//! Alerts tab: global settings card, alert list and dedicated editor.

use crate::app::{config_signature, sanitize_ui_text, split_keywords, ControlUi};
use crate::config::{AlertConfig, AlertPermission, ALERTS_CONFIG_FILE};
use crate::i18n::{tr, Lang};
use crate::model::{AppHandle, ControlCommand, UiEvent};
use crate::ui_common::{
    alert_permission_combo, elevated_card, flat_button, flat_button_sized, permission_label,
    scrolled_region, settings_checkbox, settings_row, settings_section_header, settings_slider,
    ThemePalette,
};
use egui::{RichText, Ui};

impl ControlUi {
    pub(crate) fn alerts_tab(
        &mut self,
        ui: &mut Ui,
        handle: &AppHandle,
        language: Lang,
        theme: ThemePalette,
    ) {
        ui.heading(tr(language, "alerts_title"));
        ui.label(RichText::new(tr(language, "alerts_hint")).size(11.5).color(theme.muted));
        ui.add_space(6.0);

        // ---- Global settings card ---------------------------------------
        elevated_card(ui, theme, |ui| {
            if settings_checkbox(
                ui,
                &mut self.draft.alerts.enabled,
                tr(language, "alerts_enable"),
                theme,
            ) {
                self.save_alerts_config();
            }
            ui.add_space(4.0);
            let _ = settings_row(ui, tr(language, "global_cooldown"), theme, |ui| {
                settings_slider(ui, egui::Slider::new(&mut self.draft.alerts.cooldown, 0..=300))
                    .changed()
            });
            let picked = settings_row(ui, tr(language, "global_permission"), theme, |ui| {
                alert_permission_combo(
                    ui,
                    "alerts_global_permission",
                    self.draft.alerts.global_alert_permission,
                    language,
                )
            })
            .flatten();
            if let Some(permission) = picked {
                self.draft.alerts.global_alert_permission = permission;
                self.save_alerts_config();
            }
        });
        ui.add_space(10.0);

        // ---- Split workspace: list | editor ------------------------------
        let row_width = ui.available_width();
        let column_gap = 10.0;
        let list_width = (row_width * 0.40)
            .clamp(140.0, 220.0)
            .min((row_width - column_gap - 170.0).max(130.0));
        let editor_width = (row_width - list_width - column_gap).max(150.0);
        let workspace_height = 390.0;

        ui.allocate_ui_with_layout(
            egui::vec2(row_width, workspace_height),
            egui::Layout::left_to_right(egui::Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(column_gap, 0.0);

                ui.allocate_ui_with_layout(
                    egui::vec2(list_width, workspace_height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(list_width);
                        ui.set_max_width(list_width);
                        elevated_card(ui, theme, |ui| {
                            ui.label(
                                RichText::new(tr(language, "alerts_list_title"))
                                    .size(13.0)
                                    .strong()
                                    .color(theme.accent),
                            );
                            ui.add_space(6.0);
                            if flat_button(
                                ui,
                                "alerts_new",
                                RichText::new(tr(language, "alerts_new"))
                                    .size(12.0)
                                    .color(theme.accent_text),
                                theme,
                            )
                            .clicked()
                            {
                                self.selected_alert = None;
                                self.synced_alert = None;
                            }
                            ui.add_space(6.0);
                            ui.separator();
                            scrolled_region(ui, "alerts_list", workspace_height - 108.0, false, |ui| {
                                if self.draft.alerts.alerts.is_empty() {
                                    ui.label(
                                        RichText::new(tr(language, "alert_empty"))
                                            .size(12.0)
                                            .color(theme.muted),
                                    );
                                }
                                let mut picked: Option<usize> = None;
                                for (index, alert) in self.draft.alerts.alerts.iter().enumerate() {
                                    let selected = self.selected_alert == Some(index);
                                    let title = if alert.label.is_empty() {
                                        format!("{} #{}", tr(language, "alert"), index + 1)
                                    } else {
                                        alert.label.clone()
                                    };
                                    let preview = if alert.keywords.is_empty() {
                                        "\u{2026}".to_owned()
                                    } else {
                                        alert.keywords.join(", ")
                                    };
                                    let badge = format!(
                                        "{} \u{00B7} {}s",
                                        permission_label(alert.permission, language),
                                        alert.cooldown_sec
                                    );
                                    ui.push_id(index, |ui| {
                                        let response = egui::Frame::default()
                                            .fill(if selected {
                                                theme.button_active
                                            } else {
                                                theme.button_inactive
                                            })
                                            .stroke(egui::Stroke::new(
                                                1.0_f32,
                                                if selected {
                                                    theme.accent
                                                } else {
                                                    theme.card_border
                                                },
                                            ))
                                            .corner_radius(6.0)
                                            .inner_margin(egui::Margin::symmetric(8, 6))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                let header = ui
                                                    .selectable_label(
                                                        false,
                                                        RichText::new(title)
                                                            .size(12.5)
                                                            .strong()
                                                            .color(theme.text),
                                                    )
                                                    .clicked();
                                                ui.label(
                                                    RichText::new(truncate_preview(&preview, 42))
                                                        .size(11.0)
                                                        .color(theme.muted),
                                                );
                                                ui.label(
                                                    RichText::new(badge)
                                                        .size(10.5)
                                                        .color(if selected {
                                                            theme.accent
                                                        } else {
                                                            theme.muted
                                                        }),
                                                );
                                                header
                                            });
                                        if response.inner {
                                            picked = Some(index);
                                        }
                                    });
                                    ui.add_space(4.0);
                                }
                                if let Some(index) = picked {
                                    self.selected_alert = Some(index);
                                    self.synced_alert = None;
                                }
                            });
                        });
                    },
                );

                ui.allocate_ui_with_layout(
                    egui::vec2(editor_width, workspace_height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(editor_width);
                        ui.set_max_width(editor_width);
                        elevated_card(ui, theme, |ui| {
                            let title = match self.selected_alert {
                                Some(index) => self
                                    .draft
                                    .alerts
                                    .alerts
                                    .get(index)
                                    .map(|alert| {
                                        format!(
                                            "{}: {}",
                                            tr(language, "alert"),
                                            if alert.label.is_empty() {
                                                format!("#{}", index + 1)
                                            } else {
                                                alert.label.clone()
                                            }
                                        )
                                    })
                                    .unwrap_or_else(|| tr(language, "alerts_editor_new").to_owned()),
                                None => tr(language, "alerts_editor_new").to_owned(),
                            };
                            settings_section_header(ui, &title, theme);

                            let _ = settings_row(ui, tr(language, "keywords"), theme, |ui| {
                                let w = ui.available_width();
                                ui.add_sized(
                                    egui::vec2(w, 22.0),
                                    egui::TextEdit::singleline(&mut self.alert_keywords_input)
                                        .hint_text(tr(language, "alert_keywords_hint")),
                                )
                            });
                            let _ = settings_row(ui, tr(language, "alert_label"), theme, |ui| {
                                let w = ui.available_width();
                                ui.add_sized(
                                    egui::vec2(w, 22.0),
                                    egui::TextEdit::singleline(&mut self.alert_label_input),
                                )
                            });

                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(tr(language, "alert_image"))
                                    .size(12.5)
                                    .color(theme.text),
                            );
                            let w = ui.available_width();
                            let browse_w = 72.0_f32.min(w * 0.34);
                            let input_w = (w - browse_w - 6.0).max(40.0);
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                            ui.horizontal(|ui| {
                                let img = ui.add_sized(
                                    egui::vec2(input_w, 22.0),
                                    egui::TextEdit::singleline(&mut self.alert_image_input),
                                );
                                if img.changed() {
                                    self.alert_image_input =
                                        sanitize_ui_text(&self.alert_image_input, 512);
                                }
                                if flat_button(
                                    ui,
                                    "alerts_browse",
                                    RichText::new(tr(language, "browse"))
                                        .size(11.5)
                                        .color(theme.link),
                                    theme,
                                )
                                .clicked()
                                {
                                    if let Some(path) = crate::file_picker::pick_alert_image() {
                                        self.alert_image_input = path;
                                        self.set_status(tr(language, "browse_hint"));
                                    }
                                }
                            });

                            ui.add_space(4.0);
                            let picked_perm = settings_row(ui, tr(language, "permission"), theme, |ui| {
                                alert_permission_combo(
                                    ui,
                                    "alerts_editor_permission",
                                    self.alert_permission,
                                    language,
                                )
                            })
                            .flatten();
                            if let Some(permission) = picked_perm {
                                self.alert_permission = permission;
                            }

                            let _ = settings_row(
                                ui,
                                tr(language, "per_alert_cooldown"),
                                theme,
                                |ui| {
                                    settings_slider(
                                        ui,
                                        egui::Slider::new(&mut self.alert_cooldown_sec, 0..=300),
                                    );
                                },
                            );
                            let _ = settings_row(ui, tr(language, "alert_duration"), theme, |ui| {
                                settings_slider(
                                    ui,
                                    egui::Slider::new(&mut self.alert_duration_ms, 500..=60_000)
                                        .step_by(100.0),
                                );
                            });

                            ui.add_space(8.0);
                            ui.separator();
                            ui.add_space(6.0);
                            let mut do_save = false;
                            let mut do_test = false;
                            let mut do_delete = false;
                            ui.columns(3, |cols| {
                                let width0 = cols[0].available_width();
                                if flat_button_sized(
                                    &mut cols[0],
                                    "alerts_save",
                                    RichText::new(tr(language, "alert_save"))
                                        .size(11.5)
                                        .color(theme.accent_text),
                                    theme,
                                    egui::vec2(width0, 26.0),
                                )
                                .clicked()
                                {
                                    do_save = true;
                                }
                                let width1 = cols[1].available_width();
                                if flat_button_sized(
                                    &mut cols[1],
                                    "alerts_test",
                                    RichText::new(tr(language, "alert_test"))
                                        .size(11.5)
                                        .color(theme.text),
                                    theme,
                                    egui::vec2(width1, 26.0),
                                )
                                .clicked()
                                {
                                    do_test = true;
                                }
                                let width2 = cols[2].available_width();
                                if flat_button_sized(
                                    &mut cols[2],
                                    "alerts_delete",
                                    RichText::new(tr(language, "alert_delete"))
                                        .size(11.5)
                                        .color(theme.text),
                                    theme,
                                    egui::vec2(width2, 26.0),
                                )
                                .clicked()
                                {
                                    do_delete = true;
                                }
                            });
                            if do_save {
                                self.commit_alert(language);
                            }
                            if do_test {
                                let index = self.selected_alert.unwrap_or(0);
                                handle.send_event(UiEvent::Alert { index, bytes: None, token: 0 });
                                let url = self.alert_image_input.trim().to_owned();
                                if !url.is_empty() {
                                    handle.send_command(ControlCommand::FetchAlert {
                                        index,
                                        url,
                                        token: 0,
                                    });
                                }
                                self.set_status(tr(language, "test_alert_hint"));
                            }
                            if do_delete {
                                if let Some(index) = self.selected_alert {
                                    if index < self.draft.alerts.alerts.len() {
                                        self.draft.alerts.alerts.remove(index);
                                        self.selected_alert = None;
                                        self.synced_alert = None;
                                        self.save_alerts_config();
                                        self.set_status(tr(language, "alert_deleted"));
                                    }
                                }
                            }
                        });
                    },
                );
            },
        );
    }

    fn save_alerts_config(&mut self) {
        self.draft.alerts.clamp();
        crate::config::save(ALERTS_CONFIG_FILE, &self.draft.alerts);
        self.last_saved_signature = Some(config_signature(&self.draft));
    }

    fn commit_alert(&mut self, language: Lang) {
        let mut keywords = split_keywords(&self.alert_keywords_input);
        for keyword in &mut keywords {
            if keyword.len() > 100 {
                keyword.truncate(100);
            }
        }
        keywords.truncate(50);
        let mut image_url = self.alert_image_input.trim().to_owned();
        image_url.truncate(4096);
        let mut label = if self.alert_label_input.trim().is_empty() {
            tr(language, "alert").to_owned()
        } else {
            self.alert_label_input.trim().to_owned()
        };
        label.truncate(64);
        let alert = AlertConfig {
            keywords,
            image_url,
            label,
            duration: self.alert_duration_ms.clamp(500, 60_000),
            cooldown_sec: self.alert_cooldown_sec.clamp(0, 300),
            permission: self.alert_permission,
        };
        let index = match self.selected_alert {
            Some(index) if index < self.draft.alerts.alerts.len() => {
                self.draft.alerts.alerts[index] = alert;
                index
            }
            _ => {
                if self.draft.alerts.alerts.len() >= 64 {
                    return;
                }
                self.draft.alerts.alerts.push(alert);
                self.draft.alerts.alerts.len() - 1
            }
        };
        self.selected_alert = Some(index);
        self.synced_alert = Some(index);
        self.save_alerts_config();
        self.set_status(tr(language, "alert_added"));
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
                self.alert_permission = alert.permission;
                self.alert_cooldown_sec = alert.cooldown_sec;
                self.alert_duration_ms = alert.duration;
                return;
            }
        }
        self.alert_keywords_input.clear();
        self.alert_image_input.clear();
        self.alert_label_input.clear();
        self.alert_permission = AlertPermission::default();
        self.alert_cooldown_sec = 0;
        self.alert_duration_ms = 4000;
    }
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars {
        text.to_owned()
    } else {
        let mut out: String = chars[..max_chars.saturating_sub(1)].iter().collect();
        out.push('\u{2026}');
        out
    }
}
