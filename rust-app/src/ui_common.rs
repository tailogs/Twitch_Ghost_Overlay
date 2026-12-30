//! Shared control-panel UI palette, symmetrical card/scroll layout helpers and widgets.

use crate::app::{hex_to_srgb, srgb_to_hex};
use crate::config::{ChatRoleFilter, EmoteDisplayMode};
use crate::i18n::{tr, Lang};
use crate::overlay::hex_color;
use crate::theme::ThemeFile;
use egui::{Color32, Context, CursorIcon, RichText, Ui};
use std::time::Duration;

/// Theme palette shared by the control panel and overlay cards.
#[derive(Clone, Copy)]
pub(crate) struct ThemePalette {
    pub(crate) dark: bool,
    pub(crate) window_bg: Color32,
    pub(crate) card_bg: Color32,
    pub(crate) card_border: Color32,
    pub(crate) tab_bg: Color32,
    pub(crate) button_inactive: Color32,
    pub(crate) button_hovered: Color32,
    pub(crate) button_active: Color32,
    pub(crate) accent: Color32,
    pub(crate) accent_text: Color32,
    pub(crate) text: Color32,
    pub(crate) muted: Color32,
    pub(crate) ok_bg: Color32,
    pub(crate) ok_fg: Color32,
    pub(crate) warn_bg: Color32,
    pub(crate) warn_fg: Color32,
    pub(crate) neutral_bg: Color32,
    pub(crate) neutral_fg: Color32,
    pub(crate) link: Color32,
}

impl ThemePalette {
    pub(crate) fn from_theme(theme: &ThemeFile) -> Self {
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

    pub(crate) fn apply_to_ctx(self, ctx: &Context) {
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

/// Inner padding of every tab card. The same value is used on the left and on
/// the right (plus the 1 px card stroke on both sides), so the visual gap from
/// the card border to the controls can never drift apart. It is deliberately
/// wider than the floating scroll bar's lane (`bar_width + bar_outer_margin`)
/// so the bar can appear without ever touching a control.
pub(crate) const CARD_PAD_X: f32 = 14.0;
/// Vertical inner padding of every tab card.
pub(crate) const CARD_PAD_Y: f32 = 14.0;
/// Width of the card border stroke (part of the frame's total margin).
pub(crate) const CARD_STROKE: f32 = 1.0;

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
pub(crate) fn scroll_gutter<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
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
pub(crate) fn card_body<R>(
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
pub(crate) fn elevated_card<R>(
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
pub(crate) fn scrolled_region<R>(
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

/// Linear interpolation between two colors (used for animated hover fills).
pub(crate) fn lerp_color(from: Color32, to: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        mix(from.r(), to.r()),
        mix(from.g(), to.g()),
        mix(from.b(), to.b()),
        mix(from.a(), to.a()),
    )
}

/// Smooth 0..1 hover progress for a widget, driven by egui's time-based
/// animation. Hover state from the previous frame is recorded in temp memory
/// so the animated fill can be computed *before* the widget is laid out.
pub(crate) fn animated_hover(ui: &Ui, id: egui::Id, secs: f32) -> f32 {
    let hovered: bool = ui
        .ctx()
        .data(|data| data.get_temp(id.with("hover_prev")).unwrap_or(false));
    ui.ctx()
        .animate_bool_with_time(id.with("hover_t"), hovered, secs)
}

/// Smooth 0..1 value toward `target`, driven by egui's time-based animation.
/// Public helper shared with the About window.
pub fn animated_t(ui: &Ui, id: egui::Id, target: f32, secs: f32) -> f32 {
    ui.ctx().animate_value_with_time(id, target, secs)
}

/// Store the current hover state of a widget for the next frame's animation.
pub(crate) fn store_hover(ui: &Ui, id: egui::Id, response: &egui::Response) {
    ui.ctx()
        .data_mut(|data| data.insert_temp(id.with("hover_prev"), response.hovered()));
}

/// Styled tooltip card shown after 0.15 s of continuous hover over a setting.
/// Uses the current theme's palette and explains what the setting does, with
/// concrete examples and its visible effect on the overlay.
///
/// The hover timer is keyed by the tooltip *content* rather than by the widget,
/// so a label and its `(?)` badge share one state: moving the pointer 1 px
/// between them never restarts the delay (the card simply stays open).
pub fn rich_tooltip(response: &egui::Response, title: &str, description: &str) {
    const TOOLTIP_DELAY: f32 = 0.15;
    const TOOLTIP_FADE: f32 = 0.10;
    // How long the shared hover state survives after the pointer leaves the
    // label/badge pair (lets it travel between the two adjacent widgets).
    const HOVER_GRACE: f64 = 0.35;
    let ctx = &response.ctx;
    let group_id = egui::Id::new(("rich_tooltip_group", title));
    let dt = ctx.input(|input| input.stable_dt);
    let now = ctx.input(|input| input.time);
    let (held_elapsed, last_hover_time) = ctx
        .data(|data| data.get_temp::<(f32, f64)>(group_id))
        .unwrap_or((0.0, f64::NEG_INFINITY));
    let elapsed: f32 = if response.hovered() {
        let base = if now - last_hover_time > HOVER_GRACE {
            0.0
        } else {
            held_elapsed
        };
        let next = base + dt;
        ctx.data_mut(|data| data.insert_temp(group_id, (next, now)));
        next
    } else if now - last_hover_time > HOVER_GRACE {
        ctx.data_mut(|data| data.remove_temp::<(f32, f64)>(group_id));
        0.0
    } else {
        held_elapsed
    };
    // Smooth 0.10 s fade-in right after the 0.15 s hover trigger.
    let alpha = ((elapsed - TOOLTIP_DELAY) / TOOLTIP_FADE).clamp(0.0, 1.0);
    if response.hovered() && alpha < 1.0 {
        // eframe sleeps until the next input event when no repaint is scheduled,
        // which made the card appear 10-15 s late on a completely still mouse.
        // Wake the frame loop immediately *and* keep a 16 ms tick while the card
        // is still fading in.
        ctx.request_repaint();
        ctx.request_repaint_after(Duration::from_millis(16));
    }
    if response.hovered() {
        response.ctx.set_cursor_icon(egui::CursorIcon::Help);
    }
    if elapsed < TOOLTIP_DELAY {
        return;
    }
    let visuals = ctx.style().visuals.clone();
    response.clone().on_hover_ui(move |ui| {
        ui.set_opacity(alpha);
        ui.set_max_width(320.0);
        egui::Frame::default()
            .fill(visuals.window_fill)
            .stroke(egui::Stroke::new(1.0_f32, visuals.window_stroke.color))
            .corner_radius(8.0)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_max_width(300.0);
                ui.label(RichText::new(title).size(13.0).strong().color(visuals.hyperlink_color));
                ui.add_space(4.0);
                ui.label(
                    RichText::new(description)
                        .size(11.5)
                        .color(visuals.widgets.noninteractive.fg_stroke.color),
                );
            });
    });
}

/// Flat button with a smoothly animated background fill (~0.16 s) and no
/// default hover stroke jump.
pub(crate) fn flat_button(ui: &mut Ui, id: &str, text: RichText, theme: ThemePalette) -> egui::Response {
    flat_button_sized(ui, id, text, theme, egui::Vec2::ZERO)
}

/// Same animated flat button, constrained to `size` (used for compact inline
/// actions such as Paste / Clear and monitor Refresh).
pub(crate) fn flat_button_sized(
    ui: &mut Ui,
    id: &str,
    text: RichText,
    theme: ThemePalette,
    size: egui::Vec2,
) -> egui::Response {
    let base = ui.id().with(id);
    let hover_t = animated_hover(ui, base, 0.16);
    let active_t = ui
        .ctx()
        .animate_bool_with_time(base.with("active_t"), ui.ctx().data(|data| data.get_temp(base.with("active_prev")).unwrap_or(false)), 0.12);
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
        data.insert_temp(base.with("active_prev"), response.is_pointer_button_down_on());
    });
    store_hover(ui, base, &response);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Read UTF-16 text from the Windows clipboard using `GetClipboardData(CF_UNICODETEXT)`.
#[cfg(windows)]
pub(crate) fn read_clipboard_text() -> String {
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
pub(crate) fn read_clipboard_text() -> String {
    String::new()
}

/// Category header with a subtle divider for the vertical Settings list.
pub(crate) fn settings_section_header(ui: &mut Ui, title: &str, theme: ThemePalette) {
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
    ui.label(RichText::new(title).size(13.0).strong().color(theme.accent));
    ui.add_space(4.0);
}

/// Uniform two-column settings row: label on the left, control on the right,
/// with an optional delayed rich tooltip attached to the label
/// (`(title, description)`). Both columns are derived from `ui.available_width()`
/// so the control always ends flush with the card's inner right margin (never clipped).
pub(crate) fn settings_row_tooltip<R>(
    ui: &mut Ui,
    label: &str,
    tooltip: Option<(&str, &str)>,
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
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.set_max_width(left_w);
                        let label_w = if tooltip.is_some() {
                            (left_w - 22.0).max(40.0)
                        } else {
                            left_w
                        };
                        let label_resp = ui.add_sized(
                            egui::vec2(label_w, 20.0),
                            egui::Label::new(RichText::new(label).size(12.5).color(theme.text))
                                .truncate(),
                        );
                        if let Some((title, description)) = tooltip {
                            rich_tooltip(&label_resp, title, description);
                            tooltip_badge(ui, title, description, theme);
                        }
                    });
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
pub(crate) fn settings_slider<'a>(ui: &mut Ui, slider: egui::Slider<'a>) -> egui::Response {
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
pub(crate) fn choice_button(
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
pub(crate) fn choice_pair(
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

/// Subtle muted `(?)` badge drawn next to labels that carry a rich tooltip.
/// The badge is hoverable itself and shows the same tooltip card.
pub(crate) fn tooltip_badge(
    ui: &mut Ui,
    title: &str,
    description: &str,
    theme: ThemePalette,
) -> egui::Response {
    let response = ui
        .add(egui::Label::new(RichText::new("(?)").size(10.5).color(theme.muted)).selectable(false))
        .on_hover_cursor(CursorIcon::Help);
    rich_tooltip(&response, title, description);
    response
}

/// Checkbox row with an optional delayed rich tooltip on its label.
pub(crate) fn settings_checkbox_tip(
    ui: &mut Ui,
    value: &mut bool,
    label: &str,
    tooltip: Option<(&str, &str)>,
    theme: ThemePalette,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let response = ui.checkbox(value, RichText::new(label).size(12.5).color(theme.text));
        if let Some((title, description)) = tooltip {
            rich_tooltip(&response, title, description);
            tooltip_badge(ui, title, description, theme);
        }
        changed = response.changed();
    });
    changed
}

/// Color row with an optional delayed rich tooltip on its label.
pub(crate) fn settings_color_row_tip(
    ui: &mut Ui,
    label: &str,
    tooltip: Option<(&str, &str)>,
    value: &mut String,
    theme: ThemePalette,
) {
    let _ = settings_row_tooltip(ui, label, tooltip, theme, |ui| {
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

/// Build a `(title, description)` tooltip pair from i18n keys for the language.
pub(crate) fn tip(language: Lang, setting: &str) -> (&'static str, &'static str) {
    (tr(language, &format!("{}_title", setting)), tr(language, &format!("{}_desc", setting)))
}

/// Navigation tab button with a smoothly animated active pill and hover fill.
/// The active state uses `animate_value_with_time` so switching tabs glides
/// instead of snapping, and idle frames never request extra repaints.
pub(crate) fn animated_tab_button(
    ui: &mut Ui,
    id: egui::Id,
    label: &str,
    active: bool,
    theme: ThemePalette,
) -> egui::Response {
    let active_t = ui.ctx().animate_value_with_time(
        id.with("active_t"),
        if active { 1.0 } else { 0.0 },
        0.22,
    );
    let hover_t = animated_hover(ui, id, 0.16);
    let inactive_fill = lerp_color(theme.tab_bg, theme.button_hovered, hover_t * 0.65);
    let fill = lerp_color(inactive_fill, theme.accent, active_t);
    let text_color = lerp_color(theme.muted, theme.accent_text, active_t.max(hover_t * 0.45));
    let button = egui::Button::new(
        RichText::new(label).size(12.0).color(text_color).strong(),
    )
    .fill(fill)
    .stroke(if active_t > 0.5 {
        egui::Stroke::new(1.0_f32, theme.card_border)
    } else {
        egui::Stroke::NONE
    })
    .corner_radius(6.0)
    .min_size(egui::vec2(0.0, 28.0));
    let response = ui.add(button);
    store_hover(ui, id, &response);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Full-width chat audience role selector for the Filters tab.
pub(crate) fn chat_role_combo(
    ui: &mut Ui,
    id: &str,
    current: ChatRoleFilter,
    language: Lang,
) -> Option<ChatRoleFilter> {
    let label = |value: ChatRoleFilter| -> &'static str {
        match value {
            ChatRoleFilter::All => tr(language, "role_all"),
            ChatRoleFilter::FollowersPlus => tr(language, "role_followers_plus"),
            ChatRoleFilter::SubscribersPlus => tr(language, "role_subscribers_plus"),
            ChatRoleFilter::ModsAndBroadcaster => tr(language, "role_mods_broadcaster"),
        }
    };
    let mut picked = None;
    egui::ComboBox::from_id_salt(id)
        .width(ui.available_width())
        .selected_text(label(current))
        .show_ui(ui, |ui| {
            for option in [
                ChatRoleFilter::All,
                ChatRoleFilter::FollowersPlus,
                ChatRoleFilter::SubscribersPlus,
                ChatRoleFilter::ModsAndBroadcaster,
            ] {
                if ui.selectable_label(current == option, label(option)).clicked() {
                    picked = Some(option);
                }
            }
        });
    picked
}

/// Full-width emote/sticker display mode selector for the Filters tab.
pub(crate) fn emote_mode_combo(
    ui: &mut Ui,
    id: &str,
    current: EmoteDisplayMode,
    language: Lang,
) -> Option<EmoteDisplayMode> {
    let label = |value: EmoteDisplayMode| -> &'static str {
        match value {
            EmoteDisplayMode::All => tr(language, "emote_all"),
            EmoteDisplayMode::OnlyWithEmotesOrStickers => tr(language, "emote_only_with"),
            EmoteDisplayMode::IgnoreEmoteOnlyMessages => tr(language, "emote_ignore_only"),
        }
    };
    let mut picked = None;
    egui::ComboBox::from_id_salt(id)
        .width(ui.available_width())
        .selected_text(label(current))
        .show_ui(ui, |ui| {
            for option in [
                EmoteDisplayMode::All,
                EmoteDisplayMode::OnlyWithEmotesOrStickers,
                EmoteDisplayMode::IgnoreEmoteOnlyMessages,
            ] {
                if ui.selectable_label(current == option, label(option)).clicked() {
                    picked = Some(option);
                }
            }
        });
    picked
}
