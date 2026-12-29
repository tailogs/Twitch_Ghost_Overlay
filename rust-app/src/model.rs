//! Shared types and handles connecting the IRC, UI, tray and HTTP tasks.

use crate::config::{AlertsConfig, AppState, FiltersConfig, OverlayConfig};
use crate::links::{DownloadState, SavedLink};
use crate::log::LogBuffer;
use crate::stats::Stats;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemStyle {
    Info,
    Event,
    Connect,
    Warn,
    Error,
    Delete,
    Ban,
    Timeout,
    Clear,
    Whisper,
    Raid,
    Sub,
    GiftSub,
    Bits,
    Announce,
    FirstMsg,
}

impl SystemStyle {
    /// (icon, colour, optional background tint)
    pub fn visuals(self) -> (&'static str, &'static str, Option<&'static str>) {
        match self {
            Self::Info => ("", "#AAAAAA", None),
            Self::Event => ("*", "#88AAFF", None),
            Self::Connect => ("+", "#00FF88", None),
            Self::Warn => ("!", "#FFCC44", None),
            Self::Error => ("!", "#FF4444", None),
            Self::Delete => ("-", "#FF7777", None),
            Self::Ban => ("BAN", "#FF5555", None),
            Self::Timeout => ("TIMEOUT", "#FF8800", None),
            Self::Clear => ("", "#FFAA00", None),
            Self::Whisper => ("WHISPER", "#FF88CC", None),
            Self::Raid => ("RAID", "#FF8800", Some("#1e0d00")),
            Self::Sub => ("SUB", "#00FFAA", Some("#001e0d")),
            Self::GiftSub => ("GIFT", "#FFCC44", Some("#1e1800")),
            Self::Bits => ("BITS", "#9146FF", Some("#10001e")),
            Self::Announce => ("ANN", "#44DDFF", Some("#00151e")),
            Self::FirstMsg => ("HI", "#FF88CC", Some("#1e0015")),
        }
    }

    pub fn is_framed(self) -> bool {
        matches!(
            self,
            Self::Raid | Self::Sub | Self::GiftSub | Self::Bits | Self::Announce | Self::FirstMsg
        )
    }
}

/// Quoted parent message shown as a compact thread header inside a replying card.
#[derive(Debug, Clone)]
pub struct ReplyContext {
    pub author: String,
    pub snippet: String,
}

/// Inline alert attached to the triggering user's chat card.
#[derive(Debug, Clone)]
pub struct ChatAlert {
    pub index: usize,
    /// Token tying the async image download back to this exact trigger.
    pub token: u64,
    pub started_at: Instant,
}

/// Deferred `USERNOTICE` awaiting its companion `PRIVMSG`.
#[derive(Debug, Clone)]
pub struct PendingNotice {
    pub login: String,
    pub msg_id: String,
    pub custom_reward_id: String,
    pub received_at: Instant,
}

#[derive(Debug, Clone)]
pub struct ChatMessage {
    pub id: Option<String>,
    pub display_name: String,
    pub text: String,
    pub name_color: String,
    pub badge: Option<String>,
    pub emotes: Vec<(usize, usize, String)>,
    pub is_highlighted: bool,
    /// True when the message was produced by a Channel Points text reward
    /// (IRCv3 `custom-reward-id` tag). Rendered with an accent card + badge.
    pub is_reward: bool,
    /// True for Twitch's `highlighted-message` PRIVMSG. Rendered with a compact
    /// highlighted badge and subtle accent edge inside the chat card.
    pub is_twitch_highlight: bool,
    pub timestamp: String,
    pub command_response: Option<String>,
    pub censored: Vec<(usize, usize)>,
    /// Quoted context from IRC reply tags or any `@mention` of a recent author.
    /// Rendered as an internal quote header inside the card (no horizontal indent).
    pub reply_context: Option<ReplyContext>,
    /// True for known chat bots or messages with promo links (amber accent card).
    pub is_bot: bool,
    /// Clean Twitch clip slug if the message contains a clip URL.
    pub clip_slug: Option<String>,
    /// Direct GIF/WebP viewer media URL (role-gated), rendered inline when enabled.
    pub media_url: Option<String>,
    /// Twitch built-in GIF picker key (`giphy:<title>`), resolved asynchronously
    /// into the media cache. Rendered inline when `twitch_builtin_gifs` is on.
    pub builtin_gif: Option<String>,
    /// Creation time used for the selectable entry animation.
    pub created_at: Instant,
    /// Set when a message starts its exit animation.
    pub exiting_at: Option<Instant>,
    /// Inline keyword alert rendered inside this card until its duration expires.
    pub alert: Option<ChatAlert>,
}

#[derive(Debug, Clone)]
pub enum UiEvent {
    Status {
        connected: bool,
        connecting: bool,
        channel: Option<String>,
    },
    Chat(ChatMessage),
    System {
        text: String,
        style: SystemStyle,
    },
    Translation {
        original: String,
        translated: String,
    },
    Clear,
    Delete {
        id: String,
    },
    Alert {
        index: usize,
        bytes: Option<Vec<u8>>,
        /// `0` identifies a UI test alert; positive tokens belong to a chat card.
        token: u64,
    },
    Emote {
        id: String,
        bytes: Vec<u8>,
    },
    UpdateStatus {
        latest: String,
        url: String,
        newer: bool,
        error: Option<String>,
    },
    /// OpenGraph title / thumbnail resolved for a Twitch clip.
    ClipPreview {
        slug: String,
        title: Option<String>,
        thumbnail_url: Option<String>,
        thumbnail_bytes: Option<Vec<u8>>,
    },
    /// Result of a direct clip `.mp4` download.
    LinkDownload {
        id: u64,
        state: DownloadState,
    },
    /// Decoded viewer GIF/WebP media image bytes (already bounded).
    ViewerMedia {
        url: String,
        bytes: Vec<u8>,
    },
    /// A fatal network condition that needs the UI to react (rare).
    Fatal(String),
}

#[derive(Debug, Clone)]
pub enum ControlCommand {
    Connect(String),
    Disconnect,
    Stop,
    CheckUpdates,
    Translate {
        text: String,
    },
    FetchEmote {
        id: String,
    },
    /// Resolve 7TV channel emotes for a Twitch room-id (numeric).
    FetchChannelEmotes {
        room_id: String,
    },
    /// Download and decode a viewer media image (GIF/WebP/PNG/JPG) from a direct URL.
    FetchViewerMedia {
        url: String,
    },
    /// Resolve a Twitch built-in GIF picker message by title via Giphy.
    ResolveBuiltinGif {
        key: String,
        title: String,
    },
    FetchAlert {
        index: usize,
        url: String,
        token: u64,
    },
    FetchClipPreview {
        slug: String,
    },
    DownloadClip {
        id: u64,
        slug: String,
        title: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenControl,
    ToggleOverlay,
    ToggleClickThrough,
    ToggleTheme,
    ClearChat,
    Quit,
}

#[derive(Debug, Clone, Default)]
pub struct ConnectionState {
    pub connected: bool,
    pub connecting: bool,
    pub channel: Option<String>,
    pub room_id: Option<String>,
    pub last_activity_epoch: u64,
}

pub struct SharedState {
    pub overlay: OverlayConfig,
    pub app: AppState,
    pub filters: FiltersConfig,
    pub alerts: AlertsConfig,
    pub stats: Stats,
    pub connection: ConnectionState,
    /// Cooldown key (`global`, `alert_<index>`) -> last fire time (epoch seconds).
    pub alert_last_fired: std::collections::HashMap<String, u64>,
    /// Monotonic token assigned to each keyword alert trigger (starts at 1).
    pub next_alert_token: u64,
    /// Recent `USERNOTICE` cards deferred until their companion `PRIVMSG`.
    pub pending_usernotice: VecDeque<PendingNotice>,
    /// Seen message ids (bounded).
    pub seen_ids: VecDeque<String>,
    /// Ring buffer of the last 100 parsed chat messages for `@mention` reply lookup.
    pub recent_messages: VecDeque<ChatMessage>,
    /// Last 30 chat links (newest at the back), mirrored to `links_history.jsonl`.
    pub links: VecDeque<SavedLink>,
    /// Monotonic id assigned to each saved link.
    pub next_link_id: u64,
    /// 7TV channel emotes: emote name -> synthetic emote id (id = "7tv:<emote_id>").
    pub seventv_emotes: std::collections::HashMap<String, String>,
    /// Room id the 7TV emote map belongs to.
    pub seventv_room_id: Option<String>,
}

impl SharedState {
    pub fn new(
        overlay: OverlayConfig,
        app: AppState,
        filters: FiltersConfig,
        alerts: AlertsConfig,
        links: VecDeque<SavedLink>,
    ) -> Self {
        let next_link_id = links.back().map(|link| link.id.saturating_add(1)).unwrap_or(1);
        Self {
            overlay,
            app,
            filters,
            alerts,
            stats: Stats::new(),
            connection: ConnectionState::default(),
            alert_last_fired: std::collections::HashMap::new(),
            next_alert_token: 1,
            pending_usernotice: VecDeque::with_capacity(12),
            seen_ids: VecDeque::with_capacity(1000),
            recent_messages: VecDeque::with_capacity(100),
            links,
            next_link_id,
            seventv_emotes: std::collections::HashMap::new(),
            seventv_room_id: None,
        }
    }

    pub fn mark_seen(&mut self, id: &str) -> bool {
        if self.seen_ids.iter().any(|seen| seen == id) {
            return false;
        }
        if self.seen_ids.len() >= 1000 {
            self.seen_ids.pop_front();
        }
        self.seen_ids.push_back(id.to_owned());
        true
    }
}

#[derive(Clone)]
pub struct AppHandle {
    pub shutdown: Arc<AtomicBool>,
    pub control_visible: Arc<AtomicBool>,
    pub overlay_visible: Arc<AtomicBool>,
    pub click_through: Arc<AtomicBool>,
    /// Set by the UI when visible animated emotes need continuous repaint ticks.
    pub animation_ticker: Arc<AtomicBool>,
    /// Signaled when a real batchable chat event arrives for the event batcher.
    pub batch_pending: Arc<(Mutex<bool>, Condvar)>,
    pub events: tokio::sync::mpsc::Sender<UiEvent>,
    pub commands: tokio::sync::mpsc::Sender<ControlCommand>,
    pub tray_actions: std::sync::mpsc::Sender<TrayAction>,
    pub tray_actions_rx: Arc<Mutex<std::sync::mpsc::Receiver<TrayAction>>>,
    pub state: Arc<Mutex<SharedState>>,
    pub logs: Arc<Mutex<LogBuffer>>,
    pub ui_ctx: Arc<Mutex<Option<egui::Context>>>,
    pub overlay_ctx: Arc<Mutex<Option<egui::Context>>>,
}

impl AppHandle {
    pub fn is_shutting_down(&self) -> bool {
        self.shutdown.load(Ordering::Relaxed)
    }

    pub fn request_shutdown(&self) {
        self.shutdown.store(true, Ordering::Relaxed);
        self.control_visible.store(false, Ordering::Relaxed);
        let _ = self.commands.try_send(ControlCommand::Stop);
        let (lock, cvar) = &*self.batch_pending;
        if let Ok(mut pending) = lock.lock() {
            *pending = true;
            cvar.notify_all();
        }
        self.repaint_all();
    }

    pub fn show_control(&self) {
        // Only set the flag; the UI frame applies viewport commands.
        self.control_visible.store(true, Ordering::Relaxed);
        // Wake the UI loop even when it is idle-sleeping so the flag is applied
        // immediately instead of waiting for the next unrelated event.
        self.repaint_all();
    }

    pub fn hide_control(&self) {
        self.control_visible.store(false, Ordering::Relaxed);
    }

    /// Whether the Settings window should currently be shown. Used by the frame
    /// loop to keep the hide/show flag authoritative.
    pub fn is_control_visible(&self) -> bool {
        self.control_visible.load(Ordering::Relaxed)
    }

    pub fn toggle_overlay_visible(&self) -> bool {
        let previous = self.overlay_visible.load(Ordering::Relaxed);
        let next = !previous;
        self.overlay_visible.store(next, Ordering::Relaxed);
        if let Ok(mut state) = self.state.lock() {
            state.overlay.overlay_visible = next;
            // Keep click-through state unchanged when showing/hiding overlay.
            state.overlay.click_through = self.click_through.load(Ordering::Relaxed);
        }
        next
    }

    pub fn toggle_click_through(&self) -> bool {
        let next = !self.click_through.load(Ordering::Relaxed);
        self.click_through.store(next, Ordering::Relaxed);
        if let Ok(mut state) = self.state.lock() {
            state.overlay.click_through = next;
        }
        next
    }

    pub fn send_event(&self, event: UiEvent) {
        if self.is_shutting_down() {
            return;
        }
        if let UiEvent::Status {
            connected,
            connecting,
            channel,
        } = &event
        {
            if let Ok(mut state) = self.state.lock() {
                state.connection.connected = *connected;
                state.connection.connecting = *connecting;
                state.connection.channel = channel.clone();
            }
        }
        let batchable = matches!(
            event,
            UiEvent::Chat(_) | UiEvent::System { .. } | UiEvent::Translation { .. }
        );
        if let Err(error) = self.events.try_send(event) {
            tracing::warn!(error = %error, "UI event queue full, dropping event");
        }
        if batchable {
            // Wake the batcher only when an actual chat event arrived.
            let (lock, cvar) = &*self.batch_pending;
            if let Ok(mut pending) = lock.lock() {
                *pending = true;
                cvar.notify_one();
            }
        } else {
            self.repaint_all();
        }
    }

    pub fn send_command(&self, command: ControlCommand) {
        if self.is_shutting_down() {
            return;
        }
        if let Err(error) = self.commands.try_send(command) {
            tracing::warn!(error = %error, "control queue full, dropping command");
        }
    }

    pub fn repaint_all(&self) {
        if let Ok(guard) = self.ui_ctx.lock() {
            if let Some(ctx) = guard.as_ref() {
                ctx.request_repaint();
            }
        }
        if let Ok(guard) = self.overlay_ctx.lock() {
            if let Some(ctx) = guard.as_ref() {
                ctx.request_repaint();
            }
        }
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, SharedState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
