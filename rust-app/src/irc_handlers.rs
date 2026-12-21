//! Translation of parsed IRC events into overlay messages.

use crate::irc_parse::IrcLine;
use crate::model::{AppHandle, ChatMessage, ControlCommand, SystemStyle, UiEvent};
use crate::sanitize::{
    censor_profanity, count_words, format_duration, has_highlight, has_mention,
    is_user_ignored, parse_emotes_tag, process_chat_commands, sanitize_color,
    sanitize_message, sanitize_username, valid_emote_id,
};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_COLORS: &[&str] = &[
    "#FF6699", "#00FFAA", "#FFAA00", "#66CCFF", "#FF66CC", "#AAFF66",
    "#FF8855", "#88AAFF", "#FFCC44", "#AA88FF", "#44FFCC", "#FF6644",
];

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn clock_string() -> String {
    let secs = now_secs() % 86_400;
    format!("{:02}:{:02}", secs / 3600, (secs / 60) % 60)
}

fn color_for_user(login: &str) -> String {
    let sum: u32 = login.bytes().map(u32::from).sum();
    DEFAULT_COLORS[(sum as usize) % DEFAULT_COLORS.len()].to_owned()
}

fn system(handle: &AppHandle, text: impl Into<String>, style: SystemStyle) {
    handle.send_event(UiEvent::System {
        text: text.into(),
        style,
    });
}

pub fn privmsg(handle: &AppHandle, line: &IrcLine) {
    let mut state = handle.state();

    if let Some(id) = line.tags.get("id") {
        if !id.is_empty() && !state.mark_seen(id) {
            return;
        }
    }

    let prefix_user = line.prefix.split('!').next().unwrap_or("");
    let login = {
        let tag_login = line.tag("login");
        if tag_login.is_empty() {
            prefix_user.to_ascii_lowercase()
        } else {
            tag_login.to_ascii_lowercase()
        }
    };
    let display_name = sanitize_username({
        let name = line.tag("display-name");
        if name.is_empty() { prefix_user } else { name }
    });
    if display_name.is_empty() || display_name == "unknown" {
        return;
    }

    if is_user_ignored(
        &login,
        &state.filters.ignored_users,
        state.filters.auto_filter_bots,
    ) {
        state.stats.filtered_messages = state.stats.filtered_messages.saturating_add(1);
        return;
    }

    let fallback_color = color_for_user(&login);
    let name_color = sanitize_color({
        let color = line.tag("color");
        if color.is_empty() { &fallback_color } else { color }
    });

    let badge = if line.tag("badges").starts_with("broadcaster") {
        Some("[LIVE]".to_owned())
    } else if line.tag("mod") == "1" {
        Some("[MOD]".to_owned())
    } else if line.tag("vip") == "1" {
        Some("[VIP]".to_owned())
    } else if line.tag("subscriber") == "1" {
        Some("[SUB]".to_owned())
    } else {
        None
    };

    const MSG_LIMIT: usize = 500;
    let mut text: String = line.trailing.chars().take(MSG_LIMIT * 2).collect();
    let emotes_raw = line.tag("emotes");
    let emotes = if emotes_raw.is_empty() {
        Vec::new()
    } else {
        parse_emotes_tag(emotes_raw, &text)
    };
    text = sanitize_message(&text, !emotes.is_empty());

    let custom_reward = !line.tag("custom-reward-id").is_empty();
    let twitch_highlight = line.tag("msg-id") == "highlighted-message";
    if custom_reward || twitch_highlight {
        if text.is_empty() {
            text = "[GIFT] [награда активирована]".to_owned();
        } else {
            text = format!("{} {}", if twitch_highlight { "*" } else { "Подарок" }, text);
        }
        drop(state);
        if custom_reward {
            system(handle, format!("{} активировал награду", display_name), SystemStyle::Reward);
        } else {
            system(handle, format!("{} подсветил сообщение", display_name), SystemStyle::Highlight);
        }
        state = handle.state();
    }
    if text.is_empty() {
        return;
    }

    let is_reply = !line.tag("reply-parent-user-login").is_empty()
        || !line.tag("reply-parent-msg-id").is_empty();
    let first_msg = line.tag("first-msg") == "1";

    state.stats.record_message(
        &login,
        line.tag("badges"),
        line.tag("mod") == "1",
        line.tag("subscriber") == "1",
        line.tag("vip") == "1",
    );
    state.connection.last_activity_epoch = now_secs();

    let is_highlighted = has_highlight(
        &text,
        state.filters.highlight_enabled,
        &state.filters.highlight_keywords,
    );
    let censor_enabled = state.app.censor_enabled;
    let auto_translate = state.app.auto_translate;
    let language_ru = state.app.language == "ru";

    let (censored_text, censored_ranges) = if emotes.is_empty() && censor_enabled {
        censor_profanity(&text)
    } else {
        (text.clone(), Vec::new())
    };
    let (processed, command_response) = process_chat_commands(&censored_text, language_ru);
    let needs_translation = auto_translate
        && processed.chars().count() >= 2
        && !processed.trim_start().starts_with('!')
        && !processed.trim_start().starts_with('/')
        && !has_mention(&processed)
        && count_words(&processed) >= 2
        && !is_reply
        && emotes.is_empty();

    // Alerts are checked on the original text (before commands/censoring).
    let alerts_config = state.alerts.clone();
    let alert_match = if alerts_config.enabled {
        let lower = text.to_lowercase();
        alerts_config.alerts.iter().enumerate().find_map(|(index, alert)| {
            alert.keywords.iter().find(|keyword| {
                let key = keyword.trim().to_ascii_lowercase();
                !key.is_empty() && lower.contains(&key)
            }).map(|keyword| (index, keyword.to_ascii_lowercase()))
        })
    } else {
        None
    };
    if let Some((index, key)) = alert_match {
        let cooldown = alerts_config.cooldown;
        let last = state.alert_last_fired.get(&key).copied().unwrap_or(0);
        if now_secs().saturating_sub(last) >= cooldown {
            state.alert_last_fired.insert(key, now_secs());
            if state.alert_last_fired.len() > 500 {
                if let Some(oldest) = state.alert_last_fired.keys().next().cloned() {
                    state.alert_last_fired.remove(&oldest);
                }
            }
            let alert = alerts_config.alerts.get(index).cloned();
            if let Some(alert) = alert {
                let url = alert.image_url.clone();
                drop(state);
                handle.send_event(UiEvent::Alert { index, bytes: None });
                handle.send_command(ControlCommand::FetchAlert { index, url });
                system(
                    handle,
                    format!("Алерт: {}", alert.label),
                    SystemStyle::Alert,
                );
                state = handle.state();
            }
        }
    }

    let unique_emote_ids: Vec<String> = {
        let mut ids = Vec::new();
        for (_, _, id) in &emotes {
            if valid_emote_id(id) && !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        ids
    };
    drop(state);

    for id in unique_emote_ids {
        handle.send_command(ControlCommand::FetchEmote { id });
    }
    if needs_translation {
        handle.send_command(ControlCommand::Translate {
            text: censored_text.clone(),
            name_color: name_color.clone(),
        });
    }
    if first_msg {
        system(
            handle,
            format!("{} написал первое сообщение!", display_name),
            SystemStyle::FirstMsg,
        );
    }
    crate::log::log(
        &handle.logs,
        crate::log::Level::Chat,
        format!("{}: {}", display_name, censored_text),
    );

    handle.send_event(UiEvent::Chat(ChatMessage {
        id: line.tags.get("id").cloned(),
        display_name,
        text: processed,
        name_color,
        badge,
        emotes,
        is_highlighted,
        timestamp: clock_string(),
        command_response,
        censored: censored_ranges,
    }));
}

pub fn usernotice(handle: &AppHandle, line: &IrcLine) {
    let mut state = handle.state();
    if !state.app.show_events {
        return;
    }
    let msg_id = line.tag("msg-id");
    let raw_system = line.tag("system-msg");
    let text = if raw_system.is_empty() {
        build_usernotice_text(msg_id, line)
    } else {
        raw_system.replace("\\s", " ")
    };
    if text.is_empty() {
        return;
    }
    state.stats.events = state.stats.events.saturating_add(1);
    drop(state);
    system(handle, text, usernotice_style(msg_id));
}

fn build_usernotice_text(msg_id: &str, line: &IrcLine) -> String {
    let name = {
        let value = line.tag("display-name");
        if value.is_empty() { line.tag("login").to_owned() } else { value.to_owned() }
    };
    let source = line.tag("msg-param-displayName");
    let count = line.tag("msg-param-viewerCount");
    let months = line.tag("msg-param-cumulative-months");
    let streak = line.tag("msg-param-streak-months");
    match msg_id {
        "raid" => format!("Рейд: {} зрителей от {}!", if count.is_empty() { "=" } else { count }, if source.is_empty() { "=" } else { source }),
        "unraid" => format!("Рейд отменён: {}", name),
        "sub" => format!("{} оформил подписку на {} мес. ({})", name, if months.is_empty() { "1" } else { months }, line.tag("msg-param-sub-plan")),
        "resub" => format!("{} продлил подписку ({} мес., серия {})", name, if months.is_empty() { "=" } else { months }, if streak.is_empty() { "0" } else { streak }),
        "subgift" => format!("{} подарил подписку {}!", name, fallback(line.tag("msg-param-recipient-display-name"), "=")),
        "submysterygift" => format!("{} подарил {} подписок сообществу!", name, fallback(line.tag("msg-param-mass-gift-count"), "=")),
        "anonsubgift" => format!("Аноним подарил подписку {}", fallback(line.tag("msg-param-recipient-display-name"), "=")),
        "anonsubmysterygift" => format!("Аноним подарил {} подписок сообществу!", fallback(line.tag("msg-param-mass-gift-count"), "=")),
        "giftpaidupgrade" => format!("{} апгрейд подарка от {}", name, fallback(line.tag("msg-param-sender-login"), "=")),
        "primepaidupgrade" => format!("{} апгрейд Prime → платная подписка", name),
        "bitsbadgetier" => format!("{} получил Bits-бейдж за {} битсов!", name, fallback(line.tag("msg-param-threshold"), "=")),
        "announcement" => if line.trailing.is_empty() { "Анонс".to_owned() } else { line.trailing.clone() },
        "viewermilestone" => format!("{} достиг вехи: {} = {}", name, line.tag("msg-param-category"), line.tag("msg-param-value")),
        "ritual" => format!("{} выполнил ритуал: {}", name, line.tag("msg-param-ritual-name")),
        "rewardgift" => format!("{} получил награду за просмотр", name),
        "communitypayforward" | "standardpayforward" => format!("{} оплатил подписку вперёд", name),
        "charitydonation" => if line.trailing.is_empty() { format!("{}: благотворительный донат", name) } else { line.trailing.clone() },
        _ => if line.trailing.is_empty() { format!("Событие: {}", msg_id) } else { line.trailing.clone() },
    }
}

fn fallback<'a>(value: &'a str, default: &'a str) -> &'a str {
    if value.is_empty() { default } else { value }
}

fn usernotice_style(msg_id: &str) -> SystemStyle {
    match msg_id {
        "raid" => SystemStyle::Raid,
        "sub" | "resub" | "giftpaidupgrade" | "primepaidupgrade" | "communitypayforward" | "standardpayforward" => SystemStyle::Sub,
        "subgift" | "submysterygift" | "anonsubgift" | "anonsubmysterygift" | "rewardgift" => SystemStyle::GiftSub,
        "bitsbadgetier" => SystemStyle::Bits,
        "announcement" => SystemStyle::Announce,
        _ => SystemStyle::Event,
    }
}

pub fn clearchat(handle: &AppHandle, line: &IrcLine) {
    let mut state = handle.state();
    if !state.app.show_events {
        return;
    }
    let login = line.tag("login").to_ascii_lowercase();
    let duration = line.tag("ban-duration");
    let reason = line.tag("ban-reason");
    let text = if login.is_empty() {
        "Чат очищен модератором".to_owned()
    } else if duration.is_empty() {
        format!("@{} — бан", login)
    } else {
        format!("@{} — таймаут {}", login, format_duration(duration))
    };
    let style = if login.is_empty() {
        SystemStyle::Clear
    } else if duration.is_empty() {
        SystemStyle::Ban
    } else {
        SystemStyle::Timeout
    };
    let full = if !reason.is_empty() && login.is_empty() == false {
        format!("{} · {}", text, sanitize_message(reason, false))
    } else {
        text
    };
    state.stats.events = state.stats.events.saturating_add(1);
    drop(state);
    system(handle, full, style);
}

pub fn clearmsg(handle: &AppHandle, line: &IrcLine) {
    let mut state = handle.state();
    if !state.app.show_events {
        return;
    }
    let login = fallback(line.tag("login"), "=");
    let target = line.tag("target-msg-id");
    let deleted = sanitize_message(&line.trailing, false);
    state.stats.events = state.stats.events.saturating_add(1);
    drop(state);
    if !target.is_empty() {
        handle.send_event(UiEvent::Delete { id: target.to_owned() });
    }
    let text = if deleted.is_empty() {
        format!("Сообщение от @{} удалено", login)
    } else {
        format!("@{}: {}", login, deleted)
    };
    system(handle, text, SystemStyle::Delete);
}

pub fn roomstate(handle: &AppHandle, line: &IrcLine) {
    let state = handle.state();
    if !state.app.show_events {
        return;
    }
    let mut changes = Vec::new();
    for (key, label) in [("slow", "slow"), ("subs-only", "subs-only"), ("emote-only", "emote-only"), ("followers-only", "followers-only"), ("r9k", "r9k"), ("unique-chat", "unique-chat")] {
        let value = line.tag(key);
        if !value.is_empty() {
            changes.push(format!("{}={}", label, value));
        }
    }
    drop(state);
    if !changes.is_empty() {
        system(handle, format!("Режим чата: {}", changes.join(", ")), SystemStyle::Info);
    }
}

pub fn notice(handle: &AppHandle, line: &IrcLine) {
    let state = handle.state();
    if !state.app.show_events {
        return;
    }
    drop(state);
    if !line.trailing.is_empty() && !line.trailing.to_ascii_lowercase().contains("authentication") {
        system(handle, line.trailing.clone(), SystemStyle::Info);
    }
}

pub fn whisper(handle: &AppHandle, line: &IrcLine) {
    let user = line.prefix.split('!').next().unwrap_or("");
    if user.is_empty() || line.trailing.is_empty() {
        return;
    }
    system(handle, format!("{}: {}", user, line.trailing), SystemStyle::Whisper);
}
