//! Links tab: saved chat/clip links with thumbnails and download actions.

use crate::app::{ControlUi, LinksFilter};
use crate::ui_common::{flat_button_sized, rich_tooltip, scrolled_region, tip, ThemePalette};
use crate::i18n::{tr, Lang};
use crate::links::{self, DownloadState, SavedLink};
use crate::model::AppHandle;
use crate::overlay::load_cached_clip_thumbnail;
use egui::{load::SizedTexture, Color32, Image, RichText, Ui};

impl ControlUi {
    pub(crate) fn links_tab(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang, theme: ThemePalette) {
        ui.heading(tr(language, "links_title"));
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            let all = ui.selectable_value(&mut self.links_filter, LinksFilter::All, tr(language, "links_all"));
            rich_tooltip(&all, tr(language, "tip_links_all_title"), tr(language, "tip_links_all_desc"));
            let clips = ui.selectable_value(
                &mut self.links_filter,
                LinksFilter::ClipsOnly,
                tr(language, "links_clips_only"),
            );
            rich_tooltip(&clips, tr(language, "tip_links_clips_only_title"), tr(language, "tip_links_clips_only_desc"));
            let clear = flat_button_sized(
                ui,
                "links_clear_btn",
                RichText::new(tr(language, "links_clear")).size(12.0),
                theme,
                egui::Vec2::ZERO,
            );
            rich_tooltip(&clear, tr(language, "tip_links_clear_title"), tr(language, "tip_links_clear_desc"));
            if clear.clicked() {
                links::clear_links(handle);
            }
            let folder = flat_button_sized(
                ui,
                "links_folder_btn",
                RichText::new(tr(language, "links_folder")).size(12.0),
                theme,
                egui::Vec2::ZERO,
            );
            rich_tooltip(&folder, tr(language, "tip_links_folder_title"), tr(language, "tip_links_folder_desc"));
            if folder.clicked() {
                links::open_clips_folder();
            }
        });
        ui.add_space(6.0);

        let snapshot: Vec<SavedLink> = {
            let state = handle.state();
            state
                .links
                .iter()
                .rev()
                .filter(|link| match self.links_filter {
                    LinksFilter::All => true,
                    LinksFilter::ClipsOnly => link.is_clip,
                })
                .cloned()
                .collect()
        };
        if snapshot.is_empty() {
            ui.label(RichText::new(tr(language, "links_empty")).color(theme.muted));
            return;
        }
        scrolled_region(ui, "links_list", 480.0, false, |ui| {
            for link in &snapshot {
                let badge_color = crate::overlay::hex_color(&link.user_color, theme.link);
                let badge_color = if theme.dark {
                    crate::overlay::readable_name_color(badge_color)
                } else {
                    crate::overlay::darken_for_light(badge_color)
                };
                // Every link card keeps identical left/right padding,
                // including the 1 px stroke, so the text never touches the
                // right border of a card when it wraps.
                let item_pad_x = 10.0_f32;
                let item_side = item_pad_x + 1.0;
                let item_width = (ui.available_width() - item_side * 2.0).max(0.0);
                egui::Frame::default()
                    .fill(theme.card_bg)
                    .stroke(egui::Stroke::new(1.0_f32, theme.card_border))
                    .corner_radius(6.0)
                    .inner_margin(egui::Margin::symmetric(item_pad_x as i8, 8))
                    .show(ui, |ui| {
                        ui.set_min_width(item_width);
                        ui.set_max_width(item_width);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            if !link.timestamp.is_empty() {
                                ui.label(
                                    RichText::new(format!("[{}]", link.timestamp))
                                        .small()
                                        .color(theme.muted),
                                );
                            }
                            egui::Frame::default()
                                .fill(badge_color)
                                .corner_radius(4.0)
                                .inner_margin(egui::Margin::symmetric(6, 1))
                                .show(ui, |ui| {
                                    let luminance = 0.299 * badge_color.r() as f32
                                        + 0.587 * badge_color.g() as f32
                                        + 0.114 * badge_color.b() as f32;
                                    let fg = if luminance < 140.0 {
                                        Color32::WHITE
                                    } else {
                                        Color32::from_rgb(26, 26, 26)
                                    };
                                    ui.label(RichText::new(&link.username).size(12.0).color(fg));
                                });
                            if link.is_clip {
                                ui.label(
                                    RichText::new("CLIP")
                                        .size(10.0)
                                        .strong()
                                        .color(theme.accent),
                                );
                            }
                        });
                        ui.add_space(3.0);
                        if let Some(slug) = link.clip_slug.as_deref() {
                            if !self.clip_thumbnails.contains_key(slug) {
                                if let Some(texture) = load_cached_clip_thumbnail(ui.ctx(), slug) {
                                    self.clip_thumbnails.insert(slug.to_owned(), texture);
                                }
                            }
                        }
                        ui.horizontal_top(|ui| {
                            if let Some(slug) = link.clip_slug.as_deref() {
                                if let Some(texture) = self.clip_thumbnails.get(slug) {
                                    ui.add(
                                        Image::new(SizedTexture::from_handle(texture))
                                            .fit_to_exact_size(egui::vec2(128.0, 72.0)),
                                    );
                                }
                            }
                            ui.vertical(|ui| {
                                let headline = link.title.as_deref().unwrap_or(&link.url);
                                ui.label(
                                    RichText::new(headline).size(12.5).color(theme.text),
                                );
                                if link.title.is_some() {
                                    ui.label(RichText::new(&link.url).small().color(theme.muted));
                                }
                            });
                        });
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            let open = flat_button_sized(
                                ui,
                                "link_open",
                                RichText::new(tr(language, "links_open")).size(12.0),
                                theme,
                                egui::Vec2::ZERO,
                            );
                            let (open_t, open_d) = tip(language, "tip_links_open");
                            rich_tooltip(&open, open_t, open_d);
                            if open.clicked() {
                                links::open_url_in_browser(&link.url);
                            }
                            if link.is_clip {
                                match &link.download_state {
                                    DownloadState::Idle => {
                                        let slug = link.clip_slug.as_deref().unwrap_or("");
                                        let dl = flat_button_sized(
                                            ui,
                                            "link_download",
                                            RichText::new(tr(language, "links_download")).size(12.0),
                                            theme,
                                            egui::Vec2::ZERO,
                                        );
                                        let (dl_t, dl_d) = tip(language, "tip_links_download");
                                        rich_tooltip(&dl, dl_t, dl_d);
                                        if dl.clicked() {
                                            links::start_download(
                                                handle,
                                                link.id,
                                                slug,
                                                link.title.as_deref().unwrap_or(slug),
                                            );
                                        }
                                    }
                                    DownloadState::Downloading => {
                                        ui.label(
                                            RichText::new(tr(language, "links_downloading"))
                                                .color(theme.muted),
                                        );
                                    }
                                    DownloadState::Done(path) => {
                                        ui.label(
                                            RichText::new(tr(language, "links_done"))
                                                .color(theme.ok_fg),
                                        );
                                        if ui.button(tr(language, "links_folder_btn")).clicked() {
                                            if let Some(parent) = path.parent() {
                                                links::open_folder(parent);
                                            } else {
                                                links::open_clips_folder();
                                            }
                                        }
                                    }
                                    DownloadState::Error(error) => {
                                        ui.label(
                                            RichText::new(format!(
                                                "{}: {}",
                                                tr(language, "links_error"),
                                                error
                                            ))
                                            .small()
                                            .color(Color32::from_rgb(220, 38, 38)),
                                        );
                                    }
                                }
                            }
                        });
                    });
                ui.add_space(6.0);
            }
        });
    }
}
