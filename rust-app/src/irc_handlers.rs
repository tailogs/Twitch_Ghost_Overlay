//! Translation of parsed IRC events into overlay messages.

use crate::config::{has_badge, EmoteDisplayMode};
use crate::irc_parse::IrcLine;
use crate::model::{
    AppHandle, ChatMessage, ControlCommand, PendingNotice, ReplyContext, SystemStyle, UiEvent,
};
use crate::sanitize::{
    censor_profanity, format_duration, has_highlight, mention_names,
    is_bot_message, is_invisible_tag_char, is_user_ignored,
    parse_bot_list, parse_emotes_tag, parse_unicode_emojis, process_chat_commands,
    reply_mention_prefix_len, sanitize_color, sanitize_message,
    sanitize_plain_segment, sanitize_username, valid_emote_id,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

fn unescape_irc_tag(value: &str) -> String {
    value.replace("\\s", " ").replace("\\:", ";").replace("\\\\", "\\")
}

fn truncate_snippet(value: &str, max_chars: usize) -> String {
    let clean = value.replace('\n', " ").replace('\r', " ");
    let chars: Vec<char> = clean.chars().collect();
    if chars.len() <= max_chars {
        clean
    } else {
        let mut out: String = chars[..max_chars].iter().collect();
        out.push('\u{2026}');
        out
    }
}

fn system(handle: &AppHandle, text: impl Into<String>, style: SystemStyle) {
    handle.send_event(UiEvent::System {
        text: text.into(),
        style,
    });
}

/// Build the visible chat text and emote ranges aligned to it.
///
/// Twitch `emotes` ranges are resolved against the raw IRC text first (before
/// stripping invisible anti-duplicate tag characters). Here we slice those
/// ranges out *first* and only strip invisible characters from the remaining
/// plain-text segments, so an emote such as `dearheSemaK\u{034F}rik` is
/// replaced whole and never leaves trailing `"ik"` characters behind.
///
/// When `graphical_emojis` is enabled, standard Unicode emoji clusters inside
/// the plain-text segments are additionally emitted as inline `twemoji:` emote
/// tokens (colorful PNGs, like Twitch web chat). With the setting disabled the
/// text is left untouched so egui renders the regular font glyphs.
fn assemble_chat_text(
    raw: &str,
    raw_emotes: &[(usize, usize, String)],
    graphical_emojis: bool,
) -> (String, Vec<(usize, usize, String)>) {
    const LIMIT: usize = 500;
    let raw_chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(raw.len());
    let mut out_emotes = Vec::with_capacity(raw_emotes.len());
    let mut cursor = 0usize;

    // Append one plain-text segment, collecting any inline Unicode emoji
    // tokens with ranges rebased onto the assembled output text.
    let push_segment = |out: &mut String,
                        out_emotes: &mut Vec<(usize, usize, String)>,
                        segment: &str| {
        if graphical_emojis {
            let base = out.chars().count();
            let (text, emoji_tokens) = parse_unicode_emojis(&sanitize_plain_segment(segment));
            out.push_str(&text);
            for (start, end, id) in emoji_tokens {
                out_emotes.push((base + start, base + end, id));
            }
        } else {
            out.push_str(&sanitize_plain_segment(segment));
        }
    };

    for (start, end, id) in raw_emotes {
        let start = (*start).min(raw_chars.len());
        let end = (*end).min(raw_chars.len());
        if start < cursor || end <= start {
            continue;
        }
        if start > cursor {
            let segment: String = raw_chars[cursor..start].iter().collect();
            push_segment(&mut out, &mut out_emotes, &segment);
        }
        let clean_emote: String = raw_chars[start..end]
            .iter()
            .copied()
            .filter(|c| !is_invisible_tag_char(*c))
            .take(60)
            .collect();
        let emote_start = out.chars().count();
        out.push_str(&clean_emote);
        let emote_end = out.chars().count();
        if emote_end > emote_start {
            out_emotes.push((emote_start, emote_end, id.clone()));
        }
        cursor = end;
    }
    if cursor < raw_chars.len() {
        let segment: String = raw_chars[cursor..].iter().collect();
        push_segment(&mut out, &mut out_emotes, &segment);
    }
    // Inline emoji tokens can only be appended after Twitch emote ranges, so a
    // final stable sort keeps every range ordered and non-overlapping.
    out_emotes.sort_by_key(|item| item.0);
    // Final length guard: keep ranges aligned with the truncated text.
    let max = LIMIT * 2;
    if out.chars().count() > max {
        out = out.chars().take(max - 1).collect::<String>() + "\u{2026}";
        out_emotes.retain(|(s, e, _)| *s < max - 1 && *e <= max - 1);
    }
    (out, out_emotes)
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

    let fallback_color = color_for_user(&login);
    let name_color = sanitize_color({
        let color = line.tag("color");
        if color.is_empty() { &fallback_color } else { color }
    });

    let timestamp = clock_string();

    let badges = line.tag("badges");
    let is_channel_owner = has_badge(badges, "broadcaster")
        || state.connection.channel.as_deref().is_some_and(|channel| {
            channel.trim().trim_start_matches('#').eq_ignore_ascii_case(&login)
        });

    // A companion `PRIVMSG` cancels the deferred `USERNOTICE` card for Twitch
    // highlights and text-input Channel Points rewards, so the two never stack.
    // Only the oldest matching notice is cancelled: the remaining ones are
    // flushed in strict arrival order by `flush_pending_usernotice`.
    {
        let now = Instant::now();
        let msg_id = line.tag("msg-id");
        let reward_id = line.tag("custom-reward-id");
        state.pending_usernotice.retain(|notice| {
            now.duration_since(notice.received_at) < Duration::from_secs(2)
        });
        if let Some(pos) = state.pending_usernotice.iter().position(|notice| {
            notice.login == login
                && ((msg_id == "highlighted-message" && notice.msg_id == "highlighted-message")
                    || (!reward_id.is_empty()
                        && !notice.custom_reward_id.is_empty()
                        && notice.custom_reward_id == reward_id))
        }) {
            state.pending_usernotice.remove(pos);
        }
    }

    let custom_bots = parse_bot_list(&state.overlay.custom_ignored_bots);
    let hide_bots = state.overlay.hide_known_bots;
    let role_filter = state.overlay.chat_role_filter;
    if is_user_ignored(
        &login,
        &state.filters.ignored_users,
        hide_bots,
        &custom_bots,
        is_channel_owner,
    ) || (!is_channel_owner && !role_filter.allows(badges))
    {
        state.stats.filtered_messages = state.stats.filtered_messages.saturating_add(1);
        return;
    }

    let badge = if badges.starts_with("broadcaster") {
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

    let is_privileged = line.tag("mod") == "1"
        || line.tag("vip") == "1"
        || line.tag("subscriber") == "1"
        || line.tag("badges").contains("broadcaster");
    // Early captures: the 7TV and builtin-GIF blocks below run before the
    // generic settings snapshot further down in this function.
    let safe_emote_fallback = state.overlay.safe_emote_fallback;
    let twitch_builtin_gifs = state.overlay.twitch_builtin_gifs;

    const MSG_LIMIT: usize = 500;
    let raw_text: String = line.trailing.chars().take(MSG_LIMIT * 2).collect();
    let emotes_raw = line.tag("emotes");
    // Resolve ranges on the original raw IRC text FIRST, before stripping the
    // redundant reply mention prefix or invisible anti-duplicate tag chars.
    let raw_emotes = if emotes_raw.is_empty() {
        Vec::new()
    } else {
        parse_emotes_tag(emotes_raw, &raw_text)
    };

    // Reply quote metadata from IRCv3 tags (used to decide whether the overlay
    // renders a quote block, and reused below to avoid recomputing it).
    let reply_parent_body = line.tag("reply-parent-msg-body");
    let tag_reply_context = if reply_parent_body.is_empty() {
        None
    } else {
        let parent_name = line.tag("reply-parent-display-name");
        let author = if parent_name.is_empty() {
            line.tag("reply-parent-user-login")
        } else {
            parent_name
        };
        let snippet = unescape_irc_tag(reply_parent_body);
        if author.is_empty() || snippet.is_empty() {
            None
        } else {
            Some(ReplyContext {
                author: author.to_owned(),
                snippet: truncate_snippet(&snippet, 160),
            })
        }
    };
    let has_reply_tags = !line.tag("reply-parent-msg-id").is_empty()
        || !line.tag("reply-parent-user-login").is_empty()
        || !line.tag("reply-parent-display-name").is_empty();

    let mut body_raw = raw_text;
    let mut raw_emotes = raw_emotes;
    // Strip Twitch's prepended `@<reply_user> ` ONLY when the reply quote block
    // will actually be drawn and the user did not opt to keep the mention,
    // shifting emote ranges into the rebased text.
    if !state.overlay.keep_reply_mention && has_reply_tags && tag_reply_context.is_some() {
        if let Some(prefix_chars) = reply_mention_prefix_len(
            &body_raw,
            line.tag("reply-parent-user-login"),
            line.tag("reply-parent-display-name"),
        ) {
            body_raw = body_raw.chars().skip(prefix_chars).collect();
            let mut shifted = Vec::with_capacity(raw_emotes.len());
            for (s, e, id) in raw_emotes {
                if s >= prefix_chars {
                    shifted.push((s - prefix_chars, e - prefix_chars, id));
                }
            }
            raw_emotes = shifted;
        }
    }

    let (mut text, mut emotes) = assemble_chat_text(
        &body_raw,
        &raw_emotes,
        state.overlay.graphical_emojis,
    );
    // 7TV channel emotes: match whole words not already covered by a Twitch emote.
    let seventv_map = state.seventv_emotes.clone();
    if !seventv_map.is_empty() {
        let chars: Vec<char> = text.chars().collect();
        let mut covered = vec![false; chars.len()];
        for (s, e, _) in &emotes {
            for i in (*s).min(covered.len())..(*e).min(covered.len()) {
                covered[i] = true;
            }
        }
        // Exact case-sensitive whole-word boundaries when fallback protection is
        // enabled: short Cyrillic/ASCII words like `\u{434}\u{430}` must never
        // collide with emote names that embed punctuation. The legacy looser
        // class (allowing `! : -`) is kept behind the toggle for backwards parity.
        let is_word_char = |c: char| -> bool {
            if safe_emote_fallback {
                c.is_alphanumeric() || c == '_'
            } else {
                c.is_alphanumeric() || c == '_' || c == '!' || c == ':' || c == '-'
            }
        };
        let mut i = 0usize;
        while i < chars.len() {
            let c = chars[i];
            if !is_word_char(c) {
                i += 1;
                continue;
            }
            let start = i;
            while i < chars.len() && is_word_char(chars[i]) {
                i += 1;
            }
            let end = i;
            if start < covered.len() && covered[start] { continue; }
            let word: String = chars[start..end].iter().collect();
            if let Some(id) = seventv_map.get(&word) {
                if emotes.len() < 60 {
                    emotes.push((start, end, id.clone()));
                }
            }
        }
        emotes.sort_by_key(|item| item.0);
    }

    // Twitch built-in GIF picker: `[<Title> GIF by <Author>]` resolves to a
    // Giphy animation. Role-gated exactly like direct GIF links and gated by
    // the `twitch_builtin_gifs` toggle; falls back to plain text otherwise.
    let builtin_gif = if twitch_builtin_gifs && is_privileged {
        builtin_gif_title(line.trailing.as_str()).map(|title| format!("giphy:{}", title))
    } else {
        None
    };

    // IRCv3 `custom-reward-id` marks a Channel Points text reward. Only text
    // rewards reach IRC: click-only rewards are never delivered to chat.
    let custom_reward = !line.tag("custom-reward-id").is_empty();
    let twitch_highlight = line.tag("msg-id") == "highlighted-message";
    if (custom_reward || twitch_highlight) && text.is_empty() {
        // Twitch normally omits these, but keep a readable marker just in case.
        text = "[GIFT] [\u{43D}\u{430}\u{433}\u{440}\u{430}\u{434}\u{430} \u{430}\u{43A}\u{442}\u{438}\u{432}\u{438}\u{440}\u{43E}\u{432}\u{430}\u{43D}\u{430}]".to_owned();
    } else if twitch_highlight {
        // Twitch prepends `* ` to highlighted messages; the compact badge in the
        // chat card replaces that marker. Emote/emoji ranges are rebased so
        // inline images stay aligned with the shortened text.
        if let Some(stripped) = text.strip_prefix("* ") {
            let prefix = 2usize;
            text = stripped.to_owned();
            emotes.retain(|(s, _, _)| *s >= prefix);
            for (s, e, _) in emotes.iter_mut() {
                *s -= prefix;
                *e -= prefix;
            }
        }
    }

    let viewer_media_enabled = state.overlay.viewer_media_enabled;
    let media_url = if is_privileged && viewer_media_enabled {
        crate::sanitize::extract_urls(&line.trailing)
            .into_iter()
            .find(|url| is_media_url(url))
    } else {
        None
    };

    // Emote/sticker display modes run on the assembled text + resolved emotes.
    let emote_mode = state.overlay.emote_display_mode;
    let has_emote_or_sticker = !emotes.is_empty() || builtin_gif.is_some() || media_url.is_some();
    let skip_by_emote_mode = match emote_mode {
        EmoteDisplayMode::All => false,
        EmoteDisplayMode::OnlyWithEmotesOrStickers => !has_emote_or_sticker,
        EmoteDisplayMode::IgnoreEmoteOnlyMessages => {
            has_emote_or_sticker && !has_regular_words(&text, &emotes)
        }
    };
    if skip_by_emote_mode || text.is_empty() {
        state.stats.filtered_messages = state.stats.filtered_messages.saturating_add(1);
        return;
    }

    let is_reply = !line.tag("reply-parent-user-login").is_empty()
        || !line.tag("reply-parent-msg-id").is_empty();
    let first_msg = line.tag("first-msg") == "1";

    // Prefer IRCv3 reply tags, otherwise resolve ANY `@mention` in the text
    // against the ring buffer of the last 100 parsed messages.
    let reply_context = if reply_parent_body.is_empty() {
        mention_names(&text).iter().find_map(|mentioned| {
            let target = mentioned.to_ascii_lowercase();
            state.recent_messages.iter().rev().find_map(|prev| {
                let prev_login = prev.display_name.to_ascii_lowercase();
                if prev_login == target {
                    Some(ReplyContext {
                        author: prev.display_name.clone(),
                        snippet: truncate_snippet(&prev.text, 160),
                    })
                } else {
                    None
                }
            })
        })
    } else {
        tag_reply_context
    };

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

    // Censoring is skipped for messages with real emotes (the word boundaries
    // are unreliable there). Inline Unicode emoji tokens do not affect text
    // boundaries, so they must not disable the profanity filter.
    let has_real_emotes = emotes.iter().any(|(_, _, id)| !id.starts_with("twemoji:"));
    let (censored_text, censored_ranges) = if !has_real_emotes && censor_enabled {
        censor_profanity(&text)
    } else {
        (text.clone(), Vec::new())
    };
    let (processed, command_response) = process_chat_commands(&censored_text, language_ru);
    let needs_translation = auto_translate
        && !is_reply
        && crate::http::should_translate(&processed, &state.app.language);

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
        });
    }
    if first_msg {
        system(
            handle,
            format!("{} \u{43D}\u{430}\u{43F}\u{438}\u{441}\u{430}\u{43B} \u{43F}\u{435}\u{440}\u{432}\u{43E}\u{435} \u{441}\u{43E}\u{43E}\u{431}\u{449}\u{435}\u{43D}\u{438}\u{435}!", display_name),
            SystemStyle::FirstMsg,
        );
    }
    crate::log::log(
        &handle.logs,
        crate::log::Level::Chat,
        format!("{}: {}", display_name, censored_text),
    );

    let mut message = ChatMessage {
        seq: 0,
        login: login.clone(),
        display_name,
        text: processed,
        name_color,
        badge,
        emotes,
        is_highlighted,
        is_reward: custom_reward,
        is_twitch_highlight: twitch_highlight,
        timestamp,
        command_response,
        censored: censored_ranges,
        reply_context,
        is_bot: is_bot_message(&login, &line.trailing),
        msg_id: line.tag("id").to_owned(),
        is_deleted: false,
        media_url: media_url.clone(),
        builtin_gif: builtin_gif.clone(),
        created_at: Instant::now(),
        exiting_at: None,
    };
    if let Some(url) = media_url {
        handle.send_command(ControlCommand::FetchViewerMedia { url });
    }
    if let Some(key) = builtin_gif {
        if let Some(title) = key.strip_prefix("giphy:") {
            handle.send_command(ControlCommand::ResolveBuiltinGif {
                key: key.clone(),
                title: title.to_owned(),
            });
        }
    }
    if let Ok(mut state) = handle.state.lock() {
        message.seq = state.next_message_seq();
        state.recent_messages.push_back(message.clone());
        while state.recent_messages.len() > 100 {
            state.recent_messages.pop_front();
        }
    }
    handle.send_event(UiEvent::Chat(message));
}

/// True when the visible text still has at least one regular word outside the
/// resolved Twitch/7TV emote ranges (used to discard emote-only messages).
fn has_regular_words(text: &str, emotes: &[(usize, usize, String)]) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut covered = vec![false; chars.len()];
    for (s, e, _) in emotes {
        for i in (*s).min(chars.len())..(*e).min(chars.len()) {
            covered[i] = true;
        }
    }
    let plain: String = chars
        .iter()
        .enumerate()
        .filter(|(i, _)| !covered[*i])
        .map(|(_, c)| *c)
        .collect();
    plain
        .split_whitespace()
        .any(|word| word.chars().any(|c| c.is_alphanumeric()))
}

pub fn usernotice(handle: &AppHandle, line: &IrcLine) {
    let mut state = handle.state();
    if !state.app.show_events {
        return;
    }
    let language = crate::i18n::Lang::from_str(&state.app.language);
    let msg_id = line.tag("msg-id");
    let reward_id = line.tag("custom-reward-id");
    let raw_system = line.tag("system-msg");
    // When the UI is Russian, always build clean localized text for the known
    // alert types instead of echoing Twitch's raw English `system-msg`.
    let text = match localized_usernotice(msg_id, line, language) {
        Some(text) => text,
        None if raw_system.is_empty() => build_usernotice_text(msg_id, line),
        None => raw_system.replace("\\s", " "),
    };
    if text.is_empty() {
        return;
    }
    // Highlights and text-input Channel Points rewards are always followed by a
    // PRIVMSG from the same user, which already carries a compact badge inside
    // the chat card. Defer this system card briefly and let `privmsg` cancel it.
    if msg_id == "highlighted-message" || !reward_id.is_empty() {
        let received_at = Instant::now();
        state
            .pending_usernotice
            .retain(|notice| received_at.duration_since(notice.received_at) < Duration::from_secs(10));
        while state.pending_usernotice.len() >= 12 {
            state.pending_usernotice.pop_front();
        }
        let login = {
            let value = line.tag("login");
            if value.is_empty() {
                line.tag("display-name").to_ascii_lowercase()
            } else {
                value.to_ascii_lowercase()
            }
        };
        state.pending_usernotice.push_back(PendingNotice {
            login,
            msg_id: msg_id.to_owned(),
            custom_reward_id: reward_id.to_owned(),
            received_at,
            text: text.clone(),
            style: usernotice_style(msg_id),
        });
        // Only the first deferred notice schedules the flush: a burst of notices
        // is then drained in one chronological pass, so cards can never be
        // reordered by racing per-notice timers.
        let schedule = !state.pending_usernotice_flush;
        state.pending_usernotice_flush = true;
        drop(state);
        if !schedule {
            return;
        }
        let notify_handle = handle.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(400)).await;
            if notify_handle.is_shutting_down() {
                return;
            }
            flush_pending_usernotice(&notify_handle);
        });
        return;
    }
    state.stats.events = state.stats.events.saturating_add(1);
    drop(state);
    system(handle, text, usernotice_style(msg_id));
}

/// Emit every deferred `USERNOTICE` card that is no longer cancelable, oldest
/// first, then clear the queue.
///
/// Strict chronological order is guaranteed because the queue is a `VecDeque`
/// drained from the front in a single pass instead of one timer per notice.
fn flush_pending_usernotice(handle: &AppHandle) {
    let (ready, remaining) = {
        let mut state = handle.state();
        let now = Instant::now();
        let mut ready = Vec::with_capacity(state.pending_usernotice.len());
        while let Some(notice) = state.pending_usernotice.pop_front() {
            // The companion PRIVMSG had 400 ms to arrive; anything older is a
            // real standalone event that must be shown.
            if now.duration_since(notice.received_at) < Duration::from_millis(400) {
                state.pending_usernotice.push_front(notice);
                break;
            }
            ready.push(notice);
        }
        let remaining = !state.pending_usernotice.is_empty();
        state.pending_usernotice_flush = remaining;
        (ready, remaining)
    };
    for notice in ready {
        {
            let mut state = handle.state();
            state.stats.events = state.stats.events.saturating_add(1);
        }
        system(handle, notice.text, notice.style);
    }
    if remaining && !handle.is_shutting_down() {
        // Younger notices in the same burst are not cancelable yet: keep the
        // single flush chain alive instead of spawning one timer per notice.
        let next = handle.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            if next.is_shutting_down() {
                return;
            }
            flush_pending_usernotice(&next);
        });
    }
}

/// Localized Russian text for the common USERNOTICE alert types. Returns `None`
/// when the language is not Russian or the notice type is not localized here,
/// so the caller can fall back to Twitch's original `system-msg`.
fn localized_usernotice(
    msg_id: &str,
    line: &IrcLine,
    language: crate::i18n::Lang,
) -> Option<String> {
    if language != crate::i18n::Lang::Ru {
        return None;
    }
    use crate::i18n::fmt;
    let name = {
        let value = line.tag("display-name");
        if value.is_empty() { line.tag("login").to_owned() } else { value.to_owned() }
    };
    let who = name.as_str();
    let lang = language;
    match msg_id {
        "viewermilestone" => {
            let count = {
                let value = line.tag("msg-param-value");
                if value.is_empty() { line.tag("msg-param-streak-months") } else { value }
            };
            Some(fmt(lang, "notice_milestone", &[who, fallback(count, "\u{2014}")]))
        }
        "sub" => {
            let months = fallback(line.tag("msg-param-cumulative-months"), "1");
            Some(fmt(lang, "notice_sub", &[who, months, line.tag("msg-param-sub-plan")]))
        }
        "resub" => {
            let months = fallback(line.tag("msg-param-cumulative-months"), "\u{2014}");
            let streak = fallback(line.tag("msg-param-streak-months"), "0");
            Some(fmt(lang, "notice_resub", &[who, months, streak]))
        }
        "subgift" => {
            let recipient = fallback(line.tag("msg-param-recipient-display-name"), "\u{2014}");
            Some(fmt(lang, "notice_subgift", &[who, recipient]))
        }
        "raid" => {
            let count = fallback(line.tag("msg-param-viewerCount"), "0");
            let source = fallback(line.tag("msg-param-displayName"), who);
            Some(fmt(lang, "notice_raid", &[count, source]))
        }
        _ => None,
    }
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
        "raid" => format!("\u{420}\u{435}\u{439}\u{434}: {} \u{437}\u{440}\u{438}\u{442}\u{435}\u{43B}\u{435}\u{439} \u{43E}\u{442} {}!", if count.is_empty() { "=" } else { count }, if source.is_empty() { "=" } else { source }),
        "unraid" => format!("\u{420}\u{435}\u{439}\u{434} \u{43E}\u{442}\u{43C}\u{435}\u{43D}\u{451}\u{43D}: {}", name),
        "sub" => format!("{} \u{43E}\u{444}\u{43E}\u{440}\u{43C}\u{438}\u{43B} \u{43F}\u{43E}\u{434}\u{43F}\u{438}\u{441}\u{43A}\u{443} \u{43D}\u{430} {} \u{43C}\u{435}\u{441}. ({})", name, if months.is_empty() { "1" } else { months }, line.tag("msg-param-sub-plan")),
        "resub" => format!("{} \u{43F}\u{440}\u{43E}\u{434}\u{43B}\u{438}\u{43B} \u{43F}\u{43E}\u{434}\u{43F}\u{438}\u{441}\u{43A}\u{443} ({} \u{43C}\u{435}\u{441}., \u{441}\u{435}\u{440}\u{438}\u{44F} {})", name, if months.is_empty() { "=" } else { months }, if streak.is_empty() { "0" } else { streak }),
        "subgift" => format!("{} \u{43F}\u{43E}\u{434}\u{430}\u{440}\u{438}\u{43B} \u{43F}\u{43E}\u{434}\u{43F}\u{438}\u{441}\u{43A}\u{443} {}!", name, fallback(line.tag("msg-param-recipient-display-name"), "=")),
        "submysterygift" => format!("{} \u{43F}\u{43E}\u{434}\u{430}\u{440}\u{438}\u{43B} {} \u{43F}\u{43E}\u{434}\u{43F}\u{438}\u{441}\u{43E}\u{43A} \u{441}\u{43E}\u{43E}\u{431}\u{449}\u{435}\u{441}\u{442}\u{432}\u{443}!", name, fallback(line.tag("msg-param-mass-gift-count"), "=")),
        "anonsubgift" => format!("\u{410}\u{43D}\u{43E}\u{43D}\u{438}\u{43C} \u{43F}\u{43E}\u{434}\u{430}\u{440}\u{438}\u{43B} \u{43F}\u{43E}\u{434}\u{43F}\u{438}\u{441}\u{43A}\u{443} {}", fallback(line.tag("msg-param-recipient-display-name"), "=")),
        "anonsubmysterygift" => format!("\u{410}\u{43D}\u{43E}\u{43D}\u{438}\u{43C} \u{43F}\u{43E}\u{434}\u{430}\u{440}\u{438}\u{43B} {} \u{43F}\u{43E}\u{434}\u{43F}\u{438}\u{441}\u{43E}\u{43A} \u{441}\u{43E}\u{43E}\u{431}\u{449}\u{435}\u{441}\u{442}\u{432}\u{443}!", fallback(line.tag("msg-param-mass-gift-count"), "=")),
        "giftpaidupgrade" => format!("{} \u{430}\u{43F}\u{433}\u{440}\u{435}\u{439}\u{434} \u{43F}\u{43E}\u{434}\u{430}\u{440}\u{43A}\u{430} \u{43E}\u{442} {}", name, fallback(line.tag("msg-param-sender-login"), "=")),
        "primepaidupgrade" => format!("{} \u{430}\u{43F}\u{433}\u{440}\u{435}\u{439}\u{434} Prime \u{2192} \u{43F}\u{43B}\u{430}\u{442}\u{43D}\u{430}\u{44F} \u{43F}\u{43E}\u{434}\u{43F}\u{438}\u{441}\u{43A}\u{430}", name),
        "bitsbadgetier" => format!("{} \u{43F}\u{43E}\u{43B}\u{443}\u{447}\u{438}\u{43B} Bits-\u{431}\u{435}\u{439}\u{434}\u{436} \u{437}\u{430} {} \u{431}\u{438}\u{442}\u{441}\u{43E}\u{432}!", name, fallback(line.tag("msg-param-threshold"), "=")),
        "announcement" => if line.trailing.is_empty() { "\u{410}\u{43D}\u{43E}\u{43D}\u{441}".to_owned() } else { line.trailing.clone() },
        "viewermilestone" => format!("{} \u{434}\u{43E}\u{441}\u{442}\u{438}\u{433} \u{432}\u{435}\u{445}\u{438}: {} = {}", name, line.tag("msg-param-category"), line.tag("msg-param-value")),
        "ritual" => format!("{} \u{432}\u{44B}\u{43F}\u{43E}\u{43B}\u{43D}\u{438}\u{43B} \u{440}\u{438}\u{442}\u{443}\u{430}\u{43B}: {}", name, line.tag("msg-param-ritual-name")),
        "rewardgift" => format!("{} \u{43F}\u{43E}\u{43B}\u{443}\u{447}\u{438}\u{43B} \u{43D}\u{430}\u{433}\u{440}\u{430}\u{434}\u{443} \u{437}\u{430} \u{43F}\u{440}\u{43E}\u{441}\u{43C}\u{43E}\u{442}\u{440}", name),
        "communitypayforward" | "standardpayforward" => format!("{} \u{43E}\u{43F}\u{43B}\u{430}\u{442}\u{438}\u{43B} \u{43F}\u{43E}\u{434}\u{43F}\u{438}\u{441}\u{43A}\u{443} \u{432}\u{43F}\u{435}\u{440}\u{451}\u{434}", name),
        "charitydonation" => if line.trailing.is_empty() { format!("{}: \u{431}\u{43B}\u{430}\u{433}\u{43E}\u{442}\u{432}\u{43E}\u{440}\u{438}\u{442}\u{435}\u{43B}\u{44C}\u{43D}\u{44B}\u{439} \u{434}\u{43E}\u{43D}\u{430}\u{442}", name) } else { line.trailing.clone() },
        _ => if line.trailing.is_empty() { format!("\u{421}\u{43E}\u{431}\u{44B}\u{442}\u{438}\u{435}: {}", msg_id) } else { line.trailing.clone() },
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
    let login = line.tag("login").to_ascii_lowercase();
    // Twitch removes every message of a banned/timed-out user; keep the cards
    // but mark them deleted exactly like web chat does. This runs before the
    // `show_events` gate so moderation always shows up in the chat itself,
    // even when system cards are hidden.
    if !login.is_empty() {
        handle.send_event(UiEvent::DeleteUser { login: login.clone() });
    }
    let mut state = handle.state();
    if !state.app.show_events {
        return;
    }
    let duration = line.tag("ban-duration");
    let reason = line.tag("ban-reason");
    let text = if login.is_empty() {
        "\u{427}\u{430}\u{442} \u{43E}\u{447}\u{438}\u{449}\u{435}\u{43D} \u{43C}\u{43E}\u{434}\u{435}\u{440}\u{430}\u{442}\u{43E}\u{440}\u{43E}\u{43C}".to_owned()
    } else if duration.is_empty() {
        format!("@{} \u{2014} \u{431}\u{430}\u{43D}", login)
    } else {
        format!("@{} \u{2014} \u{442}\u{430}\u{439}\u{43C}\u{430}\u{443}\u{442} {}", login, format_duration(duration))
    };
    let style = if login.is_empty() {
        SystemStyle::Clear
    } else if duration.is_empty() {
        SystemStyle::Ban
    } else {
        SystemStyle::Timeout
    };
    let full = if !reason.is_empty() && login.is_empty() == false {
        format!("{} \u{B7} {}", text, sanitize_message(reason, false))
    } else {
        text
    };
    state.stats.events = state.stats.events.saturating_add(1);
    drop(state);
    system(handle, full, style);
}

pub fn clearmsg(handle: &AppHandle, line: &IrcLine) {
    let login = fallback(line.tag("login"), "=");
    let target = line.tag("target-msg-id");
    // Mark the on-screen card as deleted before the `show_events` gate: the
    // deletion marker belongs to the chat itself, not to system cards.
    if !target.is_empty() {
        handle.send_event(UiEvent::Delete { id: target.to_owned() });
    }
    let mut state = handle.state();
    if !state.app.show_events {
        return;
    }
    let deleted = sanitize_message(&line.trailing, false);
    state.stats.events = state.stats.events.saturating_add(1);
    drop(state);
    let text = if deleted.is_empty() {
        format!("\u{421}\u{43E}\u{43E}\u{431}\u{449}\u{435}\u{43D}\u{438}\u{435} \u{43E}\u{442} @{} \u{443}\u{434}\u{430}\u{43B}\u{435}\u{43D}\u{43E}", login)
    } else {
        format!("@{}: {}", login, deleted)
    };
    system(handle, text, SystemStyle::Delete);
}

fn is_media_url(url: &str) -> bool {
    let lower = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    lower.ends_with(".gif") || lower.ends_with(".webp")
}

/// Extract the title from Twitch's built-in GIF picker format:
/// `[<Title> GIF by <Author>]`. Returns `None` when the message is not a
/// single built-in GIF token. Matching is case-insensitive on the `" GIF by "`
/// marker while preserving the original title characters for the lookup.
fn builtin_gif_title(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let inner = trimmed.strip_prefix('[')?.strip_suffix(']')?;
    let lower = inner.to_lowercase();
    let marker = " gif by ";
    let pos = lower.find(marker)?;
    if pos == 0 {
        return None;
    }
    let title: String = inner[..pos].trim().chars().take(100).collect();
    if title.is_empty() {
        None
    } else {
        Some(title)
    }
}

pub fn roomstate(handle: &AppHandle, line: &IrcLine) {
    let room_id = line.tag("room-id").trim().to_owned();
    let mut request_room: Option<String> = None;
    {
        let mut state = handle.state();
        if !room_id.is_empty() && state.connection.room_id.as_deref() != Some(room_id.as_str()) {
            state.connection.room_id = Some(room_id.clone());
            state.seventv_emotes.clear();
            state.seventv_room_id = None;
            request_room = Some(room_id.clone());
        }
    }
    if let Some(room_id) = request_room {
        handle.send_command(ControlCommand::FetchChannelEmotes { room_id });
    }

    let state = handle.state();
    if !state.app.show_events {
        return;
    }
    let language = crate::i18n::Lang::from_str(&state.app.language);
    drop(state);

    // Only modes that are actually active are reported, so a normal room never
    // produces a line full of `slow=0, r9k=0` noise.
    let mut modes: Vec<&'static str> = Vec::new();
    let slow = line.tag("slow").parse::<u32>().unwrap_or(0);
    if slow > 0 {
        modes.push(match language {
            crate::i18n::Lang::Ru => SLOW_RU,
            crate::i18n::Lang::En => SLOW_EN,
        });
    }
    if line.tag("subs-only") == "1" {
        modes.push(match language {
            crate::i18n::Lang::Ru => SUBS_ONLY_RU,
            crate::i18n::Lang::En => SUBS_ONLY_EN,
        });
    }
    if line.tag("emote-only") == "1" {
        modes.push(match language {
            crate::i18n::Lang::Ru => EMOTE_ONLY_RU,
            crate::i18n::Lang::En => EMOTE_ONLY_EN,
        });
    }
    let followers_only = line.tag("followers-only").parse::<i64>().unwrap_or(-1);
    if followers_only >= 0 {
        modes.push(match language {
            crate::i18n::Lang::Ru => FOLLOWERS_ONLY_RU,
            crate::i18n::Lang::En => FOLLOWERS_ONLY_EN,
        });
    }
    if line.tag("r9k") == "1" {
        modes.push(match language {
            crate::i18n::Lang::Ru => R9K_RU,
            crate::i18n::Lang::En => R9K_EN,
        });
    }

    let prefix = match language {
        crate::i18n::Lang::Ru => ROOM_PREFIX_RU,
        crate::i18n::Lang::En => ROOM_PREFIX_EN,
    };
    let text = if modes.is_empty() {
        let standard = match language {
            crate::i18n::Lang::Ru => STANDARD_RU,
            crate::i18n::Lang::En => STANDARD_EN,
        };
        format!("{}{}", prefix, standard)
    } else {
        format!("{}{}", prefix, modes.join(", "))
    };
    system(handle, text, SystemStyle::Info);
}

// Room-mode labels. Kept as plain constants so both languages share one path.
const ROOM_PREFIX_RU: &str = "\u{420}\u{435}\u{436}\u{438}\u{43C} \u{447}\u{430}\u{442}\u{430}: ";
const ROOM_PREFIX_EN: &str = "Chat mode: ";
const STANDARD_RU: &str = "\u{41E}\u{431}\u{44B}\u{447}\u{43D}\u{44B}\u{439}";
const STANDARD_EN: &str = "Standard";
const SLOW_RU: &str = "\u{43C}\u{435}\u{434}\u{43B}\u{435}\u{43D}\u{43D}\u{44B}\u{439} \u{440}\u{435}\u{436}\u{438}\u{43C}";
const SLOW_EN: &str = "slow mode";
const SUBS_ONLY_RU: &str = "\u{442}\u{43E}\u{43B}\u{44C}\u{43A}\u{43E} \u{434}\u{43B}\u{44F} \u{441}\u{430}\u{431}\u{441}\u{43A}\u{440}\u{438}\u{431}\u{435}\u{440}\u{43E}\u{432}";
const SUBS_ONLY_EN: &str = "subscribers only";
const EMOTE_ONLY_RU: &str = "\u{442}\u{43E}\u{43B}\u{44C}\u{43A}\u{43E} \u{441}\u{43C}\u{430}\u{439}\u{43B}\u{44B}";
const EMOTE_ONLY_EN: &str = "emotes only";
const FOLLOWERS_ONLY_RU: &str = "\u{442}\u{43E}\u{43B}\u{44C}\u{43A}\u{43E} \u{434}\u{43B}\u{44F} \u{444}\u{43E}\u{43B}\u{43B}\u{43E}\u{432}\u{435}\u{440}\u{43E}\u{432}";
const FOLLOWERS_ONLY_EN: &str = "followers only";
const R9K_RU: &str = "\u{443}\u{43D}\u{438}\u{43A}\u{430}\u{43B}\u{44C}\u{43D}\u{44B}\u{435} \u{441}\u{43E}\u{43E}\u{431}\u{449}\u{435}\u{43D}\u{438}\u{44F}";
const R9K_EN: &str = "unique messages only";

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
