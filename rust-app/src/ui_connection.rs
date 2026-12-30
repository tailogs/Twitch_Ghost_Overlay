//! Connection tab: channel input/paste/clear, connect/disconnect actions, and update banner.

use crate::app::{ControlUi, UpdateCheck};
use crate::ui_common::{flat_button_sized, read_clipboard_text, rich_tooltip, ThemePalette};
use crate::i18n::{fmt, tr, Lang};
use crate::log::{log as write_log, Level};
use crate::model::{AppHandle, ControlCommand, UiEvent};
use egui::{Color32, CursorIcon, RichText, Ui};

impl ControlUi {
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
                if flat_button_sized(
                    &mut columns[0],
                    "conn_connect",
                    RichText::new(tr(language, "connect")).size(12.5),
                    theme,
                    egui::vec2(w0, row_height),
                )
                .clicked()
                {
                    do_connect = true;
                }
                if flat_button_sized(
                    &mut columns[1],
                    "conn_disconnect",
                    RichText::new(tr(language, "disconnect")).size(12.5),
                    theme,
                    egui::vec2(w1, row_height),
                )
                .clicked()
                {
                    do_disconnect = true;
                }
            });
            // Row 2: full-width Clear overlay.
            ui.add_space(6.0);
            let clear_resp = flat_button_sized(
                ui,
                "conn_clear_overlay",
                RichText::new(tr(language, "clear_overlay")).size(12.5),
                theme,
                egui::vec2(ui.available_width(), row_height),
            );
            rich_tooltip(
                &clear_resp,
                tr(language, "tip_clear_overlay_title"),
                tr(language, "tip_clear_overlay_desc"),
            );
            if clear_resp.clicked() {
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
            .on_hover_cursor(CursorIcon::PointingHand)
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
