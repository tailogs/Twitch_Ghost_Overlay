//! Theme-styled movable "About" modal (links, version, BTC donation copy).

use crate::app::ControlUi;
use crate::ui_common::{animated_t, flat_button, lerp_color, ThemePalette};
use crate::links;
use crate::theme;
use egui::{Color32, Context, Pos2, RichText, Vec2};
use std::time::{Duration, Instant};

const ABOUT_TITLE: &str = "\u{041E}\u{0020}\u{043F}\u{0440}\u{043E}\u{0433}\u{0440}\u{0430}\u{043C}\u{043C}\u{0435}";
const ABOUT_HEADER: &str = "Twitch Ghost Overlay";
const ABOUT_DESC: &str = "\u{041B}\u{0451}\u{0433}\u{043A}\u{0438}\u{0439}\u{0020}\u{043D}\u{0430}\u{0442}\u{0438}\u{0432}\u{043D}\u{044B}\u{0439}\u{0020}\u{043E}\u{0432}\u{0435}\u{0440}\u{043B}\u{0435}\u{0439}\u{0020}\u{0447}\u{0430}\u{0442}\u{0430}\u{0020}\u{043F}\u{043E}\u{0432}\u{0435}\u{0440}\u{0445}\u{0020}\u{0438}\u{0433}\u{0440}\u{0020}\u{0434}\u{043B}\u{044F}\u{0020}Windows\u{0020}\u{0431}\u{0435}\u{0437}\u{0020}\u{0431}\u{0440}\u{0430}\u{0443}\u{0437}\u{0435}\u{0440}\u{043D}\u{044B}\u{0445}\u{0020}\u{0434}\u{0432}\u{0438}\u{0436}\u{043A}\u{043E}\u{0432}.\u{0020}\u{0410}\u{043D}\u{0438}\u{043C}\u{0438}\u{0440}\u{043E}\u{0432}\u{0430}\u{043D}\u{043D}\u{044B}\u{0435}\u{0020}\u{0441}\u{043C}\u{0430}\u{0439}\u{043B}\u{044B}\u{0020}\u{0438}\u{0020}\u{0441}\u{0442}\u{0438}\u{043A}\u{0435}\u{0440}\u{044B}\u{0020}7TV/BTTV/FFZ,\u{0020}\u{0443}\u{043C}\u{043D}\u{044B}\u{0435}\u{0020}\u{0444}\u{0438}\u{043B}\u{044C}\u{0442}\u{0440}\u{044B}\u{0020}\u{0431}\u{043E}\u{0442}\u{043E}\u{0432}\u{0020}\u{0438}\u{0020}\u{0440}\u{043E}\u{043B}\u{0435}\u{0439},\u{0020}\u{0440}\u{0435}\u{0436}\u{0438}\u{043C}\u{0020}\u{0441}\u{043A}\u{0432}\u{043E}\u{0437}\u{043D}\u{044B}\u{0445}\u{0020}\u{043A}\u{043B}\u{0438}\u{043A}\u{043E}\u{0432}.";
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

impl ControlUi {
    /// Opens the "About" modal and restarts its entrance animation.
    pub(crate) fn open_about(&mut self) {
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
    pub(crate) fn draw_about_window(&mut self, ctx: &Context) {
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
}
