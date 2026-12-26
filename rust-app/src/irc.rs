//! Anonymous Twitch IRC client with reconnect and keep-alive.

//! The session is kept alive by the standard IRC `PING`/`PONG` exchange: a
//! quiet channel that produces no messages must never trigger a reconnect. An
//! automatic reconnect fires ONLY when the underlying TCP connection actually
//! drops or fails (read EOF / `Ok(0)`, socket I/O error, or a failed initial
//! connect) and the user did not manually click the disconnect control.
//!
//! This task never touches the GUI directly. It only sends `UiEvent`s and
//! receives `ControlCommand`s through bounded channels.

use crate::irc_handlers;
use crate::irc_parse::parse;
use crate::log::{log as write_log, Level};
use crate::model::{AppHandle, ControlCommand, SystemStyle, UiEvent};
use crate::sanitize::validate_channel;
use std::io;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::OwnedWriteHalf;
use tokio::net::TcpStream;
use tokio::sync::mpsc;

const HOST: &str = "irc.chat.twitch.tv";
const PORT: u16 = 6667;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const KEEPALIVE_EVERY: Duration = Duration::from_secs(30);
const MAX_RECONNECTS: u32 = 12;

enum SessionEnd {
    Stop,
    Idle,
    Switch(String),
    Lost { reason: String, recovered: bool },
}

pub async fn run(handle: AppHandle, mut commands: mpsc::Receiver<ControlCommand>) {
    let nick = anonymous_nick();
    let initial = handle.state().app.last_channel.clone();
    let mut target = validate_channel(&initial).ok();
    let mut reconnect_attempt = 0u32;

    let mut poll = tokio::time::interval(Duration::from_millis(200));
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    while !handle.is_shutting_down() {
        let Some(channel) = target.clone() else {
            tokio::select! {
                command = commands.recv() => {
                    if let Some(command) = command {
                        if let Some(next) = apply_idle_command(&handle, command) {
                            target = Some(next);
                            reconnect_attempt = 0;
                        }
                    } else {
                        break;
                    }
                }
                _ = poll.tick() => {}
            }
            continue;
        };

        let result = connect_once(&handle, &channel, &nick, &mut commands).await;
        match result {
            SessionEnd::Stop => break,
            SessionEnd::Idle => {
                target = None;
                reconnect_attempt = 0;
            }
            SessionEnd::Switch(next) => {
                target = Some(next);
                reconnect_attempt = 0;
            }
            SessionEnd::Lost { reason, recovered } => {
                if recovered {
                    reconnect_attempt = 0;
                } else {
                    reconnect_attempt = reconnect_attempt.saturating_add(1);
                }
                if reconnect_attempt > MAX_RECONNECTS {
                    write_log(&handle.logs, Level::Warn, "too many reconnect attempts");
                    handle.send_event(crate::model::UiEvent::Fatal(
                        "\u{421}\u{43B}\u{438}\u{448}\u{43A}\u{43E}\u{43C} \u{43C}\u{43D}\u{43E}\u{433}\u{43E} \u{43F}\u{43E}\u{43F}\u{44B}\u{442}\u{43E}\u{43A} \u{43F}\u{435}\u{440}\u{435}\u{43F}\u{43E}\u{434}\u{43A}\u{43B}\u{44E}\u{447}\u{435}\u{43D}\u{438}\u{44F}".to_owned(),
                    ));
                    handle.send_event(UiEvent::Status {
                        connected: false,
                        connecting: false,
                        channel: None,
                    });
                    target = None;
                    continue;
                }
                let delay = backoff(reconnect_attempt);
                write_log(
                    &handle.logs,
                    Level::Warn,
                    format!("connection lost ({}), retry in {}s", reason, delay.as_secs()),
                );
                handle.send_event(UiEvent::Status {
                    connected: false,
                    connecting: true,
                    channel: Some(channel.clone()),
                });
                handle.send_event(UiEvent::System {
                    text: "[!] \u{41F}\u{435}\u{440}\u{435}\u{43F}\u{43E}\u{434}\u{43A}\u{43B}\u{44E}\u{447}\u{435}\u{43D}\u{438}\u{435}...".to_owned(),
                    style: SystemStyle::Warn,
                });
                if let Ok(mut state) = handle.state.lock() {
                    state.stats.reconnects = state.stats.reconnects.saturating_add(1);
                }
                tokio::select! {
                    command = commands.recv() => {
                        if let Some(command) = command {
                            match command {
                                // Disconnect cancels the pending auto-reconnect
                                // immediately and clears the connecting status.
                                ControlCommand::Disconnect => {
                                    log(&handle, Level::Info, "disconnect requested");
                                    handle.send_event(UiEvent::Status {
                                        connected: false,
                                        connecting: false,
                                        channel: None,
                                    });
                                    target = None;
                                    reconnect_attempt = 0;
                                }
                                other => {
                                    if let Some(next) = apply_idle_command(&handle, other) {
                                        target = Some(next);
                                        reconnect_attempt = 0;
                                    } else {
                                        target = None;
                                    }
                                }
                            }
                        } else {
                            break;
                        }
                    }
                    _ = tokio::time::sleep(delay) => {}
                }
            }
        }
    }

    log(&handle, Level::Info, "IRC task stopped");
}

fn log(handle: &AppHandle, level: Level, text: impl Into<String>) {
    write_log(&handle.logs, level, text);
}

fn apply_idle_command(handle: &AppHandle, command: ControlCommand) -> Option<String> {
    match command {
        ControlCommand::Connect(raw) => match validate_channel(&raw) {
            Ok(channel) => {
                write_log(&handle.logs, Level::Info, format!("connect requested: #{}", channel));
                if let Ok(mut state) = handle.state.lock() {
                    state.app.last_channel = channel.clone();
                }
                crate::config::save(crate::config::APP_STATE_FILE, &handle.state().app);
                Some(channel)
            }
            Err(error) => {
                write_log(&handle.logs, Level::Warn, format!("invalid channel: {}", error));
                None
            }
        },
        ControlCommand::Stop => None,
        _ => None,
    }
}

fn anonymous_nick() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    format!("justinfan{:05}", seed % 100_000)
}

fn backoff(attempt: u32) -> Duration {
    let seconds = match attempt {
        0 => 3,
        1 => 6,
        _ => 15,
    };
    Duration::from_secs(seconds)
}

async fn connect_once(
    handle: &AppHandle,
    channel: &str,
    nick: &str,
    commands: &mut mpsc::Receiver<ControlCommand>,
) -> SessionEnd {
    handle.send_event(UiEvent::Status {
        connected: false,
        connecting: true,
        channel: Some(channel.to_owned()),
    });
    log(handle, Level::Info, format!("connecting to {}:{}", HOST, PORT));

    let stream = match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((HOST, PORT))).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) => {
            return SessionEnd::Lost {
                reason: error.to_string(),
                recovered: false,
            }
        }
        Err(_) => {
            return SessionEnd::Lost {
                reason: "connect timeout".to_owned(),
                recovered: false,
            }
        }
    };
    let _ = stream.set_nodelay(true);
    let (reader, mut writer) = stream.into_split();

    let handshake = format!(
        "PASS oauth:anonymous\r\nNICK {}\r\nCAP REQ :twitch.tv/tags twitch.tv/commands twitch.tv/membership\r\nJOIN #{}\r\n",
        nick, channel
    );
    if let Err(error) = write_line(&mut writer, &handshake).await {
        return SessionEnd::Lost {
            reason: error.to_string(),
            recovered: false,
        };
    }

    let mut reader = BufReader::new(reader);
    let mut line = String::new();
    let mut keepalive = tokio::time::interval(KEEPALIVE_EVERY);
    keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut recovered = false;
    let mut announced = false;

    loop {
        if handle.is_shutting_down() {
            return SessionEnd::Stop;
        }
        line.clear();
        tokio::select! {
            command = commands.recv() => {
                let Some(command) = command else { return SessionEnd::Stop };
                match command {
                    ControlCommand::Stop => return SessionEnd::Stop,
                    ControlCommand::Disconnect => {
                        log(handle, Level::Info, "disconnect requested");
                        handle.send_event(UiEvent::Status {
                            connected: false,
                            connecting: false,
                            channel: None,
                        });
                        handle.send_event(UiEvent::System {
                            text: "\u{41E}\u{442}\u{43A}\u{43B}\u{44E}\u{447}\u{435}\u{43D}\u{43E} \u{43E}\u{442} \u{447}\u{430}\u{442}\u{430}".to_owned(),
                            style: SystemStyle::Info,
                        });
                        return SessionEnd::Idle;
                    }
                    ControlCommand::Connect(raw) => match validate_channel(&raw) {
                        Ok(next) => return SessionEnd::Switch(next),
                        Err(error) => log(handle, Level::Warn, format!("invalid channel: {}", error)),
                    },
                    // Translation and downloads belong to the HTTP task.
                    _ => {}
                }
            }
            _ = keepalive.tick() => {
                if let Err(error) = write_line(&mut writer, "PING :tmi.twitch.tv\r\n").await {
                    return SessionEnd::Lost { reason: error.to_string(), recovered };
                }
            }
            result = reader.read_line(&mut line) => {
                match result {
                    Ok(0) => {
                        return SessionEnd::Lost {
                            reason: "connection closed by server".to_owned(),
                            recovered,
                        }
                    }
                    Ok(_) => {
                        let content = line.trim_end_matches(['\r', '\n']).to_owned();
                        if !content.is_empty() {
                            let parsed = parse(&content);
                            match handle_line(handle, &parsed, channel, nick, &mut writer).await {
                                Ok(line_recovered) => {
                                    if line_recovered && !announced {
                                        announced = true;
                                        handle.send_event(UiEvent::Status {
                                            connected: true,
                                            connecting: false,
                                            channel: Some(channel.to_owned()),
                                        });
                                        handle.send_event(UiEvent::System {
                                            text: format!("[OK] \u{41F}\u{43E}\u{434}\u{43A}\u{43B}\u{44E}\u{447}\u{435}\u{43D}\u{43E} \u{43A} #{}", channel),
                                            style: SystemStyle::Connect,
                                        });
                                    }
                                    recovered |= line_recovered;
                                }
                                Err(error) => {
                                    return SessionEnd::Lost { reason: error, recovered };
                                }
                            }
                        }
                    }
                    Err(error) => {
                        return SessionEnd::Lost { reason: error.to_string(), recovered };
                    }
                }
            }
        }
    }
}

async fn handle_line(
    handle: &AppHandle,
    line: &crate::irc_parse::IrcLine,
    channel: &str,
    nick: &str,
    writer: &mut OwnedWriteHalf,
) -> Result<bool, String> {
    match line.command.as_str() {
        "PING" => {
            let payload = if line.trailing.is_empty() { "tmi.twitch.tv" } else { &line.trailing };
            let response = format!("PONG :{}\r\n", payload.replace(['\r', '\n'], ""));
            write_line(writer, &response).await.map_err(|e| e.to_string())?;
        }
        "PONG" => {
            if let Ok(mut state) = handle.state.lock() {
                state.stats.pings = state.stats.pings.saturating_add(1);
                state.connection.last_activity_epoch = current_epoch();
            }
        }
        "PRIVMSG" => irc_handlers::privmsg(handle, line),
        "USERNOTICE" => irc_handlers::usernotice(handle, line),
        "CLEARCHAT" => irc_handlers::clearchat(handle, line),
        "CLEARMSG" => irc_handlers::clearmsg(handle, line),
        "ROOMSTATE" => irc_handlers::roomstate(handle, line),
        "NOTICE" => {
            irc_handlers::notice(handle, line);
            let message_id = line.tag("msg-id");
            if matches!(message_id, "login_failed" | "err_loginfo" | "wrong_channel") {
                return Err(format!("notice: {}", message_id));
            }
        }
        "WHISPER" => irc_handlers::whisper(handle, line),
        "JOIN" => {
            let from_self = line
                .prefix
                .split('!')
                .next()
                .unwrap_or("")
                .eq_ignore_ascii_case(nick);
            let joined = line.params.first().map(String::as_str).unwrap_or("");
            if from_self && joined.eq_ignore_ascii_case(&format!("#{}", channel)) {
                return Ok(true);
            }
        }
        "366" | "376" => return Ok(true),
        "ERROR" => return Err("server error".to_owned()),
        "RECONNECT" => return Err("server requested reconnect".to_owned()),
        _ => {}
    }
    Ok(false)
}

fn current_epoch() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

async fn write_line(writer: &mut OwnedWriteHalf, text: &str) -> io::Result<()> {
    writer.write_all(text.as_bytes()).await?;
    writer.flush().await
}

