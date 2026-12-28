//! Filters tab: bot/ignored-user filters, highlight keywords and color.

use crate::app::{
    config_signature, hex_to_srgb, sanitize_ui_text, split_keywords, srgb_to_hex, ControlUi,
};
use crate::ui_common::ThemePalette;
use crate::config::FILTERS_CONFIG_FILE;
use crate::i18n::{tr, Lang};
use crate::log::{log as write_log, Level};
use crate::model::AppHandle;
use egui::{RichText, Ui};

impl ControlUi {
    pub(crate) fn filters_tab(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang, _theme: ThemePalette) {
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
