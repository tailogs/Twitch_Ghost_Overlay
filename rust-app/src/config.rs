//! Configuration loading and saving.
//!
//! All files live next to the executable. Writes are atomic-ish: we write a
//! temporary file and rename it, so a crash can never leave a half-written
//! JSON document behind.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Minimum usable overlay width (prevents narrow configs from turning into tall pillars).
pub const MIN_OVERLAY_WIDTH: i32 = 320;
/// Minimum usable overlay height (keeps all resize handles reachable).
pub const MIN_OVERLAY_HEIGHT: i32 = 180;

/// Serde default for newly added boolean toggles that must be enabled out of
/// the box even when loading an older `overlay_config.json` that predates them.
pub fn default_true() -> bool {
    true
}
pub const DEFAULT_OVERLAY_WIDTH: i32 = 380;

pub const OVERLAY_CONFIG_FILE: &str = "overlay_config.json";
pub const APP_STATE_FILE: &str = "app_state.json";
pub const FILTERS_CONFIG_FILE: &str = "filters_config.json";
pub const ALERTS_CONFIG_FILE: &str = "alerts_config.json";
pub const LOG_FILE: &str = "app.log";
pub const LOG_OLD_FILE: &str = "app.log.old";
pub const STATS_DIR: &str = "chat_logs";
pub const EMOTE_DIR: &str = "emote_cache";
pub const CLIP_THUMB_DIR: &str = "clip_thumb_cache";
pub const LINKS_HISTORY_FILE: &str = "links_history.jsonl";
pub const CLIPS_DIR: &str = "clips";

/// Directory next to the running executable. Falls back to the current
/// directory if the executable path cannot be determined.
pub fn app_dir() -> PathBuf {
    match std::env::current_exe() {
        Ok(path) => path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(".")),
        Err(_) => PathBuf::from("."),
    }
}

pub fn path_in_app_dir(name: &str) -> PathBuf {
    app_dir().join(name)
}

/// Filesystem cache path for a Twitch clip thumbnail, keyed by a safe slug.
pub fn clip_thumbnail_path(slug: &str) -> Option<PathBuf> {
    if slug.is_empty()
        || slug.len() > 64
        || !slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    Some(path_in_app_dir(CLIP_THUMB_DIR).join(format!("{}.png", slug)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlaySide {
    #[default]
    Left,
    Right,
}

/// Role-based chat visibility filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatRoleFilter {
    #[default]
    All,
    FollowersPlus,
    SubscribersPlus,
    ModsAndBroadcaster,
}

/// Emote/sticker visibility filter for chat messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmoteDisplayMode {
    #[default]
    All,
    OnlyWithEmotesOrStickers,
    IgnoreEmoteOnlyMessages,
}

/// Minimum viewer role allowed to trigger a keyword alert.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertPermission {
    #[default]
    All,
    FollowersPlus,
    SubscribersPlus,
    ModsAndBroadcaster,
    BroadcasterOnly,
}

/// True when IRC `badges` contains the named badge (exact id or `id/...`).
pub fn has_badge(badges: &str, name: &str) -> bool {
    badges.split(',').any(|entry| {
        let trimmed = entry.trim();
        trimmed == name || trimmed.starts_with(&format!("{}/", name))
    })
}

impl ChatRoleFilter {
    /// Whether a viewer with these IRC badges passes this role filter.
    pub fn allows(self, badges: &str) -> bool {
        match self {
            Self::All => true,
            Self::FollowersPlus => {
                has_badge(badges, "broadcaster")
                    || has_badge(badges, "moderator")
                    || has_badge(badges, "vip")
                    || has_badge(badges, "subscriber")
                    || has_badge(badges, "founder")
                    || has_badge(badges, "follower")
            }
            Self::SubscribersPlus => {
                has_badge(badges, "broadcaster")
                    || has_badge(badges, "moderator")
                    || has_badge(badges, "vip")
                    || has_badge(badges, "subscriber")
                    || has_badge(badges, "founder")
            }
            Self::ModsAndBroadcaster => {
                has_badge(badges, "broadcaster") || has_badge(badges, "moderator")
            }
        }
    }
}

impl AlertPermission {
    /// Whether a viewer with these IRC badges may fire an alert.
    pub fn allows(self, badges: &str, is_channel_owner: bool) -> bool {
        if is_channel_owner || has_badge(badges, "broadcaster") {
            return true;
        }
        match self {
            Self::All => true,
            Self::BroadcasterOnly => false,
            Self::FollowersPlus => ChatRoleFilter::FollowersPlus.allows(badges),
            Self::SubscribersPlus => ChatRoleFilter::SubscribersPlus.allows(badges),
            Self::ModsAndBroadcaster => ChatRoleFilter::ModsAndBroadcaster.allows(badges),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayConfig {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub opacity: f32,
    pub font_size: i32,
    pub font_family: String,
    pub text_color: String,
    pub max_messages: usize,
    pub bg_color: String,
    pub bg_enabled: bool,
    pub translation_color: String,
    pub emote_size: i32,
    pub show_timestamps: bool,
    pub click_through: bool,
    pub overlay_visible: bool,
    pub animate_emotes: bool,
    /// 30 FPS (power saving) by default; 60 FPS when false.
    pub fps_30: bool,
    /// Off by default: downscale emote textures to <=24px / 75% to cut GPU fill-rate.
    pub high_quality_emotes: bool,
    /// Unified overlay scale (0.75 .. 1.5). Scales fonts, emotes, padding and card width.
    pub ui_scale: f32,
    /// Which side of the screen the overlay cards anchor to.
    pub overlay_side: OverlaySide,
    /// Allow GIF/WebP media links from subscriber/VIP/mod messages to render inline.
    pub viewer_media_enabled: bool,
    /// Subtle horizontal accent gradient on highlighted/accented message cards.
    #[serde(default = "default_true")]
    pub card_side_gradient: bool,
    /// Resolve and render Twitch's built-in GIF picker messages (role-gated).
    #[serde(default = "default_true")]
    pub twitch_builtin_gifs: bool,
    /// Protect short words & fall back broken emotes to plain text.
    #[serde(default = "default_true")]
    pub safe_emote_fallback: bool,
    /// Target monitor for the overlay. `0` = Primary / Auto, `1..=N` = the
    /// 1-based index from the stable physical-monitor enumeration.
    #[serde(default)]
    pub monitor_index: usize,
    /// When true, the overlay behaves like a normal movable/resizable window
    /// (click-through disabled and a drag header / resize border are shown).
    #[serde(default)]
    pub overlay_unlocked: bool,
    /// Hide messages from built-in known Twitch bots.
    #[serde(default = "default_true")]
    pub hide_known_bots: bool,
    /// Extra bot logins to hide (comma, semicolon or newline separated).
    #[serde(default)]
    pub custom_ignored_bots: String,
    /// Show only messages from the selected role tier and above.
    #[serde(default)]
    pub chat_role_filter: ChatRoleFilter,
    /// Filter messages by presence of Twitch/7TV emotes or GIF/WebP stickers.
    #[serde(default)]
    pub emote_display_mode: EmoteDisplayMode,
    /// Preserve the leading `@<reply_user> ` mention on Twitch reply messages.
    #[serde(default)]
    pub keep_reply_mention: bool,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            x: 40,
            y: 40,
            width: DEFAULT_OVERLAY_WIDTH,
            height: 450,
            opacity: 0.0,
            font_size: 13,
            font_family: "Consolas".to_owned(),
            text_color: "#FFFFFF".to_owned(),
            max_messages: 80,
            bg_color: "#0a0a0a".to_owned(),
            bg_enabled: true,
            translation_color: "#44DDFF".to_owned(),
            emote_size: 22,
            show_timestamps: false,
            click_through: true,
            overlay_visible: true,
            animate_emotes: true,
            fps_30: true,
            high_quality_emotes: false,
            ui_scale: 1.0,
            overlay_side: OverlaySide::Left,
            viewer_media_enabled: true,
            card_side_gradient: true,
            twitch_builtin_gifs: true,
            safe_emote_fallback: true,
            monitor_index: 0,
            overlay_unlocked: false,
            hide_known_bots: true,
            custom_ignored_bots: String::new(),
            chat_role_filter: ChatRoleFilter::All,
            emote_display_mode: EmoteDisplayMode::All,
            keep_reply_mention: false,
        }
    }
}

impl OverlayConfig {
    /// Clamp every numeric field into a safe range. Corrupted or hand-edited
    /// config files must never be able to produce a zero-sized or gigantic
    /// window.
    pub fn clamp(&mut self) {
        self.x = self.x.clamp(-30000, 30000);
        self.y = self.y.clamp(-30000, 30000);
        self.width = self.width.clamp(MIN_OVERLAY_WIDTH, 8000);
        self.height = self.height.clamp(MIN_OVERLAY_HEIGHT, 8000);
        if !self.opacity.is_finite() {
            self.opacity = 0.0;
        }
        self.opacity = self.opacity.clamp(0.0, 1.0);
        self.font_size = self.font_size.clamp(6, 72);
        self.max_messages = self.max_messages.clamp(10, 500);
        self.emote_size = self.emote_size.clamp(14, 48);
        if !self.ui_scale.is_finite() {
            self.ui_scale = 1.0;
        }
        self.ui_scale = self.ui_scale.clamp(0.75, 1.5);
        if !is_hex_color(&self.text_color) {
            self.text_color = "#FFFFFF".to_owned();
        }
        if !is_hex_color(&self.bg_color) {
            self.bg_color = "#0a0a0a".to_owned();
        }
        if !is_hex_color(&self.translation_color) {
            self.translation_color = "#44DDFF".to_owned();
        }
        // 0 = Primary/Auto; keep any specific index below a sane upper bound.
        self.monitor_index = self.monitor_index.min(32);
    }
}

/// Selectable message entry / exit animation style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimationMode {
    #[default]
    SlideFade,
    PopScale,
    FadeOnly,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppState {
    pub last_channel: String,
    pub language: String,
    pub show_events: bool,
    pub auto_translate: bool,
    pub censor_enabled: bool,
    /// Persistent Dark/Light theme for control panel and overlay cards.
    pub dark_theme: bool,
    /// Selected theme name from ./themes/<name>.json
    pub theme_name: String,
    /// Selectable message entry/exit animation style.
    pub animation_mode: AnimationMode,
    /// Set after first successful layout/save so we don't re-apply default side-by-side placement.
    pub control_position_set: bool,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            last_channel: String::new(),
            language: "ru".to_owned(),
            show_events: true,
            auto_translate: true,
            censor_enabled: true,
            dark_theme: true,
            theme_name: "dark".to_owned(),
            animation_mode: AnimationMode::default(),
            control_position_set: false,
        }
    }
}

impl AppState {
    pub fn clamp(&mut self) {
        if self.language != "ru" && self.language != "en" {
            self.language = "ru".to_owned();
        }
        self.last_channel.truncate(25);
        if self.theme_name.trim().is_empty() {
            self.theme_name = if self.dark_theme {
                "dark".to_owned()
            } else {
                "light".to_owned()
            };
        }
        // Keep a sane filename-like name.
        let mut cleaned = String::new();
        for ch in self.theme_name.chars() {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                cleaned.push(ch);
            }
            if cleaned.len() >= 40 {
                break;
            }
        }
        if cleaned.is_empty() {
            cleaned = if self.dark_theme { "dark".to_owned() } else { "light".to_owned() };
        }
        self.theme_name = cleaned;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FiltersConfig {
    pub ignored_users: Vec<String>,
    pub auto_filter_bots: bool,
    pub highlight_keywords: Vec<String>,
    pub highlight_color: String,
    pub highlight_enabled: bool,
}

impl Default for FiltersConfig {
    fn default() -> Self {
        Self {
            ignored_users: Vec::new(),
            auto_filter_bots: true,
            highlight_keywords: Vec::new(),
            highlight_color: "#FFFF00".to_owned(),
            highlight_enabled: true,
        }
    }
}

impl FiltersConfig {
    /// Bound hand-edited configs so the UI can never build millions of widgets.
    pub fn clamp(&mut self) {
        for user in &mut self.ignored_users {
            user.truncate(25);
        }
        self.ignored_users.truncate(500);
        for word in &mut self.highlight_keywords {
            word.truncate(100);
        }
        self.highlight_keywords.truncate(100);
        if !is_hex_color(&self.highlight_color) {
            self.highlight_color = "#FFFF00".to_owned();
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertConfig {
    pub keywords: Vec<String>,
    pub image_url: String,
    pub label: String,
    pub duration: u64,
    /// Per-alert cooldown in seconds; `0` means only the global cooldown applies.
    #[serde(default)]
    pub cooldown_sec: u32,
    #[serde(default)]
    pub permission: AlertPermission,
}

impl Default for AlertConfig {
    fn default() -> Self {
        Self {
            keywords: Vec::new(),
            image_url: String::new(),
            label: "\u{0410}\u{043B}\u{0435}\u{0440}\u{0442}".to_owned(),
            duration: 4000,
            cooldown_sec: 0,
            permission: AlertPermission::All,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertsConfig {
    pub alerts: Vec<AlertConfig>,
    pub cooldown: u64,
    pub enabled: bool,
    #[serde(default)]
    pub global_alert_permission: AlertPermission,
}

impl Default for AlertsConfig {
    fn default() -> Self {
        Self {
            alerts: Vec::new(),
            cooldown: 10,
            enabled: true,
            global_alert_permission: AlertPermission::All,
        }
    }
}

impl AlertsConfig {
    /// Bound hand-edited configs so alerts cannot freeze the UI.
    pub fn clamp(&mut self) {
        self.cooldown = self.cooldown.clamp(0, 300);
        self.alerts.truncate(64);
        for alert in &mut self.alerts {
            for word in &mut alert.keywords {
                word.truncate(100);
            }
            alert.keywords.truncate(50);
            alert.image_url.truncate(4096);
            alert.label.truncate(64);
            if alert.label.is_empty() {
                alert.label = "\u{0410}\u{043B}\u{0435}\u{0440}\u{0442}".to_owned();
            }
            alert.duration = alert.duration.clamp(500, 60_000);
            alert.cooldown_sec = alert.cooldown_sec.clamp(0, 300);
        }
    }
}

/// Load a config, merging missing fields with defaults. Never panics.
pub fn load<T: Default + DeserializeOwned>(name: &str) -> T {
    let path = path_in_app_dir(name);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(_) => return T::default(),
    };
    match serde_json::from_str::<T>(&raw) {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(file = name, error = %error, "cannot parse config, using defaults");
            T::default()
        }
    }
}

/// Save a config atomically. Errors are logged, never propagated into UI paths.
pub fn save<T: Serialize>(name: &str, value: &T) {
    let target = path_in_app_dir(name);
    let tmp = target.with_extension(format!("{}.tmp", name));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        let json = serde_json::to_string_pretty(value)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        file.write_all(json.as_bytes())?;
        file.flush()?;
        drop(file);
        match fs::rename(&tmp, &target) {
            Ok(()) => Ok(()),
            Err(_) => {
                // Windows may refuse to rename over an existing file that is
                // still open by another process. Fall back to direct write.
                fs::write(&target, json.as_bytes())
            }
        }
    })();
    if let Err(error) = result {
        tracing::warn!(file = name, error = %error, "cannot save config");
        let _ = fs::remove_file(&tmp);
    }
}

pub fn is_hex_color(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 7
        && bytes[0] == b'#'
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_hexdigit())
}

pub fn ensure_dirs() {
    let _ = fs::create_dir_all(path_in_app_dir(STATS_DIR));
    let _ = fs::create_dir_all(path_in_app_dir(EMOTE_DIR));
    crate::theme::ensure_default_themes();
}
