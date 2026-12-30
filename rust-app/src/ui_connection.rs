//! Connection tab: channel input/paste/clear, single connect/disconnect toggle,
//! update banner and the centered bottom status pill.

use crate::app::{ChannelCheck, ControlUi, UpdateCheck};
use crate::i18n::{fmt, tr, Lang};
use crate::log::{log as write_log, Level};
use crate::model::{AppHandle, ControlCommand, UiEvent};
use crate::ui_common::{
    animated_hover, flat_button_sized, lerp_color, read_clipboard_text, rich_tooltip, store_hover,
    ThemePalette,
};
use egui::{Color32, CursorIcon, RichText, Ui};

/// Width of the single centered connect/disconnect toggle.
const TOGGLE_WIDTH: f32 = 220.0;
/// Height of the single centered connect/disconnect toggle.
const TOGGLE_HEIGHT: f32 = 34.0;

impl ControlUi {
    /// Validates the typed channel and starts the background Twitch existence
    /// probe. IRC is only contacted once the probe confirms the channel exists
    /// (or when the lookup service itself is unreachable).
    fn do_connect(&mut self, handle: &AppHandle, language: Lang) {
        self.channel = self.channel.trim().to_owned();
        match crate::sanitize::validate_channel(&self.channel) {
            Ok(_) => {
                // Keep the typed casing for the UI/error text; the lookup and
                // the IRC join normalise it to lowercase themselves.
                let typed = self.channel.clone();
                write_log(
                    &handle.logs,
                    Level::Info,
                    format!("validating channel: #{}", typed.to_lowercase()),
                );
                self.channel_check = ChannelCheck::Checking {
                    channel: typed.clone(),
                    since: std::time::Instant::now(),
                };
                self.set_notice(tr(language, "connect_checking"));
                handle.send_command(ControlCommand::CheckChannel { channel: typed });
            }
            Err(error) => self.set_error(tr(language, error)),
        }
    }

    pub(crate) fn connection_tab(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang, theme: ThemePalette) {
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
            let label_resp = ui.label(tr(language, "channel_label"));
            rich_tooltip(
                &label_resp,
                tr(language, "tip_channel_label_title"),
                tr(language, "tip_channel_label_desc"),
            );
            let avail = ui.available_width();
            let btn_w = 64.0_f32.min(avail * 0.24);
            let edit_w = (avail - 2.0 * btn_w - 12.0).max(120.0);
            let channel_edit = ui.add_sized(
                egui::vec2(edit_w, 22.0),
                egui::TextEdit::singleline(&mut self.channel),
            );
            if channel_edit.changed() {
                // Uppercase is allowed while typing; only the API/IRC calls
                // normalise the name to lowercase.
                self.channel = sanitize_channel_input(&self.channel);
                self.channel_check = ChannelCheck::Idle;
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
            self.channel_check = ChannelCheck::Idle;
        }
        if clear_clicked {
            self.channel.clear();
            self.channel_check = ChannelCheck::Idle;
        }

        let connected = handle.state().connection.connected;
        // Treat an in-flight IRC handshake as "active" too, so the toggle turns
        // into a red Disconnect that can cancel a hanging connection attempt.
        let connecting = handle.state().connection.connecting;
        let active = connected || connecting;
        // Persistent inline error for a channel that does not exist on Twitch.
        if let ChannelCheck::NotFound { channel } = &self.channel_check {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(fmt(language, "channel_not_found", &[channel]))
                        .size(11.5)
                        .strong()
                        .color(Color32::from_rgb(248, 113, 113)),
                );
            });
        }
        // Safety net: if the background probe never answers, re-enable the
        // toggle instead of leaving it disabled forever.
        if let ChannelCheck::Checking { since, .. } = &self.channel_check {
            if since.elapsed() > std::time::Duration::from_secs(9) {
                self.channel_check = ChannelCheck::Idle;
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            }
        }
        let checking = matches!(self.channel_check, ChannelCheck::Checking { .. });

        ui.add_space(10.0);
        let mut toggle_clicked = connect_on_enter && !checking && !active;
        let mut clear_overlay = false;
        let mut exit_clicked = false;

        // Single centered boolean toggle: Connect / Checking... / Disconnect.
        ui.vertical_centered(|ui| {
            if toggle_button(ui, theme, active, checking, language).clicked() {
                toggle_clicked = true;
            }
        });

        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            let clear_resp = flat_button_sized(
                ui,
                "conn_clear_overlay",
                RichText::new(tr(language, "clear_overlay"))
                    .size(12.0)
                    .color(theme.text),
                theme,
                egui::vec2(TOGGLE_WIDTH, 28.0),
            );
            rich_tooltip(
                &clear_resp,
                tr(language, "tip_clear_overlay_title"),
                tr(language, "tip_clear_overlay_desc"),
            );
            if clear_resp.clicked() {
                clear_overlay = true;
            }
            ui.add_space(6.0);
            let exit_btn = egui::Button::new(
                RichText::new(tr(language, "exit")).size(12.0).color(theme.muted),
            )
            .fill(Color32::TRANSPARENT)
            .stroke(egui::Stroke::new(1.0_f32, theme.card_border))
            .corner_radius(6.0)
            .min_size(egui::vec2(TOGGLE_WIDTH, 28.0));
            if ui
                .add(exit_btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                exit_clicked = true;
            }
        });

        if toggle_clicked {
            if active {
                handle.send_command(ControlCommand::Disconnect);
                self.set_notice(tr(language, "log_disconnect_request"));
            } else if !checking {
                self.do_connect(handle, language);
            }
        }
        if clear_overlay {
            handle.send_event(UiEvent::Clear);
        }
        if exit_clicked {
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

    pub(crate) fn update_check_ui(&mut self, ui: &mut Ui, _handle: &AppHandle, language: Lang, theme: ThemePalette) {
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
}

/// Single centered toggle button with three visual states: accent "Connect",
/// disabled "Checking channel..." and red accent "Disconnect".
fn toggle_button(
    ui: &mut Ui,
    theme: ThemePalette,
    connected: bool,
    checking: bool,
    language: Lang,
) -> egui::Response {
    let size = egui::vec2(TOGGLE_WIDTH, TOGGLE_HEIGHT);
    if checking {
        let button = egui::Button::new(
            RichText::new(tr(language, "connect_checking"))
                .size(13.0)
                .color(theme.muted),
        )
        .fill(theme.button_inactive)
        .stroke(egui::Stroke::new(1.0_f32, theme.card_border))
        .corner_radius(8.0)
        .min_size(size);
        return ui.add_enabled(false, button);
    }

    // Distinct red accent for the disconnect action, purple accent otherwise.
    let base = if connected {
        Color32::from_rgb(185, 28, 28)
    } else {
        theme.accent
    };    let hovered = if connected {
        Color32::from_rgb(220, 38, 38)
    } else {
        lerp_color(theme.accent, Color32::WHITE, 0.18)
    };
    let pressed = if connected {
        Color32::from_rgb(153, 27, 27)
    } else {
        lerp_color(theme.accent, Color32::BLACK, 0.16)
    };

    let id = ui.id().with("conn_toggle");
    let hover_t = animated_hover(ui, id, 0.14);
    let fill = lerp_color(base, hovered, hover_t);
    let label = if connected {
        tr(language, "disconnect")
    } else {
        tr(language, "connect")
    };
    let response = ui.add(
        egui::Button::new(
            RichText::new(label)
                .size(13.0)
                .strong()
                .color(theme.accent_text),
        )
        .fill(fill)
        .stroke(egui::Stroke::new(1.0_f32, pressed))
        .corner_radius(8.0)
        .min_size(size),
    );
    store_hover(ui, id, &response);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Keeps only valid channel characters while the user types. Case is preserved
/// (`A-Z` is allowed freely); the name is lowercased only for API/IRC calls.
fn sanitize_channel_input(value: &str) -> String {
    let mut raw = value.trim().to_owned();
    if let Some(rest) = raw.strip_prefix('@') {
        raw = rest.to_owned();
    }
    let lowered = raw.to_ascii_lowercase();
    if let Some(pos) = lowered.find("twitch.tv/") {
        raw = raw[(pos + "twitch.tv/".len())..].to_owned();
    }
    raw = raw.trim_matches('/').to_owned();
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
            if out.len() >= 25 {
                break;
            }
        }
    }
    out
}
