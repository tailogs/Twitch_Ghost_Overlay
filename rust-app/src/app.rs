//! eframe application: transparent overlay viewport plus control panel viewport.

use crate::config::{
    AlertConfig, AlertsConfig, AnimationMode, AppState, FiltersConfig, OverlayConfig, OverlaySide,
    APP_STATE_FILE, ALERTS_CONFIG_FILE, FILTERS_CONFIG_FILE, OVERLAY_CONFIG_FILE,
};
use crate::i18n::{fmt, tr, Lang};
use crate::links::{self, DownloadState, SavedLink};
use crate::log::{log as write_log, Level};
use crate::model::{AppHandle, ControlCommand, UiEvent};
use crate::overlay::{hex_color, load_cached_clip_thumbnail, load_thumbnail, OverlayView};
use crate::stats;
use crate::theme::{self, ThemeFile};
use egui::{
    load::SizedTexture, Color32, Context, Image, Pos2, RichText, TextureHandle, Ui, Vec2,
    ViewportBuilder, ViewportClass, ViewportCommand, ViewportId,
};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;


/// Theme palette shared by the control panel and overlay cards.
#[derive(Clone, Copy)]
struct ThemePalette {
    dark: bool,
    window_bg: Color32,
    card_bg: Color32,
    card_border: Color32,
    tab_bg: Color32,
    button_inactive: Color32,
    button_hovered: Color32,
    button_active: Color32,
    accent: Color32,
    accent_text: Color32,
    text: Color32,
    muted: Color32,
    ok_bg: Color32,
    ok_fg: Color32,
    warn_bg: Color32,
    warn_fg: Color32,
    neutral_bg: Color32,
    neutral_fg: Color32,
    link: Color32,
}

impl ThemePalette {
    fn from_theme(theme: &ThemeFile) -> Self {
        let u = &theme.ui;
        Self {
            dark: theme.dark,
            window_bg: hex_color(&u.window_bg, Color32::from_rgb(18, 20, 25)),
            card_bg: hex_color(&u.card_bg, Color32::from_rgb(27, 30, 38)),
            card_border: hex_color(&u.card_border, Color32::from_rgb(44, 48, 60)),
            tab_bg: hex_color(&u.tab_bg, Color32::from_rgb(18, 20, 25)),
            button_inactive: hex_color(&u.button_inactive, Color32::from_rgb(37, 41, 51)),
            button_hovered: hex_color(&u.button_hovered, Color32::from_rgb(48, 53, 66)),
            button_active: hex_color(&u.button_active, Color32::from_rgb(60, 66, 82)),
            accent: hex_color(&u.accent, Color32::from_rgb(139, 92, 246)),
            accent_text: hex_color(&u.accent_text, Color32::WHITE),
            text: hex_color(&u.text, Color32::from_rgb(241, 243, 245)),
            muted: hex_color(&u.muted, Color32::from_rgb(154, 160, 172)),
            ok_bg: hex_color(&u.ok_bg, Color32::from_rgb(20, 83, 45)),
            ok_fg: hex_color(&u.ok_fg, Color32::from_rgb(74, 222, 128)),
            warn_bg: hex_color(&u.warn_bg, Color32::from_rgb(92, 68, 12)),
            warn_fg: hex_color(&u.warn_fg, Color32::from_rgb(250, 204, 21)),
            neutral_bg: hex_color(&u.neutral_bg, Color32::from_rgb(44, 48, 60)),
            neutral_fg: hex_color(&u.neutral_fg, Color32::from_rgb(154, 160, 172)),
            link: hex_color(&u.link, Color32::from_rgb(167, 139, 250)),
        }
    }

    fn apply_to_ctx(self, ctx: &Context) {
        let mut visuals = if self.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        visuals.window_fill = self.window_bg;
        visuals.panel_fill = self.window_bg;
        visuals.faint_bg_color = self.card_bg;
        visuals.extreme_bg_color = self.window_bg;
        let border = egui::Stroke::new(1.0_f32, self.card_border);
        visuals.window_stroke = border;
        visuals.widgets.noninteractive.bg_fill = self.card_bg;
        visuals.widgets.noninteractive.weak_bg_fill = self.card_bg;
        visuals.widgets.noninteractive.bg_stroke = border;
        visuals.widgets.noninteractive.fg_stroke.color = self.text;
        visuals.widgets.inactive.bg_fill = self.button_inactive;
        visuals.widgets.inactive.weak_bg_fill = self.button_inactive;
        visuals.widgets.inactive.bg_stroke = border;
        visuals.widgets.inactive.fg_stroke.color = self.text;
        visuals.widgets.hovered.bg_fill = self.button_hovered;
        visuals.widgets.hovered.weak_bg_fill = self.button_hovered;
        visuals.widgets.hovered.bg_stroke = border;
        visuals.widgets.hovered.fg_stroke.color = self.text;
        visuals.widgets.active.bg_fill = self.button_active;
        visuals.widgets.active.weak_bg_fill = self.button_active;
        visuals.widgets.active.bg_stroke = border;
        visuals.widgets.active.fg_stroke.color = self.text;
        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
        ] {
            widget.corner_radius = egui::CornerRadius::same(6);
        }
        visuals.selection.bg_fill = self.accent;
        visuals.selection.stroke.color = self.accent_text;
        visuals.hyperlink_color = self.link;
        ctx.set_visuals(visuals);
        ctx.style_mut(|style| {
            style.spacing.button_padding = egui::vec2(10.0, 5.0);
        });
    }
}

const ABOUT_TITLE: &str = "\u{041E}\u{0020}\u{043F}\u{0440}\u{043E}\u{0433}\u{0440}\u{0430}\u{043C}\u{043C}\u{0435}";
const ABOUT_HEADER: &str = "Twitch Ghost Overlay";
const ABOUT_DESC: &str = "\u{041B}\u{0451}\u{0433}\u{043A}\u{0438}\u{0439}\u{0020}\u{043D}\u{0430}\u{0442}\u{0438}\u{0432}\u{043D}\u{044B}\u{0439}\u{0020}\u{043E}\u{0432}\u{0435}\u{0440}\u{043B}\u{0435}\u{0439}\u{0020}\u{0447}\u{0430}\u{0442}\u{0430}\u{0020}\u{043F}\u{043E}\u{0432}\u{0435}\u{0440}\u{0445}\u{0020}\u{0438}\u{0433}\u{0440}\u{0020}\u{0434}\u{043B}\u{044F}\u{0020}Windows\u{0020}\u{0431}\u{0435}\u{0437}\u{0020}\u{0431}\u{0440}\u{0430}\u{0443}\u{0437}\u{0435}\u{0440}\u{043D}\u{044B}\u{0445}\u{0020}\u{0434}\u{0432}\u{0438}\u{0436}\u{043A}\u{043E}\u{0432}.\u{0020}\u{041F}\u{043E}\u{0434}\u{0434}\u{0435}\u{0440}\u{0436}\u{043A}\u{0430}\u{0020}\u{0430}\u{0432}\u{0442}\u{043E}\u{043F}\u{0435}\u{0440}\u{0435}\u{0432}\u{043E}\u{0434}\u{0430},\u{0020}\u{0430}\u{043B}\u{0435}\u{0440}\u{0442}\u{043E}\u{0432}\u{0020}\u{0438}\u{0020}\u{0441}\u{043A}\u{0430}\u{0447}\u{0438}\u{0432}\u{0430}\u{043D}\u{0438}\u{044F}\u{0020}\u{043A}\u{043B}\u{0438}\u{043F}\u{043E}\u{0432}.";
const ABOUT_AUTHOR: &str = "\u{0420}\u{0430}\u{0437}\u{0440}\u{0430}\u{0431}\u{043E}\u{0442}\u{0447}\u{0438}\u{043A}: Tailogs \u{2014} \u{0441}\u{043E}\u{0437}\u{0434}\u{0430}\u{043D}\u{0438}\u{0435}\u{0020}\u{043B}\u{0451}\u{0433}\u{043A}\u{0438}\u{0445}\u{0020}\u{0443}\u{0442}\u{0438}\u{043B}\u{0438}\u{0442}\u{0020}\u{0438}\u{0020}\u{0438}\u{0433}\u{0440}.";
const ABOUT_COPY_BTC: &str = "\u{041A}\u{043E}\u{043F}\u{0438}\u{0440}\u{043E}\u{0432}\u{0430}\u{0442}\u{044C}";
const ABOUT_COPIED: &str = "\u{0421}\u{043A}\u{043E}\u{043F}\u{0438}\u{0440}\u{043E}\u{0432}\u{0430}\u{043D}\u{043E}!";
const ABOUT_BTC: &str = "bc1qd8ptc4vjq9m4f553ehul4p33akdg55kgklrxmd";
const ABOUT_SITE_LABEL: &str = "\u{0421}\u{0430}\u{0439}\u{0442}\u{0020}(\u{0432}\u{0441}\u{0435}\u{0020}\u{0441}\u{043E}\u{0446}\u{0441}\u{0435}\u{0442}\u{0438})";
const ABOUT_LINKS: &[(&str, &str)] = &[
    (ABOUT_SITE_LABEL, "https://github.io"),
    ("Telegram", "https://t.me"),
    ("GitHub", "https://github.com"),
    ("Boosty", "https://boosty.to"),
    ("DonationAlerts", "https://donationalerts.com_"),
];

/// Inner padding of every tab card. The same value is used on the left and on
/// the right (plus the 1 px card stroke on both sides), so the visual gap from
/// the card border to the controls can never drift apart. It is deliberately
/// wider than the floating scroll bar's lane (`bar_width + bar_outer_margin`)
/// so the bar can appear without ever touching a control.
const CARD_PAD_X: f32 = 14.0;
/// Vertical inner padding of every tab card.
const CARD_PAD_Y: f32 = 14.0;
/// Width of the card border stroke (part of the frame's total margin).
const CARD_STROKE: f32 = 1.0;

/// Symmetrical horizontal gutters for the content of a vertical scroll
/// viewport. A solid bar narrows the content from the right by
/// `bar_inner_margin + bar_width + bar_outer_margin`, so that same width is
/// mirrored on the left. A floating bar paints at the right edge without
/// reserving anything, so `bar_width + bar_outer_margin` is carved out on *both*
/// sides and the bar then draws inside the empty right gutter. Either way the
/// left and right gaps end up identical.
fn scroll_gutters(ui: &Ui) -> (f32, f32) {
    let scroll = ui.spacing().scroll;
    if scroll.floating {
        let gutter = scroll.bar_width + scroll.bar_outer_margin;
        (gutter, gutter)
    } else {
        (
            scroll.bar_inner_margin + scroll.bar_width + scroll.bar_outer_margin,
            0.0,
        )
    }
}

/// Insets scrolled content by the symmetrical scroll-bar gutters so the right
/// edge never looks tighter than the left one while a vertical bar is shown.
fn scroll_gutter<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    let (left, right) = scroll_gutters(ui);
    egui::Frame::default()
        .inner_margin(egui::Margin {
            left: left.round() as i8,
            right: right.round() as i8,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui)
        })
        .inner
}

/// Runs `add_contents` inside a tab card with strictly symmetrical inner
/// margins. The available width is measured from the frame's *total* margin
/// (inner margin + border stroke on both sides) and the inner UI is clamped to
/// it, so no child can overflow and shrink the gap on the right.
fn card_body<R>(
    ui: &mut Ui,
    palette: ThemePalette,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let side = CARD_PAD_X + CARD_STROKE;
    let inner_width = (ui.available_width() - side * 2.0).max(0.0);
    egui::Frame::default()
        .fill(palette.card_bg)
        .stroke(egui::Stroke::new(CARD_STROKE, palette.card_border))
        .corner_radius(10.0)
        .inner_margin(egui::Margin::symmetric(
            CARD_PAD_X.round() as i8,
            CARD_PAD_Y.round() as i8,
        ))
        .show(ui, |ui| {
            ui.set_min_width(inner_width);
            ui.set_max_width(inner_width);
            add_contents(ui)
        })
}

/// Full-width elevated card used throughout the control panel tabs.
/// Left and right margins are strictly symmetrical and the inner UI is clamped
/// to `ui.available_width()` so no child can overflow the right edge.
fn elevated_card<R>(
    ui: &mut Ui,
    palette: ThemePalette,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    card_body(ui, palette, add_contents)
}

/// A vertically scrolling region that keeps the same left and right inner
/// margins as the surrounding card: the scroll viewport is inset on both sides
/// by the scroll bar's own reserve, so content is never squeezed against the
/// right card border while the bar is visible.
fn scrolled_region<R>(
    ui: &mut Ui,
    id_salt: &str,
    max_height: f32,
    stick_to_bottom: bool,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let mut area = egui::ScrollArea::vertical()
        .id_salt(id_salt)
        .auto_shrink([false, false])
        .max_height(max_height);
    if stick_to_bottom {
        area = area.stick_to_bottom(true);
    }
    area.show(ui, |ui| scroll_gutter(ui, add_contents)).inner
}

fn control_viewport() -> ViewportId {
    ViewportId::from_hash_of("twitch_ghost_control")
}

/// Linear interpolation between two colors (used for animated hover fills).
fn lerp_color(from: Color32, to: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        mix(from.r(), to.r()),
        mix(from.g(), to.g()),
        mix(from.b(), to.b()),
        mix(from.a(), to.a()),
    )
}

/// Advances a 0..1 value stored in egui temp memory toward `target` using
/// wall-clock time, so hover/active transitions are frame-rate independent.
fn animated_t(ui: &Ui, id: egui::Id, target: f32, secs: f32) -> f32 {
    let current: f32 = ui.ctx().data(|data| data.get_temp(id).unwrap_or(0.0));
    let dt = ui.ctx().input(|input| input.stable_dt).clamp(0.0, 0.05);
    let step = if secs > 0.0 { dt / secs } else { 1.0 };
    let next = if current < target {
        (current + step).min(target)
    } else if current > target {
        (current - step).max(target)
    } else {
        current
    };
    if (next - current).abs() > 0.0005 {
        ui.ctx().data_mut(|data| data.insert_temp(id, next));
        ui.ctx().request_repaint();
    }
    next
}

/// Flat button with a smoothly animated background fill (~0.12 s) and no
/// default hover stroke jump.
fn flat_button(ui: &mut Ui, id: &str, text: RichText, theme: ThemePalette) -> egui::Response {
    flat_button_sized(ui, id, text, theme, egui::Vec2::ZERO)
}

/// Same animated flat button, constrained to `size` (used for compact inline
/// actions such as Paste / Clear and monitor Refresh).
fn flat_button_sized(
    ui: &mut Ui,
    id: &str,
    text: RichText,
    theme: ThemePalette,
    size: egui::Vec2,
) -> egui::Response {
    let base = ui.id().with(id);
    let hover_id = base.with("hover");
    let active_id = base.with("active");
    // Read the interaction state recorded on the previous frame so the fill
    // can be computed *before* the button is laid out.
    let hovered: bool = ui.ctx().data(|data| data.get_temp(hover_id).unwrap_or(false));
    let pressed: bool = ui.ctx().data(|data| data.get_temp(active_id).unwrap_or(false));
    let hover_t = animated_t(ui, base.with("hover_t"), if hovered { 1.0 } else { 0.0 }, 0.12);
    let active_t = animated_t(ui, base.with("active_t"), if pressed { 1.0 } else { 0.0 }, 0.12);
    let fill = lerp_color(
        lerp_color(theme.button_inactive, theme.button_hovered, hover_t),
        theme.button_active,
        active_t,
    );
    let response = ui.add(
        egui::Button::new(text)
            .fill(fill)
            .stroke(egui::Stroke::NONE)
            .corner_radius(6.0)
            .min_size(size),
    );
    ui.ctx().data_mut(|data| {
        data.insert_temp(hover_id, response.hovered());
        data.insert_temp(active_id, response.is_pointer_button_down_on());
    });
    response
}

/// Read UTF-16 text from the Windows clipboard using `GetClipboardData(CF_UNICODETEXT)`.
#[cfg(windows)]
fn read_clipboard_text() -> String {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    const MAX_UNITS: usize = 4096;
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return String::new();
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        if handle.is_null() {
            CloseClipboard();
            return String::new();
        }
        let ptr = GlobalLock(handle) as *const u16;
        if ptr.is_null() {
            CloseClipboard();
            return String::new();
        }
        let mut len = 0usize;
        while len < MAX_UNITS && *ptr.add(len) != 0 {
            len += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
        GlobalUnlock(handle);
        CloseClipboard();
        text
    }
}

#[cfg(not(windows))]
fn read_clipboard_text() -> String {
    String::new()
}

/// Category header with a subtle divider for the vertical Settings list.
fn settings_section_header(ui: &mut Ui, title: &str, theme: ThemePalette) {
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
    ui.label(RichText::new(title).size(13.0).strong().color(theme.accent));
    ui.add_space(4.0);
}

/// Uniform two-column settings row: label on the left, control on the right.
/// Both columns are derived from `ui.available_width()` so the control always
/// ends flush with the card's inner right margin (never clipped).
fn settings_row<R>(
    ui: &mut Ui,
    label: &str,
    theme: ThemePalette,
    add_control: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let total = ui.available_width();
    let gap = 8.0;
    let left_w = (total * 0.44)
        .clamp(110.0, 220.0)
        .min((total - gap - 90.0).max(90.0));
    let right_w = (total - left_w - gap).max(60.0);
    let mut result = None;
    ui.push_id(("settings_row", label), |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            ui.set_max_width(total);
            ui.allocate_ui_with_layout(
                egui::vec2(left_w, 20.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.label(RichText::new(label).size(12.5).color(theme.text));
                },
            );
            ui.add_space(gap);
            result = Some(
                ui.allocate_ui_with_layout(
                    egui::vec2(right_w, 20.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        // Pin the control to the exact right column width so the
                        // gap to the card's right border matches the left one.
                        ui.set_width(right_w);
                        ui.set_max_width(right_w);
                        add_control(ui)
                    },
                )
                .inner,
            );
        });
    });
    result
}

/// Stretches a slider so its rail plus the numeric value fill the whole
/// available width. Without this the rail stops at `Spacing::slider_width`
/// and leaves an uneven gap before the card's right inner margin.
fn settings_slider<'a>(ui: &mut Ui, slider: egui::Slider<'a>) -> egui::Response {
    ui.scope(|ui| {
        // Compact padding keeps the numeric `DragValue` inside
        // `interact_size.x`, which is exactly the width reserved below, so the
        // slider row ends flush with the column and can never overflow.
        ui.spacing_mut().button_padding.x = 5.0;
        ui.spacing_mut().item_spacing.x = 8.0;
        let reserve = ui.spacing().interact_size.x + ui.spacing().item_spacing.x;
        ui.spacing_mut().slider_width = (ui.available_width() - reserve).max(60.0);
        ui.add(slider)
    })
    .inner
}

/// Uniform segmented choice button used by the paired toggles (Frame rate,
/// Screen side, Language). Both the picked and the unpicked option share the
/// same `width`/height/padding so every option clearly reads as a clickable
/// button: the picked one uses the accent fill, the unpicked one a subtle
/// elevated surface fill that highlights on hover.
fn choice_button(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    width: f32,
    theme: ThemePalette,
) -> egui::Response {
    let text = RichText::new(label)
        .size(12.0)
        .color(if selected { theme.accent_text } else { theme.text });
    let button = if selected {
        egui::Button::new(text)
            .fill(theme.accent)
            .stroke(egui::Stroke::new(1.0_f32, theme.card_border))
    } else {
        egui::Button::new(text)
            .fill(ui.visuals().widgets.inactive.weak_bg_fill)
            .stroke(egui::Stroke::new(1.0_f32, theme.card_border))
    };
    ui.add(button.corner_radius(6.0).min_size(egui::vec2(width, 26.0)))
}

/// Lays out a two-option segmented toggle across the full available width,
/// using `choice_button` for both options so widths always match.
fn choice_pair(
    ui: &mut Ui,
    id: &str,
    left: (&str, bool),
    right: (&str, bool),
    theme: ThemePalette,
) -> (bool, bool) {
    let mut left_clicked = false;
    let mut right_clicked = false;
    let total = ui.available_width();
    let gap = 6.0;
    let width = ((total - gap) * 0.5).max(40.0);
    ui.push_id(id, |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(gap, 0.0);
        // Clamp the row to the exact available width so the second option can
        // never overflow past the card's right inner margin.
        ui.set_width(total);
        ui.set_max_width(total);
        ui.horizontal(|ui| {
            left_clicked = choice_button(ui, left.0, left.1, width, theme).clicked();
            right_clicked = choice_button(ui, right.0, right.1, width, theme).clicked();
        });
    });
    (left_clicked, right_clicked)
}

fn settings_checkbox(ui: &mut Ui, value: &mut bool, label: &str, theme: ThemePalette) -> bool {
    ui.checkbox(value, RichText::new(label).size(12.5).color(theme.text))
        .changed()
}

fn settings_color_row(ui: &mut Ui, label: &str, value: &mut String, theme: ThemePalette) {
    let _ = settings_row(ui, label, theme, |ui| {
        let mut rgb = hex_to_srgb(value);
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
        let changed = ui
            .push_id(("settings_color", label), |ui| ui.color_edit_button_srgb(&mut rgb))
            .inner
            .changed();
        if changed {
            *value = srgb_to_hex(rgb);
        }
        ui.label(
            RichText::new(value.clone())
                .size(12.0)
                .monospace()
                .color(theme.muted),
        );
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Connection,
    Links,
    Logs,
    Settings,
    Statistics,
    Alerts,
    Filters,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LinksFilter {
    All,
    ClipsOnly,
}

#[derive(Clone, Debug)]
enum UpdateCheck {
    Idle,
    Checking,
    Latest { version: String, url: String },
    Available { latest: String, current: String, url: String },
    Error { message: String, url: String },
}

#[derive(Clone)]
struct Draft {
    overlay: OverlayConfig,
    app: AppState,
    filters: FiltersConfig,
    alerts: AlertsConfig,
}

pub struct OverlayApp {
    handle: AppHandle,
    events: Mutex<mpsc::Receiver<UiEvent>>,
    overlay_view: OverlayView,
    control: ControlUi,
    last_geometry: Option<(i32, i32, i32, i32)>,
    last_root_visible_cmd: Option<bool>,
    last_min_inner_size_sent: bool,
    last_viewport_passthrough: Option<bool>,
    last_opacity: f32,
    last_click_through: bool,
    last_overlay_visible: bool,
    last_topmost_assert: Instant,
    /// While set, the overlay draws a 2px accent border so resize changes are
    /// clearly visible, and keeps repainting until the highlight expires.
    resize_highlight_until: Option<Instant>,
    last_overlay_unlocked: bool,
    control_position_initialized: bool,
    /// True on the frame the Settings viewport was reopened from the tray, so a
    /// stale `close_requested()` from the previous X press is never re-processed
    /// (which would instantly re-hide the freshly shown window).
    control_just_opened: bool,
    #[cfg(windows)]
    hwnd: Option<isize>,
}

impl OverlayApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        handle: AppHandle,
        events: mpsc::Receiver<UiEvent>,
    ) -> Self {
        let (overlay, app, filters, alerts) = {
            let state = handle.state();
            (
                state.overlay.clone(),
                state.app.clone(),
                state.filters.clone(),
                state.alerts.clone(),
            )
        };
        let opacity = overlay.opacity;
        let geometry = (overlay.x, overlay.y, overlay.width, overlay.height);

        let mut app_struct = Self {
            control: ControlUi::new(Draft {
                overlay: overlay.clone(),
                app,
                filters,
                alerts,
            }),
            handle: handle.clone(),
            events: Mutex::new(events),
            overlay_view: OverlayView::new(),
            last_geometry: Some(geometry),
            last_root_visible_cmd: None,
            last_min_inner_size_sent: false,
            last_viewport_passthrough: None,
            last_opacity: -1.0,
            last_click_through: !overlay.click_through,
            last_overlay_visible: !overlay.overlay_visible,
            last_topmost_assert: Instant::now(),
            resize_highlight_until: None,
            last_overlay_unlocked: overlay.overlay_unlocked,
            // Always center once at startup, regardless of persisted position.
            control_position_initialized: false,
            control_just_opened: false,
            #[cfg(windows)]
            hwnd: None,
        };

        configure_fonts(&cc.egui_ctx);

        if let Ok(mut guard) = handle.ui_ctx.lock() {
            *guard = Some(cc.egui_ctx.clone());
        }
        if let Ok(mut guard) = handle.overlay_ctx.lock() {
            *guard = Some(cc.egui_ctx.clone());
        }

        // Check for updates automatically, exactly once per launch (never on
        // every Settings window reopen).
        app_struct.control.trigger_update_check(&handle);

        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
            if let Ok(window_handle) = cc.window_handle() {
                if let RawWindowHandle::Win32(win32) = window_handle.as_raw() {
                    let hwnd = win32.hwnd.get() as isize;
                    configure_overlay_hwnd(
                        hwnd,
                        opacity,
                        overlay.click_through && !overlay.overlay_unlocked,
                    );
                    app_struct.hwnd = Some(hwnd);
                } else {
                    write_log(&handle.logs, Level::Warn, "unexpected window handle type");
                }
            } else {
                write_log(&handle.logs, Level::Warn, "cannot obtain overlay window handle");
            }
        }

        app_struct
    }

    fn control_builder(&mut self, language: Lang) -> ViewportBuilder {
        // Visibility is driven purely by egui viewport commands
        // (`ViewportCommand::Visible`) so winit/eframe and the glow swapchain stay
        // in sync. Raw Win32 `ShowWindow(SW_HIDE)` desynchronises them and makes
        // the Settings window freeze black on the second close.
        let visible = self.handle.is_control_visible();
        let mut builder = ViewportBuilder::default()
            .with_title(tr(language, "app_title"))
            .with_inner_size(Vec2::new(580.0, 560.0))
            .with_min_inner_size(Vec2::new(480.0, 420.0))
            // The viewport itself is kept alive for the whole process lifetime;
            // showing/hiding goes through `ViewportCommand::Visible`, and this
            // flag keeps the builder consistent with that state.
            .with_visible(visible)
            .with_resizable(true)
            .with_taskbar(true);
        // Center on the primary monitor once at startup, then let the window
        // manager remember where the user moves it on subsequent re-opens.
        if !self.control_position_initialized {
            builder = builder.with_position(initial_control_position());
            self.control_position_initialized = true;
            if let Ok(mut state) = self.handle.state.lock() {
                state.app.control_position_set = true;
            }
        }
        builder
    }

    fn process_tray_actions(&mut self, ctx: &Context) {
        // Tray unlock/lock uses an atomic request (no model enum change needed).
        // Apply it here on the UI thread so the Settings draft and shared config
        // never disagree.
        if crate::tray::take_unlock_toggle_request() {
            let unlocked = !self.control.draft.overlay.overlay_unlocked;
            self.control.draft.overlay.overlay_unlocked = unlocked;
            crate::tray::set_overlay_unlocked(unlocked);
            let (mut overlay, app, filters, alerts) = {
                let st = self.handle.state();
                (st.overlay.clone(), st.app.clone(), st.filters.clone(), st.alerts.clone())
            };
            overlay.overlay_unlocked = unlocked;
            {
                let mut state = self.handle.state();
                state.overlay.overlay_unlocked = unlocked;
            }
            std::thread::spawn(move || {
                crate::config::save(OVERLAY_CONFIG_FILE, &overlay);
                crate::config::save(APP_STATE_FILE, &app);
                crate::config::save(FILTERS_CONFIG_FILE, &filters);
                crate::config::save(ALERTS_CONFIG_FILE, &alerts);
            });
            self.control.last_saved_signature = Some(config_signature(&self.control.draft));
            ctx.request_repaint_of(ViewportId::ROOT);
            ctx.request_repaint();
        }

        // Drain tray actions on UI thread to avoid tray/UI deadlocks.
        let mut actions = Vec::new();
        if let Ok(rx) = self.handle.tray_actions_rx.lock() {
            while let Ok(action) = rx.try_recv() {
                actions.push(action);
            }
        }
        for action in actions {
            match action {
                crate::model::TrayAction::OpenControl => {
                    self.handle.show_control();
                    // Purely egui-driven restore: the Settings viewport is never
                    // destroyed, so `Visible(true)` + `Minimized(false)` + `Focus`
                    // re-shows it instantly without touching the glow swapchain.
                    let control_id = control_viewport();
                    ctx.send_viewport_cmd_to(control_id, ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd_to(control_id, ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd_to(control_id, ViewportCommand::Focus);
                    ctx.request_repaint_of(control_id);
                    ctx.request_repaint();
                    // Suppress the stale `close_requested()` left over from the
                    // previous X press so the window is not re-hidden this frame.
                    self.control_just_opened = true;
                }
                crate::model::TrayAction::ToggleOverlay => {
                    let visible = self.handle.toggle_overlay_visible();
                    // Apply immediately for reliability. Do NOT use ViewportCommand::Visible(false)
                    // on Windows root viewport: it can stop the eframe/winit event loop and freeze tray handling.
                    // We keep the viewport alive and "hide" via geometry/alpha/passthrough in apply_geometry().
                    if visible {
                        // Restore viewport presence; actual geometry/alpha are applied by apply_geometry().
                        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Visible(true));
                    }
                    // Persist immediately (background) so tray-only toggles survive restarts.
                    let (mut overlay, app, filters, alerts) = {
                        let st = self.handle.state();
                        (st.overlay.clone(), st.app.clone(), st.filters.clone(), st.alerts.clone())
                    };
                    overlay.overlay_visible = visible;
                    overlay.click_through = self.handle.click_through.load(Ordering::Relaxed);
                    std::thread::spawn(move || {
                        crate::config::save(OVERLAY_CONFIG_FILE, &overlay);
                        crate::config::save(APP_STATE_FILE, &app);
                        crate::config::save(FILTERS_CONFIG_FILE, &filters);
                        crate::config::save(ALERTS_CONFIG_FILE, &alerts);
                    });
                    // Keep control draft/autosave signature in sync.
                    self.control.draft.overlay.overlay_visible = visible;
                    self.control.last_saved_overlay_visible = visible;
                    self.control.last_saved_signature = Some(config_signature(&self.control.draft));
                    // Wake the overlay viewport immediately so showing it (and its
                    // backdrop, even with no messages) is visible without delay.
                    ctx.request_repaint_of(ViewportId::ROOT);
                    ctx.request_repaint();
                }
                crate::model::TrayAction::ToggleClickThrough => {
                    let click_through = self.handle.toggle_click_through();
                    let passthrough = click_through && !self.control.draft.overlay.overlay_unlocked;
                    ctx.send_viewport_cmd_to(
                        ViewportId::ROOT,
                        ViewportCommand::MousePassthrough(passthrough),
                    );
                    #[cfg(windows)]
                    if let Some(hwnd) = self.hwnd {
                        set_click_through(hwnd, passthrough);
                    }
                    // Persist immediately (background) so tray-only toggles survive restarts.
                    let (mut overlay, app, filters, alerts) = {
                        let st = self.handle.state();
                        (st.overlay.clone(), st.app.clone(), st.filters.clone(), st.alerts.clone())
                    };
                    overlay.click_through = click_through;
                    overlay.overlay_visible = self.handle.overlay_visible.load(Ordering::Relaxed);
                    std::thread::spawn(move || {
                        crate::config::save(OVERLAY_CONFIG_FILE, &overlay);
                        crate::config::save(APP_STATE_FILE, &app);
                        crate::config::save(FILTERS_CONFIG_FILE, &filters);
                        crate::config::save(ALERTS_CONFIG_FILE, &alerts);
                    });
                    self.control.draft.overlay.click_through = click_through;
                    self.control.last_saved_click_through = click_through;
                    self.control.last_saved_signature = Some(config_signature(&self.control.draft));
                    ctx.request_repaint();
                }
                crate::model::TrayAction::ToggleTheme => {
                    // Route through the exact same function as the Settings
                    // Light/Dark buttons so both paths apply the same theme file
                    // and refresh both viewports identically.
                    let dark_theme = {
                        let state = self.handle.state();
                        !state.app.dark_theme
                    };
                    self.control.draft.app.dark_theme = dark_theme;
                    self.control.draft.app.theme_name = theme::theme_name_for(dark_theme).to_owned();
                    theme::apply_theme(&self.handle, dark_theme);
                    let (overlay, app, filters, alerts) = {
                        let st = self.handle.state();
                        (st.overlay.clone(), st.app.clone(), st.filters.clone(), st.alerts.clone())
                    };
                    std::thread::spawn(move || {
                        crate::config::save(OVERLAY_CONFIG_FILE, &overlay);
                        crate::config::save(APP_STATE_FILE, &app);
                        crate::config::save(FILTERS_CONFIG_FILE, &filters);
                        crate::config::save(ALERTS_CONFIG_FILE, &alerts);
                    });
                    self.control.last_saved_signature = Some(config_signature(&self.control.draft));
                    // Force-refresh both viewports so the new palette is visible
                    // immediately, even while the app is otherwise idle.
                    ctx.request_repaint_of(ViewportId::ROOT);
                    ctx.request_repaint_of(control_viewport());
                    ctx.request_repaint();
                }
                crate::model::TrayAction::ClearChat => {
                    self.overlay_view.clear();
                    ctx.request_repaint();
                }
                crate::model::TrayAction::Quit => {
                    crate::log::log(
                        &self.handle.logs,
                        crate::log::Level::Info,
                        "quit requested from tray",
                    );
                    self.handle.request_shutdown();
                }
            }
        }
    }

    fn apply_geometry(&mut self, ctx: &Context) {
        let config = self.handle.state().overlay.clone();
        let overlay_visible = self.handle.overlay_visible.load(Ordering::Relaxed);
        let click_through = self.handle.click_through.load(Ordering::Relaxed);
        let overlay_unlocked = config.overlay_unlocked;

        // IMPORTANT: keep root viewport visible to avoid winit/eframe event-loop sleep on Windows.
        // Send this command once only: egui's send_viewport_cmd_to ALWAYS requests a repaint,
        // so repeating it every frame causes a permanent idle repaint loop (~30% CPU).
        if self.last_root_visible_cmd != Some(true) {
            self.last_root_visible_cmd = Some(true);
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Visible(true));
        }

        // Enforce the safe minimum inner size at the native window level too, so
        // dragging any edge while unlocked can never collapse past the handles.
        if !self.last_min_inner_size_sent {
            self.last_min_inner_size_sent = true;
            ctx.send_viewport_cmd_to(
                ViewportId::ROOT,
                ViewportCommand::MinInnerSize(Vec2::new(
                    crate::overlay::MIN_SAFE_OVERLAY_WIDTH,
                    crate::overlay::MIN_SAFE_OVERLAY_HEIGHT,
                )),
            );
        }

        // Window-level alpha stays 255 while visible: individual card backdrops
        // own their >=200 alpha so 0% global background never hides chat text.
        let (apply_x, apply_y, apply_w, apply_h, apply_alpha, apply_passthrough) = if overlay_visible {
            let (x, y, w, h) =
                compact_overlay_geometry(&config, ctx.pixels_per_point(), config.monitor_index);
            (x, y, w, h, 1.0, click_through && !overlay_unlocked)
        } else {
            // Offscreen + transparent + passthrough keeps the app responsive and non-intrusive.
            (-32_000, -32_000, 1, 1, 0.0, true)
        };

        if overlay_unlocked && overlay_visible {
            // While unlocked the native window owns position and size. Sync its
            // real geometry back into OverlayConfig so Settings sliders update
            // live, and do NOT push config-driven geometry over the user's drag.
            self.sync_geometry_from_window(ctx);
            self.last_geometry = None;
        } else {
            let applied_geometry = (apply_x, apply_y, apply_w, apply_h);
            if self.last_geometry != Some(applied_geometry) {
                ctx.send_viewport_cmd_to(
                    ViewportId::ROOT,
                    ViewportCommand::OuterPosition(Pos2::new(apply_x as f32, apply_y as f32)),
                );
                ctx.send_viewport_cmd_to(
                    ViewportId::ROOT,
                    ViewportCommand::InnerSize(Vec2::new(apply_w as f32, apply_h as f32)),
                );
                // Store real geometry as "last requested" marker only when visible; when hidden we still track applied.
                self.last_geometry = Some(applied_geometry);
                // Re-render at the new size/position so the overlay's font atlas is
                // never left frozen at an uninitialized first-frame size.
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }

        // Keep mouse passthrough in sync at egui viewport level, only on change.
        if self.last_viewport_passthrough != Some(apply_passthrough) {
            self.last_viewport_passthrough = Some(apply_passthrough);
            ctx.send_viewport_cmd_to(
                ViewportId::ROOT,
                ViewportCommand::MousePassthrough(apply_passthrough),
            );
        }

        if (self.last_opacity - apply_alpha).abs() > 0.001
            || self.last_click_through != apply_passthrough
            || self.last_overlay_visible != overlay_visible
            || self.last_overlay_unlocked != overlay_unlocked
        {
            #[cfg(windows)]
            if let Some(hwnd) = self.hwnd {
                set_window_alpha(hwnd, apply_alpha);
                set_click_through(hwnd, apply_passthrough);
            }
            self.last_opacity = apply_alpha;
            self.last_click_through = apply_passthrough;
            self.last_overlay_visible = overlay_visible;
            self.last_overlay_unlocked = overlay_unlocked;
        }

        // Gently re-assert topmost every 2s so stubborn games cannot cover us.
        // Uses only SetWindowPos (no hooks / OpenProcess): anti-cheat safe.
        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd {
            if overlay_visible && self.last_topmost_assert.elapsed() >= Duration::from_secs(2) {
                self.last_topmost_assert = Instant::now();
                assert_topmost(hwnd);
            }
        }
    }

    /// Read the real Win32 window rect while unlocked and mirror it back into
    /// `OverlayConfig` (monitor index, side, position, width, height, scale).
    fn sync_geometry_from_window(&mut self, ctx: &Context) {
        #[cfg(windows)]
        {
            let Some(hwnd) = self.hwnd else { return; };
            self.sync_geometry_from_hwnd(ctx, hwnd);
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    #[cfg(windows)]
    fn sync_geometry_from_hwnd(&mut self, ctx: &Context, hwnd: isize) {
        let Some((left, top, right, bottom)) = crate::win32::window_rect(hwnd) else {
            return;
        };
        let (x, y, right_pts, bottom_pts) =
            crate::overlay::monitor_bounds_to_points((left, top, right, bottom), ctx.pixels_per_point());
        // Match the native MinInnerSize floor so a narrow unlocked resize never
        // collapses past the resize handles or feeds an invalid width to config.
        let w = (right_pts - x).max(crate::overlay::MIN_SAFE_OVERLAY_WIDTH.ceil() as i32);
        let h = (bottom_pts - y).max(crate::overlay::MIN_SAFE_OVERLAY_HEIGHT.ceil() as i32);
        let cx = ((left as i64 + right as i64) / 2) as i32;
        let cy = ((top as i64 + bottom as i64) / 2) as i32;

        let monitors = crate::win32::enumerate_monitors();
        let Some(monitor) = monitors
            .iter()
            .find(|m| cx >= m.left && cx < m.right && cy >= m.top && cy < m.bottom)
            .or_else(|| monitors.iter().find(|m| m.is_primary))
            .or_else(|| monitors.first())
        else {
            return;
        };
        let side = if cx >= (monitor.left + monitor.right) / 2 {
            OverlaySide::Right
        } else {
            OverlaySide::Left
        };

        let (changed, font_factor) = {
            let mut state = self.handle.state();
            let o = &mut state.overlay;
            let mut changed = false;
            if o.monitor_index != monitor.index {
                o.monitor_index = monitor.index;
                changed = true;
            }
            if o.overlay_side != side {
                o.overlay_side = side;
                changed = true;
            }
            if o.x != x {
                o.x = x;
                changed = true;
            }
            if o.y != y {
                o.y = y;
                changed = true;
            }
            if o.width != w {
                o.width = w;
                changed = true;
            }
            if o.height != h {
                o.height = h;
                changed = true;
            }
            let font_factor = (o.font_size.clamp(6, 72) as f32 / 14.0).max(0.1);
            let target_scale = (w as f32
                / (crate::overlay::OVERLAY_MIN_VIEWPORT_WIDTH * font_factor))
                .clamp(0.75, 1.5);
            if (o.ui_scale - target_scale).abs() > 0.002 {
                o.ui_scale = target_scale;
                changed = true;
            }
            (changed, font_factor)
        };
        if changed {
            let draft = &mut self.control.draft.overlay;
            draft.monitor_index = monitor.index;
            draft.overlay_side = side;
            draft.x = x;
            draft.y = y;
            draft.width = w;
            draft.height = h;
            draft.ui_scale = (w as f32
                / (crate::overlay::OVERLAY_MIN_VIEWPORT_WIDTH * font_factor))
                .clamp(0.75, 1.5);
            // Keep autosave signature stale so the new geometry is persisted.
            ctx.request_repaint_of(control_viewport());
            ctx.request_repaint();
        }
    }
}

impl eframe::App for OverlayApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if self.handle.is_shutting_down() {
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
            return;
        }
        self.process_tray_actions(ctx);

        let (language, max_messages, _dark_theme, animation_mode, theme_name) = {
            let state = self.handle.state();
            (
                Lang::from_str(&state.app.language),
                state.overlay.max_messages,
                state.app.dark_theme,
                state.app.animation_mode,
                state.app.theme_name.clone(),
            )
        };
        let active_theme = theme::load_theme(&theme_name);

        let events = match self.events.lock() {
            Ok(mut receiver) => {
                let mut collected = Vec::new();
                while let Ok(event) = receiver.try_recv() {
                    collected.push(event);
                }
                collected
            }
            Err(poisoned) => {
                let mut receiver = poisoned.into_inner();
                let mut collected = Vec::new();
                while let Ok(event) = receiver.try_recv() {
                    collected.push(event);
                }
                collected
            }
        };
        for event in events {
            // Any overlay-visible event (chat, system, translation, alert,
            // emote, media) must wake the secondary viewport so its font atlas
            // is never left stale on an uninitialized first frame.
            let repaint_overlay = matches!(
                event,
                UiEvent::Chat(_)
                    | UiEvent::System { .. }
                    | UiEvent::Translation { .. }
                    | UiEvent::Clear
                    | UiEvent::Delete { .. }
                    | UiEvent::Alert { .. }
                    | UiEvent::Emote { .. }
                    | UiEvent::ViewerMedia { .. }
                    | UiEvent::Fatal(_)
                    | UiEvent::Status { .. }
            );
            match &event {
                UiEvent::UpdateStatus { latest, url, newer, error } => {
                    self.control.apply_update_status(latest.clone(), url.clone(), *newer, error.clone());
                }
                UiEvent::ClipPreview { .. } | UiEvent::LinkDownload { .. } => {
                    links::apply_ui_event(&self.handle, &event);
                    if let UiEvent::ClipPreview {
                        slug,
                        thumbnail_bytes: Some(bytes),
                        ..
                    } = &event
                    {
                        if let Some(texture) = load_thumbnail(ctx, slug, bytes) {
                            self.control.clip_thumbnails.insert(slug.clone(), texture);
                        }
                    }
                    self.overlay_view
                        .apply_event(ctx, event, max_messages, language, animation_mode);
                }
                _ => {
                    self.overlay_view
                        .apply_event(ctx, event, max_messages, language, animation_mode);
                }
            }
            if repaint_overlay {
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }
        self.apply_geometry(ctx);

        let overlay_visible = self.handle.overlay_visible.load(Ordering::Relaxed);
        let mut animate_emotes = false;
        let overlay_empty = self.overlay_view.is_empty();
        // Even with no messages, an enabled backdrop must render so showing the
        // overlay from the tray immediately reveals the tinted panel.
        let backdrop_enabled = {
            let state = self.handle.state();
            state.overlay.bg_enabled && state.overlay.opacity > 0.0
        };
        let chrome_visible = {
            let state = self.handle.state();
            state.overlay.overlay_unlocked
        } || self.resize_highlight_until.is_some();
        if overlay_visible {
            if overlay_empty && !backdrop_enabled && !chrome_visible {
                // Nothing to render: keep framebuffer transparent and skip layout/repaint timers.
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |_ui| {});
            } else {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        // Overlay is display-only: never capture/select text with mouse.
                        ui.style_mut().interaction.selectable_labels = false;
                        let (config, alerts) = {
                            let state = self.handle.state();
                            (state.overlay.clone(), state.alerts.clone())
                        };
                        animate_emotes = config.animate_emotes;
                        self.overlay_view.ui(
                            ui,
                            &config,
                            &alerts,
                            &active_theme,
                            language,
                            animation_mode,
                            self.resize_highlight_until,
                        );
                    });
            }
        } else {
            // Keep a tiny transparent frame alive so the event loop stays active.
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |_ui| {});
        }

        // The Settings viewport is shown on EVERY frame (even while "hidden")
        // so that its native window is created once and never destroyed by the
        // idle-sleeper or by egui pruning. Pressing X never closes it: the close
        // request is intercepted below, cancelled and turned into a clean
        // `ViewportCommand::Visible(false)` so winit/eframe and the glow
        // swapchain stay in sync (a raw `ShowWindow(SW_HIDE)` desynchronises
        // them and freezes the window black on the second close).
        {
            let builder = self.control_builder(language);
            let control = &mut self.control;
            let handle = self.handle.clone();
            // Consume the one-shot "just reopened" flag so a stale close request
            // from the previous X press cannot immediately hide the window again.
            let just_opened = self.control_just_opened;
            self.control_just_opened = false;
            ctx.show_viewport_immediate(control_viewport(), builder, |ctx, class| {
                if class == ViewportClass::Embedded {
                    egui::Window::new(tr(language, "app_title"))
                        .resizable(true)
                        .show(ctx, |ui| control.render(ui, &handle, language));
                    // Draw the modal inside the control window so it is never
                    // rendered into the tiny transparent overlay viewport.
                    if control.about_open {
                        control.draw_about_window(ctx);
                    }
                } else {
                    if ctx.input(|input| input.viewport().close_requested()) {
                        if just_opened || !handle.is_control_visible() {
                            // Stale close request from the previous X press:
                            // swallow it instead of hiding the reopened window.
                            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                            return;
                        }
                        // Pressing X must NOT destroy the Settings viewport or
                        // tear down its graphics context. Cancel the close and
                        // hide via egui so the swapchain stays valid.
                        handle.hide_control();
                        control.about_open = false;
                        control.about_closing = false;
                        control.about_visible = 0.0;
                        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                        // Skip drawing while hidden: glow must not render into a
                        // hidden window, which is what caused the black freeze.
                        return;
                    }
                    if !handle.is_control_visible() {
                        // Hidden: keep the viewport alive but render nothing.
                        return;
                    }
                    control.update(ctx, &handle, language);
                    // Draw the modal inside the control window so it is never
                    // rendered into the tiny transparent overlay viewport.
                    if control.about_open {
                        control.draw_about_window(ctx);
                    }
                }
            });
        }

        if self.control.take_geometry_slider_changed() {
            self.resize_highlight_until = Some(Instant::now() + Duration::from_millis(1200));
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        if let Some(until) = self.resize_highlight_until {
            if Instant::now() < until {
                let wait = until
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(50));
                ctx.request_repaint_after(wait);
            } else {
                self.resize_highlight_until = None;
            }
        }

        // Smart repaint scheduler: capped at 30 FPS (or 60 FPS when selected)
        // only while entrance/exit animations run, an alert banner is visible
        // with an animated image, or a visible message contains a multi-frame
        // animated GIF/WebP emote. Static messages/alerts schedule a single
        // wake-up (alert expiry) instead of per-frame repaints, and an empty
        // overlay schedules no timer at all.
        let (fps_30, alert_duration_ms) = {
            let state = self.handle.state();
            let duration = self
                .overlay_view
                .active_alert_index()
                .and_then(|idx| state.alerts.alerts.get(idx).map(|a| a.duration))
                .unwrap_or(4000);
            (state.overlay.fps_30, duration)
        };
        let min_frame = Duration::from_millis(if fps_30 { 33 } else { 16 });
        let next_wake = if overlay_visible {
            let side_gradient = {
                let state = self.handle.state();
                state.overlay.card_side_gradient
            };
            self.overlay_view
                .next_wake(animation_mode, animate_emotes, min_frame, Some(alert_duration_ms), side_gradient)
        } else {
            None
        };
        let animating_entries = overlay_visible
            && !self.overlay_view.is_empty()
            && self.overlay_view.has_active_entry_animation(animation_mode);
        let animating_alert = overlay_visible
            && self.overlay_view.has_animated_alert(animate_emotes);
        let animating_emotes = overlay_visible
            && animate_emotes
            && self.overlay_view.has_visible_animated_emote();
        self.handle
            .animation_ticker
            .store(animating_entries || animating_alert || animating_emotes, Ordering::Relaxed);
        if let Some(wait) = next_wake {
            ctx.request_repaint_after(wait);
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Fully transparent framebuffer: overlay background is controlled only by
        // per-message drawing. This allows a fully invisible overlay.
        egui::Color32::TRANSPARENT.to_normalized_gamma_f32()
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn auto_save_interval(&self) -> Duration {
        Duration::from_secs(3600)
    }
}

struct ControlUi {
    tab: Tab,
    channel: String,
    draft: Draft,
    status: Option<(String, Instant)>,
    ignored_input: String,
    highlight_input: String,
    alert_keywords_input: String,
    alert_image_input: String,
    alert_label_input: String,
    alert_duration_input: String,
    selected_alert: Option<usize>,
    synced_alert: Option<usize>,
    update_check: UpdateCheck,
    links_filter: LinksFilter,
    clip_thumbnails: HashMap<String, TextureHandle>,
    about_open: bool,
    /// 0..1 progress of the About modal open/close animation.
    about_visible: f32,
    /// True while the reverse (closing) animation is running.
    about_closing: bool,
    /// Last position of the About modal (kept while the user drags it).
    about_pos: Option<Pos2>,
    about_btc_copied_at: Option<Instant>,
    last_auto_save: Instant,
    last_saved_signature: Option<String>,
    last_saved_overlay_visible: bool,
    last_saved_click_through: bool,
    /// Set when the width/height/scale sliders change so the overlay flashes a
    /// resize border for ~1.2s.
    geometry_slider_changed: bool,
}

impl ControlUi {
    fn new(draft: Draft) -> Self {
        let highlight_input = draft.filters.highlight_keywords.join(", ");
        let sig = config_signature(&draft);
        Self {
            tab: Tab::Connection,
            channel: draft.app.last_channel.clone(),
            last_saved_overlay_visible: draft.overlay.overlay_visible,
            last_saved_click_through: draft.overlay.click_through,
            draft,
            status: None,
            ignored_input: String::new(),
            highlight_input,
            alert_keywords_input: String::new(),
            alert_image_input: String::new(),
            alert_label_input: "\u{0410}\u{043B}\u{0435}\u{0440}\u{0442}".to_owned(),
            alert_duration_input: "4000".to_owned(),
            selected_alert: None,
            synced_alert: None,
            update_check: UpdateCheck::Idle,
            links_filter: LinksFilter::All,
            clip_thumbnails: HashMap::new(),
            about_open: false,
            about_visible: 0.0,
            about_closing: false,
            about_pos: None,
            about_btc_copied_at: None,
            last_auto_save: Instant::now(),
            last_saved_signature: Some(sig),
            geometry_slider_changed: false,
        }
    }

    fn take_geometry_slider_changed(&mut self) -> bool {
        std::mem::take(&mut self.geometry_slider_changed)
    }

    fn trigger_update_check(&mut self, handle: &AppHandle) {
        self.update_check = UpdateCheck::Checking;
        handle.send_command(ControlCommand::CheckUpdates);
    }

    fn apply_update_status(&mut self, latest: String, url: String, newer: bool, error: Option<String>) {
        self.update_check = if let Some(message) = error {
            UpdateCheck::Error { message, url }
        } else if newer {
            UpdateCheck::Available {
                latest,
                current: env!("CARGO_PKG_VERSION").to_owned(),
                url,
            }
        } else {
            UpdateCheck::Latest {
                version: if latest.is_empty() { env!("CARGO_PKG_VERSION").to_owned() } else { latest },
                url,
            }
        };
    }

    fn maybe_auto_save(&mut self, handle: &AppHandle) {
        // Debounced autosave: no UI blocking (save runs on a tiny background thread).
        let sig = config_signature(&self.draft);
        let overlay_visible = handle.overlay_visible.load(Ordering::Relaxed);
        let click_through = handle.click_through.load(Ordering::Relaxed);
        let changed = self.last_saved_signature.as_deref() != Some(sig.as_str())
            || self.last_saved_overlay_visible != overlay_visible
            || self.last_saved_click_through != click_through;
        if !changed {
            return;
        }
        if self.last_auto_save.elapsed() < Duration::from_millis(900) {
            return;
        }
        self.last_auto_save = Instant::now();
        self.last_saved_signature = Some(sig);
        self.last_saved_overlay_visible = overlay_visible;
        self.last_saved_click_through = click_through;

        let mut overlay = self.draft.overlay.clone();
        let mut app = self.draft.app.clone();
        let mut filters = self.draft.filters.clone();
        let mut alerts = self.draft.alerts.clone();
        overlay.overlay_visible = overlay_visible;
        overlay.click_through = click_through;
        overlay.clamp();
        app.clamp();
        filters.clamp();
        alerts.clamp();

        std::thread::spawn(move || {
            crate::config::save(OVERLAY_CONFIG_FILE, &overlay);
            crate::config::save(APP_STATE_FILE, &app);
            crate::config::save(FILTERS_CONFIG_FILE, &filters);
            crate::config::save(ALERTS_CONFIG_FILE, &alerts);
        });
    }

    fn set_status(&mut self, text: impl Into<String>) {
        self.status = Some((text.into(), Instant::now()));
    }

    /// Opens the "About" modal and restarts its entrance animation.
    fn open_about(&mut self) {
        self.about_open = true;
        self.about_closing = false;
        self.about_visible = 0.0;
        self.about_pos = None;
    }

    /// Theme-styled movable "About" modal centered over the control window.
    ///
    /// Both directions are animated over ~140 ms: opening fades/scales the card
    /// in, and the custom red `x` close button (or Esc) plays the mirrored
    /// reverse animation before `about_open` is actually cleared.
    fn draw_about_window(&mut self, ctx: &Context) {
        const FADE_SECS: f32 = 0.14;

        // Advance the open/close animation (same duration both ways).
        let target = if self.about_open && !self.about_closing { 1.0 } else { 0.0 };
        let dt = ctx.input(|input| input.stable_dt).clamp(0.0, 0.05);
        let step = dt.max(0.001) / FADE_SECS;
        if self.about_visible < target {
            self.about_visible = (self.about_visible + step).min(1.0);
        } else if self.about_visible > target {
            self.about_visible = (self.about_visible - step).max(0.0);
        }
        if (self.about_visible - target).abs() > 0.0005 {
            ctx.request_repaint();
        }
        if self.about_visible <= 0.0 {
            // Reverse animation finished: now the modal is really hidden.
            self.about_open = false;
            self.about_closing = false;
            return;
        }

        let progress = self.about_visible.clamp(0.0, 1.0);
        // Smoothstep easing keeps both directions soft at the edges.
        let eased = progress * progress * (3.0 - 2.0 * progress);

        let theme = ThemePalette::from_theme(&theme::load_theme(&self.draft.app.theme_name));
        theme.apply_to_ctx(ctx);
        let mut close_clicked = false;
        let mut drag_delta = Vec2::ZERO;

        // Center over the control viewport on first appearance; afterwards the
        // custom header keeps the card draggable.
        let screen = ctx.screen_rect();
        let width = screen.width().min(440.0).max(340.0);
        let height = screen.height().min(360.0).max(220.0);
        let default_pos = Pos2::new(
            screen.center().x - width * 0.5,
            screen.center().y - height * 0.5,
        );
        let pos = self.about_pos.unwrap_or(default_pos);
        let header = format!("{} v{}", ABOUT_HEADER, env!("CARGO_PKG_VERSION"));

        // Uniform, subtle, perfectly centered all-around shadow (no offset).
        let shadow = egui::Shadow {
            offset: [0, 0],
            blur: 14,
            spread: 0,
            color: Color32::from_black_alpha((65.0 * eased) as u8),
        };

        let response = egui::Window::new(ABOUT_TITLE)
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            // Dragging is handled by the custom header below so the position
            // can be animated/scaled deterministically.
            .movable(false)
            .constrain(true)
            .current_pos(pos)
            .default_size(egui::vec2(width, height))
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(theme.card_bg.gamma_multiply(eased))
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        theme.card_border.gamma_multiply(eased),
                    ))
                    .shadow(shadow)
                    .corner_radius(10.0)
                    .inner_margin(egui::Margin::symmetric(18, 14)),
            )
            .show(ctx, |ui| {
                // Fade the whole content in/out together with the frame.
                ui.multiply_opacity(eased);
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.set_min_width((width - 40.0).max(320.0));

                // Custom header: title on the left (drag handle), red close
                // button on the right. The default egui close button cannot
                // animate its hover fill, so the modal draws its own.
                let header_size = egui::vec2(ui.available_width(), 22.0);
                let (header_rect, _) =
                    ui.allocate_exact_size(header_size, egui::Sense::hover());
                let drag_rect = egui::Rect::from_min_max(
                    header_rect.min,
                    Pos2::new(header_rect.right() - 30.0, header_rect.bottom()),
                );
                let drag = ui.interact(drag_rect, ui.id().with("about_drag"), egui::Sense::drag());
                if drag.dragged() {
                    drag_delta = drag.drag_delta();
                }
                if drag.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                }
                ui.painter().text(
                    header_rect.left_center(),
                    egui::Align2::LEFT_CENTER,
                    &header,
                    egui::FontId::proportional(18.0),
                    theme.text.gamma_multiply(eased),
                );

                let btn_size = egui::vec2(22.0, 22.0);
                let btn_rect = egui::Rect::from_center_size(
                    Pos2::new(header_rect.right() - btn_size.x * 0.5, header_rect.center().y),
                    btn_size,
                );
                let close_id = ui.id().with("about_close");
                let hovered_prev: bool = ui
                    .ctx()
                    .data(|data| data.get_temp(close_id.with("h")).unwrap_or(false));
                let close_t = animated_t(ui, close_id.with("t"), if hovered_prev { 1.0 } else { 0.0 }, 0.12);
                let close_resp = ui.interact(btn_rect, close_id, egui::Sense::click());
                let red = Color32::from_rgb(225, 29, 72);
                if close_t > 0.001 {
                    ui.painter().rect_filled(
                        btn_rect,
                        6.0,
                        lerp_color(Color32::TRANSPARENT, red, close_t).gamma_multiply(eased),
                    );
                }
                ui.painter().text(
                    btn_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "\u{00D7}",
                    egui::FontId::proportional(17.0),
                    lerp_color(theme.muted, Color32::WHITE, close_t).gamma_multiply(eased),
                );
                ui.ctx()
                    .data_mut(|data| data.insert_temp(close_id.with("h"), close_resp.hovered()));
                if close_resp.clicked() {
                    close_clicked = true;
                }

                ui.label(RichText::new(ABOUT_DESC).size(12.5).color(theme.muted));
                ui.add_space(2.0);
                ui.label(RichText::new(ABOUT_AUTHOR).size(12.5).color(theme.text));
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(2.0);

                // Wrapped row: ONLY the five profile links (no BTC button here).
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                    for (label, url) in ABOUT_LINKS {
                        let btn = flat_button(
                            ui,
                            label,
                            RichText::new(*label).size(12.0).color(theme.link),
                            theme,
                        );
                        if btn.clicked() {
                            links::open_url_in_browser(url);
                        }
                    }
                });
                ui.add_space(6.0);

                // Dedicated crypto row: selectable monospace address + copy button.
                ui.label(
                    RichText::new("\u{0421}\u{043F}\u{0430}\u{0441}\u{0438}\u{0431}\u{043E} \u{0437}\u{0430} \u{043F}\u{043E}\u{0434}\u{0434}\u{0435}\u{0440}\u{0436}\u{043A}\u{0443}:")
                        .size(11.0)
                        .strong()
                        .color(theme.muted),
                );
                ui.horizontal(|ui| {
                    egui::Frame::default()
                        .fill(theme.button_inactive)
                        .corner_radius(6.0)
                        .inner_margin(egui::Margin::symmetric(10, 5))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(ABOUT_BTC)
                                        .size(11.0)
                                        .monospace()
                                        .color(theme.text),
                                )
                                .selectable(true),
                            );
                        });
                    let copied_recently = self
                        .about_btc_copied_at
                        .is_some_and(|t| t.elapsed() < Duration::from_secs(2));
                    let btc_label = if copied_recently { ABOUT_COPIED } else { ABOUT_COPY_BTC };
                    let btc_btn = flat_button(
                        ui,
                        "about_btc_copy",
                        RichText::new(btc_label).size(12.0).color(theme.link),
                        theme,
                    );
                    if btc_btn.clicked() {
                        ctx.copy_text(ABOUT_BTC.to_owned());
                        self.about_btc_copied_at = Some(Instant::now());
                    }
                });
            });

        if let Some(response) = &response {
            // Scale the whole card (shadow included) around its own center for
            // a soft pop-in / shrink-out that mirrors the opening animation.
            let layer_id = response.response.layer_id;
            let center = response.response.rect.center();
            if eased < 0.999 {
                let scale = 0.94 + 0.06 * eased;
                let transform =
                    egui::emath::TSTransform::new(center.to_vec2() * (1.0 - scale), scale);
                ctx.set_transform_layer(layer_id, transform);
            } else {
                // Fully open: restore identity so no stale scale lingers.
                ctx.set_transform_layer(layer_id, egui::emath::TSTransform::IDENTITY);
            }
        }

        if drag_delta != Vec2::ZERO {
            let base = self.about_pos.unwrap_or(pos);
            self.about_pos = Some(base + drag_delta);
            ctx.request_repaint();
        }
        if close_clicked || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            // Start the reverse animation; `about_open` is cleared only once it
            // has fully played out.
            self.about_closing = true;
            ctx.request_repaint();
        }
    }

    fn update(&mut self, ctx: &Context, handle: &AppHandle, language: Lang) {
        ThemePalette::from_theme(&theme::load_theme(&self.draft.app.theme_name)).apply_to_ctx(ctx);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::default()
                    .fill(ThemePalette::from_theme(&theme::load_theme(&self.draft.app.theme_name)).window_bg)
                    .inner_margin(egui::Margin::symmetric(12, 12)),
            )
            .show(ctx, |ui| {
                ui.set_max_width(ui.available_width());
                self.render(ui, handle, language)
            });
    }

    fn render(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang) {
        self.geometry_slider_changed = false;
        self.draft.filters.highlight_keywords = split_keywords(&self.highlight_input);
        self.draft.filters.clamp();
        self.draft.alerts.clamp();
        self.draft.overlay.clamp();
        self.draft.app.clamp();
        // Tray toggles are the source of truth for these runtime flags.
        self.draft.overlay.overlay_visible = handle.overlay_visible.load(Ordering::Relaxed);
        self.draft.overlay.click_through = handle.click_through.load(Ordering::Relaxed);
        {
            let mut state = handle.state();
            state.overlay = self.draft.overlay.clone();
            state.app = self.draft.app.clone();
            state.filters = self.draft.filters.clone();
            state.alerts = self.draft.alerts.clone();
        }
        self.sync_alert_fields();
        self.maybe_auto_save(handle);

        let theme = ThemePalette::from_theme(&theme::load_theme(&self.draft.app.theme_name));
        theme.apply_to_ctx(ui.ctx());

        // Clean typographic header: title + version/developer on the left,
        // quick theme toggle and live #channel status pill on the right.
        let (status_text, status_bg, status_fg) = {
            let state = handle.state();
            if state.connection.connected {
                let channel = state.connection.channel.as_deref().unwrap_or("");
                (
                    if channel.is_empty() {
                        tr(language, "status_connected").to_owned()
                    } else {
                        format!("#{} \u{2022} {}", channel, tr(language, "status_connected"))
                    },
                    theme.ok_bg,
                    theme.ok_fg,
                )
            } else if state.connection.connecting {
                (tr(language, "status_connecting").to_owned(), theme.warn_bg, theme.warn_fg)
            } else {
                (tr(language, "status_disconnected").to_owned(), theme.neutral_bg, theme.neutral_fg)
            }
        };
        scroll_gutter(ui, |ui| {
            let header_width = ui.available_width();
            egui::Frame::default()
                .fill(theme.window_bg)
                .stroke(egui::Stroke::new(1.0_f32, theme.card_border))
                .corner_radius(10.0)
                .inner_margin(egui::Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_min_width((header_width - 26.0).max(0.0));
                    ui.set_max_width((header_width - 26.0).max(0.0));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            egui::Frame::default()
                                .fill(status_bg)
                                .corner_radius(6.0)
                                .inner_margin(egui::Margin::symmetric(10, 4))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(status_text)
                                            .size(12.0)
                                            .strong()
                                            .color(status_fg),
                                    );
                                });
                            ui.add_space(6.0);
                            let about_btn = egui::Button::new(RichText::new(tr(language, "about_open")).size(11.5).color(theme.link))
                                .fill(Color32::TRANSPARENT)
                                .stroke(egui::Stroke::NONE)
                                .corner_radius(4.0);
                            if ui.add(about_btn).clicked() {
                                self.open_about();
                            }
                            ui.add_space(2.0);
                            let theme_hint = if self.draft.app.dark_theme {
                                tr(language, "theme_dark")
                            } else {
                                tr(language, "theme_light")
                            };
                            let icon = if self.draft.app.dark_theme { "\u{263D}" } else { "\u{2600}" };
                            if ui
                                .button(RichText::new(format!("{} {}", icon, theme_hint)).size(11.5))
                                .clicked()
                            {
                                let next_dark = !self.draft.app.dark_theme;
                                self.draft.app.dark_theme = next_dark;
                                self.draft.app.theme_name = theme::theme_name_for(next_dark).to_owned();
                                theme::apply_theme(handle, next_dark);
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.set_max_width(ui.available_width());
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(tr(language, "app_title"))
                                                .size(17.0)
                                                .strong()
                                                .color(theme.text),
                                        )
                                        .truncate(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "v{} \u{2022} {}",
                                                env!("CARGO_PKG_VERSION"),
                                                tr(language, "developer")
                                            ))
                                            .size(11.0)
                                            .color(theme.muted),
                                        )
                                        .truncate(),
                                    );
                                });
                            });
                        });
                    });
                });
            ui.add_space(10.0);

            let tabs = [
                (Tab::Connection, tr(language, "tab_connection")),
                (Tab::Links, tr(language, "tab_links")),
                (Tab::Logs, tr(language, "tab_logs")),
                (Tab::Settings, tr(language, "tab_settings")),
                (Tab::Filters, tr(language, "tab_filters")),
                (Tab::Statistics, tr(language, "tab_stats")),
                (Tab::Alerts, tr(language, "tab_alerts")),
            ];
            let tabs_width = ui.available_width();
            egui::Frame::default()
                .fill(theme.tab_bg)
                .stroke(egui::Stroke::new(1.0_f32, theme.card_border))
                .corner_radius(8.0)
                .inner_margin(egui::Margin::symmetric(4, 3))
                .show(ui, |ui| {
                    ui.set_min_width((tabs_width - 10.0).max(0.0));
                    ui.set_max_width((tabs_width - 10.0).max(0.0));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
                        for (tab, label) in tabs {
                            let active = self.tab == tab;
                            let button = egui::Button::new(
                                RichText::new(label)
                                    .size(12.0)
                                    .color(if active { theme.accent_text } else { theme.muted })
                                    .strong(),
                            )
                            .fill(if active { theme.accent } else { Color32::TRANSPARENT })
                            .stroke(if active {
                                egui::Stroke::new(1.0_f32, theme.card_border)
                            } else {
                                egui::Stroke::NONE
                            })
                            .corner_radius(6.0)
                            .min_size(egui::vec2(0.0, 28.0));
                            if ui.add(button).clicked() {
                                self.tab = tab;
                            }
                        }
                    });
                });
        });
        ui.add_space(10.0);

        // Reserve room for the transient status line *before* the scroll area
        // so its fixed height never squeezes the text off the bottom edge.
        let status_line = self.status.as_ref().and_then(|(text, when)| {
            (when.elapsed() < Duration::from_secs(5)).then(|| text.clone())
        });
        let status_height = if status_line.is_some() { 30.0 } else { 0.0 };
        let scroll_height = (ui.available_height() - status_height).max(0.0);
        let content_width = ui.available_width();
        ui.allocate_ui_with_layout(
            egui::vec2(content_width, scroll_height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_width(content_width);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        scroll_gutter(ui, |ui| {
                            elevated_card(ui, theme, |ui| match self.tab {
                                Tab::Connection => self.connection_tab(ui, handle, language, theme),
                                Tab::Links => self.links_tab(ui, handle, language, theme),
                                Tab::Logs => self.logs_tab(ui, handle, language, theme),
                                Tab::Settings => self.settings_tab(ui, handle, language, theme),
                                Tab::Statistics => self.stats_tab(ui, handle, language, theme),
                                Tab::Alerts => self.alerts_tab(ui, handle, language, theme),
                                Tab::Filters => self.filters_tab(ui, handle, language, theme),
                            });
                        });
                        ui.add_space(6.0);
                    });
            },
        );
        if let Some(text) = status_line {
            // Bottom padding keeps the text fully inside the panel edge.
            ui.add_space(4.0);
            ui.scope(|ui| {
                ui.set_width(content_width);
                ui.label(RichText::new(text).color(theme.ok_fg));
            });
            ui.add_space(10.0);
        }
    }

    fn do_connect(&mut self, handle: &AppHandle, language: Lang) {
        match crate::sanitize::validate_channel(&self.channel) {
            Ok(channel) => {
                self.channel = channel.clone();
                self.draft.app.last_channel = channel.clone();
                write_log(
                    &handle.logs,
                    Level::Info,
                    format!("connect requested: #{}", channel),
                );
                handle.send_command(ControlCommand::Connect(channel.clone()));
                self.set_status(fmt(language, "connect_ok", &[&channel]));
            }
            Err(error) => self.set_status(tr(language, error)),
        }
    }

    fn connection_tab(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang, theme: ThemePalette) {
        ui.heading(tr(language, "conn_title"));
        ui.label(tr(language, "conn_hint"));
        ui.add_space(8.0);
        // Automatic startup update check result (no manual button any more).
        self.update_check_ui(ui, handle, language, theme);
        ui.add_space(8.0);

        let (status_text, status_color) = {
            let state = handle.state();
            if state.connection.connected {
                (tr(language, "status_connected").to_owned(), theme.ok_fg)
            } else if state.connection.connecting {
                (tr(language, "status_connecting").to_owned(), theme.warn_fg)
            } else {
                (tr(language, "status_disconnected").to_owned(), theme.muted)
            }
        };
        ui.horizontal(|ui| {
            ui.label(tr(language, "status"));
            ui.label(RichText::new(status_text).color(status_color).strong());
        });
        ui.add_space(8.0);

        let mut connect_on_enter = false;
        let mut paste_clicked = false;
        let mut clear_clicked = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
            ui.spacing_mut().button_padding = egui::vec2(5.0, 4.0);
            ui.set_max_width(ui.available_width());
            ui.label(tr(language, "channel_label"));
            let avail = ui.available_width();
            let btn_w = 64.0_f32.min(avail * 0.24);
            let edit_w = (avail - 2.0 * btn_w - 12.0).max(120.0);
            let channel_edit = ui.add_sized(
                egui::vec2(edit_w, 22.0),
                egui::TextEdit::singleline(&mut self.channel),
            );
            if channel_edit.changed() {
                self.channel = sanitize_channel_input(&self.channel);
            }
            connect_on_enter =
                channel_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let paste = flat_button_sized(
                ui,
                "channel_paste",
                RichText::new(tr(language, "paste")).size(11.5).color(theme.link),
                theme,
                egui::vec2(btn_w, 22.0),
            );
            if paste.clicked() {
                paste_clicked = true;
            }
            let clear = flat_button_sized(
                ui,
                "channel_clear",
                RichText::new(tr(language, "clear")).size(11.5).color(theme.muted),
                theme,
                egui::vec2(btn_w, 22.0),
            );
            if clear.clicked() {
                clear_clicked = true;
            }
        });
        if paste_clicked {
            // Trim, strip twitch.tv URLs, and keep only a valid channel name.
            self.channel = sanitize_channel_input(&read_clipboard_text());
        }
        if clear_clicked {
            self.channel.clear();
        }

        // Symmetrical 2-column grid for the two paired actions, plus full-width
        // rows below (Clear overlay / Exit), so nothing looks ragged and there
        // is no empty gap left where "Clear log" used to live (it moved to Logs).
        let gap = 8.0;
        let row_height = 26.0;

        ui.add_space(gap);
        let (do_connect, do_disconnect, clear_overlay) = {
            let mut do_connect = connect_on_enter;
            let mut do_disconnect = false;
            let mut clear_overlay = false;
            // Row 1: Connect | Disconnect (equal halves, flush with card edges).
            ui.columns(2, |columns| {
                let w0 = columns[0].available_width();
                let w1 = columns[1].available_width();
                if columns[0]
                    .add_sized(
                        egui::vec2(w0, row_height),
                        egui::Button::new(tr(language, "connect")),
                    )
                    .clicked()
                {
                    do_connect = true;
                }
                if columns[1]
                    .add_sized(
                        egui::vec2(w1, row_height),
                        egui::Button::new(tr(language, "disconnect")),
                    )
                    .clicked()
                {
                    do_disconnect = true;
                }
            });
            // Row 2: full-width Clear overlay.
            ui.add_space(6.0);
            if ui
                .add_sized(
                    egui::vec2(ui.available_width(), row_height),
                    egui::Button::new(tr(language, "clear_overlay")),
                )
                .clicked()
            {
                clear_overlay = true;
            }
            (do_connect, do_disconnect, clear_overlay)
        };

        if do_connect {
            self.do_connect(handle, language);
        }
        if do_disconnect {
            handle.send_command(ControlCommand::Disconnect);
            self.set_status(tr(language, "log_disconnect_request"));
        }
        if clear_overlay {
            handle.send_event(UiEvent::Clear);
        }

        // Bottom row (Row 3), cleanly separated from the action rows: one
        // full-width button flush with the same left/right edges as the rows above.
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(12.0);
        let exit_btn = egui::Button::new(
            RichText::new(tr(language, "exit"))
                .size(12.5)
                .color(theme.muted),
        )
        .corner_radius(6.0);
        if ui
            .add_sized(egui::vec2(ui.available_width(), row_height), exit_btn)
            .clicked()
        {
            write_log(&handle.logs, Level::Info, "quit requested from control panel");
            handle.request_shutdown();
        }

        // Compact note moved from Settings: anonymous IRC only receives text
        // Channel Points rewards; click-only rewards never reach IRC.
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(
                RichText::new("\u{2139}")
                    .size(12.5)
                    .color(theme.link),
            );
            ui.label(
                RichText::new(tr(language, "rewards_hint"))
                    .size(11.5)
                    .italics()
                    .color(theme.muted),
            );
        });
    }

    fn links_tab(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang, theme: ThemePalette) {
        ui.heading(tr(language, "links_title"));
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.links_filter, LinksFilter::All, tr(language, "links_all"));
            ui.selectable_value(
                &mut self.links_filter,
                LinksFilter::ClipsOnly,
                tr(language, "links_clips_only"),
            );
            if ui.button(tr(language, "links_clear")).clicked() {
                links::clear_links(handle);
            }
            if ui.button(tr(language, "links_folder")).clicked() {
                links::open_clips_folder();
            }
        });
        ui.add_space(6.0);

        let snapshot: Vec<SavedLink> = {
            let state = handle.state();
            state
                .links
                .iter()
                .rev()
                .filter(|link| match self.links_filter {
                    LinksFilter::All => true,
                    LinksFilter::ClipsOnly => link.is_clip,
                })
                .cloned()
                .collect()
        };
        if snapshot.is_empty() {
            ui.label(RichText::new(tr(language, "links_empty")).color(theme.muted));
            return;
        }
        scrolled_region(ui, "links_list", 480.0, false, |ui| {
            for link in &snapshot {
                let badge_color = crate::overlay::hex_color(&link.user_color, theme.link);
                let badge_color = if theme.dark {
                    crate::overlay::readable_name_color(badge_color)
                } else {
                    crate::overlay::darken_for_light(badge_color)
                };
                // Every link card keeps identical left/right padding,
                // including the 1 px stroke, so the text never touches the
                // right border of a card when it wraps.
                let item_pad_x = 10.0_f32;
                let item_side = item_pad_x + 1.0;
                let item_width = (ui.available_width() - item_side * 2.0).max(0.0);
                egui::Frame::default()
                    .fill(theme.card_bg)
                    .stroke(egui::Stroke::new(1.0_f32, theme.card_border))
                    .corner_radius(6.0)
                    .inner_margin(egui::Margin::symmetric(item_pad_x as i8, 8))
                    .show(ui, |ui| {
                        ui.set_min_width(item_width);
                        ui.set_max_width(item_width);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            if !link.timestamp.is_empty() {
                                ui.label(
                                    RichText::new(format!("[{}]", link.timestamp))
                                        .small()
                                        .color(theme.muted),
                                );
                            }
                            egui::Frame::default()
                                .fill(badge_color)
                                .corner_radius(4.0)
                                .inner_margin(egui::Margin::symmetric(6, 1))
                                .show(ui, |ui| {
                                    let luminance = 0.299 * badge_color.r() as f32
                                        + 0.587 * badge_color.g() as f32
                                        + 0.114 * badge_color.b() as f32;
                                    let fg = if luminance < 140.0 {
                                        Color32::WHITE
                                    } else {
                                        Color32::from_rgb(26, 26, 26)
                                    };
                                    ui.label(RichText::new(&link.username).size(12.0).color(fg));
                                });
                            if link.is_clip {
                                ui.label(
                                    RichText::new("CLIP")
                                        .size(10.0)
                                        .strong()
                                        .color(theme.accent),
                                );
                            }
                        });
                        ui.add_space(3.0);
                        if let Some(slug) = link.clip_slug.as_deref() {
                            if !self.clip_thumbnails.contains_key(slug) {
                                if let Some(texture) = load_cached_clip_thumbnail(ui.ctx(), slug) {
                                    self.clip_thumbnails.insert(slug.to_owned(), texture);
                                }
                            }
                        }
                        ui.horizontal_top(|ui| {
                            if let Some(slug) = link.clip_slug.as_deref() {
                                if let Some(texture) = self.clip_thumbnails.get(slug) {
                                    ui.add(
                                        Image::new(SizedTexture::from_handle(texture))
                                            .fit_to_exact_size(egui::vec2(128.0, 72.0)),
                                    );
                                }
                            }
                            ui.vertical(|ui| {
                                let headline = link.title.as_deref().unwrap_or(&link.url);
                                ui.label(
                                    RichText::new(headline).size(12.5).color(theme.text),
                                );
                                if link.title.is_some() {
                                    ui.label(RichText::new(&link.url).small().color(theme.muted));
                                }
                            });
                        });
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(tr(language, "links_open")).clicked() {
                                links::open_url_in_browser(&link.url);
                            }
                            if link.is_clip {
                                match &link.download_state {
                                    DownloadState::Idle => {
                                        let slug = link.clip_slug.as_deref().unwrap_or("");
                                        if ui.button(tr(language, "links_download")).clicked() {
                                            links::start_download(
                                                handle,
                                                link.id,
                                                slug,
                                                link.title.as_deref().unwrap_or(slug),
                                            );
                                        }
                                    }
                                    DownloadState::Downloading => {
                                        ui.label(
                                            RichText::new(tr(language, "links_downloading"))
                                                .color(theme.muted),
                                        );
                                    }
                                    DownloadState::Done(path) => {
                                        ui.label(
                                            RichText::new(tr(language, "links_done"))
                                                .color(theme.ok_fg),
                                        );
                                        if ui.button(tr(language, "links_folder_btn")).clicked() {
                                            if let Some(parent) = path.parent() {
                                                links::open_folder(parent);
                                            } else {
                                                links::open_clips_folder();
                                            }
                                        }
                                    }
                                    DownloadState::Error(error) => {
                                        ui.label(
                                            RichText::new(format!(
                                                "{}: {}",
                                                tr(language, "links_error"),
                                                error
                                            ))
                                            .small()
                                            .color(Color32::from_rgb(220, 38, 38)),
                                        );
                                    }
                                }
                            }
                        });
                    });
                ui.add_space(6.0);
            }
        });
    }

    fn logs_tab(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang, theme: ThemePalette) {
        ui.heading(tr(language, "tab_logs"));
        ui.separator();
        // Header actions: clear the buffer or copy every log line to clipboard.
        let mut do_clear = false;
        let mut do_copy = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let clear_resp = flat_button(
                ui,
                "clear_log",
                RichText::new(tr(language, "clear_log")).size(11.5),
                theme,
            );
            if clear_resp.clicked() {
                do_clear = true;
            }
            let copy_resp = flat_button(
                ui,
                "copy_log",
                RichText::new(tr(language, "log_copy")).size(11.5),
                theme,
            );
            if copy_resp.clicked() {
                do_copy = true;
            }
        });
        if do_clear {
            if let Ok(mut logs) = handle.logs.lock() {
                logs.clear();
            }
        }
        ui.add_space(6.0);

        let logs: Vec<_> = match handle.logs.lock() {
            Ok(logs) => logs.iter().rev().take(300).cloned().collect(),
            Err(poisoned) => poisoned.into_inner().iter().rev().take(300).cloned().collect(),
        };
        if do_copy {
            // Copy every buffered line (chronological order) as plain text.
            let mut out = String::new();
            for line in logs.iter().rev() {
                out.push_str(&line.time);
                out.push(' ');
                out.push_str(&line.text);
                out.push('\n');
            }
            ui.ctx().copy_text(out);
            self.set_status(tr(language, "saved_status"));
        }
        // Constrain the list to the card's inner width so long lines wrap
        // inside the padded card instead of stretching it past the right edge.
        // The scroll viewport is inset symmetrically (see `scroll_gutter`), so
        // wrapped log lines keep the same left/right gap to the card border.
        scrolled_region(ui, "logs_list", f32::INFINITY, true, |ui| {
            for line in logs.iter().rev() {
                let color = match line.level {
                    crate::log::Level::Warn => Color32::from_rgb(202, 138, 4),
                    crate::log::Level::Error => Color32::from_rgb(220, 38, 38),
                    crate::log::Level::Chat => theme.muted,
                    crate::log::Level::Info => theme.text,
                };
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(RichText::new(&line.time).color(theme.muted));
                    ui.add(egui::Label::new(RichText::new(&line.text).color(color)).wrap());
                });
            }
        });
    }

    fn update_check_ui(&mut self, ui: &mut Ui, _handle: &AppHandle, language: Lang, theme: ThemePalette) {
        // The update check runs automatically once at startup, so this widget
        // only reports its result (no redundant manual button).
        ui.horizontal_wrapped(|ui| {
            match &self.update_check {
                UpdateCheck::Idle => {}
                UpdateCheck::Checking => {
                    ui.label(RichText::new(tr(language, "update_checking")).color(theme.warn_fg));
                }
                UpdateCheck::Latest { version, url } => {
                    ui.label(RichText::new(fmt(language, "update_latest", &[version])).color(theme.ok_fg));
                    ui.hyperlink_to(tr(language, "update_open"), url);
                }
                UpdateCheck::Available { latest, current, url } => {
                    ui.label(RichText::new(fmt(language, "update_available", &[latest, current])).color(theme.link).strong());
                    ui.hyperlink_to(tr(language, "update_open"), url);
                }
                UpdateCheck::Error { message, url } => {
                    let short = if message.chars().count() > 90 { format!("{}...", message.chars().take(90).collect::<String>()) } else { message.clone() };
                    ui.label(RichText::new(fmt(language, "update_error", &[&short])).color(Color32::from_rgb(220, 38, 38)));
                    ui.hyperlink_to(tr(language, "update_open"), url);
                }
            }
        });
    }

    fn apply_theme_choice(&mut self, handle: &AppHandle, name: &str) {
        let dark = theme::load_theme(name).dark;
        self.draft.app.dark_theme = dark;
        self.draft.app.theme_name = name.to_owned();
        if name.eq_ignore_ascii_case("dark") || name.eq_ignore_ascii_case("light") {
            theme::apply_theme(handle, dark);
        } else {
            #[cfg(windows)]
            crate::tray::apply_windows_theme(dark);
            theme::force_refresh_viewports(handle);
        }
    }

    fn settings_tab(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang, theme: ThemePalette) {
        ui.set_max_width(ui.available_width());
        ui.heading(tr(language, "settings_title"));
        ui.label(RichText::new(tr(language, "settings_hint")).size(11.5).color(theme.muted));
        ui.add_space(2.0);
        self.update_check_ui(ui, handle, language, theme);

        // ---- Appearance -------------------------------------------------
        settings_section_header(ui, tr(language, "appearance"), theme);

        // Single theme ComboBox: Dark / Light / any custom ./themes/*.json file.
        let picked_theme = settings_row(ui, tr(language, "settings_theme"), theme, |ui| {
            let current = self.draft.app.theme_name.clone();
            let mut names = theme::list_theme_names();
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&current)) {
                names.push(current.clone());
                names.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
            }
            let label_for = |name: &str| -> String {
                if name.eq_ignore_ascii_case("dark") {
                    tr(language, "theme_dark").to_owned()
                } else if name.eq_ignore_ascii_case("light") {
                    tr(language, "theme_light").to_owned()
                } else {
                    name.to_owned()
                }
            };
            let mut picked: Option<String> = None;
            egui::ComboBox::from_id_salt("settings_theme_combo")
                .width(ui.available_width())
                .selected_text(label_for(&current))
                .show_ui(ui, |ui| {
                    for name in &names {
                        if ui
                            .selectable_label(current.eq_ignore_ascii_case(name), label_for(name))
                            .clicked()
                        {
                            picked = Some(name.clone());
                        }
                    }
                });
            picked
        })
        .flatten();
        if let Some(name) = picked_theme {
            self.apply_theme_choice(handle, &name);
        }

        // Single message-animation ComboBox.
        let animation_key = match self.draft.app.animation_mode {
            AnimationMode::SlideFade => "anim_slide_fade",
            AnimationMode::PopScale => "anim_pop_scale",
            AnimationMode::FadeOnly => "anim_fade_only",
            AnimationMode::None => "anim_none",
        };
        let picked_anim = settings_row(
            ui,
            tr(language, "settings_animation"),
            theme,
            |ui| {
                let mut picked: Option<AnimationMode> = None;
                egui::ComboBox::from_id_salt("settings_anim_combo")
                    .width(ui.available_width())
                    .selected_text(tr(language, animation_key))
                    .show_ui(ui, |ui| {
                        for (mode, key) in [
                            (AnimationMode::SlideFade, "anim_slide_fade"),
                            (AnimationMode::PopScale, "anim_pop_scale"),
                            (AnimationMode::FadeOnly, "anim_fade_only"),
                            (AnimationMode::None, "anim_none"),
                        ] {
                            if ui
                                .selectable_label(self.draft.app.animation_mode == mode, tr(language, key))
                                .clicked()
                            {
                                picked = Some(mode);
                            }
                        }
                    });
                picked
            },
        )
        .flatten();
        if let Some(mode) = picked_anim {
            self.draft.app.animation_mode = mode;
        }

        // Frame rate segmented toggle.
        let _ = settings_row(ui, tr(language, "frame_rate"), theme, |ui| {
            let fps_30 = self.draft.overlay.fps_30;
            let (pick_30, pick_60) = choice_pair(
                ui,
                "settings_frame_rate_toggle",
                ("30 FPS", fps_30),
                ("60 FPS", !fps_30),
                theme,
            );
            if pick_30 {
                self.draft.overlay.fps_30 = true;
            }
            if pick_60 {
                self.draft.overlay.fps_30 = false;
            }
        });

        // Uniform sliders: label left, slider + numeric value right, within right edge.
        let _ = settings_row(ui, tr(language, "backdrop_opacity"), theme, |ui| {
            settings_slider(ui, egui::Slider::new(&mut self.draft.overlay.opacity, 0.0..=1.0));
        });
        let scale_changed = settings_row(ui, tr(language, "overlay_scale"), theme, |ui| {
            settings_slider(ui, egui::Slider::new(&mut self.draft.overlay.ui_scale, 0.75..=1.50))
                .changed()
        })
        .unwrap_or(false);
        if scale_changed {
            self.geometry_slider_changed = true;
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
        let _ = settings_row(ui, tr(language, "font_size"), theme, |ui| {
            settings_slider(ui, egui::Slider::new(&mut self.draft.overlay.font_size, 6..=72));
        });
        let _ = settings_row(ui, tr(language, "max_messages"), theme, |ui| {
            settings_slider(ui, egui::Slider::new(&mut self.draft.overlay.max_messages, 10..=500));
        });
        let _ = settings_row(ui, tr(language, "emote_size"), theme, |ui| {
            settings_slider(ui, egui::Slider::new(&mut self.draft.overlay.emote_size, 14..=48));
        });

        // ---- Window & Monitor -------------------------------------------
        settings_section_header(ui, tr(language, "window_monitor_section"), theme);

        let mut overlay_visible = handle.overlay_visible.load(Ordering::Relaxed);
        if settings_checkbox(ui, &mut overlay_visible, tr(language, "show_overlay"), theme) {
            handle.overlay_visible.store(overlay_visible, Ordering::Relaxed);
            self.draft.overlay.overlay_visible = overlay_visible;
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
        if settings_checkbox(
            ui,
            &mut self.draft.overlay.overlay_unlocked,
            tr(language, "overlay_unlock_control"),
            theme,
        ) {
            let unlocked = self.draft.overlay.overlay_unlocked;
            // Unlocking enables mouse interaction; locking restores click-through.
            let click_through = !unlocked;
            self.draft.overlay.click_through = click_through;
            handle.click_through.store(click_through, Ordering::Relaxed);
            crate::tray::set_overlay_unlocked(unlocked);
            if let Ok(mut state) = handle.state.lock() {
                state.overlay.overlay_unlocked = unlocked;
                state.overlay.click_through = click_through;
            }
            ui.ctx().request_repaint_of(ViewportId::ROOT);
            ui.ctx().request_repaint();
        }

        let _ = settings_row(ui, tr(language, "overlay_side"), theme, |ui| {
            let mut side = self.draft.overlay.overlay_side;
            let (pick_left, pick_right) = choice_pair(
                ui,
                "settings_overlay_side_toggle",
                (tr(language, "side_left"), side == OverlaySide::Left),
                (tr(language, "side_right"), side == OverlaySide::Right),
                theme,
            );
            if pick_left {
                side = OverlaySide::Left;
            }
            if pick_right {
                side = OverlaySide::Right;
            }
            self.draft.overlay.overlay_side = side;
        });

        let picked_monitor = settings_row(ui, tr(language, "monitor"), theme, |ui| {
            let total = ui.available_width();
            let gap = 6.0;
            let refresh_w = (total * 0.28)
                .clamp(58.0, 90.0)
                .min((total - gap - 60.0).max(48.0));
            let combo_w = (total - gap - refresh_w).max(60.0);
            // Cached physical-monitor scan, primary first ("Monitor 1").
            let monitors = crate::win32::monitors();
            let selected_index = self.draft.overlay.monitor_index;
            let monitor_label = |index: usize, resolution: &str| {
                format!("{} {} ({})", tr(language, "monitor"), index, resolution)
            };
            let selected_text = if selected_index == 0 {
                tr(language, "monitor_primary").to_owned()
            } else {
                monitors
                    .iter()
                    .find(|monitor| monitor.index == selected_index)
                    .map(|monitor| monitor_label(monitor.index, &monitor.resolution()))
                    .unwrap_or_else(|| tr(language, "monitor_primary").to_owned())
            };
            let mut picked: Option<usize> = None;
            ui.spacing_mut().item_spacing = egui::vec2(gap, 0.0);
            ui.spacing_mut().button_padding = egui::vec2(5.0, 4.0);
            egui::ComboBox::from_id_salt("overlay_monitor_combo")
                .width(combo_w)
                .selected_text(selected_text)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_value(
                            &mut self.draft.overlay.monitor_index,
                            0,
                            tr(language, "monitor_primary"),
                        )
                        .changed()
                    {
                        picked = Some(0);
                    }
                    for monitor in &monitors {
                        let label = monitor_label(monitor.index, &monitor.resolution());
                        let response = ui
                            .selectable_value(
                                &mut self.draft.overlay.monitor_index,
                                monitor.index,
                                label,
                            )
                            .on_hover_text(&monitor.device);
                        if response.changed() {
                            picked = Some(monitor.index);
                        }
                    }
                });
            // Compact re-scan for plug/unplug events; the button width is
            // proportional to the right column so it never clips.
            let refresh_text = if refresh_w >= 84.0 {
                format!("\u{21BB} {}", tr(language, "refresh"))
            } else {
                "\u{21BB}".to_owned()
            };
            if flat_button_sized(
                ui,
                "overlay_monitor_refresh",
                RichText::new(refresh_text).size(11.5).color(theme.link),
                theme,
                egui::vec2(refresh_w, 22.0),
            )
            .clicked()
            {
                let fresh = crate::win32::refresh_monitors();
                let mut index = self.draft.overlay.monitor_index;
                if index != 0 && !fresh.iter().any(|monitor| monitor.index == index) {
                    index = 0;
                }
                picked = Some(index);
            }
            picked
        })
        .flatten();
        if let Some(index) = picked_monitor {
            self.draft.overlay.monitor_index = index;
            if let Ok(mut state) = handle.state.lock() {
                state.overlay.monitor_index = index;
            }
            if handle.overlay_visible.load(Ordering::Relaxed) {
                apply_overlay_geometry_now(ui.ctx(), &self.draft.overlay);
            }
        }

        // ---- Chat & Emotes ----------------------------------------------
        settings_section_header(ui, tr(language, "chat_emotes_section"), theme);
        let _ = settings_checkbox(ui, &mut self.draft.overlay.bg_enabled, tr(language, "show_bg"), theme);
        let _ = settings_checkbox(
            ui,
            &mut self.draft.overlay.high_quality_emotes,
            tr(language, "high_quality_emotes"),
            theme,
        );
        let _ = settings_checkbox(
            ui,
            &mut self.draft.overlay.animate_emotes,
            tr(language, "animate_emotes"),
            theme,
        );
        let _ = settings_checkbox(
            ui,
            &mut self.draft.overlay.twitch_builtin_gifs,
            tr(language, "twitch_builtin_gifs"),
            theme,
        );
        let _ = settings_checkbox(
            ui,
            &mut self.draft.overlay.card_side_gradient,
            tr(language, "card_side_gradient"),
            theme,
        );
        let _ = settings_checkbox(
            ui,
            &mut self.draft.overlay.safe_emote_fallback,
            tr(language, "safe_emote_fallback"),
            theme,
        );
        // Other chat toggles, kept clean without subtitles.
        let _ = settings_checkbox(
            ui,
            &mut self.draft.overlay.show_timestamps,
            tr(language, "show_timestamps"),
            theme,
        );
        let _ = settings_checkbox(
            ui,
            &mut self.draft.overlay.viewer_media_enabled,
            tr(language, "viewer_media"),
            theme,
        );
        let _ = settings_checkbox(ui, &mut self.draft.app.show_events, tr(language, "show_events"), theme);
        let _ = settings_checkbox(ui, &mut self.draft.app.censor_enabled, tr(language, "censor"), theme);
        let _ = settings_checkbox(ui, &mut self.draft.app.auto_translate, tr(language, "auto_translate"), theme);

        // ---- Colors -----------------------------------------------------
        settings_section_header(ui, tr(language, "colors_section"), theme);
        settings_color_row(ui, tr(language, "text_color"), &mut self.draft.overlay.text_color, theme);
        settings_color_row(ui, tr(language, "bg_color"), &mut self.draft.overlay.bg_color, theme);
        settings_color_row(
            ui,
            tr(language, "translation_color"),
            &mut self.draft.overlay.translation_color,
            theme,
        );

        // ---- Language ---------------------------------------------------
        settings_section_header(ui, tr(language, "language_section"), theme);
        let lang_is_ru = self.draft.app.language != "en";
        let (pick_ru, pick_en) = choice_pair(
            ui,
            "settings_language_toggle",
            (tr(language, "lang_ru"), lang_is_ru),
            (tr(language, "lang_en"), !lang_is_ru),
            theme,
        );
        if pick_ru {
            self.draft.app.language = "ru".to_owned();
        }
        if pick_en {
            self.draft.app.language = "en".to_owned();
        }

        // ---- Bottom actions: equal left/right alignment ------------------
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(8.0);
        ui.columns(2, |cols| {
            let w0 = cols[0].available_width();
            let w1 = cols[1].available_width();
            let mut do_save = false;
            let mut do_reset = false;
            if cols[0]
                .add_sized(egui::vec2(w0, 30.0), egui::Button::new(tr(language, "save")))
                .clicked()
            {
                do_save = true;
            }
            if cols[1]
                .add_sized(egui::vec2(w1, 30.0), egui::Button::new(tr(language, "reset")))
                .clicked()
            {
                do_reset = true;
            }
            if do_save {
                self.draft.overlay.clamp();
                self.draft.app.clamp();
                crate::config::save(OVERLAY_CONFIG_FILE, &self.draft.overlay);
                crate::config::save(APP_STATE_FILE, &self.draft.app);
                self.last_saved_signature = Some(config_signature(&self.draft));
                self.last_saved_overlay_visible = handle.overlay_visible.load(Ordering::Relaxed);
                self.last_saved_click_through = handle.click_through.load(Ordering::Relaxed);
                write_log(&handle.logs, Level::Info, "settings saved");
                self.set_status(tr(language, "saved_status"));
            }
            if do_reset {
                self.draft.overlay = OverlayConfig::default();
                write_log(&handle.logs, Level::Info, "overlay settings reset");
                self.set_status(tr(language, "log_settings_reset"));
            }
        });
    }

    fn stats_tab(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang, theme: ThemePalette) {
        ui.heading(tr(language, "stats_title"));
        ui.separator();
        let snapshot = match handle.state.lock() {
            Ok(state) => state.stats.snapshot(&state.app.last_channel),
            Err(poisoned) => {
                let state = poisoned.into_inner();
                state.stats.snapshot(&state.app.last_channel)
            }
        };
        stat_row(ui, tr(language, "stat_channel"), &snapshot.channel, theme);
        stat_row(
            ui,
            tr(language, "stat_duration"),
            &stats::format_duration(snapshot.duration_seconds),
            theme,
        );
        stat_row(
            ui,
            tr(language, "stat_messages"),
            &snapshot.total_messages.to_string(),
            theme,
        );
        stat_row(
            ui,
            tr(language, "stat_filtered"),
            &snapshot.filtered_messages.to_string(),
            theme,
        );
        stat_row(
            ui,
            tr(language, "stat_users"),
            &snapshot.unique_users_count.to_string(),
            theme,
        );
        stat_row(
            ui,
            tr(language, "stat_events"),
            &snapshot.events_count.to_string(),
            theme,
        );
        stat_row(
            ui,
            tr(language, "stat_reconnects"),
            &snapshot.reconnects.to_string(),
            theme,
        );
        stat_row(
            ui,
            tr(language, "stat_errors"),
            &snapshot.errors.to_string(),
            theme,
        );
        let pings = match handle.state.lock() {
            Ok(state) => state.stats.pings,
            Err(poisoned) => poisoned.into_inner().stats.pings,
        };
        stat_row(ui, tr(language, "stat_pings"), &pings.to_string(), theme);
        if ui.button(tr(language, "save")).clicked() {
            stats::save_snapshot(&snapshot);
            self.set_status(tr(language, "stats_saved"));
        }
    }

    fn alerts_tab(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang, theme: ThemePalette) {
        ui.heading(tr(language, "alerts_title"));
        ui.label(tr(language, "alerts_hint"));
        ui.separator();
        ui.checkbox(&mut self.draft.alerts.enabled, tr(language, "alerts_enable"));
        let _ = settings_row(ui, tr(language, "cooldown"), theme, |ui| {
            settings_slider(ui, egui::Slider::new(&mut self.draft.alerts.cooldown, 0..=300));
        });
        ui.add_space(6.0);

        let row_width = ui.available_width();
        let column_gap = 10.0;
        let list_width = (row_width * 0.38).clamp(110.0, 180.0);
        let editor_width = (row_width - list_width - column_gap).max(120.0);
        ui.allocate_ui_with_layout(
            egui::vec2(row_width, 190.0),
            egui::Layout::left_to_right(egui::Align::Min),

            |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(column_gap, 0.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(list_width, 190.0),
                    egui::Layout::top_down(egui::Align::Min),

                    |ui| {
                        ui.set_width(list_width);
                        ui.set_max_width(list_width);
                        scrolled_region(ui, "alerts_list", 190.0, false, |ui| {
                            for (index, alert) in self.draft.alerts.alerts.iter().enumerate() {
                                let label = if alert.label.is_empty() {
                                    format!("{} #{}", tr(language, "alert"), index + 1)
                                } else {
                                    format!("{} {}", alert.label, alert.keywords.join(", "))
                                };
                                if ui
                                    .selectable_value(&mut self.selected_alert, Some(index), label)
                                    .clicked()
                                {
                                    self.synced_alert = None;
                                }
                            }
                        });
                    },
                );
                ui.allocate_ui_with_layout(
                    egui::vec2(editor_width, 190.0),
                    egui::Layout::top_down(egui::Align::Min),

                    |ui| {
                        ui.set_width(editor_width);
                        ui.set_max_width(editor_width);
                        ui.spacing_mut().text_edit_width = editor_width;
                        ui.label(tr(language, "keywords"));
                        let kw = ui.add_sized(
                            egui::vec2(editor_width, 22.0),
                            egui::TextEdit::singleline(&mut self.alert_keywords_input),
                        );
                        if kw.changed() {
                            self.alert_keywords_input = sanitize_ui_text(&self.alert_keywords_input, 300);
                        }
                        ui.label(tr(language, "image_file"));
                        let img = ui.add_sized(
                            egui::vec2(editor_width, 22.0),
                            egui::TextEdit::singleline(&mut self.alert_image_input),
                        );
                        if img.changed() {
                            self.alert_image_input = sanitize_ui_text(&self.alert_image_input, 512);
                        }
                        if ui.button(tr(language, "browse")).clicked() {
                            if let Some(path) = crate::file_picker::pick_alert_image() {
                                self.alert_image_input = path.clone();
                                if let Some(index) = self.selected_alert {
                                    if let Some(alert) = self.draft.alerts.alerts.get_mut(index) {
                                        alert.image_url = path.clone();
                                        crate::config::save(ALERTS_CONFIG_FILE, &self.draft.alerts);
                                        self.last_saved_signature = Some(config_signature(&self.draft));
                                        handle.send_command(ControlCommand::FetchAlert {
                                            index,
                                            url: path,
                                        });
                                    }
                                }
                                self.set_status(tr(language, "browse_hint"));
                            }
                        }
                        ui.label(tr(language, "label"));
                        let lbl = ui.add_sized(
                            egui::vec2(editor_width, 22.0),
                            egui::TextEdit::singleline(&mut self.alert_label_input),
                        );
                        if lbl.changed() {
                            self.alert_label_input = sanitize_ui_text(&self.alert_label_input, 80);
                        }
                        ui.label(tr(language, "duration"));
                        let dur = ui.add_sized(
                            egui::vec2(editor_width, 22.0),
                            egui::TextEdit::singleline(&mut self.alert_duration_input),
                        );
                        if dur.changed() {
                            self.alert_duration_input = sanitize_duration_input(&self.alert_duration_input);
                        }
                    },
                );
            },
        );
        ui.add_space(6.0);

        ui.horizontal_wrapped(|ui| {
            if ui.button(tr(language, "add_alert")).clicked() {
                let alert = AlertConfig {
                    keywords: split_keywords(&self.alert_keywords_input),
                    image_url: self.alert_image_input.trim().to_owned(),
                    label: if self.alert_label_input.trim().is_empty() {
                        "\u{0410}\u{043B}\u{0435}\u{0440}\u{0442}".to_owned()
                    } else {
                        self.alert_label_input.trim().to_owned()
                    },
                    duration: self
                        .alert_duration_input
                        .parse::<u64>()
                        .unwrap_or(4000)
                        .clamp(500, 60_000),
                };
                let index = match self.selected_alert {
                    Some(index) if index < self.draft.alerts.alerts.len() => {
                        self.draft.alerts.alerts[index] = alert;
                        index
                    }
                    _ => {
                        self.draft.alerts.alerts.push(alert);
                        self.draft.alerts.alerts.len() - 1
                    }
                };
                self.selected_alert = Some(index);
                self.synced_alert = Some(index);
                self.draft.alerts.clamp();
                crate::config::save(ALERTS_CONFIG_FILE, &self.draft.alerts);
                self.last_saved_signature = Some(config_signature(&self.draft));
                self.set_status(tr(language, "alert_added"));
            }
            if ui.button(tr(language, "delete_alert")).clicked() {
                if let Some(index) = self.selected_alert {
                    if index < self.draft.alerts.alerts.len() {
                        self.draft.alerts.alerts.remove(index);
                        self.selected_alert = None;
                        self.synced_alert = None;
                        self.draft.alerts.clamp();
                        crate::config::save(ALERTS_CONFIG_FILE, &self.draft.alerts);
                        self.last_saved_signature = Some(config_signature(&self.draft));
                        self.set_status(tr(language, "alert_deleted"));
                    }
                }
            }
            if ui.button(tr(language, "test_alert")).clicked() {
                let index = self.selected_alert.unwrap_or(0);
                handle.send_event(UiEvent::Alert { index, bytes: None });
                if let Some(alert) = self.draft.alerts.alerts.get(index) {
                    if !alert.image_url.is_empty() {
                        handle.send_command(ControlCommand::FetchAlert {
                            index,
                            url: alert.image_url.clone(),
                        });
                    }
                }
                self.set_status(tr(language, "test_alert_hint"));
            }
        });
    }

    fn filters_tab(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang, _theme: ThemePalette) {
        ui.heading(tr(language, "filters_title"));
        ui.label(tr(language, "filters_hint"));
        ui.separator();
        ui.checkbox(
            &mut self.draft.filters.auto_filter_bots,
            tr(language, "bot_filter"),
        );
        ui.collapsing(tr(language, "ignored_section"), |ui| {
            ui.label(tr(language, "ignored_hint"));
            ui.horizontal(|ui| {
                let ign = ui.text_edit_singleline(&mut self.ignored_input);
                if ign.changed() { self.ignored_input = sanitize_username_input(&self.ignored_input); }
                if ui.button(tr(language, "add")).clicked() {
                    let user = crate::sanitize::sanitize_username(&sanitize_username_input(&self.ignored_input));
                    if user != "unknown" && !self.draft.filters.ignored_users.contains(&user) {
                        self.draft.filters.ignored_users.push(user);
                    }
                    self.ignored_input.clear();
                }
            });
            let mut remove: Option<usize> = None;
            for (index, user) in self.draft.filters.ignored_users.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(user);
                    if ui.button(tr(language, "remove")).clicked() {
                        remove = Some(index);
                    }
                });
            }
            if let Some(index) = remove {
                self.draft.filters.ignored_users.remove(index);
            }
        });
        ui.collapsing(tr(language, "highlight_section"), |ui| {
            ui.checkbox(
                &mut self.draft.filters.highlight_enabled,
                tr(language, "highlight_enable"),
            );
            color_field(
                ui,
                tr(language, "highlight_color"),
                &mut self.draft.filters.highlight_color,
            );
            ui.label(tr(language, "highlight_keywords"));
            let hi = ui.text_edit_singleline(&mut self.highlight_input);
            if hi.changed() { self.highlight_input = sanitize_ui_text(&self.highlight_input, 300); }
        });
        if ui.button(tr(language, "save_filters")).clicked() {
            self.draft.filters.highlight_keywords = split_keywords(&self.highlight_input);
            self.draft.filters.clamp();
            crate::config::save(FILTERS_CONFIG_FILE, &self.draft.filters);
            self.last_saved_signature = Some(config_signature(&self.draft));
            write_log(&handle.logs, Level::Info, "filters saved");
            self.set_status(tr(language, "filter_saved"));
        }
    }

    fn sync_alert_fields(&mut self) {
        if self.synced_alert == self.selected_alert {
            return;
        }
        self.synced_alert = self.selected_alert;
        if let Some(index) = self.selected_alert {
            if let Some(alert) = self.draft.alerts.alerts.get(index) {
                self.alert_keywords_input = alert.keywords.join(", ");
                self.alert_image_input = alert.image_url.clone();
                self.alert_label_input = alert.label.clone();
                self.alert_duration_input = alert.duration.to_string();
            }
        }
    }
}


fn sanitize_ui_text(value: &str, max_len: usize) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if ch.is_control() && ch != ' ' {
            continue;
        }
        out.push(ch);
        if out.chars().count() >= max_len {
            break;
        }
    }
    out
}

fn sanitize_channel_input(value: &str) -> String {
    let mut raw = value.trim().to_ascii_lowercase();
    if let Some(rest) = raw.strip_prefix('@') { raw = rest.to_owned(); }
    if let Some(pos) = raw.find("twitch.tv/") {
        raw = raw[(pos + "twitch.tv/".len())..].to_owned();
    }
    raw = raw.trim_matches('/').to_owned();
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
            if out.len() >= 25 { break; }
        }
    }
    out
}

fn sanitize_username_input(value: &str) -> String {
    let mut out = String::new();
    for ch in value.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
            if out.len() >= 25 { break; }
        }
    }
    out
}

fn sanitize_duration_input(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if ch.is_ascii_digit() {
            out.push(ch);
            if out.len() >= 5 { break; }
        }
    }
    out
}
fn config_signature(draft: &Draft) -> String {
    // Stable signature for autosave debounce; includes settings that must persist reliably.
    fn norm(s: &str) -> String { s.trim().to_owned() }
    let mut parts = Vec::new();
    let o = &draft.overlay;
    parts.push(format!(
        "o:{}:{}:{}:{}:{:.4}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{:.3}:{:?}:{}:{}:{}:{}:{}:{}",
        o.x, o.y, o.width, o.height, o.opacity, o.font_size, norm(&o.font_family),
        norm(&o.text_color), o.max_messages, norm(&o.bg_color), o.bg_enabled,
        norm(&o.translation_color), o.emote_size, o.show_timestamps, o.animate_emotes,
        o.fps_30, o.high_quality_emotes, o.ui_scale, o.overlay_side,
        o.viewer_media_enabled, o.card_side_gradient, o.twitch_builtin_gifs,
        o.safe_emote_fallback, o.monitor_index, o.overlay_unlocked
    ));
    let a = &draft.app;
    parts.push(format!("a:{}:{}:{}:{}:{}:{}:{}:{:?}:{}", norm(&a.last_channel), norm(&a.language), a.show_events, a.auto_translate, a.censor_enabled, a.control_position_set, a.dark_theme, a.animation_mode, norm(&a.theme_name)));
    let f = &draft.filters;
    parts.push(format!("f:{}:{}:{}:{}", f.auto_filter_bots, norm(&f.highlight_color), f.highlight_enabled, f.highlight_keywords.join("|")));
    parts.push(format!("iu:{}", f.ignored_users.join("|")));
    let al = &draft.alerts;
    parts.push(format!("al:{}:{}", al.cooldown, al.enabled));
    for x in &al.alerts {
        parts.push(format!("ai:{}:{}:{}:{}", x.keywords.join("|"), norm(&x.image_url), norm(&x.label), x.duration));
    }
    parts.join("\n")
}

fn split_keywords(value: &str) -> Vec<String> {
    value
        .split(|c| c == ',' || c == ';')
        .map(str::trim)
        .filter(|word| !word.is_empty())
        .take(100)
        .map(str::to_owned)
        .collect()
}

fn stat_row(ui: &mut Ui, label: &str, value: &str, theme: ThemePalette) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).strong().color(theme.text));
        ui.label(RichText::new(value).color(theme.muted));
    });
}

fn color_field(ui: &mut Ui, label: &str, value: &mut String) {
    let mut rgb = hex_to_srgb(value);
    ui.horizontal(|ui| {
        ui.push_id(("color_field", label), |ui| {
            if ui.color_edit_button_srgb(&mut rgb).changed() {
                *value = srgb_to_hex(rgb);
            }
        });
        ui.label(label);
        ui.label(RichText::new(value.clone()).monospace());
    });
}

fn hex_to_srgb(value: &str) -> [u8; 3] {
    let color = hex_color(value, Color32::from_gray(255));
    [color.r(), color.g(), color.b()]
}

fn srgb_to_hex(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

fn configure_fonts(ctx: &Context) {
    use egui::{FontData, FontDefinitions, FontFamily};

    let mut fonts = FontDefinitions::default();
    // Load Windows fonts so Cyrillic and common symbols render without tofu.
    let candidates: &[(&str, &str)] = &[
        ("segoeui", "C:\\Windows\\Fonts\\segoeui.ttf"),
        ("arial", "C:\\Windows\\Fonts\\arial.ttf"),
        ("consola", "C:\\Windows\\Fonts\\consola.ttf"),
        // Symbol/emoji fallbacks (full Unicode emoji coverage where available).
        ("seguiemj", "C:\\Windows\\Fonts\\seguiemj.ttf"),
        ("seguisym", "C:\\Windows\\Fonts\\seguisym.ttf"),
        ("segoeuib", "C:\\Windows\\Fonts\\segoeuib.ttf"),
        ("arialbd", "C:\\Windows\\Fonts\\arialbd.ttf"),
    ];

    let mut installed = Vec::new();
    for (key, path) in candidates {
        let bytes = read_windows_font(path);
        if bytes.is_empty() {
            continue;
        }
        fonts
            .font_data
            .insert((*key).to_owned(), FontData::from_owned(bytes).into());
        installed.push((*key).to_owned());
    }

    if !installed.is_empty() {
        // Text fonts first, emoji/symbol fonts as fallbacks.
        let text_fonts: Vec<String> = installed
            .iter()
            .filter(|k| !matches!(k.as_str(), "seguiemj" | "seguisym" | "segoeuib" | "arialbd"))
            .cloned()
            .collect();
        let emoji_fonts: Vec<String> = installed
            .iter()
            .filter(|k| matches!(k.as_str(), "seguiemj" | "seguisym"))
            .cloned()
            .collect();

        let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
        proportional.splice(0..0, text_fonts.iter().cloned());
        for key in &emoji_fonts {
            if !proportional.iter().any(|v| v == key) {
                proportional.push(key.clone());
            }
        }

        let monospace = fonts.families.entry(FontFamily::Monospace).or_default();
        monospace.splice(0..0, text_fonts.iter().cloned());
        for key in &emoji_fonts {
            if !monospace.iter().any(|v| v == key) {
                monospace.push(key.clone());
            }
        }
        let bold_names: Vec<String> = ["segoeuib", "arialbd"]
            .iter()
            .filter(|k| installed.iter().any(|v| v == *k))
            .map(|k| (*k).to_owned())
            .collect();
        if !bold_names.is_empty() {
            let mut named = bold_names;
            named.extend(text_fonts.iter().cloned());
            fonts
                .families
                .insert(FontFamily::Name("overlay_bold".into()), named);
        }
        ctx.set_fonts(fonts);
    }
}

fn read_windows_font(path: &str) -> Vec<u8> {
    // Read at startup from system fonts; missing files are tolerated.
    // This avoids bundling copyrighted font binaries into the executable.
    std::fs::read(path).unwrap_or_default()
}

fn initial_control_position() -> Pos2 {
    // Center the control panel on the primary monitor at startup, so it never
    // lands in an off-screen corner. Screen bounds come from the virtual screen
    // (physical pixels); at 100% DPI scaling physical == logical points, which
    // is the correct denomination for `ViewportBuilder::with_position`. The OS
    // additionally clamps the window into the visible work area, so centering
    // remains correct even at non-integer DPI scales.
    let (phys_x, phys_y, phys_w, phys_h) = overlay_screen_bounds();
    let x = phys_x.saturating_add((phys_w.saturating_sub(580) / 2).max(0));
    let y = phys_y.saturating_add((phys_h.saturating_sub(560) / 2).max(0));
    Pos2::new((x.max(phys_x)) as f32, (y.max(phys_y)) as f32)
}

/// Compute the overlay viewport geometry (logical points) for the monitor
/// selected by `monitor_index` (`0` = Primary / Auto, `1..=N` = a specific
/// 1-based monitor from `crate::win32::monitors()`).
///
/// Monitor bounds come back from Win32 in *physical* pixels and are divided by
/// `pixels_per_point`, so the column pins itself to the left or right edge of
/// that one monitor instead of spanning the combined virtual desktop. A saved
/// index that is no longer connected degrades gracefully: the helper falls back
/// to the primary monitor, then to the virtual screen rect.
pub(crate) fn compact_overlay_geometry(
    config: &OverlayConfig,
    pixels_per_point: f32,
    monitor_index: usize,
) -> (i32, i32, i32, i32) {
    // Match the single combined scale used by overlay.rs so card width and
    // viewport width always agree at every font size / ui_scale combination.
    let combined = crate::overlay::combined_scale(config);
    // `ViewportCommand::{InnerSize,OuterPosition}` and `with_inner_size` are all
    // denominated in egui *logical points*, while the Win32 monitor rects below
    // are *physical* pixels. Normalise screen geometry with the device pixel
    // ratio and keep the width floor in logical points - the backend scales
    // physical pixels by this ratio automatically, which is what keeps glyphs
    // crisp on high-DPI.
    let ppp = if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
        pixels_per_point.clamp(0.5, 4.0)
    } else {
        1.0
    };

    // Safe floor that always fits the 8 resize handles inside the window.
    let min_w = (crate::overlay::MIN_SAFE_OVERLAY_WIDTH.ceil() as i32)
        .max(crate::config::MIN_OVERLAY_WIDTH);
    let min_h = crate::config::MIN_OVERLAY_HEIGHT
        .max(crate::overlay::MIN_SAFE_OVERLAY_HEIGHT.ceil() as i32);

    // Full-width card column: max card width + 16px side margins + safety padding.
    // Floored at least at OVERLAY_MIN_VIEWPORT_WIDTH (380 logical points) so cards
    // can never be squished into a narrow vertical strip, scaled by ui_scale.
    let content_w = ((crate::overlay::CARD_MAX_WIDTH + 32.0) * combined).ceil() as i32;
    let width = content_w
        .max((crate::overlay::OVERLAY_MIN_VIEWPORT_WIDTH * combined).ceil() as i32)
        .clamp(min_w, 8000);

    // Chosen monitor bounds in physical pixels; `0`/stale index falls back to
    // the primary monitor and finally to the virtual screen rect.
    let phys_bounds = crate::win32::monitor_bounds(monitor_index).unwrap_or_else(|| {
        let (x, y, w, h) = overlay_screen_bounds();
        (x, y, x.saturating_add(w), y.saturating_add(h))
    });
    // Win32 rects are physical pixels; viewport commands take logical points.
    let (screen_x, screen_y, screen_right, screen_bottom) =
        crate::overlay::monitor_bounds_to_points(phys_bounds, ppp);
    let screen_w = (screen_right - screen_x).max(min_w);
    let screen_h = (screen_bottom - screen_y).max(min_h);

    // Never wider/taller than the chosen monitor: the column must stay inside it.
    let width = width.min(screen_w).max(crate::overlay::MIN_SAFE_OVERLAY_WIDTH.ceil() as i32);
    let height = config.height.clamp(min_h, screen_h);
    // Pin the column strictly to the chosen monitor's left/right edge.
    let x = match config.overlay_side {
        OverlaySide::Left => screen_x,
        OverlaySide::Right => screen_right - width,
    };
    // Keep a user-chosen Y only while it still lands inside this monitor;
    // otherwise anchor to the top of the selected monitor.
    let y = if config.y <= -30_000
        || config.y >= 30_000
        || config.y < screen_y
        || config.y > (screen_bottom - 20)
    {
        screen_y
    } else {
        config.y
    };
    (x, y, width, height)
}

#[cfg(windows)]
fn overlay_screen_bounds() -> (i32, i32, i32, i32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if w > 0 && h > 0 {
            (x, y, w, h)
        } else {
            (0, 0, 1920, 1080)
        }
    }
}

#[cfg(not(windows))]
fn overlay_screen_bounds() -> (i32, i32, i32, i32) {
    (0, 0, 1920, 1080)
}

/// Immediately move/resize the overlay root viewport to the geometry implied by
/// `config` (including its selected `monitor_index`). Used when the user picks a
/// different monitor in Settings so the column jumps to the new screen without
/// waiting for the next config-driven `apply_geometry` pass.
fn apply_overlay_geometry_now(ctx: &Context, config: &OverlayConfig) {
    let (x, y, w, h) = compact_overlay_geometry(config, ctx.pixels_per_point(), config.monitor_index);
    ctx.send_viewport_cmd_to(
        ViewportId::ROOT,
        ViewportCommand::OuterPosition(Pos2::new(x as f32, y as f32)),
    );
    ctx.send_viewport_cmd_to(
        ViewportId::ROOT,
        ViewportCommand::InnerSize(Vec2::new(w.max(1) as f32, h.max(1) as f32)),
    );
    ctx.request_repaint_of(ViewportId::ROOT);
    ctx.request_repaint();
}

#[cfg(windows)]
fn configure_overlay_hwnd(hwnd: isize, opacity: f32, click_through: bool) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_TOPMOST,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW,
    };
    unsafe {
        let handle = hwnd as HWND;
        let previous = GetWindowLongPtrW(handle, GWL_EXSTYLE) as u32;
        let mut style = previous | WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        if click_through {
            style |= windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_TRANSPARENT;
        } else {
            style &= !windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_TRANSPARENT;
        }
        SetWindowLongPtrW(handle, GWL_EXSTYLE, style as isize);
        SetWindowPos(
            handle,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        set_window_alpha(hwnd, opacity);
    }
}

#[cfg(windows)]
fn set_click_through(hwnd: isize, enabled: bool) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_TRANSPARENT,
    };
    unsafe {
        let handle = hwnd as HWND;
        let previous = GetWindowLongPtrW(handle, GWL_EXSTYLE) as u32;
        let next = if enabled {
            previous | WS_EX_TRANSPARENT
        } else {
            previous & !WS_EX_TRANSPARENT
        };
        if next != previous {
            SetWindowLongPtrW(handle, GWL_EXSTYLE, next as isize);
        }
    }
}

#[cfg(not(windows))]
fn set_click_through(_hwnd: isize, _enabled: bool) {}

/// Lightweight anti-cheat-safe topmost re-assertion (no hooks, no OpenProcess).
#[cfg(windows)]
fn assert_topmost(hwnd: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };
    unsafe {
        SetWindowPos(
            hwnd as HWND,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
fn assert_topmost(_hwnd: isize) {}

#[cfg(windows)]
fn set_window_alpha(hwnd: isize, opacity: f32) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetLayeredWindowAttributes, LWA_ALPHA};
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0) as u8;
    unsafe {
        SetLayeredWindowAttributes(hwnd as HWND, 0, alpha, LWA_ALPHA);
    }
}

#[cfg(not(windows))]
fn set_window_alpha(_hwnd: isize, _opacity: f32) {}

