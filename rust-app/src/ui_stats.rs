//! Statistics tab: session counters and snapshot saving.

use crate::app::ControlUi;
use crate::ui_common::ThemePalette;
use crate::i18n::{tr, Lang};
use crate::model::AppHandle;
use crate::stats;
use egui::{RichText, Ui};

impl ControlUi {
    pub(crate) fn stats_tab(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang, theme: ThemePalette) {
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
}

fn stat_row(ui: &mut Ui, label: &str, value: &str, theme: ThemePalette) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).strong().color(theme.text));
        ui.label(RichText::new(value).color(theme.muted));
    });
}
