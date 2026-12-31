//! Settings tab: Appearance, Window & Monitor, Chat & Emotes, Colors, Language, Save/Reset.

use crate::app::{apply_overlay_geometry_now, config_signature, ControlUi};
use crate::ui_common::{
    choice_pair, flat_button_sized, settings_checkbox_tip, settings_color_row_tip,
    settings_row_tooltip, settings_section_header, settings_slider, tip, ThemePalette,
};
use crate::config::{
    AnimationMode, OverlayConfig, OverlaySide, APP_STATE_FILE, OVERLAY_CONFIG_FILE,
};
use crate::i18n::{tr, Lang};
use crate::log::{log as write_log, Level};
use crate::model::AppHandle;
use crate::theme;
use egui::{RichText, Ui, ViewportId};
use std::sync::atomic::Ordering;

impl ControlUi {
    fn apply_theme_choice(&mut self, handle: &AppHandle, name: &str) {
        let dark = theme::load_theme(name).dark;
        self.draft.app.dark_theme = dark;
        self.draft.app.theme_name = name.to_owned();
        if name.eq_ignore_ascii_case("dark") || name.eq_ignore_ascii_case("light") {
            theme::apply_theme(handle, dark);
        } else {
            #[cfg(windows)]
            crate::tray::apply_windows_theme(dark);
            theme::force_refresh_viewports(handle);
        }
    }

    pub(crate) fn settings_tab(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang, theme: ThemePalette) {
        ui.set_max_width(ui.available_width());
        ui.heading(tr(language, "settings_title"));
        ui.label(RichText::new(tr(language, "settings_hint")).size(11.5).color(theme.muted));
        ui.add_space(2.0);
        self.update_check_ui(ui, handle, language, theme);

        // ---- Appearance -------------------------------------------------
        settings_section_header(ui, tr(language, "appearance"), theme);

        // Single theme ComboBox: Dark / Light / any custom ./themes/*.json file.
        let picked_theme = settings_row_tooltip(
            ui,
            tr(language, "settings_theme"),
            Some(tip(language, "tip_settings_theme")),
            theme,
            |ui| {
            let current = self.draft.app.theme_name.clone();
            let mut names = theme::list_theme_names();
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&current)) {
                names.push(current.clone());
                names.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
            }
            let label_for = |name: &str| -> String {
                if name.eq_ignore_ascii_case("dark") {
                    tr(language, "theme_dark").to_owned()
                } else if name.eq_ignore_ascii_case("light") {
                    tr(language, "theme_light").to_owned()
                } else {
                    name.to_owned()
                }
            };
            let mut picked: Option<String> = None;
            egui::ComboBox::from_id_salt("settings_theme_combo")
                .width(ui.available_width())
                .selected_text(label_for(&current))
                .show_ui(ui, |ui| {
                    for name in &names {
                        if ui
                            .selectable_label(current.eq_ignore_ascii_case(name), label_for(name))
                            .clicked()
                        {
                            picked = Some(name.clone());
                        }
                    }
                });
            picked
        })
        .flatten();
        if let Some(name) = picked_theme {
            self.apply_theme_choice(handle, &name);
        }

        // Single message-animation ComboBox.
        let animation_key = match self.draft.app.animation_mode {
            AnimationMode::SlideFade => "anim_slide_fade",
            AnimationMode::PopScale => "anim_pop_scale",
            AnimationMode::FadeOnly => "anim_fade_only",
            AnimationMode::None => "anim_none",
        };
        let picked_anim = settings_row_tooltip(
            ui,
            tr(language, "settings_animation"),
            Some(tip(language, "tip_animation_mode")),
            theme,
            |ui| {
                let mut picked: Option<AnimationMode> = None;
                egui::ComboBox::from_id_salt("settings_anim_combo")
                    .width(ui.available_width())
                    .selected_text(tr(language, animation_key))
                    .show_ui(ui, |ui| {
                        for (mode, key) in [
                            (AnimationMode::SlideFade, "anim_slide_fade"),
                            (AnimationMode::PopScale, "anim_pop_scale"),
                            (AnimationMode::FadeOnly, "anim_fade_only"),
                            (AnimationMode::None, "anim_none"),
                        ] {
                            if ui
                                .selectable_label(self.draft.app.animation_mode == mode, tr(language, key))
                                .clicked()
                            {
                                picked = Some(mode);
                            }
                        }
                    });
                picked
            },
        )
        .flatten();
        if let Some(mode) = picked_anim {
            self.draft.app.animation_mode = mode;
        }

        // Frame rate segmented toggle.
        let _ = settings_row_tooltip(
            ui,
            tr(language, "frame_rate"),
            Some(tip(language, "tip_fps_30")),
            theme,
            |ui| {
            let fps_30 = self.draft.overlay.fps_30;
            let (pick_30, pick_60) = choice_pair(
                ui,
                "settings_frame_rate_toggle",
                ("30 FPS", fps_30),
                ("60 FPS", !fps_30),
                theme,
            );
            if pick_30 {
                self.draft.overlay.fps_30 = true;
            }
            if pick_60 {
                self.draft.overlay.fps_30 = false;
            }
        });

        // Uniform sliders: label left, slider + numeric value right, within right edge.
        let _ = settings_row_tooltip(
            ui,
            tr(language, "backdrop_opacity"),
            Some(tip(language, "tip_opacity")),
            theme,
            |ui| {
                settings_slider(ui, egui::Slider::new(&mut self.draft.overlay.opacity, 0.0..=1.0));
            },
        );
        let scale_changed = settings_row_tooltip(
            ui,
            tr(language, "overlay_scale"),
            Some(tip(language, "tip_overlay_scale")),
            theme,
            |ui| {
                settings_slider(ui, egui::Slider::new(&mut self.draft.overlay.ui_scale, 0.75..=1.50))
                    .changed()
            },
        )
        .unwrap_or(false);
        if scale_changed {
            self.geometry_slider_changed = true;
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
        let _ = settings_row_tooltip(
            ui,
            tr(language, "font_size"),
            Some(tip(language, "tip_font_size")),
            theme,
            |ui| {
                settings_slider(ui, egui::Slider::new(&mut self.draft.overlay.font_size, 6..=72));
            },
        );
        let _ = settings_row_tooltip(
            ui,
            tr(language, "max_messages"),
            Some(tip(language, "tip_max_messages")),
            theme,
            |ui| {
                settings_slider(ui, egui::Slider::new(&mut self.draft.overlay.max_messages, 10..=500));
            },
        );
        let _ = settings_row_tooltip(
            ui,
            tr(language, "emote_size"),
            Some(tip(language, "tip_emote_size")),
            theme,
            |ui| {
                settings_slider(ui, egui::Slider::new(&mut self.draft.overlay.emote_size, 14..=48));
            },
        );

        // ---- Window & Monitor -------------------------------------------
        settings_section_header(ui, tr(language, "window_monitor_section"), theme);

        let mut overlay_visible = handle.overlay_visible.load(Ordering::Relaxed);
        if settings_checkbox_tip(
            ui,
            &mut overlay_visible,
            tr(language, "show_overlay"),
            Some(tip(language, "tip_show_overlay")),
            theme,
        ) {
            handle.overlay_visible.store(overlay_visible, Ordering::Relaxed);
            self.draft.overlay.overlay_visible = overlay_visible;
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
        if settings_checkbox_tip(
            ui,
            &mut self.draft.overlay.overlay_unlocked,
            tr(language, "overlay_unlock_control"),
            Some(tip(language, "tip_overlay_unlock_control")),
            theme,
        ) {
            let unlocked = self.draft.overlay.overlay_unlocked;
            // Unlocking enables mouse interaction; locking restores click-through.
            let click_through = !unlocked;
            self.draft.overlay.click_through = click_through;
            handle.click_through.store(click_through, Ordering::Relaxed);
            crate::tray::set_overlay_unlocked(unlocked);
            if let Ok(mut state) = handle.state.lock() {
                state.overlay.overlay_unlocked = unlocked;
                state.overlay.click_through = click_through;
            }
            ui.ctx().request_repaint_of(ViewportId::ROOT);
            ui.ctx().request_repaint();
        }

        let _ = settings_row_tooltip(
            ui,
            tr(language, "overlay_side"),
            Some(tip(language, "tip_overlay_side")),
            theme,
            |ui| {
            let mut side = self.draft.overlay.overlay_side;
            let (pick_left, pick_right) = choice_pair(
                ui,
                "settings_overlay_side_toggle",
                (tr(language, "side_left"), side == OverlaySide::Left),
                (tr(language, "side_right"), side == OverlaySide::Right),
                theme,
            );
            if pick_left {
                side = OverlaySide::Left;
            }
            if pick_right {
                side = OverlaySide::Right;
            }
            self.draft.overlay.overlay_side = side;
        });

        let picked_monitor = settings_row_tooltip(
            ui,
            tr(language, "monitor"),
            Some(tip(language, "tip_monitor")),
            theme,
            |ui| {
            let total = ui.available_width();
            let gap = 6.0;
            let refresh_w = (total * 0.28)
                .clamp(58.0, 90.0)
                .min((total - gap - 60.0).max(48.0));
            let combo_w = (total - gap - refresh_w).max(60.0);
            // Cached physical-monitor scan, primary first ("Monitor 1").
            let monitors = crate::win32::monitors();
            let selected_index = self.draft.overlay.monitor_index;
            let monitor_label = |index: usize, resolution: &str| {
                format!("{} {} ({})", tr(language, "monitor"), index, resolution)
            };
            let selected_text = if selected_index == 0 {
                tr(language, "monitor_primary").to_owned()
            } else {
                monitors
                    .iter()
                    .find(|monitor| monitor.index == selected_index)
                    .map(|monitor| monitor_label(monitor.index, &monitor.resolution()))
                    .unwrap_or_else(|| tr(language, "monitor_primary").to_owned())
            };
            let mut picked: Option<usize> = None;
            ui.spacing_mut().item_spacing = egui::vec2(gap, 0.0);
            ui.spacing_mut().button_padding = egui::vec2(5.0, 4.0);
            egui::ComboBox::from_id_salt("overlay_monitor_combo")
                .width(combo_w)
                .selected_text(selected_text)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_value(
                            &mut self.draft.overlay.monitor_index,
                            0,
                            tr(language, "monitor_primary"),
                        )
                        .changed()
                    {
                        picked = Some(0);
                    }
                    for monitor in &monitors {
                        let label = monitor_label(monitor.index, &monitor.resolution());
                        let response = ui
                            .selectable_value(
                                &mut self.draft.overlay.monitor_index,
                                monitor.index,
                                label,
                            )
                            .on_hover_text(&monitor.device);
                        if response.changed() {
                            picked = Some(monitor.index);
                        }
                    }
                });
            // Compact re-scan for plug/unplug events; the button width is
            // proportional to the right column so it never clips.
            let refresh_text = if refresh_w >= 84.0 {
                format!("\u{21BB} {}", tr(language, "refresh"))
            } else {
                "\u{21BB}".to_owned()
            };
            if flat_button_sized(
                ui,
                "overlay_monitor_refresh",
                RichText::new(refresh_text).size(11.5).color(theme.link),
                theme,
                egui::vec2(refresh_w, 22.0),
            )
            .clicked()
            {
                let fresh = crate::win32::refresh_monitors();
                let mut index = self.draft.overlay.monitor_index;
                if index != 0 && !fresh.iter().any(|monitor| monitor.index == index) {
                    index = 0;
                }
                picked = Some(index);
            }
            picked
        })
        .flatten();
        if let Some(index) = picked_monitor {
            self.draft.overlay.monitor_index = index;
            if let Ok(mut state) = handle.state.lock() {
                state.overlay.monitor_index = index;
            }
            if handle.overlay_visible.load(Ordering::Relaxed) {
                apply_overlay_geometry_now(ui.ctx(), &self.draft.overlay);
            }
        }

        let mut click_through = handle.click_through.load(Ordering::Relaxed);
        if settings_checkbox_tip(
            ui,
            &mut click_through,
            tr(language, "click_through"),
            Some(tip(language, "tip_click_through")),
            theme,
        ) {
            let unlocked = !click_through;
            handle.click_through.store(click_through, Ordering::Relaxed);
            self.draft.overlay.click_through = click_through;
            self.draft.overlay.overlay_unlocked = unlocked;
            crate::tray::set_overlay_unlocked(unlocked);
            if let Ok(mut state) = handle.state.lock() {
                state.overlay.click_through = click_through;
                state.overlay.overlay_unlocked = unlocked;
            }
            ui.ctx().request_repaint_of(ViewportId::ROOT);
            ui.ctx().request_repaint();
        }

        // ---- Chat & Emotes ----------------------------------------------
        settings_section_header(ui, tr(language, "chat_emotes_section"), theme);
        let _ = settings_checkbox_tip(
            ui,
            &mut self.draft.overlay.bg_enabled,
            tr(language, "show_bg"),
            Some(tip(language, "tip_show_bg")),
            theme,
        );
        let _ = settings_checkbox_tip(
            ui,
            &mut self.draft.overlay.high_quality_emotes,
            tr(language, "high_quality_emotes"),
            Some(tip(language, "tip_high_quality_emotes")),
            theme,
        );
        let _ = settings_checkbox_tip(
            ui,
            &mut self.draft.overlay.animate_emotes,
            tr(language, "animate_emotes"),
            Some(tip(language, "tip_animate_emotes")),
            theme,
        );
        let _ = settings_checkbox_tip(
            ui,
            &mut self.draft.overlay.twitch_builtin_gifs,
            tr(language, "twitch_builtin_gifs"),
            Some(tip(language, "tip_twitch_builtin_gifs")),
            theme,
        );
        // Colorful inline Unicode emojis (Twemoji PNGs) vs. plain text glyphs.
        let _ = settings_checkbox_tip(
            ui,
            &mut self.draft.overlay.graphical_emojis,
            tr(language, "graphical_emojis"),
            Some(tip(language, "tip_graphical_emojis")),
            theme,
        );
        let _ = settings_checkbox_tip(
            ui,
            &mut self.draft.overlay.card_side_gradient,
            tr(language, "card_side_gradient"),
            Some(tip(language, "tip_card_side_gradient")),
            theme,
        );
        let _ = settings_checkbox_tip(
            ui,
            &mut self.draft.overlay.safe_emote_fallback,
            tr(language, "safe_emote_fallback"),
            Some(tip(language, "tip_safe_emote_fallback")),
            theme,
        );
        let _ = settings_checkbox_tip(
            ui,
            &mut self.draft.overlay.keep_reply_mention,
            tr(language, "keep_reply_mention"),
            Some(tip(language, "tip_keep_reply_mention")),
            theme,
        );
        let _ = settings_checkbox_tip(
            ui,
            &mut self.draft.overlay.show_timestamps,
            tr(language, "show_timestamps"),
            Some(tip(language, "tip_show_timestamps")),
            theme,
        );
        let _ = settings_checkbox_tip(
            ui,
            &mut self.draft.overlay.viewer_media_enabled,
            tr(language, "viewer_media"),
            Some(tip(language, "tip_viewer_media")),
            theme,
        );
        let _ = settings_checkbox_tip(
            ui,
            &mut self.draft.app.show_events,
            tr(language, "show_events"),
            Some(tip(language, "tip_show_events")),
            theme,
        );
        let _ = settings_checkbox_tip(
            ui,
            &mut self.draft.app.censor_enabled,
            tr(language, "censor"),
            Some(tip(language, "tip_censor")),
            theme,
        );
        let _ = settings_checkbox_tip(
            ui,
            &mut self.draft.app.auto_translate,
            tr(language, "auto_translate"),
            Some(tip(language, "tip_auto_translate")),
            theme,
        );

        // ---- Colors -----------------------------------------------------
        settings_section_header(ui, tr(language, "colors_section"), theme);
        settings_color_row_tip(
            ui,
            tr(language, "text_color"),
            Some(tip(language, "tip_text_color")),
            &mut self.draft.overlay.text_color,
            theme,
        );
        settings_color_row_tip(
            ui,
            tr(language, "bg_color"),
            Some(tip(language, "tip_bg_color")),
            &mut self.draft.overlay.bg_color,
            theme,
        );
        settings_color_row_tip(
            ui,
            tr(language, "translation_color"),
            Some(tip(language, "tip_translation_color")),
            &mut self.draft.overlay.translation_color,
            theme,
        );

        // ---- Language ---------------------------------------------------
        settings_section_header(ui, tr(language, "language_section"), theme);
        let lang_is_ru = self.draft.app.language != "en";
        let (pick_ru, pick_en) = choice_pair(
            ui,
            "settings_language_toggle",
            (tr(language, "lang_ru"), lang_is_ru),
            (tr(language, "lang_en"), !lang_is_ru),
            theme,
        );
        if pick_ru {
            self.draft.app.language = "ru".to_owned();
        }
        if pick_en {
            self.draft.app.language = "en".to_owned();
        }

        // ---- Bottom actions: equal left/right alignment ------------------
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(8.0);
        ui.columns(2, |cols| {
            let w0 = cols[0].available_width();
            let w1 = cols[1].available_width();
            let mut do_save = false;
            let mut do_reset = false;
            if flat_button_sized(
                &mut cols[0],
                "settings_save",
                RichText::new(tr(language, "save")).size(12.5),
                theme,
                egui::vec2(w0, 30.0),
            )
            .clicked()
            {
                do_save = true;
            }
            if flat_button_sized(
                &mut cols[1],
                "settings_reset",
                RichText::new(tr(language, "reset")).size(12.5).color(theme.muted),
                theme,
                egui::vec2(w1, 30.0),
            )
            .clicked()
            {
                do_reset = true;
            }
            if do_save {
                self.draft.overlay.clamp();
                self.draft.app.clamp();
                crate::config::save(OVERLAY_CONFIG_FILE, &self.draft.overlay);
                crate::config::save(APP_STATE_FILE, &self.draft.app);
                self.last_saved_signature = Some(config_signature(&self.draft));
                self.last_saved_overlay_visible = handle.overlay_visible.load(Ordering::Relaxed);
                self.last_saved_click_through = handle.click_through.load(Ordering::Relaxed);
                write_log(&handle.logs, Level::Info, "settings saved");
                self.set_status(tr(language, "saved_status"));
            }
            if do_reset {
                self.draft.overlay = OverlayConfig::default();
                write_log(&handle.logs, Level::Info, "overlay settings reset");
                self.set_status(tr(language, "log_settings_reset"));
            }
        });
    }
}
