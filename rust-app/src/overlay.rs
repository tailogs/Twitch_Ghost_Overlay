//! Transparent overlay rendering and texture management.

use crate::config::{AlertsConfig, OverlayConfig};
use crate::i18n::{fmt, tr, Lang};
use crate::model::{ChatMessage, SystemStyle, UiEvent};
use egui::load::SizedTexture;
use egui::{Color32, Context, FontId, Image, RichText, TextureHandle, TextureOptions, Ui};
use image::AnimationDecoder;
use std::collections::HashMap;
use std::io::Cursor;
use std::time::{Duration, Instant};

enum OverlayEntry {
    Chat(ChatMessage),
    System {
        text: String,
        style: SystemStyle,
    },
    Translation {
        original: String,
        translated: String,
        name_color: String,
    },
}

#[derive(Clone)]
struct EmoteFrame {
    texture: TextureHandle,
    delay: Duration,
}

#[derive(Clone)]
struct EmoteAnim {
    frames: Vec<EmoteFrame>,
    total: Duration,
}

pub struct OverlayView {
    entries: Vec<OverlayEntry>,
    emotes: HashMap<String, EmoteAnim>,
    alert_images: HashMap<usize, TextureHandle>,
    active_alert: Option<(usize, Instant)>,
}

impl OverlayView {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            emotes: HashMap::new(),
            alert_images: HashMap::new(),
            active_alert: None,
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.active_alert = None;
    }

    pub fn has_animated_emotes(&self) -> bool {
        // True only when an animated emote is referenced by a currently visible chat message.
        for entry in &self.entries {
            if let OverlayEntry::Chat(msg) = entry {
                for (_, _, id) in &msg.emotes {
                    if let Some(anim) = self.emotes.get(id) {
                        if anim.frames.len() > 1 {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    pub fn apply_event(
        &mut self,
        ctx: &Context,
        event: UiEvent,
        max_messages: usize,
        language: Lang,
    ) {
        match event {
            UiEvent::Chat(message) => {
                self.entries.push(OverlayEntry::Chat(message));
                self.trim(max_messages);
            }
            UiEvent::System { text, style } => {
                self.entries.push(OverlayEntry::System { text, style });
                self.trim(max_messages);
            }
            UiEvent::Translation {
                original,
                translated,
                name_color,
            } => {
                self.entries.push(OverlayEntry::Translation {
                    original,
                    translated,
                    name_color,
                });
                self.trim(max_messages);
            }
            UiEvent::Clear => {
                self.entries.clear();
                self.active_alert = None;
            }
            UiEvent::Delete { id } => {
                self.entries.retain(|entry| match entry {
                    OverlayEntry::Chat(message) => message.id.as_deref() != Some(id.as_str()),
                    _ => true,
                });
            }
            UiEvent::Alert { index, bytes } => {
                self.active_alert = Some((index, Instant::now()));
                if let Some(bytes) = bytes {
                    if let Some(texture) = load_texture(ctx, format!("alert_{}", index), &bytes) {
                        self.alert_images.insert(index, texture);
                    }
                }
            }
            UiEvent::Emote { id, bytes } => {
                if !self.emotes.contains_key(&id) {
                    if let Some(anim) = load_emote_anim(ctx, &format!("emote_{}", id), &bytes) {
                        self.emotes.insert(id, anim);
                    }
                }
            }
            UiEvent::Status { connected, connecting, channel } => {
                let channel_name = channel.unwrap_or_else(|| "=".to_owned());
                let (text, style) = match (connected, connecting) {
                    (true, _) => (
                        fmt(language, "ov_status_connected", &[&channel_name]),
                        SystemStyle::Connect,
                    ),
                    (false, true) => (tr(language, "ov_status_connecting").to_owned(), SystemStyle::Warn),
                    (false, false) => (tr(language, "ov_status_disconnected").to_owned(), SystemStyle::Info),
                };
                self.entries.push(OverlayEntry::System { text, style });
                self.trim(max_messages);
            }
            UiEvent::UpdateStatus { .. } => {
                // Handled by control panel.
            }
            UiEvent::Fatal(text) => {
                self.entries.push(OverlayEntry::System {
                    text,
                    style: SystemStyle::Error,
                });
                self.trim(max_messages);
            }
        }
    }

    fn trim(&mut self, max_messages: usize) {
        let limit = max_messages.clamp(10, 500);
        while self.entries.len() > limit {
            self.entries.remove(0);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, config: &OverlayConfig, alerts: &AlertsConfig) {
        let rect = ui.max_rect();
        if config.bg_enabled {
            let bg = hex_color(&config.bg_color, Color32::from_gray(10));
            let bg = Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 220);
            ui.painter().rect_filled(rect.shrink(1.0), 4.0, bg);
        }

        let font = FontId::monospace(config.font_size.clamp(6, 72) as f32);
        let text_color = hex_color(&config.text_color, Color32::WHITE);

        // Inner padding prevents text from touching/clipping at window edges.
        let content_rect = rect.shrink2(egui::vec2(12.0, 8.0));
        let mut content_ui = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));
        content_ui.set_clip_rect(content_rect);
        // Bottom-up layout keeps newest messages pinned to the bottom and prevents
        // wrapped/translation lines from being clipped by fixed line-height math.
        content_ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.set_width(content_rect.width());
            for entry in self.entries.iter().rev() {
                // Stop rendering once we are above the visible area.
                if ui.available_height() <= 0.0 {
                    break;
                }
                match entry {
                    OverlayEntry::Chat(message) => {
                        self.draw_chat(ui, message, config, font.clone(), text_color);
                    }
                    OverlayEntry::System { text, style } => {
                        let (icon, color, tint) = style.visuals();
                        let color = hex_color(color, Color32::WHITE);
                        if style.is_framed() {
                            let tint = tint.unwrap_or("#101010");
                            let tint = hex_color(tint, Color32::from_gray(16));
                            let row = ui.available_rect_before_wrap();
                            let row_height = ui.text_style_height(&egui::TextStyle::Body).max(font.size + 6.0);
                            let row = egui::Rect::from_min_size(
                                egui::pos2(row.min.x, row.max.y - row_height - 2.0),
                                egui::vec2(row.width(), row_height + 2.0),
                            );
                            ui.painter().rect_filled(row, 3.0, tint);
                        }
                        ui.label(
                            RichText::new(format!("{} {}", icon, text))
                                .font(font.clone())
                                .color(color),
                        );
                    }
                    OverlayEntry::Translation {
                        original,
                        translated,
                        name_color,
                    } => {
                        let name_color = readable_name_color(hex_color(
                            name_color,
                            Color32::from_rgb(180, 140, 255),
                        ));
                        let tr_color = hex_color(
                            &config.translation_color,
                            Color32::from_rgb(68, 221, 255),
                        );
                        let same = translated.trim() == original.trim() || translated.trim().is_empty();
                        // Bottom-up layout: add translation first (rendered lower), then original above it.
                        // This guarantees no overlap and includes both heights in layout.
                        if !same {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(translated.clone())
                                        .font(font.clone())
                                        .color(tr_color),
                                )
                                .wrap(),
                            );
                            ui.add_space(2.0);
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(if same { original.clone() } else { format!("{}  ->", original) })
                                    .font(font.clone())
                                    .color(name_color),
                            )
                            .wrap(),
                        );
                    }
                }
                ui.add_space(2.0);
            }
        });

        self.draw_alert(ui, config, alerts);
    }

    fn draw_chat(
        &self,
        ui: &mut Ui,
        message: &ChatMessage,
        config: &OverlayConfig,
        font: FontId,
        text_color: Color32,
    ) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if config.show_timestamps && !message.timestamp.is_empty() {
                ui.label(
                    RichText::new(format!("[{}]", message.timestamp))
                        .font(font.clone())
                        .color(Color32::from_gray(130)),
                );
            }
            if let Some(badge) = message.badge.as_deref() {
                ui.label(RichText::new(badge.to_owned()).font(font.clone()));
            }
            let name_color = readable_name_color(hex_color(
                &message.name_color,
                Color32::from_rgb(180, 140, 255),
            ));
            // No white/opaque background fill and no blur/shadow behind usernames.
            ui.label(
                RichText::new(format!("{}:", message.display_name))
                    .font(font.clone())
                    .color(name_color),
            );

            let body_color = if message.is_highlighted {
                hex_color(&config.translation_color, Color32::YELLOW)
            } else {
                text_color
            };
            self.draw_message_text(ui, message, config, font.clone(), body_color);

            if let Some(response) = &message.command_response {
                ui.label(
                    RichText::new(response.clone())
                        .font(font.clone())
                        .color(Color32::from_rgb(255, 210, 120)),
                );
            }
        });
        // Censored ranges are already rendered as block characters by the
        // sanitizer; the metadata is kept for future per-fragment styling.
        let _ = &message.censored;
    }

    fn draw_message_text(
        &self,
        ui: &mut Ui,
        message: &ChatMessage,
        config: &OverlayConfig,
        font: FontId,
        color: Color32,
    ) {
        if message.emotes.is_empty() {
            ui.label(RichText::new(message.text.clone()).font(font).color(color));
            return;
        }
        let chars: Vec<char> = message.text.chars().collect();
        let mut cursor = 0usize;
        let size = config.emote_size.clamp(14, 48) as f32;
        for (start, end, id) in &message.emotes {
            if *start < cursor || *end > chars.len() || *end <= *start {
                continue;
            }
            if *start > cursor {
                let fragment: String = chars[cursor..*start].iter().collect();
                if !fragment.is_empty() {
                    ui.label(RichText::new(fragment).font(font.clone()).color(color));
                }
            }
            if let Some(anim) = self.emotes.get(id) {
                if let Some(texture) = current_emote_texture(anim, config.animate_emotes) {
                    let image = Image::new(SizedTexture::from_handle(texture))
                        .fit_to_exact_size(egui::Vec2::splat(size));
                    ui.add(image);
                    if config.animate_emotes {
                        if let Some(delay) = next_emote_delay(anim) {
                            ui.ctx().request_repaint_after(delay);
                        }
                    }
                } else {
                    let fragment: String = chars[*start..*end].iter().collect();
                    ui.label(RichText::new(fragment).font(font.clone()).color(color));
                }
            } else {
                let fragment: String = chars[*start..*end].iter().collect();
                ui.label(RichText::new(fragment).font(font.clone()).color(color));
            }
            cursor = *end;
        }
        if cursor < chars.len() {
            let fragment: String = chars[cursor..].iter().collect();
            ui.label(RichText::new(fragment).font(font).color(color));
        }
    }

    fn draw_alert(&mut self, ui: &mut Ui, _config: &OverlayConfig, alerts: &AlertsConfig) {
        let Some((index, started)) = self.active_alert else {
            return;
        };
        let duration_ms = alerts
            .alerts
            .get(index)
            .map(|alert| alert.duration)
            .unwrap_or(4000)
            .clamp(500, 60_000);
        if started.elapsed().as_millis() >= duration_ms as u128 {
            self.active_alert = None;
            return;
        }
        let label = alerts
            .alerts
            .get(index)
            .map(|alert| alert.label.clone())
            .unwrap_or_else(|| "!".to_owned());
        let anchor = ui.max_rect().center();
        let size = egui::vec2(220.0, 190.0);
        let alert_rect = egui::Rect::from_center_size(anchor - egui::vec2(0.0, 60.0), size);
        let painter = ui.painter();
        painter.rect_filled(alert_rect, 8.0, Color32::from_rgba_unmultiplied(8, 8, 12, 180));
        painter.rect_stroke(
            alert_rect,
            8.0,
            egui::Stroke::new(2.0_f32, Color32::from_rgb(255, 215, 0)),
            egui::StrokeKind::Inside,
        );
        let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(alert_rect));
        child_ui.vertical_centered(|ui| {
            ui.add_space(8.0);
            if let Some(texture) = self.alert_images.get(&index) {
                ui.add(
                    Image::new(SizedTexture::from_handle(texture)).fit_to_exact_size(
                        egui::vec2(140.0, 120.0),
                    ),
                );
            } else {
                ui.label(RichText::new("!").size(72.0));
            }
            ui.label(RichText::new(label).size(20.0).color(Color32::from_rgb(255, 215, 0)));
        });
        ctx_request_repaint(ui);
    }
}

fn ctx_request_repaint(ui: &Ui) {
    ui.ctx().request_repaint();
}


fn has_webp_anim_chunks(bytes: &[u8]) -> bool {
    // RIFF header: "RIFF" + size + "WEBP", then chunks: 4cc + u32le size + payload (+ pad)
    if bytes.len() < 16 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return false;
    }
    let mut i = 12usize;
    while i + 8 <= bytes.len() {
        let fourcc = &bytes[i..i + 4];
        let size = u32::from_le_bytes([bytes[i + 4], bytes[i + 5], bytes[i + 6], bytes[i + 7]]) as usize;
        if fourcc == b"ANIM" || fourcc == b"ANMF" {
            return true;
        }
        let mut next = i + 8 + size;
        if next % 2 == 1 { next += 1; }
        if next <= i || next > bytes.len() { break; }
        i = next;
    }
    false
}
fn load_texture(ctx: &Context, name: String, bytes: &[u8]) -> Option<TextureHandle> {
    load_emote_anim(ctx, &name, bytes)
        .and_then(|anim| anim.frames.first().map(|f| f.texture.clone()))
}

fn load_emote_anim(ctx: &Context, name: &str, bytes: &[u8]) -> Option<EmoteAnim> {
    // Detect animated formats by magic bytes (not URL extension).
    let is_gif = bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a");
    let is_webp = bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP";
    let is_animated_webp = is_webp && has_webp_anim_chunks(bytes);
    let mut frames: Vec<EmoteFrame> = Vec::new();

    if is_gif {
        if let Ok(decoder) = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)) {
            for (i, frame) in decoder.into_frames().take(90).enumerate() {
                let Ok(frame) = frame else { break; };
                let delay_ms = frame_delay_ms(frame.delay());
                let rgba = frame.into_buffer();
                let (width, height) = rgba.dimensions();
                if width == 0 || height == 0 || width > 512 || height > 512 { continue; }
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [width as usize, height as usize],
                    rgba.as_raw(),
                );
                let texture = ctx.load_texture(format!("{}_{}", name, i), image, TextureOptions::LINEAR);
                frames.push(EmoteFrame { texture, delay: Duration::from_millis(delay_ms) });
            }
        }
    } else if is_animated_webp {
        // Best-effort WebP animation decode (image crate 0.25). Fallback to static frame.
        if let Ok(decoder) = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)) {
            if decoder.has_animation() {
                let mut any = false;
                for (i, frame) in decoder.into_frames().take(90).enumerate() {
                    let Ok(frame) = frame else { break; };
                    let delay_ms = frame_delay_ms(frame.delay());
                    let rgba = frame.into_buffer();
                    let (width, height) = rgba.dimensions();
                    if width == 0 || height == 0 || width > 512 || height > 512 { continue; }
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [width as usize, height as usize],
                        rgba.as_raw(),
                    );
                    let texture = ctx.load_texture(format!("{}_{}", name, i), image, TextureOptions::LINEAR);
                    frames.push(EmoteFrame { texture, delay: Duration::from_millis(delay_ms) });
                    any = true;
                }
                if !any {
                    frames.clear();
                }
            }
        }
    }

    if frames.is_empty() {
        let image = image::load_from_memory(bytes).ok()?.to_rgba8();
        let (width, height) = image.dimensions();
        if width == 0 || height == 0 || width > 512 || height > 512 {
            return None;
        }
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [width as usize, height as usize],
            image.as_raw(),
        );
        let texture = ctx.load_texture(name.to_owned(), image, TextureOptions::LINEAR);
        frames.push(EmoteFrame { texture, delay: Duration::from_millis(100) });
    }

    let total_ms = frames.iter().map(|f| f.delay.as_millis() as u64).sum::<u64>().max(20);
    Some(EmoteAnim { frames, total: Duration::from_millis(total_ms) })
}

/// Delay in milliseconds from an `image` crate `Delay` (numerator/denominator is already ms).
fn frame_delay_ms(delay: image::Delay) -> u64 {
    let (numer, denom) = delay.numer_denom_ms();
    let ms = if denom == 0 {
        100
    } else {
        ((numer as u64 * 1000) + (denom as u64 / 2)) / denom as u64
    };
    ms.clamp(20, 1000)
}

/// Global elapsed clock -> (frame index, remaining ms in that frame).
/// Frames advance smoothly across repaints without ever resetting on tick.
fn active_frame(anim: &EmoteAnim) -> (usize, u64) {
    if anim.frames.len() <= 1 {
        return (0, 100);
    }
    let total = anim.total.as_millis() as u64;
    let elapsed = Instant::now().duration_since(program_start()).as_millis() as u64;
    let mut t = elapsed % total.max(1);
    for (index, frame) in anim.frames.iter().enumerate() {
        let d = frame.delay.as_millis() as u64;
        if t < d.max(1) {
            return (index, (d.max(1) - t).clamp(16, 1000));
        }
        t = t.saturating_sub(d.max(1));
    }
    (anim.frames.len() - 1, 100)
}

fn current_emote_texture<'a>(anim: &'a EmoteAnim, animate: bool) -> Option<&'a TextureHandle> {
    if anim.frames.is_empty() { return None; }
    if !animate || anim.frames.len() == 1 { return Some(&anim.frames[0].texture); }
    let (index, _) = active_frame(anim);
    anim.frames.get(index).or_else(|| anim.frames.last()).map(|f| &f.texture)
}

fn next_emote_delay(anim: &EmoteAnim) -> Option<Duration> {
    if anim.frames.len() <= 1 { return None; }
    let (_, remaining_ms) = active_frame(anim);
    Some(Duration::from_millis(remaining_ms))
}

fn program_start() -> Instant {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *START.get_or_init(Instant::now)
}

pub fn hex_color(value: &str, fallback: Color32) -> Color32 {
    Color32::from_hex(value).unwrap_or_else(|_| fallback)
}

/// Boost dark Twitch nick colors so they remain readable on dark overlays.
fn readable_name_color(color: Color32) -> Color32 {
    let [r, g, b, _] = color.to_array();
    // Relative luminance approximation (0..255 range).
    let luminance = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
    if luminance >= 95.0 {
        return color;
    }
    let lift = ((95.0 - luminance) / 95.0).clamp(0.0, 1.0);
    let blend = |channel: u8| -> u8 {
        let value = channel as f32 + (210.0 - channel as f32) * (0.45 + lift * 0.35);
        value.clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(blend(r), blend(g), blend(b))
}

