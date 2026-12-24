//! Persistent chat link history, Twitch clip metadata and direct MP4 downloader.

use crate::config::{app_dir, CLIPS_DIR, LINKS_HISTORY_FILE};
use crate::log::{log as write_log, Level};
use crate::model::{AppHandle, ControlCommand, UiEvent};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

pub const MAX_LINKS: usize = 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "detail")]
pub enum DownloadState {
    Idle,
    Downloading,
    Done(PathBuf),
    Error(String),
}

impl Default for DownloadState {
    fn default() -> Self {
        Self::Idle
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedLink {
    pub id: u64,
    pub timestamp: String,
    pub username: String,
    pub user_color: String,
    pub url: String,
    pub title: Option<String>,
    pub thumbnail_url: Option<String>,
    pub is_clip: bool,
    pub clip_slug: Option<String>,
    pub download_state: DownloadState,
}

impl Default for SavedLink {
    fn default() -> Self {
        Self {
            id: 0,
            timestamp: String::new(),
            username: String::new(),
            user_color: "#FFFFFF".to_owned(),
            url: String::new(),
            title: None,
            thumbnail_url: None,
            is_clip: false,
            clip_slug: None,
            download_state: DownloadState::Idle,
        }
    }
}

pub fn links_path() -> PathBuf {
    app_dir().join(LINKS_HISTORY_FILE)
}

pub fn clips_dir() -> PathBuf {
    app_dir().join(CLIPS_DIR)
}

/// Load only the last 30 lines of `links_history.jsonl` into RAM.
pub fn load_recent_links() -> VecDeque<SavedLink> {
    let bytes = match fs::read(links_path()) {
        Ok(bytes) => bytes,
        Err(_) => return VecDeque::with_capacity(MAX_LINKS),
    };
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    let tail = if lines.len() > MAX_LINKS {
        &lines[lines.len() - MAX_LINKS..]
    } else {
        &lines[..]
    };
    let mut out = VecDeque::with_capacity(MAX_LINKS);
    for line in tail {
        if let Ok(mut link) = serde_json::from_str::<SavedLink>(line) {
            // A download interrupted by a restart becomes idle again.
            if link.download_state == DownloadState::Downloading {
                link.download_state = DownloadState::Idle;
            }
            out.push_back(link);
        }
    }
    out
}

pub fn append_link(link: &SavedLink) {
    let mut persisted = link.clone();
    if persisted.download_state == DownloadState::Downloading {
        persisted.download_state = DownloadState::Idle;
    }
    let Ok(line) = serde_json::to_string(&persisted) else {
        return;
    };
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(links_path()) {
        let _ = writeln!(file, "{}", line);
    }
}

/// Rewrite the bounded history (used when metadata such as a clip title changes).
pub fn save_all(links: &VecDeque<SavedLink>) {
    let mut content = String::new();
    for link in links.iter().rev().take(MAX_LINKS) {
        let mut persisted = link.clone();
        if persisted.download_state == DownloadState::Downloading {
            persisted.download_state = DownloadState::Idle;
        }
        if let Ok(line) = serde_json::to_string(&persisted) {
            content.push_str(&line);
            content.push('\n');
        }
    }
    let _ = fs::write(links_path(), content);
}

pub fn clear_links(handle: &AppHandle) {
    if let Ok(mut state) = handle.state.lock() {
        state.links.clear();
    }
    let _ = fs::write(links_path(), "");
    handle.repaint_all();
}

/// Find `http://` and `https://` URLs in chat text, trimming trailing punctuation.
pub fn extract_urls(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i + 7 <= bytes.len() {
        let starts_http = bytes[i..].starts_with(b"https://");
        let starts_plain = bytes[i..].starts_with(b"http://");
        if !starts_http && !starts_plain {
            i += 1;
            continue;
        }
        if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
            i += 1;
            continue;
        }
        let start = i;
        i += if starts_http { 8 } else { 7 };
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'<' && bytes[i] != b'"' {
            i += 1;
        }
        let slice = &text[start..i];
        // Preserve balanced parentheses, cut at an unmatched closing one.
        let mut cut = i;
        let mut open_parens = 0i32;
        for (offset, ch) in slice.char_indices() {
            match ch {
                '(' => open_parens += 1,
                ')' if open_parens > 0 => open_parens -= 1,
                ')' => {
                    cut = start + offset;
                    break;
                }
                _ => {}
            }
        }
        let mut trimmed = &text[start..cut];
        while let Some(last) = trimmed.chars().last() {
            if matches!(
                last,
                '.' | ',' | '!' | '?' | ';' | ':' | '\'' | '"' | ']' | '}' | '\u{BB}' | '\u{203A}'
            ) {
                trimmed = &trimmed[..trimmed.len() - last.len_utf8()];
            } else {
                break;
            }
        }
        let url = trimmed.to_owned();
        let authority = url.split([':', '/']).nth(2).unwrap_or("");
        if url.len() >= 8 && authority.contains('.') && !out.contains(&url) {
            out.push(url);
        }
    }
    out
}

/// Extract a clean Twitch clip slug from `clips.twitch.tv/<slug>` or
/// `twitch.tv/<channel>/clip/<slug>`, stripping any query parameters.
pub fn parse_clip_slug(url: &str) -> Option<String> {
    let no_query = url.split(['?', '#']).next().unwrap_or(url);
    let no_scheme = no_query
        .strip_prefix("https://")
        .or_else(|| no_query.strip_prefix("http://"))
        .unwrap_or(no_query);
    let no_scheme = no_scheme.trim_start_matches("www.").trim_start_matches("m.");
    let parts: Vec<&str> = no_scheme.split('/').filter(|part| !part.is_empty()).collect();
    let slug = if parts.first().is_some_and(|host| host.eq_ignore_ascii_case("clips.twitch.tv")) {
        parts.get(1).copied()
    } else if parts.first().is_some_and(|host| host.eq_ignore_ascii_case("twitch.tv")) {
        let clip_pos = parts.iter().position(|part| part.eq_ignore_ascii_case("clip"));
        clip_pos.and_then(|pos| parts.get(pos + 1).copied())
    } else {
        None
    }?;
    let clean: String = slug
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if clean.len() >= 2 && clean.len() == slug.len() {
        Some(clean)
    } else {
        None
    }
}

pub fn clip_url(slug: &str) -> String {
    format!("https://clips.twitch.tv/{}", slug)
}

/// Percent-encode a query component without adding dependencies.
pub fn url_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

pub fn sanitize_filename(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        let mapped = if ch.is_ascii_alphanumeric() { ch } else { '_' };
        out.push(mapped);
        if out.chars().count() >= 80 {
            break;
        }
    }
    let cleaned = out.trim_matches('_').to_owned();
    if cleaned.is_empty() { "clip".to_owned() } else { cleaned }
}

pub fn html_unescape(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#x27;", "'")
}

pub fn parse_og_meta(html: &str) -> (Option<String>, Option<String>) {
    let mut title = None;
    let mut image = None;
    for tag in html.split('<').filter(|part| part.starts_with("meta")) {
        let lower = tag.to_ascii_lowercase();
        let prop = if lower.contains("property=\"og:title\"") || lower.contains("property='og:title'") {
            Some("title")
        } else if lower.contains("property=\"og:image\"") || lower.contains("property='og:image'") {
            Some("image")
        } else {
            None
        };
        let Some(kind) = prop else { continue };
        let Some(content_start) = tag.find("content=") else { continue };
        let rest = &tag[content_start + "content=".len()..];
        let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            continue;
        };
        let Some(end_rel) = rest[1..].find(quote) else { continue };
        let value = html_unescape(&rest[1..1 + end_rel]).trim().to_owned();
        if value.is_empty() {
            continue;
        }
        match kind {
            "title" if title.is_none() => title = Some(value),
            "image" if image.is_none() => image = Some(value),
            _ => {}
        }
    }
    (title, image)
}

/// Persist every detected URL immediately and enqueue clip metadata fetches.
pub fn record_urls(
    handle: &AppHandle,
    text: &str,
    username: &str,
    user_color: &str,
    timestamp: &str,
) {
    let urls = extract_urls(text);
    if urls.is_empty() {
        return;
    }
    let mut new_links = Vec::new();
    {
        let mut state = handle.state();
        for url in urls {
            let slug = parse_clip_slug(&url);
            let id = state.next_link_id;
            state.next_link_id = state.next_link_id.saturating_add(1);
            let link = SavedLink {
                id,
                timestamp: timestamp.to_owned(),
                username: username.to_owned(),
                user_color: user_color.to_owned(),
                url: url.clone(),
                title: None,
                thumbnail_url: None,
                is_clip: slug.is_some(),
                clip_slug: slug.clone(),
                download_state: DownloadState::Idle,
            };
            state.links.push_back(link.clone());
            while state.links.len() > MAX_LINKS {
                state.links.pop_front();
            }
            new_links.push(link);
        }
    }
    for link in &new_links {
        append_link(link);
        if let Some(slug) = &link.clip_slug {
            handle.send_command(ControlCommand::FetchClipPreview { slug: slug.clone() });
        }
    }
    handle.repaint_all();
}

/// Apply asynchronous clip metadata / download state updates to shared link history.
pub fn apply_ui_event(handle: &AppHandle, event: &UiEvent) {
    match event {
        UiEvent::ClipPreview {
            slug,
            title,
            thumbnail_url,
            ..
        } => {
            let mut persist = false;
            if let Ok(mut state) = handle.state.lock() {
                for link in state.links.iter_mut() {
                    if link.clip_slug.as_deref() == Some(slug.as_str()) {
                        if let Some(value) = title {
                            link.title = Some(value.clone());
                        }
                        if let Some(value) = thumbnail_url {
                            link.thumbnail_url = Some(value.clone());
                        }
                        persist = true;
                    }
                }
            }
            if persist {
                let snapshot = handle
                    .state()
                    .links
                    .iter()
                    .cloned()
                    .collect::<VecDeque<_>>();
                save_all(&snapshot);
            }
        }
        UiEvent::LinkDownload { id, state: dl_state } => {
            let mut changed = false;
            if let Ok(mut state) = handle.state.lock() {
                for link in state.links.iter_mut() {
                    if link.id == *id {
                        link.download_state = dl_state.clone();
                        changed = true;
                        break;
                    }
                }
            }
            if changed {
                let snapshot = handle
                    .state()
                    .links
                    .iter()
                    .cloned()
                    .collect::<VecDeque<_>>();
                save_all(&snapshot);
            }
        }
        _ => {}
    }
}

pub fn start_download(handle: &AppHandle, id: u64, slug: &str, title: &str) {
    if let Ok(mut state) = handle.state.lock() {
        for link in state.links.iter_mut() {
            if link.id == id {
                link.download_state = DownloadState::Downloading;
                break;
            }
        }
    }
    handle.repaint_all();
    handle.send_command(ControlCommand::DownloadClip {
        id,
        slug: slug.to_owned(),
        title: title.to_owned(),
    });
}

pub fn open_url_in_browser(url: &str) {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
    }
}

pub fn open_folder(dir: &std::path::Path) {
    let _ = fs::create_dir_all(dir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("explorer")
            .arg(dir)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("explorer").arg(dir).spawn();
    }
}

pub fn open_clips_folder() {
    open_folder(&clips_dir());
}

pub fn log_link_error(handle: &AppHandle, message: &str) {
    write_log(&handle.logs, Level::Warn, format!("clip download: {}", message));
}
