//! Logs tab: header copy/clear actions and wrapped log output.

use crate::app::ControlUi;
use crate::ui_common::{flat_button, scrolled_region, ThemePalette};
use crate::i18n::{tr, Lang};
use crate::model::AppHandle;
use egui::{Color32, RichText, Ui};

impl ControlUi {
    pub(crate) fn logs_tab(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang, theme: ThemePalette) {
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
}
