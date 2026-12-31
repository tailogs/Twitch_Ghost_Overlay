//! Outbound HTTP work: emote/media images, clip previews and offline translation.
//!
//! Downloads run on the Tokio runtime. Results are sent back as UI events, so
//! decoding textures never blocks the network or the tray thread.

use crate::links::{self, DownloadState};
use crate::log::{log as write_log, Level};
use crate::model::{AppHandle, ControlCommand, UiEvent};
use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc;

const MAX_IMAGE_BYTES: usize = 2 * 1024 * 1024;
const MAX_CLIP_BYTES: u64 = 1024 * 1024 * 1024;
const USER_AGENT: &str = "TwitchGhostOverlay/2.3.5";
/// Fast public Twitch user lookup (no token). Used to reject non-existent
/// channels before opening an IRC session.
const TWITCH_USER_LOOKUP_URL: &str = "https://api.ivr.fi/v2/twitch/user?login=";
const SEVENTV_USER_URL: &str = "https://7tv.io/v3/users/twitch/";
const SEVENTV_CDN: &str = "https://cdn.7tv.app/emote/";
const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/tailogs/Twitch_Ghost_Overlay/releases/latest";
const GITHUB_RELEASES_PAGE: &str =
    "https://github.com/tailogs/Twitch_Ghost_Overlay/releases/latest";
const TWITCH_GQL_URL: &str = "https://gql.twitch.tv/gql";
const TWITCH_CLIENT_ID: &str = "kimne78kx3ncx6brgo4mv6wki5h1ko";
/// Giphy public API key used to resolve Twitch's built-in GIF picker messages.
/// Resolution is best-effort: any failure falls back to plain chat text.
const GIPHY_TRANSLATE_URL: &str = "https://api.giphy.com/v1/gifs/translate";
const GIPHY_API_KEY: &str = "dc6zaTOxFJmzC";
const GIPHY_MEDIA_BASE: &str = "https://media.giphy.com/media/";
/// Colorful Twemoji PNGs (72x72) used for inline Unicode emoji rendering, so
/// standard emojis look exactly like Twitch web chat. Asset names are lowercase
/// hex codepoints joined by `-`.
const TWEMOJI_BASE: &str = "https://cdn.jsdelivr.net/gh/twitter/twemoji@14.0.2/assets/72x72/";
const CLIP_METADATA_QUERY: &str =
    "query Clip($slug: ID!) { clip(slug: $slug) { title thumbnailURL } }";
const VIDEO_ACCESS_TOKEN_HASH: &str =
    "36b89d2507fce29e5ca551df756d27c1cfe079e2609642b4390aa4c35796eb11";

pub async fn run(handle: AppHandle, mut commands: mpsc::Receiver<ControlCommand>) {
    let client = match reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(8))
        .http1_only()
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            write_log(&handle.logs, Level::Warn, format!("cannot create HTTP client: {}", error));
            while commands.recv().await.is_some() {}
            return;
        }
    };

    let download_client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(600))
        .http1_only()
        .build()
        .unwrap_or_else(|_| client.clone());

    let mut emote_cache: HashMap<String, Vec<u8>> = HashMap::new();
    let cache_dir = crate::config::path_in_app_dir(crate::config::EMOTE_DIR);
    let _ = fs::create_dir_all(&cache_dir);

    while let Some(command) = commands.recv().await {
        if handle.is_shutting_down() {
            break;
        }
        match command {
            ControlCommand::Stop => break,
            ControlCommand::FetchEmote { id } => {
                if emote_cache.contains_key(&id) {
                    continue;
                }
                // Inline Unicode emojis are resolved from the Twemoji CDN and
                // cached under their `twemoji:` synthetic id. A 404 or a decode
                // failure simply never emits an event, so the overlay keeps
                // showing the original Unicode text glyph instead.
                let is_twemoji = id.starts_with("twemoji:");
                let cached_path = safe_cache_path(&cache_dir, &id);
                let bytes = match cached_path.as_ref().and_then(|path| fs::read(path).ok()) {
                    Some(bytes) if valid_image(&bytes) => Some(bytes),
                    _ => {
                        let url = emote_url_for_id(&id);
                        download(&client, &url).await
                    }
                };
                if let Some(bytes) = bytes {
                    if let Some(path) = &cached_path {
                        let _ = fs::write(path, &bytes);
                    }
                    // Emoji PNGs are tiny but numerous: keep their own bound so
                    // a busy chat cannot evict every real channel emote.
                    let cache_limit = if is_twemoji { 512 } else { 256 };
                    if emote_cache.len() >= cache_limit {
                        emote_cache.clear();
                    }
                    emote_cache.insert(id.clone(), bytes.clone());
                    handle.send_event(UiEvent::Emote { id, bytes });
                }
            }
            ControlCommand::FetchChannelEmotes { room_id } => {
                let room_id_trim = room_id.trim().to_owned();
                if room_id_trim.is_empty() || !room_id_trim.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                // Avoid refetching if we already have this room's map.
                let already = {
                    let st = handle.state();
                    st.seventv_room_id.as_deref() == Some(room_id_trim.as_str()) && !st.seventv_emotes.is_empty()
                };
                if already {
                    continue;
                }
                let client = client.clone();
                let handle = handle.clone();
                tokio::spawn(async move {
                    if let Some(map) = fetch_7tv_channel_emotes(&client, &room_id_trim).await {
                        let mut st = handle.state();
                        // Only apply if still same room.
                        if st.connection.room_id.as_deref() == Some(room_id_trim.as_str())
                            || st.seventv_room_id.is_none()
                        {
                            st.seventv_room_id = Some(room_id_trim.clone());
                            st.seventv_emotes = map;
                        }
                    }
                });
            }
            ControlCommand::FetchViewerMedia { url } => {
                let key = format!("media:{}", url);
                if emote_cache.contains_key(&key) {
                    continue;
                }
                if !is_safe_media_url(&url) {
                    continue;
                }
                // Mark as in-flight/seen to avoid duplicate downloads.
                if emote_cache.len() >= 256 {
                    emote_cache.clear();
                }
                emote_cache.insert(key, Vec::new());
                let client = client.clone();
                let handle = handle.clone();
                let url_clone = url.clone();
                tokio::spawn(async move {
                    if let Some(bytes) = download(&client, &url_clone).await {
                        handle.send_event(UiEvent::ViewerMedia { url: url_clone, bytes });
                    }
                });
            }
            ControlCommand::Translate { text } => {
                let language = handle.state().app.language.clone();
                // Target is Russian and the text is already Russian: never
                // produce a `[RU->EN]` line for it.
                let target_ru = language.eq_ignore_ascii_case("ru");
                if target_ru && contains_cyrillic(&text) {
                    continue;
                }
                let translated = if should_translate(&text, &language) {
                    translate(&text)
                } else {
                    text.clone()
                };
                if translated != text {
                    handle.send_event(UiEvent::Translation {
                        original: text,
                        translated,
                    });
                }
            }
            ControlCommand::CheckChannel { channel } => {
                // Fast non-blocking existence check on the Tokio runtime so the
                // UI thread never waits on the network.
                let client = client.clone();
                let handle = handle.clone();
                tokio::spawn(async move {
                    let exists = check_channel_exists(&client, &channel).await;
                    handle.send_event(UiEvent::ChannelCheck { channel, exists });
                });
            }
            ControlCommand::CheckUpdates => {
                // Spawn so the startup check never stalls IRC/HTTP handling
                // (e.g. when the app starts fully offline).
                let client = client.clone();
                let handle = handle.clone();
                tokio::spawn(async move {
                    let status = check_updates(&client).await;
                    handle.send_event(status);
                });
            }
            ControlCommand::FetchClipPreview { slug } => {
                let client = client.clone();
                let handle = handle.clone();
                tokio::spawn(async move {
                    let preview = fetch_clip_preview(&client, &slug).await;
                    handle.send_event(UiEvent::ClipPreview {
                        slug,
                        title: preview.as_ref().and_then(|p| p.title.clone()),
                        thumbnail_url: preview.as_ref().and_then(|p| p.thumbnail_url.clone()),
                        thumbnail_bytes: preview.and_then(|p| p.thumbnail_bytes),
                    });
                });
            }
            ControlCommand::DownloadClip { id, slug, title } => {
                let client = download_client.clone();
                let handle = handle.clone();
                tokio::spawn(async move {
                    let state = match download_clip_mp4(&client, &slug, &title).await {
                        Ok(path) => DownloadState::Done(path),
                        Err(error) => {
                            links::log_link_error(&handle, &error);
                            DownloadState::Error(error)
                        }
                    };
                    handle.send_event(UiEvent::LinkDownload { id, state });
                });
            }
            ControlCommand::ResolveBuiltinGif { key, title } => {
                // Best-effort Giphy resolution; on any failure the message stays
                // plain text (no empty/blank animated placeholder is ever shown).
                if emote_cache.contains_key(&key) {
                    continue;
                }
                if emote_cache.len() >= 256 {
                    emote_cache.clear();
                }
                // Mark in-flight to deduplicate repeated identical titles.
                emote_cache.insert(key.clone(), Vec::new());
                let client = client.clone();
                let handle = handle.clone();
                tokio::spawn(async move {
                    let resolved = resolve_builtin_gif(&client, &title).await;
                    match resolved {
                        Some(bytes) => {
                            handle.send_event(UiEvent::ViewerMedia {
                                url: key,
                                bytes,
                            });
                        }
                        None => {}
                    }
                });
            }
            ControlCommand::Connect(_) | ControlCommand::Disconnect => {}
        }
    }

    write_log(&handle.logs, Level::Info, "HTTP task stopped");
}

fn safe_cache_path(dir: &std::path::Path, id: &str) -> Option<PathBuf> {
    if id.is_empty() || id.len() > 96 {
        return None;
    }
    // Allow 7TV synthetic ids like "7tv:<id>" by hashing to a safe filename.
    let safe: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    if safe.is_empty() {
        return None;
    }
    Some(dir.join(format!("{}.img", safe)))
}

fn emote_url_for_id(id: &str) -> String {
    if let Some(name) = id.strip_prefix("twemoji:") {
        // Twemoji 72x72 PNG, e.g. `twemoji:1f973` or `twemoji:2764-fe0f`.
        return format!("{}{}.png", TWEMOJI_BASE, name);
    }
    if let Some(rest) = id.strip_prefix("7tv:") {
        // 7TV CDN: 1x.webp (small, fits overlay). 
        return format!("{}{}{}", SEVENTV_CDN, rest, "/1x.webp");
    }
    format!(
        "https://static-cdn.jtvnw.net/emoticons/v2/{}/default/dark/1.0",
        id
    )
}

fn is_safe_media_url(url: &str) -> bool {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return false;
    }
    let lower = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    lower.ends_with(".gif") || lower.ends_with(".webp") || lower.ends_with(".png") || lower.ends_with(".jpg") || lower.ends_with(".jpeg")
}

async fn fetch_7tv_channel_emotes(
    client: &reqwest::Client,
    room_id: &str,
) -> Option<HashMap<String, String>> {
    let url = format!("{}{}", SEVENTV_USER_URL, room_id);
    let resp = client
        .get(&url)
        .header("Accept", "application/json")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body = resp.bytes().await.ok()?;
    if body.len() > 2 * 1024 * 1024 {
        return None;
    }
    let v: serde_json::Value = serde_json::from_slice(&body).ok()?;
    let emotes = v
        .get("emote_set")
        .and_then(|s| s.get("emotes"))
        .and_then(|e| e.as_array())?;
    let mut out: HashMap<String, String> = HashMap::new();
    for item in emotes {
        let name = item.get("name").and_then(|n| n.as_str()).unwrap_or("");
        let id = item.get("id").and_then(|n| n.as_str()).unwrap_or("");
        if name.is_empty() || id.is_empty() {
            continue;
        }
        // Keep name as-is (7TV is case-sensitive in practice); store synthetic id.
        out.insert(name.to_owned(), format!("7tv:{}", id));
        if out.len() >= 800 {
            break;
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

fn valid_image(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return false;
    }
    image::guess_format(bytes).is_ok()
}

/// Resolve a Twitch built-in GIF picker title to a Giphy animation and return
/// decoded bytes (or `None` so the chat falls back to plain text). Giphy's
/// public translate endpoint maps a free-text title to the closest GIF; we
/// then fetch the canonical `.gif` from the media CDN.
async fn resolve_builtin_gif(client: &reqwest::Client, title: &str) -> Option<Vec<u8>> {
    let query = format!(
        "{}?api_key={}&s={}&rating=g",
        GIPHY_TRANSLATE_URL,
        GIPHY_API_KEY,
        links::url_encode(title)
    );
    let work = async {
        let response = client.get(&query).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let body = response.bytes().await.ok()?;
        if body.len() > 512 * 1024 {
            return None;
        }
        let value: serde_json::Value = serde_json::from_slice(&body).ok()?;
        let id = value["data"]["id"].as_str().filter(|s| !s.is_empty())?;
        // A canonical Giphy GIF path ends in `.gif`, which `download` accepts
        // and `load_media_anim` decodes as an animated GIF.
        let media_url = format!("{}{}/giphy.gif", GIPHY_MEDIA_BASE, id);
        download(client, &media_url).await
    };
    tokio::time::timeout(Duration::from_secs(12), work)
        .await
        .ok()
        .flatten()
}

async fn download(client: &reqwest::Client, url: &str) -> Option<Vec<u8>> {
    let mut response = client.get(url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    if response
        .content_length()
        .map(|len| len as usize > MAX_IMAGE_BYTES)
        .unwrap_or(false)
    {
        return None;
    }
    // Stream into a bounded buffer: a malicious server cannot force us to
    // allocate gigabytes even when Content-Length is missing or forged.
    let mut owned = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if owned.len().saturating_add(chunk.len()) > MAX_IMAGE_BYTES {
            return None;
        }
        owned.extend_from_slice(&chunk);
    }
    if valid_image(&owned) {
        Some(owned)
    } else {
        None
    }
}

struct ClipPreview {
    title: Option<String>,
    thumbnail_url: Option<String>,
    thumbnail_bytes: Option<Vec<u8>>,
}

/// Fetch a Twitch clip's `title` and `thumbnailURL` directly from the public
/// Twitch GraphQL endpoint (no SPA HTML scraping), then cache the thumbnail.
async fn fetch_clip_preview(client: &reqwest::Client, slug: &str) -> Option<ClipPreview> {
    let work = async {
        let body = serde_json::json!({
            "operationName": "Clip",
            "query": CLIP_METADATA_QUERY,
            "variables": { "slug": slug },
        });
        let response = client
            .post(TWITCH_GQL_URL)
            .header("Client-ID", TWITCH_CLIENT_ID)
            .json(&body)
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        let value: serde_json::Value = response.json().await.ok()?;
        let clip = &value["data"]["clip"];
        let title = clip["title"]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        let thumbnail_url = clip["thumbnailURL"]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        let thumbnail_bytes = if let Some(image_url) = &thumbnail_url {
            download_thumbnail(client, slug, image_url).await
        } else {
            None
        };
        if title.is_none() && thumbnail_bytes.is_none() {
            return None;
        }
        Some(ClipPreview {
            title,
            thumbnail_url,
            thumbnail_bytes,
        })
    };
    tokio::time::timeout(Duration::from_secs(6), work).await.ok().flatten()
}

async fn bounded_bytes(mut response: reqwest::Response, max_bytes: usize) -> Option<Vec<u8>> {
    if response
        .content_length()
        .map(|len| len as usize > max_bytes)
        .unwrap_or(false)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}

async fn download_thumbnail(client: &reqwest::Client, slug: &str, url: &str) -> Option<Vec<u8>> {
    if let Some(path) = crate::config::clip_thumbnail_path(slug) {
        if let Ok(bytes) = fs::read(&path) {
            if valid_image(&bytes) {
                return Some(bytes);
            }
        }
    }
    let response = client.get(url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let bytes = bounded_bytes(response, MAX_IMAGE_BYTES).await?;
    let img = image::load_from_memory(&bytes).ok()?.thumbnail(160, 90);
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    let png = out.into_inner();
    if let Some(path) = crate::config::clip_thumbnail_path(slug) {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, &png);
    }
    Some(png)
}

fn quality_rank(quality: &serde_json::Value) -> u64 {
    let label = quality["quality"].as_str().unwrap_or("");
    if label.eq_ignore_ascii_case("source") {
        return 10_000_000;
    }
    let resolution: u64 = label
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .unwrap_or(0);
    let fps = if label.ends_with("60") {
        60
    } else {
        quality["frameRate"].as_f64().unwrap_or(30.0) as u64
    };
    resolution.saturating_mul(1000).saturating_add(fps)
}

/// Resolve a Twitch clip's direct playback URL via the public player GraphQL
/// endpoint and stream the MP4 into `./clips/`.
async fn download_clip_mp4(
    client: &reqwest::Client,
    slug: &str,
    title: &str,
) -> Result<PathBuf, String> {
    let body = serde_json::json!({
        "operationName": "VideoAccessToken_Clip",
        "variables": { "slug": slug },
        "extensions": {
            "persistedQuery": {
                "version": 1,
                "sha256Hash": VIDEO_ACCESS_TOKEN_HASH
            }
        }
    });
    let response = tokio::time::timeout(
        Duration::from_secs(10),
        client
            .post(TWITCH_GQL_URL)
            .header("Client-ID", TWITCH_CLIENT_ID)
            .json(&body)
            .send(),
    )
    .await
    .map_err(|_| "GraphQL request timed out".to_owned())?
    .map_err(|err| format!("GraphQL request failed: {}", err))?;
    if !response.status().is_success() {
        return Err(format!("GraphQL HTTP {}", response.status()));
    }
    let value: serde_json::Value = response
        .json()
        .await
        .map_err(|err| format!("GraphQL parse failed: {}", err))?;
    let clip = &value["data"]["clip"];
    let signature = clip["playbackAccessToken"]["signature"]
        .as_str()
        .ok_or_else(|| "missing playback signature".to_owned())?;
    let token = clip["playbackAccessToken"]["value"]
        .as_str()
        .ok_or_else(|| "missing playback token".to_owned())?;
    let qualities = clip["videoQualities"]
        .as_array()
        .ok_or_else(|| "missing video qualities".to_owned())?;
    let source_url = qualities
        .iter()
        .max_by_key(|entry| quality_rank(entry))
        .and_then(|entry| entry["sourceURL"].as_str())
        .ok_or_else(|| "missing source URL".to_owned())?;

    let direct_url = format!(
        "{}?sig={}&token={}",
        source_url,
        links::url_encode(signature),
        links::url_encode(token)
    );
    let mut media = client
        .get(&direct_url)
        .send()
        .await
        .map_err(|err| format!("download request failed: {}", err))?;
    if !media.status().is_success() {
        return Err(format!("download HTTP {}", media.status()));
    }
    if media
        .content_length()
        .map(|len| len > MAX_CLIP_BYTES)
        .unwrap_or(false)
    {
        return Err("clip exceeds size limit".to_owned());
    }

    let dir = links::clips_dir();
    fs::create_dir_all(&dir).map_err(|err| format!("cannot create clips folder: {}", err))?;
    let base = if title.trim().is_empty() { slug } else { title };
    let path = dir.join(format!("{}.mp4", links::sanitize_filename(base)));
    let temp_path = path.with_extension("mp4.part");
    {
        let mut file = fs::File::create(&temp_path)
            .map_err(|err| format!("cannot create clip file: {}", err))?;
        let mut total: u64 = 0;
        while let Some(chunk) = media
            .chunk()
            .await
            .map_err(|err| format!("download stream failed: {}", err))?
        {
            total = total.saturating_add(chunk.len() as u64);
            if total > MAX_CLIP_BYTES {
                return Err("clip exceeds size limit".to_owned());
            }
            file.write_all(&chunk)
                .map_err(|err| format!("cannot write clip file: {}", err))?;
        }
        file.flush()
            .map_err(|err| format!("cannot flush clip file: {}", err))?;
    }
    fs::rename(&temp_path, &path)
        .map_err(|err| format!("cannot finalize clip file: {}", err))?;
    Ok(path)
}

/// True when the text already uses Cyrillic script (i.e. it is Russian).
pub fn contains_cyrillic(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '\u{400}'..='\u{4FF}'))
}

/// Strict translation gate ported from twitch_overlay.pyw:
/// - strip emote codes / URLs / commands / mentions before counting letters,
/// - ignore anything with fewer than 4 alphabetic letters,
/// - translate only when the foreign-script letters are >= 4 and > 50% of all letters.
///
/// When the target language is Russian, anything that already contains Cyrillic
/// (or is detected as `ru`) is left untouched: a Russian viewer must never see
/// their own Russian text "translated" back with a `[RU->EN]` prefix.
pub fn should_translate(text: &str, language: &str) -> bool {
    use std::sync::OnceLock;
    static CLEAN_RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = CLEAN_RE.get_or_init(|| {
        regex::Regex::new(
            r"(?i)\b(?:https?://|ftp://|www\.)[^\s]+|:[a-z0-9_]+:|!\w+|@\w+|\[[^\]]+\]",
        )
        .expect("valid translation cleanup regex")
    });
    let target_ru = language.eq_ignore_ascii_case("ru");
    // Never auto-translate Russian text when the configured target is Russian.
    if target_ru && contains_cyrillic(text) {
        return false;
    }
    let cleaned = re.replace_all(text, " ");
    let mut latin = 0usize;
    let mut cyrillic = 0usize;
    for c in cleaned.chars() {
        if c.is_ascii_alphabetic() {
            latin += 1;
        } else if matches!(c, '\u{400}'..='\u{4FF}') {
            cyrillic += 1;
        }
    }
    let total = latin + cyrillic;
    if total < 4 {
        return false;
    }
    if target_ru {
        latin >= 4 && latin * 2 > total
    } else {
        cyrillic >= 4 && cyrillic * 2 > total
    }
}

/// Small offline EN\u{2194}RU dictionary for typical chat phrases. It is
/// deliberately dependency-free and never sends chat text to a third party.
pub fn translate(text: &str) -> String {
    let cyrillic = text.chars().any(|c| matches!(c, '\u{410}'..='\u{44F}' | '\u{401}' | '\u{451}'));
    let (prefix, table): (&str, &[(&str, &str)]) = if cyrillic {
        ("[RU\u{2192}EN] ", RU_EN)
    } else {
        ("[EN\u{2192}RU] ", EN_RU)
    };

    let lower = text.to_lowercase();
    for (phrase, replacement) in PHRASES {
        if lower.contains(phrase) {
            return format!("{}{}", prefix, replacement);
        }
    }

    let mut result = String::with_capacity(text.len() + 16);
    let mut translated_any = false;
    for word in text.split_whitespace() {
        let chars: Vec<char> = word.chars().collect();
        let first = chars.iter().position(|c| c.is_alphanumeric()).unwrap_or(chars.len());
        let last = chars
            .iter()
            .rposition(|c| c.is_alphanumeric())
            .map(|index| index + 1)
            .unwrap_or(first);
        let leading: String = chars[..first].iter().collect();
        let trailing: String = if last <= chars.len() { chars[last..].iter().collect() } else { String::new() };
        let core: String = if first < last { chars[first..last].iter().collect() } else { String::new() };
        let replacement = table
            .iter()
            .find(|(en, _)| en.eq_ignore_ascii_case(&core))
            .map(|(_, ru)| *ru);
        match replacement {
            Some(value) => {
                result.push_str(&leading);
                result.push_str(value);
                result.push_str(&trailing);
                translated_any = true;
            }
            None => result.push_str(word),
        }
        result.push(' ');
    }
    let trimmed = result.trim_end();
    if translated_any {
        format!("{}{}", prefix, trimmed)
    } else {
        text.to_owned()
    }
}

const PHRASES: &[(&str, &str)] = &[
    ("hello", "\u{41F}\u{440}\u{438}\u{432}\u{435}\u{442}!"),
    ("hi chat", "\u{41F}\u{440}\u{438}\u{432}\u{435}\u{442}, \u{447}\u{430}\u{442}!"),
    ("good morning", "\u{414}\u{43E}\u{431}\u{440}\u{43E}\u{435} \u{443}\u{442}\u{440}\u{43E}!"),
    ("good night", "\u{421}\u{43F}\u{43E}\u{43A}\u{43E}\u{439}\u{43D}\u{43E}\u{439} \u{43D}\u{43E}\u{447}\u{438}!"),
    ("thank you", "\u{421}\u{43F}\u{430}\u{441}\u{438}\u{431}\u{43E}!"),
    ("thanks", "\u{421}\u{43F}\u{430}\u{441}\u{438}\u{431}\u{43E}!"),
    ("how are you", "\u{41A}\u{430}\u{43A} \u{434}\u{435}\u{43B}\u{430}="),
    ("what a", "\u{41A}\u{430}\u{43A}\u{43E}\u{439} \u{436}\u{435}"),
    ("let's go", "\u{41F}\u{43E}\u{433}\u{43D}\u{430}\u{43B}\u{438}!"),
    ("nice stream", "\u{41A}\u{43B}\u{430}\u{441}\u{441}\u{43D}\u{44B}\u{439} \u{441}\u{442}\u{440}\u{438}\u{43C}!"),
    ("first time here", "\u{412}\u{43F}\u{435}\u{440}\u{432}\u{44B}\u{435} \u{437}\u{434}\u{435}\u{441}\u{44C}!"),
    ("just came", "\u{422}\u{43E}\u{43B}\u{44C}\u{43A}\u{43E} \u{437}\u{430}\u{448}\u{451}\u{43B}!"),
    ("\u{43F}\u{440}\u{438}\u{432}\u{435}\u{442}", "Hello!"),
    ("\u{441}\u{43F}\u{430}\u{441}\u{438}\u{431}\u{43E}", "Thank you!"),
    ("\u{43A}\u{430}\u{43A} \u{434}\u{435}\u{43B}\u{430}", "How are you="),
    ("\u{434}\u{43E}\u{431}\u{440}\u{44B}\u{439} \u{432}\u{435}\u{447}\u{435}\u{440}", "Good evening!"),
    ("\u{434}\u{43E}\u{431}\u{440}\u{43E}\u{435} \u{443}\u{442}\u{440}\u{43E}", "Good morning!"),
    ("\u{43E}\u{442}\u{43B}\u{438}\u{447}\u{43D}\u{44B}\u{439} \u{441}\u{442}\u{440}\u{438}\u{43C}", "Great stream!"),
    ("\u{432}\u{43F}\u{435}\u{440}\u{432}\u{44B}\u{435} \u{437}\u{434}\u{435}\u{441}\u{44C}", "First time here!"),
    ("\u{43F}\u{43E}\u{433}\u{43D}\u{430}\u{43B}\u{438}", "Let's go!"),
];

const EN_RU: &[(&str, &str)] = &[
    ("a", "\u{430}"), ("about", "\u{43E}"), ("all", "\u{432}\u{441}\u{435}"), ("am", "\u{44F}"), ("and", "\u{438}"),
    ("any", "\u{43B}\u{44E}\u{431}\u{43E}\u{439}"), ("are", "\u{435}\u{441}\u{442}\u{44C}"), ("back", "\u{43D}\u{430}\u{437}\u{430}\u{434}"), ("bad", "\u{43F}\u{43B}\u{43E}\u{445}\u{43E}"),
    ("be", "\u{431}\u{44B}\u{442}\u{44C}"), ("because", "\u{43F}\u{43E}\u{442}\u{43E}\u{43C}\u{443} \u{447}\u{442}\u{43E}"), ("best", "\u{43B}\u{443}\u{447}\u{448}\u{438}\u{439}"), ("better", "\u{43B}\u{443}\u{447}\u{448}\u{435}"),
    ("big", "\u{431}\u{43E}\u{43B}\u{44C}\u{448}\u{43E}\u{439}"), ("but", "\u{43D}\u{43E}"), ("bye", "\u{43F}\u{43E}\u{43A}\u{430}"), ("can", "\u{43C}\u{43E}\u{436}\u{435}\u{442}"),
    ("chat", "\u{447}\u{430}\u{442}"), ("come", "\u{43F}\u{440}\u{438}\u{445}\u{43E}\u{434}\u{438}"), ("cool", "\u{43A}\u{440}\u{443}\u{442}\u{43E}"), ("could", "\u{43C}\u{43E}\u{433}"),
    ("day", "\u{434}\u{435}\u{43D}\u{44C}"), ("do", "\u{434}\u{435}\u{43B}\u{430}\u{442}\u{44C}"), ("does", "\u{434}\u{435}\u{43B}\u{430}\u{435}\u{442}"), ("don't", "\u{43D}\u{435}"),
    ("down", "\u{432}\u{43D}\u{438}\u{437}"), ("dream", "\u{43C}\u{435}\u{447}\u{442}\u{430}"), ("each", "\u{43A}\u{430}\u{436}\u{434}\u{44B}\u{439}"), ("eat", "\u{435}\u{441}\u{442}\u{44C}"),
    ("every", "\u{43A}\u{430}\u{436}\u{434}\u{44B}\u{439}"), ("even", "\u{434}\u{430}\u{436}\u{435}"), ("ever", "\u{43A}\u{43E}\u{433}\u{434}\u{430}-\u{43B}\u{438}\u{431}\u{43E}"), ("face", "\u{43B}\u{438}\u{446}\u{43E}"),
    ("family", "\u{441}\u{435}\u{43C}\u{44C}\u{44F}"), ("fan", "\u{444}\u{430}\u{43D}"), ("far", "\u{434}\u{430}\u{43B}\u{435}\u{43A}\u{43E}"), ("fast", "\u{431}\u{44B}\u{441}\u{442}\u{440}\u{43E}"),
    ("feel", "\u{447}\u{443}\u{432}\u{441}\u{442}\u{432}\u{43E}\u{432}\u{430}\u{442}\u{44C}"), ("few", "\u{43D}\u{435}\u{43C}\u{43D}\u{43E}\u{433}\u{43E}"), ("find", "\u{43D}\u{430}\u{439}\u{442}\u{438}"), ("fine", "\u{43D}\u{43E}\u{440}\u{43C}\u{430}"),
    ("fire", "\u{43E}\u{433}\u{43E}\u{43D}\u{44C}"), ("first", "\u{43F}\u{435}\u{440}\u{432}\u{44B}\u{439}"), ("for", "\u{434}\u{43B}\u{44F}"), ("friend", "\u{434}\u{440}\u{443}\u{433}"),
    ("from", "\u{43E}\u{442}"), ("fun", "\u{432}\u{435}\u{441}\u{435}\u{43B}\u{43E}"), ("game", "\u{438}\u{433}\u{440}\u{430}"), ("get", "\u{43F}\u{43E}\u{43B}\u{443}\u{447}\u{438}\u{442}\u{44C}"),
    ("give", "\u{434}\u{430}\u{442}\u{44C}"), ("go", "\u{438}\u{434}\u{442}\u{438}"), ("good", "\u{445}\u{43E}\u{440}\u{43E}\u{448}\u{43E}"), ("great", "\u{43E}\u{442}\u{43B}\u{438}\u{447}\u{43D}\u{43E}"),
    ("happy", "\u{441}\u{447}\u{430}\u{441}\u{442}\u{43B}\u{438}\u{432}"), ("has", "\u{438}\u{43C}\u{435}\u{435}\u{442}"), ("have", "\u{438}\u{43C}\u{435}\u{44E}"), ("he", "\u{43E}\u{43D}"),
    ("hello", "\u{43F}\u{440}\u{438}\u{432}\u{435}\u{442}"), ("help", "\u{43F}\u{43E}\u{43C}\u{43E}\u{449}\u{44C}"), ("here", "\u{437}\u{434}\u{435}\u{441}\u{44C}"), ("hey", "\u{44D}\u{439}"),
    ("hi", "\u{43F}\u{440}\u{438}\u{432}\u{435}\u{442}"), ("high", "\u{432}\u{44B}\u{441}\u{43E}\u{43A}\u{43E}"), ("how", "\u{43A}\u{430}\u{43A}"), ("huge", "\u{43E}\u{433}\u{440}\u{43E}\u{43C}\u{43D}\u{44B}\u{439}"),
    ("i", "\u{44F}"), ("if", "\u{435}\u{441}\u{43B}\u{438}"), ("in", "\u{432}"), ("is", "\u{435}\u{441}\u{442}\u{44C}"), ("it", "\u{44D}\u{442}\u{43E}"),
    ("just", "\u{43F}\u{440}\u{43E}\u{441}\u{442}\u{43E}"), ("keep", "\u{434}\u{435}\u{440}\u{436}\u{430}\u{442}\u{44C}"), ("kind", "\u{434}\u{43E}\u{431}\u{440}\u{44B}\u{439}"), ("know", "\u{437}\u{43D}\u{430}\u{44E}"),
    ("last", "\u{43F}\u{43E}\u{441}\u{43B}\u{435}\u{434}\u{43D}\u{438}\u{439}"), ("late", "\u{43F}\u{43E}\u{437}\u{434}\u{43D}\u{43E}"), ("like", "\u{43D}\u{440}\u{430}\u{432}\u{438}\u{442}\u{441}\u{44F}"), ("little", "\u{43D}\u{435}\u{43C}\u{43D}\u{43E}\u{433}\u{43E}"),
    ("lol", "\u{43B}\u{43E}\u{43B}"), ("look", "\u{441}\u{43C}\u{43E}\u{442}\u{440}\u{438}"), ("love", "\u{43B}\u{44E}\u{431}\u{43E}\u{432}\u{44C}"), ("lucky", "\u{43F}\u{43E}\u{432}\u{435}\u{437}\u{43B}\u{43E}"),
    ("made", "\u{441}\u{434}\u{435}\u{43B}\u{430}\u{43B}"), ("make", "\u{434}\u{435}\u{43B}\u{430}\u{442}\u{44C}"), ("many", "\u{43C}\u{43D}\u{43E}\u{433}\u{43E}"), ("maybe", "\u{43C}\u{43E}\u{436}\u{435}\u{442} \u{431}\u{44B}\u{442}\u{44C}"),
    ("me", "\u{43C}\u{435}\u{43D}\u{44F}"), ("more", "\u{431}\u{43E}\u{43B}\u{44C}\u{448}\u{435}"), ("most", "\u{431}\u{43E}\u{43B}\u{44C}\u{448}\u{438}\u{43D}\u{441}\u{442}\u{432}\u{43E}"), ("much", "\u{43C}\u{43D}\u{43E}\u{433}\u{43E}"),
    ("my", "\u{43C}\u{43E}\u{439}"), ("name", "\u{438}\u{43C}\u{44F}"), ("never", "\u{43D}\u{438}\u{43A}\u{43E}\u{433}\u{434}\u{430}"), ("new", "\u{43D}\u{43E}\u{432}\u{44B}\u{439}"),
    ("next", "\u{441}\u{43B}\u{435}\u{434}\u{443}\u{44E}\u{449}\u{438}\u{439}"), ("nice", "\u{43A}\u{43B}\u{430}\u{441}\u{441}\u{43D}\u{43E}"), ("no", "\u{43D}\u{435}\u{442}"), ("not", "\u{43D}\u{435}"),
    ("now", "\u{441}\u{435}\u{439}\u{447}\u{430}\u{441}"), ("of", "\u{438}\u{437}"), ("off", "\u{432}\u{44B}\u{43A}\u{43B}"), ("oh", "\u{43E}\u{445}"), ("ok", "\u{43E}\u{43A}"),
    ("old", "\u{441}\u{442}\u{430}\u{440}\u{44B}\u{439}"), ("on", "\u{43D}\u{430}"), ("one", "\u{43E}\u{434}\u{438}\u{43D}"), ("only", "\u{442}\u{43E}\u{43B}\u{44C}\u{43A}\u{43E}"),
    ("or", "\u{438}\u{43B}\u{438}"), ("other", "\u{434}\u{440}\u{443}\u{433}\u{43E}\u{439}"), ("our", "\u{43D}\u{430}\u{448}"), ("out", "\u{432}\u{43D}\u{435}"),
    ("over", " \u{43D}\u{430}\u{434}"), ("own", "\u{441}\u{432}\u{43E}\u{439}"), ("people", "\u{43B}\u{44E}\u{434}\u{438}"), ("please", "\u{43F}\u{43E}\u{436}\u{430}\u{43B}\u{443}\u{439}\u{441}\u{442}\u{430}"),
    ("pretty", "\u{434}\u{43E}\u{432}\u{43E}\u{43B}\u{44C}\u{43D}\u{43E}"), ("really", "\u{43F}\u{440}\u{430}\u{432}\u{434}\u{430}"), ("right", "\u{43F}\u{440}\u{430}\u{432}\u{43E}"), ("said", "\u{441}\u{43A}\u{430}\u{437}\u{430}\u{43B}"),
    ("same", "\u{442}\u{43E} \u{436}\u{435}"), ("say", "\u{441}\u{43A}\u{430}\u{437}\u{430}\u{442}\u{44C}"), ("see", "\u{432}\u{438}\u{436}\u{443}"), ("she", "\u{43E}\u{43D}\u{430}"),
    ("should", "\u{434}\u{43E}\u{43B}\u{436}\u{435}\u{43D}"), ("so", "\u{442}\u{430}\u{43A}"), ("some", "\u{43D}\u{435}\u{43A}\u{43E}\u{442}\u{43E}\u{440}\u{44B}\u{435}"), ("sorry", "\u{438}\u{437}\u{432}\u{438}\u{43D}\u{438}"),
    ("stream", "\u{441}\u{442}\u{440}\u{438}\u{43C}"), ("such", "\u{442}\u{430}\u{43A}\u{43E}\u{439}"), ("sure", "\u{43A}\u{43E}\u{43D}\u{435}\u{447}\u{43D}\u{43E}"), ("take", "\u{432}\u{437}\u{44F}\u{442}\u{44C}"),
    ("tell", "\u{441}\u{43A}\u{430}\u{436}\u{438}"), ("than", "\u{447}\u{435}\u{43C}"), ("that", "\u{442}\u{43E}\u{442}"), ("the", ""), ("their", "\u{438}\u{445}"),
    ("them", "\u{438}\u{43C}"), ("then", "\u{442}\u{43E}\u{433}\u{434}\u{430}"), ("there", "\u{442}\u{430}\u{43C}"), ("they", "\u{43E}\u{43D}\u{438}"),
    ("thing", "\u{432}\u{435}\u{449}\u{44C}"), ("think", "\u{434}\u{443}\u{43C}\u{430}\u{44E}"), ("this", "\u{44D}\u{442}\u{43E}\u{442}"), ("time", "\u{432}\u{440}\u{435}\u{43C}\u{44F}"),
    ("to", "\u{43A}"), ("too", "\u{441}\u{43B}\u{438}\u{448}\u{43A}\u{43E}\u{43C}"), ("up", "\u{432}\u{432}\u{435}\u{440}\u{445}"), ("us", "\u{43D}\u{430}\u{441}"), ("very", "\u{43E}\u{447}\u{435}\u{43D}\u{44C}"),
    ("want", "\u{445}\u{43E}\u{447}\u{443}"), ("was", "\u{431}\u{44B}\u{43B}"), ("watch", "\u{441}\u{43C}\u{43E}\u{442}\u{440}\u{438}"), ("we", "\u{43C}\u{44B}"), ("well", "\u{43D}\u{443}"),
    ("were", "\u{431}\u{44B}\u{43B}\u{438}"), ("what", "\u{447}\u{442}\u{43E}"), ("when", "\u{43A}\u{43E}\u{433}\u{434}\u{430}"), ("where", "\u{433}\u{434}\u{435}"),
    ("which", "\u{43A}\u{430}\u{43A}\u{43E}\u{439}"), ("who", "\u{43A}\u{442}\u{43E}"), ("why", "\u{43F}\u{43E}\u{447}\u{435}\u{43C}\u{443}"), ("will", "\u{431}\u{443}\u{434}\u{435}\u{442}"),
    ("with", "\u{441}"), ("wow", "\u{432}\u{430}\u{443}"), ("yes", "\u{434}\u{430}"), ("you", "\u{442}\u{44B}"), ("your", "\u{442}\u{432}\u{43E}\u{439}"),
];

const RU_EN: &[(&str, &str)] = &[
    ("\u{430}", "a"), ("\u{438}", "and"), ("\u{43D}\u{43E}", "but"), ("\u{434}\u{430}", "yes"), ("\u{43D}\u{435}\u{442}", "no"),
    ("\u{44F}", "I"), ("\u{442}\u{44B}", "you"), ("\u{43E}\u{43D}", "he"), ("\u{43E}\u{43D}\u{430}", "she"), ("\u{43C}\u{44B}", "we"),
    ("\u{43E}\u{43D}\u{438}", "they"), ("\u{44D}\u{442}\u{43E}", "this"), ("\u{442}\u{43E}\u{442}", "that"), ("\u{437}\u{434}\u{435}\u{441}\u{44C}", "here"),
    ("\u{442}\u{430}\u{43C}", "there"), ("\u{441}\u{435}\u{439}\u{447}\u{430}\u{441}", "now"), ("\u{43E}\u{447}\u{435}\u{43D}\u{44C}", "very"), ("\u{445}\u{43E}\u{440}\u{43E}\u{448}\u{43E}", "good"),
    ("\u{43F}\u{43B}\u{43E}\u{445}\u{43E}", "bad"), ("\u{43A}\u{43B}\u{430}\u{441}\u{441}\u{43D}\u{43E}", "cool"), ("\u{43A}\u{440}\u{443}\u{442}\u{43E}", "cool"), ("\u{43E}\u{442}\u{43B}\u{438}\u{447}\u{43D}\u{43E}", "great"),
    ("\u{441}\u{43F}\u{430}\u{441}\u{438}\u{431}\u{43E}", "thanks"), ("\u{43F}\u{43E}\u{436}\u{430}\u{43B}\u{443}\u{439}\u{441}\u{442}\u{430}", "please"), ("\u{43F}\u{440}\u{438}\u{432}\u{435}\u{442}", "hello"),
    ("\u{43F}\u{43E}\u{43A}\u{430}", "bye"), ("\u{43A}\u{430}\u{43A}", "how"), ("\u{447}\u{442}\u{43E}", "what"), ("\u{433}\u{434}\u{435}", "where"),
    ("\u{43A}\u{43E}\u{433}\u{434}\u{430}", "when"), ("\u{43F}\u{43E}\u{447}\u{435}\u{43C}\u{443}", "why"), ("\u{43A}\u{442}\u{43E}", "who"), ("\u{435}\u{441}\u{43B}\u{438}", "if"),
    ("\u{442}\u{43E}\u{43B}\u{44C}\u{43A}\u{43E}", "only"), ("\u{435}\u{449}\u{451}", "still"), ("\u{443}\u{436}\u{435}", "already"), ("\u{432}\u{441}\u{435}", "all"),
    ("\u{432}\u{441}\u{451}", "everything"), ("\u{434}\u{440}\u{443}\u{433}", "friend"), ("\u{441}\u{435}\u{43C}\u{44C}\u{44F}", "family"), ("\u{438}\u{43C}\u{44F}", "name"),
    ("\u{432}\u{440}\u{435}\u{43C}\u{44F}", "time"), ("\u{434}\u{435}\u{43D}\u{44C}", "day"), ("\u{443}\u{442}\u{440}\u{43E}", "morning"), ("\u{432}\u{435}\u{447}\u{435}\u{440}", "evening"),
    ("\u{43D}\u{43E}\u{447}\u{44C}", "night"), ("\u{441}\u{442}\u{440}\u{438}\u{43C}", "stream"), ("\u{438}\u{433}\u{440}\u{430}", "game"), ("\u{447}\u{430}\u{442}", "chat"),
    ("\u{441}\u{43C}\u{43E}\u{442}\u{440}\u{438}", "watch"), ("\u{43B}\u{44E}\u{431}\u{43B}\u{44E}", "love"), ("\u{43B}\u{44E}\u{431}\u{43E}\u{432}\u{44C}", "love"), ("\u{441}\u{447}\u{430}\u{441}\u{442}\u{43B}\u{438}\u{432}", "happy"),
    ("\u{434}\u{443}\u{43C}\u{430}\u{44E}", "think"), ("\u{437}\u{43D}\u{430}\u{44E}", "know"), ("\u{445}\u{43E}\u{447}\u{443}", "want"), ("\u{43C}\u{43E}\u{433}\u{443}", "can"),
    ("\u{434}\u{430}\u{432}\u{430}\u{439}", "let's"), ("\u{43F}\u{43E}\u{433}\u{43D}\u{430}\u{43B}\u{438}", "let's go"), ("\u{432}\u{430}\u{443}", "wow"), ("\u{43B}\u{43E}\u{43B}", "lol"),
];

/// Fast (4 s) Twitch channel existence probe.
///
/// Returns `Some(true)` when the channel exists, `Some(false)` when the public
/// lookup explicitly reports "no such user", and `None` when the lookup service
/// itself failed (offline, timeout, 5xx) - in that case the caller connects to
/// IRC normally instead of blocking the user.
async fn check_channel_exists(client: &reqwest::Client, channel: &str) -> Option<bool> {
    #[derive(serde::Deserialize)]
    struct TwitchUser {
        #[serde(default)]
        login: String,
    }

    let login = channel.trim().trim_start_matches('#').to_lowercase();
    if login.is_empty() {
        return Some(false);
    }
    let url = format!("{}{}", TWITCH_USER_LOOKUP_URL, login);

    let response = match tokio::time::timeout(
        Duration::from_secs(4),
        client
            .get(&url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send(),
    )
    .await
    {
        Ok(Ok(response)) => response,
        // Timeout or transport error: unknown, connect anyway.
        _ => return None,
    };

    if response.status().as_u16() == 404 {
        return Some(false);
    }
    if !response.status().is_success() {
        return None;
    }

    let users: Vec<TwitchUser> = match response.json().await {
        Ok(users) => users,
        Err(_) => return None,
    };
    if users.is_empty() {
        return Some(false);
    }
    Some(users.iter().any(|user| user.login.eq_ignore_ascii_case(&login)))
}

async fn check_updates(client: &reqwest::Client) -> UiEvent {
    #[derive(serde::Deserialize)]
    struct Release {
        tag_name: String,
        html_url: Option<String>,
    }

    let response = match client
        .get(GITHUB_LATEST_RELEASE_URL)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
    {
        Ok(r) => r,
        Err(err) => {
            return UiEvent::UpdateStatus {
                latest: String::new(),
                url: GITHUB_RELEASES_PAGE.to_owned(),
                newer: false,
                error: Some(err.to_string()),
            }
        }
    };

    if !response.status().is_success() {
        return UiEvent::UpdateStatus {
            latest: String::new(),
            url: GITHUB_RELEASES_PAGE.to_owned(),
            newer: false,
            error: Some(format!("HTTP {}", response.status())),
        };
    }

    let release: Release = match response.json().await {
        Ok(v) => v,
        Err(err) => {
            return UiEvent::UpdateStatus {
                latest: String::new(),
                url: GITHUB_RELEASES_PAGE.to_owned(),
                newer: false,
                error: Some(err.to_string()),
            }
        }
    };

    let latest = release.tag_name.trim().trim_start_matches('v').to_owned();
    let current = env!("CARGO_PKG_VERSION");
    let newer = is_newer_version(&latest, current);
    UiEvent::UpdateStatus {
        latest,
        url: release.html_url.unwrap_or_else(|| GITHUB_RELEASES_PAGE.to_owned()),
        newer,
        error: None,
    }
}

fn is_newer_version(latest: &str, current: &str) -> bool {
    fn parse(v: &str) -> Option<(u64, u64, u64)> {
        let mut parts = v.trim().trim_start_matches('v').split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next().unwrap_or("0").parse().ok()?;
        let patch = parts.next().unwrap_or("0").split(|c: char| !c.is_ascii_digit()).next().unwrap_or("0").parse().ok()?;
        Some((major, minor, patch))
    }
    match (parse(latest), parse(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}
