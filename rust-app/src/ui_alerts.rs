//! Alerts tab: alert list, editor, preview/test and field synchronization.

use crate::app::{config_signature, sanitize_ui_text, split_keywords, ControlUi};
use crate::ui_common::{
    scrolled_region, settings_row, settings_slider, ThemePalette,
};
use crate::config::{AlertConfig, ALERTS_CONFIG_FILE};
use crate::i18n::{tr, Lang};
use crate::model::{AppHandle, ControlCommand, UiEvent};
use egui::Ui;

impl ControlUi {
    pub(crate) fn alerts_tab(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang, theme: ThemePalette) {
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

    pub(crate) fn sync_alert_fields(&mut self) {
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
