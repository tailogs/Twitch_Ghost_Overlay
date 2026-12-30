//! Filters tab: bot/audience/emote filters, ignored users and highlight keywords.

use crate::app::{
    config_signature, hex_to_srgb, sanitize_ui_text, split_keywords, srgb_to_hex, ControlUi,
};
use crate::config::{FILTERS_CONFIG_FILE, OVERLAY_CONFIG_FILE};
use crate::i18n::{tr, Lang};
use crate::log::{log as write_log, Level};
use crate::model::AppHandle;
use crate::ui_common::{
    chat_role_combo, elevated_card, emote_mode_combo, rich_tooltip, settings_checkbox_tip,
    settings_row_tooltip, settings_section_header, tip, tooltip_badge, ThemePalette,
};
use egui::{RichText, Ui};

impl ControlUi {
    pub(crate) fn filters_tab(
        &mut self,
        ui: &mut Ui,
        handle: &AppHandle,
        language: Lang,
        theme: ThemePalette,
    ) {
        ui.heading(tr(language, "filters_title"));
        ui.label(RichText::new(tr(language, "filters_hint")).size(11.5).color(theme.muted));
        ui.add_space(6.0);
        // The first card has its own header, so the page title above must stay
        // a distinct "Chat Filters" heading and never duplicate it.
        // ---- Bot & audience filters -------------------------------------
        elevated_card(ui, theme, |ui| {
            settings_section_header(ui, tr(language, "filters_bots_header"), theme);
            let _ = settings_checkbox_tip(
                ui,
                &mut self.draft.overlay.hide_known_bots,
                tr(language, "bot_filter"),
                Some(tip(language, "tip_bot_filter")),
                theme,
            );
            ui.add_space(4.0);
            let bots_label = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let resp = ui.label(
                        RichText::new(tr(language, "custom_bots")).size(12.5).color(theme.text),
                    );
                    tooltip_badge(
                        ui,
                        tr(language, "tip_custom_bots_title"),
                        tr(language, "tip_custom_bots_desc"),
                        theme,
                    );
                    resp
                })
                .inner;
            rich_tooltip(&bots_label, tr(language, "tip_custom_bots_title"), tr(language, "tip_custom_bots_desc"));
            let w = ui.available_width();
            let custom = ui.add_sized(
                egui::vec2(w, 40.0),
                egui::TextEdit::multiline(&mut self.draft.overlay.custom_ignored_bots)
                    .hint_text(tr(language, "custom_bots_hint")),
            );
            if custom.changed() {
                self.draft.overlay.custom_ignored_bots =
                    sanitize_ui_text(&self.draft.overlay.custom_ignored_bots, 500);
            }

            ui.add_space(6.0);
            let picked_role = settings_row_tooltip(
                ui,
                tr(language, "chat_role_filter"),
                Some(tip(language, "tip_chat_role_filter")),
                theme,
                |ui| chat_role_combo(ui, "filters_chat_role", self.draft.overlay.chat_role_filter, language),
            )
            .flatten();
            if let Some(role) = picked_role {
                self.draft.overlay.chat_role_filter = role;
            }
            let picked_emote = settings_row_tooltip(
                ui,
                tr(language, "emote_display_mode"),
                Some(tip(language, "tip_emote_display_mode")),
                theme,
                |ui| emote_mode_combo(ui, "filters_emote_mode", self.draft.overlay.emote_display_mode, language),
            )
            .flatten();
            if let Some(mode) = picked_emote {
                self.draft.overlay.emote_display_mode = mode;
            }
        });
        ui.add_space(10.0);

        // ---- Ignored users ----------------------------------------------
        elevated_card(ui, theme, |ui| {
            settings_section_header(ui, tr(language, "ignored_section"), theme);
            let hint = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let resp = ui.label(RichText::new(tr(language, "ignored_hint")).size(11.5).color(theme.muted));
                    tooltip_badge(
                        ui,
                        tr(language, "tip_ignored_users_title"),
                        tr(language, "tip_ignored_users_desc"),
                        theme,
                    );
                    resp
                })
                .inner;
            rich_tooltip(&hint, tr(language, "tip_ignored_users_title"), tr(language, "tip_ignored_users_desc"));
            ui.horizontal(|ui| {
                let ign = ui.text_edit_singleline(&mut self.ignored_input);
                if ign.changed() {
                    self.ignored_input = sanitize_username_input(&self.ignored_input);
                }
                if ui.button(tr(language, "add")).clicked() {
                    let user = crate::sanitize::sanitize_username(&sanitize_username_input(
                        &self.ignored_input,
                    ));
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
        ui.add_space(10.0);

        // ---- Highlight keywords -----------------------------------------
        elevated_card(ui, theme, |ui| {
            settings_section_header(ui, tr(language, "highlight_section"), theme);
            let _ = settings_checkbox_tip(
                ui,
                &mut self.draft.filters.highlight_enabled,
                tr(language, "highlight_enable"),
                Some(tip(language, "tip_highlight_enable")),
                theme,
            );
            color_field(
                ui,
                tr(language, "highlight_color"),
                Some(tip(language, "tip_highlight_color")),
                &mut self.draft.filters.highlight_color,
                theme,
            );
            let kw_label = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let resp = ui.label(tr(language, "highlight_keywords"));
                    tooltip_badge(
                        ui,
                        tr(language, "tip_highlight_keywords_title"),
                        tr(language, "tip_highlight_keywords_desc"),
                        theme,
                    );
                    resp
                })
                .inner;
            rich_tooltip(
                &kw_label,
                tr(language, "tip_highlight_keywords_title"),
                tr(language, "tip_highlight_keywords_desc"),
            );
            let hi = ui.text_edit_singleline(&mut self.highlight_input);
            if hi.changed() {
                self.highlight_input = sanitize_ui_text(&self.highlight_input, 300);
            }
        });
        ui.add_space(8.0);
        if ui.button(tr(language, "save_filters")).clicked() {
            self.draft.filters.highlight_keywords = split_keywords(&self.highlight_input);
            self.draft.filters.clamp();
            self.draft.overlay.clamp();
            crate::config::save(FILTERS_CONFIG_FILE, &self.draft.filters);
            crate::config::save(OVERLAY_CONFIG_FILE, &self.draft.overlay);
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
            if out.len() >= 25 {
                break;
            }
        }
    }
    out
}

fn color_field(
    ui: &mut Ui,
    label: &str,
    tooltip: Option<(&str, &str)>,
    value: &mut String,
    theme: ThemePalette,
) {
    let mut rgb = hex_to_srgb(value);
    ui.horizontal(|ui| {
        ui.push_id(("color_field", label), |ui| {
            if ui.color_edit_button_srgb(&mut rgb).changed() {
                *value = srgb_to_hex(rgb);
            }
        });
        let resp = ui.label(label);
        if let Some((title, description)) = tooltip {
            rich_tooltip(&resp, title, description);
            tooltip_badge(ui, title, description, theme);
        }
        ui.label(RichText::new(value.clone()).monospace());
    });
}
