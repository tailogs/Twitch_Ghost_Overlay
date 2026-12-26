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
        }
    }
    pub fn light() -> Self {
        Self {
            card_bg: "#FFFFFF".to_owned(),
            card_bg_alpha: 240,
            card_border: "#D0D5DD".to_owned(),
            card_border_alpha: 255,
            text: "#181A1F".to_owned(),
            muted: "#5F6672".to_owned(),
            quote_author: "#0369A1".to_owned(),
            accent: "#8B5CF6".to_owned(),
            bot_accent: "#F59E0B".to_owned(),
            tr_text: "#0369A1".to_owned(),
            tr_bar: "#0284C7".to_owned(),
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
        Self {
            window_bg: "#F3F4F6".to_owned(),
            card_bg: "#FFFFFF".to_owned(),
            card_border: "#DCE0E6".to_owned(),
            tab_bg: "#F3F4F6".to_owned(),
            button_inactive: "#EAEDF2".to_owned(),
            button_hovered: "#DFE3EB".to_owned(),
            button_active: "#D2D7E1".to_owned(),
            accent: "#7C3AED".to_owned(),
            accent_text: "#FFFFFF".to_owned(),
            text: "#181A1F".to_owned(),
            muted: "#5F6672".to_owned(),
            ok_bg: "#DCFCE7".to_owned(),
            ok_fg: "#166534".to_owned(),
            warn_bg: "#FEF9C3".to_owned(),
            warn_fg: "#A16207".to_owned(),
            neutral_bg: "#EAEDF2".to_owned(),
            neutral_fg: "#5F6672".to_owned(),
            link: "#0369A1".to_owned(),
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
    }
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
