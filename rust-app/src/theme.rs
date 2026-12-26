//! Custom JSON theme loading.
//!
//! Themes live in `./themes/*.json` next to the executable. On startup we
//! ensure default `dark.json` and `light.json` exist, then the Settings UI
//! lists all `*.json` files found in that directory.

use crate::config::{app_dir, is_hex_color};
use egui::Color32;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const THEMES_DIR: &str = "themes";

pub fn themes_dir() -> PathBuf {
    app_dir().join(THEMES_DIR)
}

fn hex_or(value: &str, fallback: &str) -> String {
    if is_hex_color(value) {
        value.to_owned()
    } else {
        fallback.to_owned()
    }
}

pub fn parse_hex(value: &str, fallback: Color32) -> Color32 {
    Color32::from_hex(value).unwrap_or(fallback)
}

pub fn parse_hex_a(value: &str, alpha: u8, fallback: Color32) -> Color32 {
    let c = parse_hex(value, fallback);
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

/// Serializable overlay palette definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayPaletteDef {
    pub card_bg: String,
    pub card_bg_alpha: u8,
    pub card_border: String,
    pub card_border_alpha: u8,
    pub text: String,
    pub muted: String,
    pub quote_author: String,
    pub accent: String,
    pub bot_accent: String,
    pub tr_text: String,
    pub tr_bar: String,
    /// Translucent tint behind the whole chat column. Dark themes use a near
    /// black veil; the light theme uses a soft gray veil instead of a harsh
    /// dark one, so it stays comfortable for the eyes.
    pub backdrop: String,
    /// Maximum tint strength (0..=255) multiplied by the configured opacity.
    pub backdrop_alpha: u8,
}

impl Default for OverlayPaletteDef {
    fn default() -> Self {
        Self::dark()
    }
}

impl OverlayPaletteDef {
    pub fn dark() -> Self {
        Self {
            card_bg: "#14161C".to_owned(),
            card_bg_alpha: 230,
            card_border: "#2C303C".to_owned(),
            card_border_alpha: 230,
            text: "#F1F3F5".to_owned(),
            muted: "#9AA0AC".to_owned(),
            quote_author: "#A78BFA".to_owned(),
            accent: "#8B5CF6".to_owned(),
            bot_accent: "#F59E0B".to_owned(),
            tr_text: "#E0F2FE".to_owned(),
            tr_bar: "#38BDF8".to_owned(),
            backdrop: "#0A0A0A".to_owned(),
            backdrop_alpha: 220,
        }
    }
    pub fn light() -> Self {
        // Soft slate palette: high-opacity near-white cards on a gentle gray
        // veil. Avoids pure white (#FFFFFF) surfaces that glare, while keeping
        // text dark enough for strong contrast on bright cards.
        Self {
            card_bg: "#EDF1F6".to_owned(),
            card_bg_alpha: 242,
            card_border: "#CBD5E1".to_owned(),
            card_border_alpha: 255,
            text: "#0F172A".to_owned(),
            muted: "#334155".to_owned(),
            quote_author: "#0F766E".to_owned(),
            accent: "#7C3AED".to_owned(),
            bot_accent: "#B45309".to_owned(),
            tr_text: "#0F4C81".to_owned(),
            tr_bar: "#0284C7".to_owned(),
            backdrop: "#E8ECF0".to_owned(),
            backdrop_alpha: 150,
        }
    }
    pub fn clamp(&mut self) {
        let d = Self::dark();
        self.card_bg = hex_or(&self.card_bg, &d.card_bg);
        self.card_border = hex_or(&self.card_border, &d.card_border);
        self.text = hex_or(&self.text, &d.text);
        self.muted = hex_or(&self.muted, &d.muted);
        self.quote_author = hex_or(&self.quote_author, &d.quote_author);
        self.accent = hex_or(&self.accent, &d.accent);
        self.bot_accent = hex_or(&self.bot_accent, &d.bot_accent);
        self.tr_text = hex_or(&self.tr_text, &d.tr_text);
        self.tr_bar = hex_or(&self.tr_bar, &d.tr_bar);
        self.backdrop = hex_or(&self.backdrop, &d.backdrop);
    }
}

/// Serializable UI/control panel palette definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPaletteDef {
    pub window_bg: String,
    pub card_bg: String,
    pub card_border: String,
    pub tab_bg: String,
    pub button_inactive: String,
    pub button_hovered: String,
    pub button_active: String,
    pub accent: String,
    pub accent_text: String,
    pub text: String,
    pub muted: String,
    pub ok_bg: String,
    pub ok_fg: String,
    pub warn_bg: String,
    pub warn_fg: String,
    pub neutral_bg: String,
    pub neutral_fg: String,
    pub link: String,
}

impl Default for UiPaletteDef {
    fn default() -> Self {
        Self::dark()
    }
}

impl UiPaletteDef {
    pub fn dark() -> Self {
        Self {
            window_bg: "#121419".to_owned(),
            card_bg: "#1B1E26".to_owned(),
            card_border: "#2C303C".to_owned(),
            tab_bg: "#121419".to_owned(),
            button_inactive: "#252933".to_owned(),
            button_hovered: "#303542".to_owned(),
            button_active: "#3C4252".to_owned(),
            accent: "#8B5CF6".to_owned(),
            accent_text: "#FFFFFF".to_owned(),
            text: "#F1F3F5".to_owned(),
            muted: "#9AA0AC".to_owned(),
            ok_bg: "#14532D".to_owned(),
            ok_fg: "#4ADE80".to_owned(),
            warn_bg: "#5C440C".to_owned(),
            warn_fg: "#FACC15".to_owned(),
            neutral_bg: "#2C303C".to_owned(),
            neutral_fg: "#9AA0AC".to_owned(),
            link: "#A78BFA".to_owned(),
        }
    }
    pub fn light() -> Self {
        // Soft slate light palette: gray window, near-white cards, gentle
        // borders and dark slate text. Muted tones stay dark enough to read
        // clearly instead of washing out into pale gray.
        Self {
            window_bg: "#E8ECF0".to_owned(),
            card_bg: "#F5F7FA".to_owned(),
            card_border: "#CBD5E1".to_owned(),
            tab_bg: "#E8ECF0".to_owned(),
            button_inactive: "#E2E8F0".to_owned(),
            button_hovered: "#D6DEE8".to_owned(),
            button_active: "#C9D3DF".to_owned(),
            accent: "#7C3AED".to_owned(),
            accent_text: "#FFFFFF".to_owned(),
            text: "#0F172A".to_owned(),
            muted: "#334155".to_owned(),
            ok_bg: "#DCFCE7".to_owned(),
            ok_fg: "#166534".to_owned(),
            warn_bg: "#FEF9C3".to_owned(),
            warn_fg: "#A16207".to_owned(),
            neutral_bg: "#E2E8F0".to_owned(),
            neutral_fg: "#334155".to_owned(),
            link: "#1D4ED8".to_owned(),
        }
    }
    pub fn clamp(&mut self) {
        let d = Self::dark();
        macro_rules! h {
            ($f:ident) => {
                self.$f = hex_or(&self.$f, &d.$f);
            };
        }
        h!(window_bg);
        h!(card_bg);
        h!(card_border);
        h!(tab_bg);
        h!(button_inactive);
        h!(button_hovered);
        h!(button_active);
        h!(accent);
        h!(accent_text);
        h!(text);
        h!(muted);
        h!(ok_bg);
        h!(ok_fg);
        h!(warn_bg);
        h!(warn_fg);
        h!(neutral_bg);
        h!(neutral_fg);
        h!(link);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeFile {
    pub name: String,
    pub dark: bool,
    pub overlay: OverlayPaletteDef,
    pub ui: UiPaletteDef,
}

impl Default for ThemeFile {
    fn default() -> Self {
        Self::dark("dark")
    }
}

impl ThemeFile {
    pub fn dark(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            dark: true,
            overlay: OverlayPaletteDef::dark(),
            ui: UiPaletteDef::dark(),
        }
    }
    pub fn light(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            dark: false,
            overlay: OverlayPaletteDef::light(),
            ui: UiPaletteDef::light(),
        }
    }
    pub fn clamp(&mut self) {
        if self.name.trim().is_empty() {
            self.name = "custom".to_owned();
        }
        self.overlay.clamp();
        self.ui.clamp();
    }
}

/// Ensure ./themes/ exists and contains default dark.json / light.json.
pub fn ensure_default_themes() {
    let dir = themes_dir();
    let _ = fs::create_dir_all(&dir);
    let dark_path = dir.join("dark.json");
    if !dark_path.exists() {
        let _ = write_theme(&dark_path, &ThemeFile::dark("dark"));
    }
    let light_path = dir.join("light.json");
    if !light_path.exists() {
        let _ = write_theme(&light_path, &ThemeFile::light("light"));
    } else {
        migrate_light_theme(&light_path);
    }
}

/// Older builds shipped a harsh pure-white `light.json` (window `#F3F4F6`,
/// card `#FFFFFF`, border `#DCE0E6`) or a washed-out `#F5F7FA` card with pale
/// `#64748B` muted text. Rewrite such files to the current soft slate palette,
/// but never touch a file the user has clearly customized.
fn migrate_light_theme(path: &PathBuf) {
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    let Ok(mut theme) = serde_json::from_str::<ThemeFile>(&raw) else {
        return;
    };
    if theme.dark {
        return;
    }
    let old_window = theme.ui.window_bg.eq_ignore_ascii_case("#F3F4F6");
    let old_card = theme.ui.card_bg.eq_ignore_ascii_case("#FFFFFF");
    let old_border = theme.ui.card_border.eq_ignore_ascii_case("#DCE0E6");
    let old_overlay_card = theme.overlay.card_bg.eq_ignore_ascii_case("#FFFFFF");
    let washed_overlay_card = theme.overlay.card_bg.eq_ignore_ascii_case("#F5F7FA");
    let pale_muted = theme.overlay.muted.eq_ignore_ascii_case("#94A3B8")
        || theme.overlay.muted.eq_ignore_ascii_case("#64748B");
    let harsh_white = old_window
        || old_card
        || old_border
        || old_overlay_card
        || washed_overlay_card
        || pale_muted;
    if !harsh_white {
        return;
    }
    let soft = ThemeFile::light("light");
    theme.name = soft.name.clone();
    theme.dark = false;
    theme.ui = soft.ui;
    theme.overlay = soft.overlay;
    let _ = write_theme(path, &theme);
}

fn write_theme(path: &PathBuf, theme: &ThemeFile) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(theme)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    fs::write(path, json)
}

/// List theme names (file stem) for all *.json files in ./themes/.
pub fn list_theme_names() -> Vec<String> {
    let dir = themes_dir();
    let mut names = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("json"))
                .unwrap_or(false)
            {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    let name = stem.trim().to_owned();
                    if !name.is_empty() {
                        names.push(name);
                    }
                }
            }
        }
    }
    names.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
    if !names.iter().any(|n| n.eq_ignore_ascii_case("dark")) {
        names.insert(0, "dark".to_owned());
    }
    if !names.iter().any(|n| n.eq_ignore_ascii_case("light")) {
        names.insert(1.min(names.len()), "light".to_owned());
    }
    names
}

/// Load a theme by name from ./themes/<name>.json. Falls back to built-ins.
pub fn load_theme(name: &str) -> ThemeFile {
    let name_trimmed = name.trim();
    let path = themes_dir().join(format!("{}.json", name_trimmed));
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(mut theme) = serde_json::from_str::<ThemeFile>(&raw) {
            if theme.name.trim().is_empty() {
                theme.name = name_trimmed.to_owned();
            }
            theme.clamp();
            return theme;
        }
    }
    if name_trimmed.eq_ignore_ascii_case("light") {
        ThemeFile::light("light")
    } else {
        ThemeFile::dark("dark")
    }
}

/// Theme name that a given Dark/Light mode maps to. Used by both the Settings
/// UI buttons and the tray menu so both paths pick the same file.
pub fn theme_name_for(dark: bool) -> &'static str {
    if dark { "dark" } else { "light" }
}

/// Single source of truth for switching the active theme.
///
/// Applies the change to shared state (so the overlay reads the new palette on
/// its very next frame), updates the native Windows tray/menu theming, and
/// requests an immediate repaint of BOTH viewports. Clicking Light/Dark inside
/// Settings and the tray "Toggle theme" action both route through here, so the
/// two paths can never diverge.
pub fn apply_theme(handle: &crate::model::AppHandle, dark: bool) {
    let name = theme_name_for(dark).to_owned();
    if let Ok(mut state) = handle.state.lock() {
        state.app.dark_theme = dark;
        state.app.theme_name = name;
    }
    #[cfg(windows)]
    crate::tray::apply_windows_theme(dark);
    force_refresh_viewports(handle);
}

/// Request an immediate repaint of both the control panel and overlay
/// viewports so a palette change is visible without waiting for new chat.
pub fn force_refresh_viewports(handle: &crate::model::AppHandle) {
    if let Ok(guard) = handle.ui_ctx.lock() {
        if let Some(ctx) = guard.as_ref() {
            ctx.request_repaint();
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }
    if let Ok(guard) = handle.overlay_ctx.lock() {
        if let Some(ctx) = guard.as_ref() {
            ctx.request_repaint();
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }
}
