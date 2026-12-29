//! Transparent overlay rendering and texture management.

use crate::config::{AlertsConfig, AnimationMode, OverlayConfig, OverlaySide};
use crate::i18n::{fmt, tr, Lang};
use crate::model::{ChatMessage, SystemStyle, UiEvent};
use crate::theme::{parse_hex, parse_hex_a, ThemeFile};
use egui::load::SizedTexture;
use egui::{
    Color32, Context, FontId, Id, Image, ResizeDirection, RichText, TextureHandle, TextureOptions, Ui,
    ViewportCommand, ViewportId,
};
use image::{AnimationDecoder, GenericImageView};
use std::collections::HashMap;
use std::io::Cursor;
use std::time::{Duration, Instant};

const ENTER_SLIDE_MS: u64 = 220;
const ENTER_POP_MS: u64 = 200;
pub(crate) const CARD_MAX_WIDTH: f32 = 340.0;
/// Minimum viewport width (logical points) that fits a full-width card plus its
/// side margins without clipping. Kept in logical points: the backend multiplies
/// by the monitor's pixels-per-point ratio to get physical pixels.
pub(crate) const OVERLAY_MIN_VIEWPORT_WIDTH: f32 = 380.0;
/// Safe minimum unlocked overlay size in logical points. The window must stay
/// wide/tall enough for all 8 edge/corner resize hit-boxes to remain reachable
/// inside the viewport.
pub(crate) const MIN_SAFE_OVERLAY_WIDTH: f32 = 220.0;
pub(crate) const MIN_SAFE_OVERLAY_HEIGHT: f32 = 180.0;
const EMOTE_BYTES_LIMIT: usize = 250;
/// Duration (seconds) of the one-shot glass shimmer sweep that glides across a
/// freshly-bred highlighted card before it settles into the static side glow.
const SHIMMER_SWEEP_SECS: f32 = 0.85;

/// Convert physical monitor bounds `(left, top, right, bottom)` returned by
/// Win32 into egui *logical points* used by `ViewportCommand::{OuterPosition,
/// InnerSize}`. Keeps the overlay pinned to a single monitor's edges instead of
/// the combined virtual desktop, and stays crisp on high-DPI displays.
pub(crate) fn monitor_bounds_to_points(
    bounds: (i32, i32, i32, i32),
    pixels_per_point: f32,
) -> (i32, i32, i32, i32) {
    let ppp = if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
        pixels_per_point.clamp(0.5, 4.0)
    } else {
        1.0
    };
    let (left, top, right, bottom) = bounds;
    (
        (left as f32 / ppp).round() as i32,
        (top as f32 / ppp).round() as i32,
        (right as f32 / ppp).round() as i32,
        (bottom as f32 / ppp).round() as i32,
    )
}

/// Single combined scale factor applied uniformly across every overlay element.
/// `s = (config.font_size / 14.0) * config.ui_scale` ties font size, usernames,
/// role badges, reply quotes, emotes/GIFs, reward cards and system notices to
/// one coherent scale.
pub(crate) fn combined_scale(config: &OverlayConfig) -> f32 {
    let font_size = config.font_size.clamp(6, 72) as f32;
    let ui_scale = if config.ui_scale.is_finite() {
        config.ui_scale.clamp(0.75, 1.5)
    } else {
        1.0
    };
    (font_size / 14.0) * ui_scale
}

/// Theme-bound overlay palette. EVERY overlay card type shares the active
/// theme's opaque readable backdrop, with accent bars carrying card identity.
#[derive(Clone, Copy)]
struct OverlayPalette {
    dark: bool,
    card_bg: Color32,
    card_border: Color32,
    text: Color32,
    muted: Color32,
    quote_author: Color32,
    accent: Color32,
    bot_accent: Color32,
    reward_accent: Color32,
    tr_text: Color32,
    tr_bar: Color32,
    /// Translucent veil behind the whole chat column (soft gray in light theme).
    backdrop: Color32,
    /// Maximum veil strength (0..=255), scaled by the configured opacity.
    backdrop_alpha: u8,
}

impl OverlayPalette {
    fn from_theme(theme: &ThemeFile) -> Self {
        let o = &theme.overlay;
        let dark = theme.dark;
        // Light themes must never render pale washed-out text on bright cards:
        // clamp the configured colors to dark, readable tones.
        let clamp_light = |c: Color32, max_lum: f32| -> Color32 {
            if dark {
                c
            } else {
                darken_to_max_luminance(c, max_lum)
            }
        };
        let muted_fallback = if dark {
            Color32::from_rgb(154, 160, 172)
        } else {
            Color32::from_rgb(51, 65, 85)
        };
        let text_fallback = if dark {
            Color32::from_rgb(241, 243, 245)
        } else {
            Color32::from_rgb(15, 23, 42)
        };
        Self {
            dark,
            card_bg: if dark {
                parse_hex_a(&o.card_bg, o.card_bg_alpha, Color32::from_rgba_unmultiplied(20, 22, 28, 230))
            } else {
                // Force a high-opacity soft surface so text always sits on a
                // solid, readable background.
                let c = parse_hex(&o.card_bg, Color32::from_rgb(237, 241, 246));
                let alpha = o.card_bg_alpha.max(238);
                Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
            },
            card_border: parse_hex_a(&o.card_border, o.card_border_alpha, Color32::from_rgba_unmultiplied(44, 48, 60, 230)),
            text: clamp_light(parse_hex(&o.text, text_fallback), 80.0),
            muted: clamp_light(parse_hex(&o.muted, muted_fallback), 110.0),
            quote_author: clamp_light(parse_hex(&o.quote_author, Color32::from_rgb(167, 139, 250)), 150.0),
            accent: parse_hex(&o.accent, Color32::from_rgb(139, 92, 246)),
            bot_accent: parse_hex(&o.bot_accent, Color32::from_rgb(245, 158, 11)),
            reward_accent: parse_hex(&o.accent, Color32::from_rgb(139, 92, 246)),
            tr_text: clamp_light(parse_hex(&o.tr_text, Color32::from_rgb(224, 242, 254)), 150.0),
            tr_bar: parse_hex(&o.tr_bar, Color32::from_rgb(56, 189, 248)),
            backdrop: parse_hex(&o.backdrop, Color32::from_rgb(10, 10, 10)),
            backdrop_alpha: o.backdrop_alpha,
        }
    }
}

/// Relative luminance (0..=255 scale) of an sRGB color.
fn relative_luminance(color: Color32) -> f32 {
    0.2126 * color.r() as f32 + 0.7152 * color.g() as f32 + 0.0722 * color.b() as f32
}

/// Darken `color` until its relative luminance is at most `max_lum`, so light
/// themes never render pale gray / pastel text against a bright card.
fn darken_to_max_luminance(color: Color32, max_lum: f32) -> Color32 {
    let lum = relative_luminance(color);
    if lum <= max_lum || lum <= 0.001 {
        return color;
    }
    let scale = max_lum / lum;
    Color32::from_rgba_unmultiplied(
        (color.r() as f32 * scale).clamp(0.0, 255.0).round() as u8,
        (color.g() as f32 * scale).clamp(0.0, 255.0).round() as u8,
        (color.b() as f32 * scale).clamp(0.0, 255.0).round() as u8,
        color.a(),
    )
}

enum OverlayEntry {
    Chat {
        message: ChatMessage,
        translation: Option<String>,
        clip_slug: Option<String>,
        clip_title: Option<String>,
        height: f32,
    },
    System {
        text: String,
        style: SystemStyle,
        created_at: Instant,
        exiting_at: Option<Instant>,
        height: f32,
    },
}

impl OverlayEntry {
    fn created_at(&self) -> Instant {
        match self {
            Self::Chat { message, .. } => message.created_at,
            Self::System { created_at, .. } => *created_at,
        }
    }

    /// Seconds since this card first appeared on screen (0 as soon as entered).
    fn age_secs(&self) -> f32 {
        self.created_at().elapsed().as_secs_f32()
    }

    fn exiting_at(&self) -> Option<Instant> {
        match self {
            Self::Chat { message, .. } => message.exiting_at,
            Self::System { exiting_at, .. } => *exiting_at,
        }
    }

    fn set_exiting_at(&mut self, when: Instant) {
        match self {
            Self::Chat { message, .. } => message.exiting_at = Some(when),
            Self::System { exiting_at, .. } => *exiting_at = Some(when),
        }
    }

    fn height(&self) -> f32 {
        match self {
            Self::Chat { height, .. } | Self::System { height, .. } => *height,
        }
    }

    fn set_height(&mut self, height: f32) {
        match self {
            Self::Chat { height: h, .. } | Self::System { height: h, .. } => *h = height,
        }
    }

    fn animation_duration(mode: AnimationMode) -> u64 {
        match mode {
            AnimationMode::PopScale => ENTER_POP_MS,
            _ => ENTER_SLIDE_MS,
        }
    }

    fn is_animating(&self, mode: AnimationMode) -> bool {
        if mode == AnimationMode::None {
            return false;
        }
        let duration = Duration::from_millis(Self::animation_duration(mode));
        match self.exiting_at() {
            Some(at) => at.elapsed() < duration,
            None => self.created_at().elapsed() < duration,
        }
    }

    fn is_expired(&self, mode: AnimationMode) -> bool {
        self.exiting_at()
            .is_some_and(|at| at.elapsed() >= Duration::from_millis(Self::animation_duration(mode)))
    }

    /// Returns `(opacity, vertical_offset, horizontal_inset, scale)` for the current frame.
    /// `horizontal_inset` is a positive inset from the anchor edge (mirrored by caller).
    fn animation_state(&self, mode: AnimationMode) -> (f32, f32, f32, f32) {
        if mode == AnimationMode::None {
            return (1.0, 0.0, 0.0, 1.0);
        }
        let duration = Self::animation_duration(mode) as f32;
        let (progress, exiting) = match self.exiting_at() {
            Some(at) => ((at.elapsed().as_millis() as f32 / duration).clamp(0.0, 1.0), true),
            None => (
                (self.created_at().elapsed().as_millis() as f32 / duration).clamp(0.0, 1.0),
                false,
            ),
        };
        match mode {
            AnimationMode::SlideFade => {
                if exiting {
                    // Slide out toward anchor edge.
                    (1.0 - progress, -10.0 * progress, 18.0 * progress, 1.0)
                } else {
                    // Slide in from anchor edge.
                    (progress, 14.0 * (1.0 - progress), 18.0 * (1.0 - progress), 1.0)
                }
            }
            AnimationMode::PopScale => {
                if exiting {
                    (1.0 - progress, 0.0, 0.0, 1.0 - 0.04 * progress)
                } else {
                    (progress, 6.0 * (1.0 - progress), 0.0, 0.94 + 0.06 * progress)
                }
            }
            AnimationMode::FadeOnly => {
                if exiting {
                    (1.0 - progress, 0.0, 0.0, 1.0)
                } else {
                    (progress, 0.0, 0.0, 1.0)
                }
            }
            AnimationMode::None => (1.0, 0.0, 0.0, 1.0),
        }
    }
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
    emote_bytes: HashMap<String, Vec<u8>>,
    last_high_quality: Option<bool>,
    /// Alert images keyed by trigger token (`0` = UI test alert).
    alert_anims: HashMap<u64, EmoteAnim>,
    clip_thumbnails: HashMap<String, TextureHandle>,
    /// Cache for viewer media (GIF/WebP) keyed by URL.
    media_cache: HashMap<String, EmoteAnim>,
    /// Standalone compact test alert (keyword alerts live inside chat cards).
    test_alert: Option<(usize, Instant)>,
    content_height: f32,
}

impl OverlayView {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            emotes: HashMap::new(),
            emote_bytes: HashMap::new(),
            last_high_quality: None,
            alert_anims: HashMap::new(),
            clip_thumbnails: HashMap::new(),
            media_cache: HashMap::new(),
            test_alert: None,
            content_height: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.test_alert = None;
        self.alert_anims.clear();
    }

    /// True when the overlay has nothing on screen and needs no timer repaints.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.test_alert.is_none()
    }

    /// Exact time until the soonest VISIBLE animated emote advances to its next frame.
    /// Messages scrolled above the top edge never keep the idle app repainting.
    pub fn next_emote_repaint(&self) -> Option<Duration> {
        let mut soonest: Option<Duration> = None;
        let mut used = 0.0_f32;
        for entry in self.entries.iter().rev() {
            if entry.exiting_at().is_some() {
                continue;
            }
            if let OverlayEntry::Chat { message: msg, .. } = entry {
                for (_, _, id) in &msg.emotes {
                    if let Some(anim) = self.emotes.get(id) {
                        if let Some(delay) = next_emote_delay(anim) {
                            soonest = Some(soonest.map_or(delay, |cur| cur.min(delay)));
                        }
                    }
                }
                if let Some(url) = &msg.media_url {
                    if let Some(anim) = self.media_cache.get(url) {
                        if let Some(delay) = next_emote_delay(anim) {
                            soonest = Some(soonest.map_or(delay, |cur| cur.min(delay)));
                        }
                    }
                }
                if let Some(key) = &msg.builtin_gif {
                    if let Some(anim) = self.media_cache.get(key) {
                        if let Some(delay) = next_emote_delay(anim) {
                            soonest = Some(soonest.map_or(delay, |cur| cur.min(delay)));
                        }
                    }
                }
            }
            used += entry.height().max(48.0) + 6.0;
            if used > self.content_height + 48.0 {
                break;
            }
        }
        soonest
    }

    /// True while any freshly-entered highlighted/accented card is still inside
    /// its one-shot glass shimmer sweep window and therefore needs live repaints.
    fn has_active_shimmer(&self, card_side_gradient: bool) -> bool {
        if !card_side_gradient {
            return false;
        }
        self.entries.iter().any(|entry| {
            if entry.age_secs() >= SHIMMER_SWEEP_SECS {
                return false;
            }
            match entry {
                OverlayEntry::Chat { message, .. } => {
                    message.is_reward
                        || message.is_twitch_highlight
                        || message.is_bot
                        || message.is_highlighted
                }
                OverlayEntry::System { .. } => true,
            }
        })
    }

    /// True while a message is actively entering/leaving (not just present).
    pub fn has_active_entry_animation(&self, mode: AnimationMode) -> bool {
        mode != AnimationMode::None && self.entries.iter().any(|entry| entry.is_animating(mode))
    }

    pub fn has_animated_alert(&self, animate_emotes: bool) -> bool {
        if !animate_emotes {
            return false;
        }
        if self.test_alert.is_some()
            && self.alert_anims.get(&0).is_some_and(|anim| anim.frames.len() > 1)
        {
            return true;
        }
        self.entries.iter().any(|entry| match entry {
            OverlayEntry::Chat { message, .. } => message.alert.as_ref().is_some_and(|alert| {
                self.alert_anims
                    .get(&alert.token)
                    .is_some_and(|anim| anim.frames.len() > 1)
            }),
            OverlayEntry::System { .. } => false,
        })
    }

    pub fn has_visible_animated_emote(&self) -> bool {
        let mut used = 0.0_f32;
        for entry in self.entries.iter().rev() {
            if entry.exiting_at().is_some() {
                continue;
            }
            if let OverlayEntry::Chat { message: msg, .. } = entry {
                for (_, _, id) in &msg.emotes {
                    if self.emotes.get(id).is_some_and(|anim| anim.frames.len() > 1) {
                        return true;
                    }
                }
                if let Some(url) = &msg.media_url {
                    if self.media_cache.get(url).is_some_and(|anim| anim.frames.len() > 1) {
                        return true;
                    }
                }
                if let Some(key) = &msg.builtin_gif {
                    if self.media_cache.get(key).is_some_and(|anim| anim.frames.len() > 1) {
                        return true;
                    }
                }
            }
            used += entry.height().max(48.0) + 6.0;
            if used > self.content_height + 48.0 {
                break;
            }
        }
        false
    }

    /// Deadline until an inline alert either advances its animated image or
    /// collapses at the end of its configured duration.
    fn inline_alert_wait(
        &self,
        token: u64,
        started: Instant,
        duration_ms: u64,
        animate_emotes: bool,
        min_frame: Duration,
    ) -> Option<Duration> {
        let total = Duration::from_millis(duration_ms.clamp(500, 60_000));
        let elapsed = started.elapsed();
        if elapsed >= total {
            return Some(min_frame);
        }
        let until_expiry = total.saturating_sub(elapsed);
        let animated = animate_emotes
            && self
                .alert_anims
                .get(&token)
                .is_some_and(|anim| anim.frames.len() > 1);
        if animated {
            Some(
                self.alert_anims
                    .get(&token)
                    .and_then(next_emote_delay)
                    .map(|d| d.max(min_frame).min(until_expiry))
                    .unwrap_or(until_expiry),
            )
        } else {
            Some(until_expiry)
        }
    }

    /// Compute the next repaint deadline. Returns None when the UI can sleep.
    /// Continuous 30/60 FPS only during entrance/exit animations, inline alerts
    /// with animated images, or visible multi-frame animated GIF/WebP emotes.
    /// Static messages/alerts schedule a single wake-up (e.g. alert expiry) instead
    /// of per-frame repaints. Empty overlay schedules no timer at all.
    pub fn next_wake(
        &self,
        mode: AnimationMode,
        animate_emotes: bool,
        min_frame: Duration,
        alerts: &AlertsConfig,
        card_side_gradient: bool,
    ) -> Option<Duration> {
        if self.is_empty() {
            return None;
        }

        // Entrance/exit animations need continuous frame pacing.
        if mode != AnimationMode::None && self.entries.iter().any(|entry| entry.is_animating(mode)) {
            return Some(min_frame);
        }

        // The one-shot glass shimmer sweep gliding across freshly-entered
        // highlighted cards needs continuous frame pacing for its ~0.85s run,
        // then it settles into the static glow and the app can sleep again.
        if self.has_active_shimmer(card_side_gradient) {
            return Some(min_frame);
        }

        let mut wake: Option<Duration> = None;
        let mut add_wait = |wait: Option<Duration>| {
            if let Some(w) = wait {
                wake = Some(wake.map_or(w, |cur| cur.min(w)));
            }
        };

        // Inline keyword alerts attached to chat cards.
        for entry in &self.entries {
            if let OverlayEntry::Chat { message, .. } = entry {
                if let Some(alert) = &message.alert {
                    let duration = alerts
                        .alerts
                        .get(alert.index)
                        .map_or(4000, |a| a.duration);
                    add_wait(self.inline_alert_wait(
                        alert.token,
                        alert.started_at,
                        duration,
                        animate_emotes,
                        min_frame,
                    ));
                }
            }
        }
        // Standalone test alert (no triggering chat card).
        if let Some((index, started)) = self.test_alert {
            let duration = alerts.alerts.get(index).map_or(4000, |a| a.duration);
            add_wait(self.inline_alert_wait(
                0,
                started,
                duration,
                animate_emotes,
                min_frame,
            ));
        }

        // Visible multi-frame animated emotes.
        if animate_emotes {
            if let Some(delay) = self.next_emote_repaint() {
                let d = delay.max(min_frame);
                add_wait(Some(d));
            }
        }

        // Static messages with no active animation/emote: no timer.
        wake
    }

    pub fn apply_event(
        &mut self,
        ctx: &Context,
        event: UiEvent,
        max_messages: usize,
        language: Lang,
        mode: AnimationMode,
    ) {
        match event {
            UiEvent::Chat(message) => {
                let clip_slug = message.clip_slug.clone();
                self.entries.push(OverlayEntry::Chat {
                    message,
                    translation: None,
                    clip_slug,
                    clip_title: None,
                    height: 0.0,
                });
                self.trim(max_messages, mode);
            }
            UiEvent::System { text, style } => {
                self.entries.push(OverlayEntry::System {
                    text,
                    style,
                    created_at: Instant::now(),
                    exiting_at: None,
                    height: 0.0,
                });
                self.trim(max_messages, mode);
            }
            UiEvent::Translation { original, translated, .. } => {
                // Attach translation to its chat card; never render as a separate message.
                let needle = original.trim();
                for entry in self.entries.iter_mut().rev() {
                    if let OverlayEntry::Chat { message, translation, .. } = entry {
                        if message.text.trim() == needle || message.text.trim().ends_with(needle) {
                            *translation = Some(translated);
                            break;
                        }
                    }
                }
            }
            UiEvent::Clear => {
                self.entries.clear();
                self.test_alert = None;
                self.alert_anims.clear();
            }
            UiEvent::Delete { id } => {
                self.entries.retain(|entry| match entry {
                    OverlayEntry::Chat { message, .. } => message.id.as_deref() != Some(id.as_str()),
                    _ => true,
                });
            }
            UiEvent::Alert { index, bytes, token } => {
                // For a UI test alert (`token == 0`), an image arriving
                // milliseconds after the initial event must not restart the
                // duration from zero. Keyword alerts (`token > 0`) carry their
                // own start time on the triggering `ChatMessage`.
                if token == 0 && bytes.is_none() {
                    self.test_alert = Some((index, Instant::now()));
                }
                match bytes {
                    Some(bytes) => {
                        if let Some(anim) =
                            load_alert_anim(ctx, &format!("alert_{}_{}", index, token), &bytes)
                        {
                            if self.alert_anims.len() >= 16 {
                                if let Some(oldest) = self.alert_anims.keys().next().copied() {
                                    self.alert_anims.remove(&oldest);
                                }
                            }
                            self.alert_anims.insert(token, anim);
                        } else {
                            self.alert_anims.remove(&token);
                        }
                    }
                    None => {
                        self.alert_anims.remove(&token);
                    }
                }
            }
            UiEvent::Emote { id, bytes } => {
                let high_quality = self.last_high_quality.unwrap_or(false);
                if !self.emotes.contains_key(&id) {
                    if let Some(anim) =
                        load_emote_anim(ctx, &format!("emote_{}", id), &bytes, high_quality)
                    {
                        let total = self.emotes.len() + self.media_cache.len();
                        if total >= EMOTE_BYTES_LIMIT {
                            if let Some(first) = self.media_cache.keys().next().cloned() {
                                self.media_cache.remove(&first);
                            } else if let Some(first) = self.emotes.keys().next().cloned() {
                                self.emotes.remove(&first);
                                self.emote_bytes.remove(&first);
                            }
                        }
                        self.emotes.insert(id.clone(), anim);
                        if self.emote_bytes.len() >= EMOTE_BYTES_LIMIT {
                            if let Some(first) = self.emote_bytes.keys().next().cloned() {
                                self.emote_bytes.remove(&first);
                            }
                        }
                        self.emote_bytes.insert(id, bytes);
                    }
                }
            }
            UiEvent::ClipPreview {
                slug,
                title,
                thumbnail_bytes,
                ..
            } => {
                if let Some(bytes) = thumbnail_bytes {
                    if let Some(texture) = load_thumbnail(ctx, &slug, &bytes) {
                        self.clip_thumbnails.insert(slug.clone(), texture);
                    }
                }
                for entry in &mut self.entries {
                    if let OverlayEntry::Chat {
                        clip_slug,
                        clip_title,
                        ..
                    } = entry
                    {
                        if clip_slug.as_deref() == Some(slug.as_str()) {
                            if let Some(value) = &title {
                                *clip_title = Some(value.clone());
                            }
                        }
                    }
                }
                ctx.request_repaint();
            }
            UiEvent::ViewerMedia { url, bytes } => {
                if !self.media_cache.contains_key(&url) {
                    // Store in bounded texture cache by sharing the emote cache budget.
                    // We key as "media:<hashless url>" to avoid collisions with emote ids.
                    let cache_key = format!("media:{}", url);
                    if let Some(anim) = load_media_anim(ctx, &cache_key, &bytes) {
                        // Enforce overall texture cache bound (250 total across emotes+media).
                        let total = self.emotes.len() + self.media_cache.len();
                        if total >= 250 {
                            // Drop an arbitrary media entry first to make room.
                            if let Some(first) = self.media_cache.keys().next().cloned() {
                                self.media_cache.remove(&first);
                            } else if let Some(first) = self.emotes.keys().next().cloned() {
                                self.emotes.remove(&first);
                                self.emote_bytes.remove(&first);
                            }
                        }
                        self.media_cache.insert(url, anim);
                        ctx.request_repaint();
                    }
                }
            }
            UiEvent::LinkDownload { .. } => {}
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
                self.entries.push(OverlayEntry::System {
                    text,
                    style,
                    created_at: Instant::now(),
                    exiting_at: None,
                    height: 0.0,
                });
                self.trim(max_messages, mode);
            }
            UiEvent::UpdateStatus { .. } => {
                // Handled by control panel.
            }
            UiEvent::Fatal(text) => {
                self.entries.push(OverlayEntry::System {
                    text,
                    style: SystemStyle::Error,
                    created_at: Instant::now(),
                    exiting_at: None,
                    height: 0.0,
                });
                self.trim(max_messages, mode);
            }
        }
    }

    fn trim(&mut self, max_messages: usize, mode: AnimationMode) {
        let limit = max_messages.clamp(10, 500);
        let now = Instant::now();
        self.entries.retain(|entry| !entry.is_expired(mode));
        let active = self
            .entries
            .iter()
            .filter(|entry| entry.exiting_at().is_none())
            .count();
        let mut to_exit = active.saturating_sub(limit);
        if mode == AnimationMode::None {
            while self.entries.len() > limit {
                self.entries.remove(0);
            }
        } else {
            for entry in &mut self.entries {
                if to_exit == 0 {
                    break;
                }
                if entry.exiting_at().is_none() {
                    entry.set_exiting_at(now);
                    to_exit -= 1;
                }
            }
            // Bound total RAM even if many exits overlap.
            while self.entries.len() > limit + 16 {
                self.entries.remove(0);
            }
        }
    }

    /// Mark oldest entries that have been pushed above the top boundary as exiting.
    fn begin_exit_for_overflow(&mut self, viewport_height: f32, mode: AnimationMode) {
        if mode == AnimationMode::None {
            return;
        }
        let now = Instant::now();
        let mut used = 0.0_f32;
        for index in (0..self.entries.len()).rev() {
            let height = self.entries[index].height().max(48.0);
            used += height;
            if used > viewport_height + 8.0 && self.entries[index].exiting_at().is_none() {
                self.entries[index].set_exiting_at(now);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        config: &OverlayConfig,
        alerts: &AlertsConfig,
        theme: &ThemeFile,
        language: Lang,
        mode: AnimationMode,
        resize_highlight_until: Option<Instant>,
    ) {
        let ctx = ui.ctx().clone();
        let palette = OverlayPalette::from_theme(theme);
        // Single combined scale factor `s = (font_size / 14.0) * ui_scale`,
        // applied uniformly to every chat element, padding and card height.
        let s = combined_scale(config);
        let ui_scale = s;
        let resize_highlight = resize_highlight_until.is_some_and(|until| Instant::now() < until);
        let right_side = config.overlay_side == OverlaySide::Right;
        // Anchor every layout and hit-box strictly inside the screen rect. Letting
        // inner content or the card-column floor widen the layout past
        // `ctx.screen_rect().max.x` pushes the right-edge resize handle off-screen
        // when the unlocked overlay is shrunk narrow.
        let rect = ui.max_rect().intersect(ctx.screen_rect());
        let effective_rect = rect;
        // The backdrop is drawn BEFORE the empty-state early return, so showing
        // the overlay from the tray immediately reveals the tinted panel even
        // when there are no messages yet (e.g. before chat arrives).
        if config.bg_enabled && config.opacity > 0.0 {
            let bg = backdrop_color(config, &palette);
            ui.painter().rect_filled(effective_rect.shrink(1.0), 4.0, bg);
        }
        if self.is_empty() {
            // No messages/alerts: keep the (optional) backdrop and viewport
            // chrome, skip all layout and repaint scheduling otherwise.
            self.draw_viewport_chrome(
                ui, &ctx, palette, language, s, effective_rect, resize_highlight,
                config.overlay_unlocked,
            );
            return;
        }
        let high_quality = config.high_quality_emotes;
        // Re-upload cached emote frames if the quality setting was toggled.
        if self.last_high_quality != Some(high_quality) {
            self.last_high_quality = Some(high_quality);
            if !self.emote_bytes.is_empty() {
                self.emotes.clear();
                for (id, bytes) in &self.emote_bytes {
                    if let Some(anim) =
                        load_emote_anim(&ctx, &format!("emote_{}", id), bytes, high_quality)
                    {
                        self.emotes.insert(id.clone(), anim);
                    }
                }
                ctx.request_repaint();
            }
        }

        // 14.0 * s == font_size * config.ui_scale (no double scaling).
        let font = FontId::monospace((14.0 * s).round());
        // Explicit horizontal margins keep cards and text from clipping at x = 0.
        let margin_left = 8.0 * ui_scale;
        let margin_right = 8.0 * ui_scale;
        let content_rect = egui::Rect::from_min_max(
            egui::pos2(effective_rect.min.x + margin_left, effective_rect.min.y + 8.0 * ui_scale),
            egui::pos2(effective_rect.max.x - margin_right, effective_rect.max.y - 8.0 * ui_scale),
        )
        .intersect(rect);
        if !content_rect.is_positive() {
            return;
        }
        self.content_height = content_rect.height();
        // Strict per-card clamp prevents egui from stretching the first widget in
        // the layout across the full viewport width or past the screen edge.
        let card_max_width = content_rect
            .width()
            .min((CARD_MAX_WIDTH * ui_scale) - margin_left - margin_right)
            .max(120.0 * ui_scale)
            .min(content_rect.width());

        self.begin_exit_for_overflow(content_rect.height(), mode);
        self.entries.retain(|entry| !entry.is_expired(mode));

        // Restore persisted clip thumbnails that are not yet in GPU memory.
        for entry in &self.entries {
            if let OverlayEntry::Chat { clip_slug: Some(slug), .. } = entry {
                if !self.clip_thumbnails.contains_key(slug) {
                    if let Some(texture) = load_cached_clip_thumbnail(&ctx, slug) {
                        self.clip_thumbnails.insert(slug.clone(), texture);
                    }
                }
            }
        }

        // Top-down cards pinned to the bottom via stick_to_bottom: the newest
        // message always sits at the bottom and wrapped/translation lines can
        // never overlap or be clipped by fixed line-height math.
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(content_rect), |ui| {
            ui.set_clip_rect(content_rect);
            let mut heights = vec![0.0_f32; self.entries.len()];
            egui::ScrollArea::vertical()
                .stick_to_bottom(true)
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.set_width(content_rect.width());
                    for index in 0..self.entries.len() {
                        let (alpha, offset_y, slide_inset, scale) = self.entries[index].animation_state(mode);
                        let slide = slide_inset * ui_scale;
                        let used_height = match &self.entries[index] {
                            OverlayEntry::Chat {
                                message,
                                translation,
                                clip_slug,
                                clip_title,
                                ..
                            } => {
                                // Reply cards keep the exact same horizontal edge as
                                // normal cards; only the internal quote header differs.
                                let card_width = card_max_width.max(80.0 * ui_scale) * scale;
                                let mut scaled_font = font.clone();
                                scaled_font.size *= scale;
                                let side_align = if right_side { egui::Align::Max } else { egui::Align::Min };
                                ui.allocate_ui_with_layout(
                                    egui::vec2(content_rect.width(), 0.0),
                                    egui::Layout::top_down(side_align),
                                    |ui| {
                                        ui.set_clip_rect(ui.clip_rect().intersect(content_rect));
                                        ui.multiply_opacity(alpha);
                                        ui.set_max_width(content_rect.width());
                                        if offset_y.abs() > 0.01 {
                                            ui.add_space(offset_y);
                                        }
                                        ui.horizontal(|ui| {
                                            if !right_side {
                                                if slide > 0.01 { ui.add_space(slide); }
                                            }
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(card_width, 0.0),
                                                egui::Layout::top_down(side_align),
                                                |ui| {
                                                    ui.set_max_width(card_width);
                                                    let _ = self.draw_chat_card(
                                                        ui,
                                                        message,
                                                        translation.as_deref(),
                                                        clip_slug.as_deref(),
                                                        clip_title.as_deref(),
                                                        config,
                                                        alerts,
                                                        scaled_font.clone(),
                                                        palette,
                                                        language,
                                                        ui_scale,
                                                        right_side,
                                                    );
                                                },
                                            );
                                            if right_side {
                                                if slide > 0.01 { ui.add_space(slide); }
                                            }
                                        });
                                    },
                                )
                                .response
                                .rect
                                .height()
                            }
                            OverlayEntry::System { text, style, created_at, .. } => {
                                let mut scaled_font = font.clone();
                                scaled_font.size *= scale;
                                let side_align = if right_side { egui::Align::Max } else { egui::Align::Min };
                                ui.allocate_ui_with_layout(
                                    egui::vec2(content_rect.width(), 0.0),
                                    egui::Layout::top_down(side_align),
                                    |ui| {
                                        ui.set_clip_rect(ui.clip_rect().intersect(content_rect));
                                        ui.multiply_opacity(alpha);
                                        ui.set_max_width(card_max_width * scale);
                                        if offset_y.abs() > 0.01 {
                                            ui.add_space(offset_y);
                                        }
                                        ui.horizontal(|ui| {
                                            if !right_side && slide > 0.01 { ui.add_space(slide); }
                                            let _ = self.draw_system_entry(
                                                ui,
                                                text,
                                                *style,
                                                &scaled_font,
                                                card_max_width * scale,
                                                palette,
                                                ui_scale,
                                                right_side,
                                                config.card_side_gradient,
                                                created_at.elapsed().as_secs_f32(),
                                            );
                                            if right_side && slide > 0.01 { ui.add_space(slide); }
                                        });
                                    },
                                )
                                .response
                                .rect
                                .height()
                            }
                        };
                        heights[index] = used_height;
                        // Vertical gap between message cards.
                        ui.add_space(6.0 * ui_scale);
                    }
                });
            for (entry, height) in self.entries.iter_mut().zip(heights.into_iter()) {
                if height > 0.0 {
                    entry.set_height(height);
                }
            }
        });

        self.draw_test_alert(ui, config, alerts, palette, s, card_max_width, right_side);
        self.draw_viewport_chrome(
            ui, &ctx, palette, language, s, effective_rect, resize_highlight,
            config.overlay_unlocked,
        );
    }

    /// Accent resize-highlight border and unlocked-mode window chrome: a 2px
    /// accent frame, compact top drag header and 8 edge/corner resize hotspots.
    /// Painted and interacted on the foreground layer strictly inside
    /// `ctx.screen_rect()` so chat content and header text can never push a
    /// resize handle off-screen or steal its drag.
    #[allow(clippy::too_many_arguments)]
    fn draw_viewport_chrome(
        &self,
        ui: &mut Ui,
        ctx: &Context,
        palette: OverlayPalette,
        language: Lang,
        s: f32,
        rect: egui::Rect,
        resize_highlight: bool,
        unlocked: bool,
    ) {
        let rect = rect.intersect(ctx.screen_rect());
        if !rect.is_positive() {
            return;
        }
        // Every child `Ui` and every `interact` inside this function must live on
        // exactly ONE layer for the whole frame. `allocate_new_ui` cannot be used
        // here: after running its closure it calls `parent.interact(rect,
        // child.unique_id, ..)`, which re-registers that id on the *parent's*
        // (Background) layer even though the child was created on the Foreground
        // layer. egui 0.31 then trips its debug assertion
        // `Widget .. changed layer_id during the frame from LayerId { Foreground .. }
        // to LayerId { Background .. }`.
        // `scope_builder` finishes with `child.remember_min_rect()`, which updates
        // the widget rect on the child's OWN layer, so the layer stays consistent.
        // All ids below are explicit and unique so no two chrome widgets can ever
        // collide with chat content or with each other.
        let chrome_id = Id::new("overlay_chrome");
        let chrome_layer = egui::LayerId::new(egui::Order::Foreground, chrome_id);
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt(chrome_id)
                .max_rect(rect)
                .layer_id(chrome_layer),
            |ui| {
                ui.set_clip_rect(rect);
                if resize_highlight || unlocked {
                    ui.painter().rect_stroke(
                        rect.shrink(1.0),
                        4.0 * s,
                        egui::Stroke::new(2.0_f32, palette.accent),
                        egui::StrokeKind::Inside,
                    );
                }
                if resize_highlight {
                    // Keep repainting until the 1.2s highlight expires.
                    ctx.request_repaint_of(ViewportId::ROOT);
                    ctx.request_repaint();
                }
                if !unlocked {
                    return;
                }

                let header_h = (26.0 * s).min(rect.height() * 0.25);
                let header_rect = egui::Rect::from_min_max(
                    rect.min,
                    egui::pos2(rect.max.x, rect.min.y + header_h),
                );
                let edge = (7.0 * s).clamp(6.0, 8.0);
                if rect.width() < 2.0 * edge || rect.height() < 2.0 * edge {
                    return;
                }
                let l = rect.min.x;
                let t = rect.min.y;
                let r = rect.max.x;
                let b = rect.max.y;

                let header_fill = Color32::from_rgba_unmultiplied(
                    palette.accent.r(),
                    palette.accent.g(),
                    palette.accent.b(),
                    210,
                );
                ui.painter().rect_filled(header_rect, 4.0 * s, header_fill);
                // Truncate the header label inside the clipped header rect so
                // localized text never forces the window wider.
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .id_salt(Id::new("overlay_chrome_header"))
                        .max_rect(header_rect)
                        .layer_id(chrome_layer),
                    |ui| {
                        ui.set_clip_rect(header_rect);
                        ui.centered_and_justified(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(tr(language, "overlay_drag_hint"))
                                        .size((11.0 * s).max(9.0))
                                        .color(Color32::WHITE),
                                )
                                .truncate(),
                            );
                        });
                    },
                );
                let drag_rect = egui::Rect::from_min_max(
                    egui::pos2(header_rect.min.x + edge, header_rect.min.y + edge),
                    egui::pos2(header_rect.max.x - edge, header_rect.max.y),
                );
                let drag = ui.interact(
                    drag_rect,
                    Id::new("overlay_chrome_drag"),
                    egui::Sense::drag(),
                );
                if drag.drag_started() {
                    ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::StartDrag);
                }
                if drag.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::Grab);
                }

                // All 8 edge/corner resize hit-boxes stay strictly inside
                // `ctx.screen_rect()`; registering them last gives them top
                // priority over the header drag and all chat content.
                let zones: [(egui::Rect, egui::CursorIcon, ResizeDirection); 8] = [
                    (
                        egui::Rect::from_min_max(egui::pos2(l, t), egui::pos2(l + edge, t + edge)),
                        egui::CursorIcon::ResizeNwSe,
                        ResizeDirection::NorthWest,
                    ),
                    (
                        egui::Rect::from_min_max(egui::pos2(r - edge, t), egui::pos2(r, t + edge)),
                        egui::CursorIcon::ResizeNeSw,
                        ResizeDirection::NorthEast,
                    ),
                    (
                        egui::Rect::from_min_max(egui::pos2(l, b - edge), egui::pos2(l + edge, b)),
                        egui::CursorIcon::ResizeNeSw,
                        ResizeDirection::SouthWest,
                    ),
                    (
                        egui::Rect::from_min_max(egui::pos2(r - edge, b - edge), egui::pos2(r, b)),
                        egui::CursorIcon::ResizeNwSe,
                        ResizeDirection::SouthEast,
                    ),
                    (
                        egui::Rect::from_min_max(egui::pos2(l + edge, t), egui::pos2(r - edge, t + edge)),
                        egui::CursorIcon::ResizeVertical,
                        ResizeDirection::North,
                    ),
                    (
                        egui::Rect::from_min_max(egui::pos2(l + edge, b - edge), egui::pos2(r - edge, b)),
                        egui::CursorIcon::ResizeVertical,
                        ResizeDirection::South,
                    ),
                    (
                        egui::Rect::from_min_max(egui::pos2(l, t + edge), egui::pos2(l + edge, b - edge)),
                        egui::CursorIcon::ResizeHorizontal,
                        ResizeDirection::West,
                    ),
                    (
                        egui::Rect::from_min_max(egui::pos2(r - edge, t + edge), egui::pos2(r, b - edge)),
                        egui::CursorIcon::ResizeHorizontal,
                        ResizeDirection::East,
                    ),
                ];
                for (index, (zone, cursor, direction)) in zones.iter().enumerate() {
                    let response = ui.interact(
                        *zone,
                        Id::new(("overlay_resize_zone", index)),
                        egui::Sense::drag(),
                    );
                    if response.drag_started() {
                        ctx.send_viewport_cmd_to(
                            ViewportId::ROOT,
                            ViewportCommand::BeginResize(*direction),
                        );
                    }
                    if response.hovered() {
                        ctx.set_cursor_icon(*cursor);
                    }
                }
            },
        );
    }

    /// Sleek chat card: wrapped reply quote box, username pill + role badges,
    /// clean message text with inline emotes, optional clip preview and a
    /// tinted translation sub-block inside.
    #[allow(clippy::too_many_arguments)]
    fn draw_chat_card(
        &self,
        ui: &mut Ui,
        message: &ChatMessage,
        translation: Option<&str>,
        clip_slug: Option<&str>,
        clip_title: Option<&str>,
        config: &OverlayConfig,
        alerts: &AlertsConfig,
        font: FontId,
        palette: OverlayPalette,
        language: Lang,
        ui_scale: f32,
        right_side: bool,
    ) -> f32 {
        // Channel Points text rewards and Twitch highlighted messages get a
        // crisp accent border + subtle tint so they stand out from normal chat.
        let accented = message.is_reward || message.is_twitch_highlight;
        let (frame_fill, frame_stroke) = if accented {
            let tint = if message.is_reward {
                palette.reward_accent
            } else {
                if palette.dark {
                    Color32::from_rgb(255, 215, 0)
                } else {
                    Color32::from_rgb(161, 98, 7)
                }
            };
            let fill = Color32::from_rgba_unmultiplied(
                ((palette.card_bg.r() as u16 + tint.r() as u16 * 2) / 3) as u8,
                ((palette.card_bg.g() as u16 + tint.g() as u16 * 2) / 3) as u8,
                ((palette.card_bg.b() as u16 + tint.b() as u16 * 2) / 3) as u8,
                palette.card_bg.a(),
            );
            (fill, egui::Stroke::new((1.6 * ui_scale).max(1.5), tint))
        } else {
            (palette.card_bg, egui::Stroke::new(1.0_f32, palette.card_border))
        };
        let frame = egui::Frame::default()
            .fill(frame_fill)
            .stroke(frame_stroke)
            .corner_radius(8.0 * ui_scale)
            .inner_margin(egui::Margin {
                left: (11.0 * ui_scale).round() as i8,
                right: (8.0 * ui_scale).round() as i8,
                top: (7.0 * ui_scale).round() as i8,
                bottom: (7.0 * ui_scale).round() as i8,
            })
            .show(ui, |ui| {
                // cross_justify(false) is critical: without it egui stretches
                // rows vertically to fill the scroll area, creating empty gaps.
                let align = if right_side { egui::Align::Max } else { egui::Align::Min };
                ui.with_layout(
                    egui::Layout::top_down(align).with_cross_justify(false),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0 * ui_scale;

                        // Compact localized badge above the message text for
                        // Channel Points rewards and Twitch highlights.
                        let badge_label = if message.is_reward {
                            Some(tr(language, "reward_badge"))
                        } else if message.is_twitch_highlight {
                            Some(tr(language, "highlight_badge"))
                        } else {
                            None
                        };
                        if let Some(label) = badge_label {
                            let badge_font = bold_font((font.size * 0.82).max(9.0 * ui_scale));
                            let accent = if message.is_reward {
                                palette.reward_accent
                            } else if palette.dark {
                                Color32::from_rgb(255, 215, 0)
                            } else {
                                Color32::from_rgb(161, 98, 7)
                            };
                            let galley = ui.painter().layout_no_wrap(
                                label.to_owned(),
                                badge_font,
                                accent,
                            );
                            let pad = egui::vec2(7.0 * ui_scale, 2.0 * ui_scale);
                            let (badge_rect, _) =
                                ui.allocate_exact_size(galley.size() + pad * 2.0, egui::Sense::hover());
                            let tint = Color32::from_rgba_unmultiplied(
                                accent.r(),
                                accent.g(),
                                accent.b(),
                                28,
                            );
                            ui.painter().rect_filled(badge_rect, 4.0 * ui_scale, tint);
                            ui.painter().rect_stroke(
                                badge_rect,
                                4.0 * ui_scale,
                                egui::Stroke::new(1.0_f32, accent),
                                egui::StrokeKind::Inside,
                            );
                            ui.painter().galley(badge_rect.min + pad, galley, accent);
                        }

                        // Wrapped 3-line reply quote box stays strictly inside this
                        // card's allocate_ui_with_layout container and clip rect.
                        if let Some(ctx) = &message.reply_context {
                            let quote_width = ui.available_width().max(40.0 * ui_scale);
                            ui.allocate_ui_with_layout(
                                egui::vec2(quote_width, 0.0),
                                egui::Layout::top_down(egui::Align::LEFT)
                                    .with_cross_justify(false),
                                |ui| {
                                    ui.set_max_width(quote_width);
                                    self.draw_reply_quote(ui, ctx, palette, ui_scale);
                                },
                            );
                        }

                        // Top row: fixed-height horizontal row with timestamp,
                        // crisp role badges and compact username pill.
                        let row_h = 22.0 * ui_scale;
                        let row_layout = if right_side {
                            egui::Layout::right_to_left(egui::Align::Center)
                        } else {
                            egui::Layout::left_to_right(egui::Align::Center)
                        };
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), row_h),
                            row_layout.with_cross_justify(false),
                            |ui| {
                                ui.set_max_height(row_h);
                                ui.spacing_mut().item_spacing.x = 6.0 * ui_scale;
                                if config.show_timestamps && !message.timestamp.is_empty() {
                                    let mut ts_font = font.clone();
                                    ts_font.size = (font.size * 0.85).max(8.0 * ui_scale);
                                    ui.label(
                                        RichText::new(format!("[{}]", message.timestamp))
                                            .font(ts_font)
                                            .color(palette.muted),
                                    );
                                }
                                let name_color = readable_name_color(hex_color(
                                    &message.name_color,
                                    Color32::from_rgb(180, 140, 255),
                                ));
                                // Light themes: clamp the nick color so colored
                                // usernames never blend into the bright card.
                                let name_color = if palette.dark {
                                    name_color
                                } else {
                                    darken_to_max_luminance(name_color, 110.0)
                                };
                                if let Some(badge) = message.badge.as_deref() {
                                    let (label, color) = role_badge(badge);
                                    self.draw_pill(ui, label, color, font.clone(), (font.size * 0.78).max(9.0 * ui_scale), ui_scale);
                                }
                                self.draw_pill(ui, &message.display_name, name_color, font.clone(), font.size, ui_scale);
                            },
                        );

                        // Message row: clean text with inline emotes aligned to center.
                        let body_color = if message.is_highlighted {
                            let color = hex_color(&config.translation_color, Color32::from_rgb(253, 224, 71));
                            if palette.dark {
                                color
                            } else {
                                darken_to_max_luminance(color, 110.0)
                            }
                        } else {
                            palette.text
                        };
                        let body_layout = if right_side {
                            egui::Layout::right_to_left(egui::Align::Center)
                        } else {
                            egui::Layout::left_to_right(egui::Align::Center)
                        };
                        ui.with_layout(
                            body_layout.with_main_wrap(true),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 3.0 * ui_scale;
                                self.draw_message_text(ui, message, config, font.clone(), body_color, ui_scale);
                                if let Some(response) = &message.command_response {
                                    ui.label(
                                        RichText::new(response.clone())
                                            .font(font.clone())
                                            .color(if palette.dark {
                                                Color32::from_rgb(255, 210, 120)
                                            } else {
                                                Color32::from_rgb(161, 98, 7)
                                            }),
                                    );
                                }
                            },
                        );

                        // Inline keyword alert attached to this message card;
                        // collapses automatically after the alert's duration.
                        if let Some(alert) = &message.alert {
                            self.draw_inline_alert(
                                ui,
                                alert,
                                config,
                                alerts,
                                font.clone(),
                                palette,
                                ui_scale,
                                right_side,
                            );
                        }

                        // Compact clip preview sub-card (thumbnail + 2-line title).
                        if let Some(slug) = clip_slug {
                            let thumbnail = self.clip_thumbnails.get(slug);
                            let title = clip_title.unwrap_or(tr(language, "clip_preview_title"));
                            if thumbnail.is_some() || clip_title.is_some() {
                                let available = ui.available_width();
                                let thumb = egui::vec2(96.0 * ui_scale, 54.0 * ui_scale);
                                egui::Frame::default()
                                    .fill(palette.card_bg)
                                    .stroke(egui::Stroke::new(1.0_f32, palette.card_border))
                                    .corner_radius(6.0 * ui_scale)
                                    .inner_margin(egui::Margin::symmetric((6.0 * ui_scale).round() as i8, (3.0 * ui_scale).round() as i8))
                                    .show(ui, |ui| {
                                        ui.set_max_width((available - 12.0 * ui_scale).max(40.0));
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0 * ui_scale;
                                            if let Some(texture) = thumbnail {
                                                ui.add(
                                                    Image::new(SizedTexture::from_handle(texture))
                                                        .fit_to_exact_size(thumb),
                                                );
                                            } else {
                                                ui.allocate_space(thumb);
                                            }
                                            ui.label(
                                                RichText::new(truncate_two_lines(title, 66))
                                                    .size(11.0 * ui_scale)
                                                    .color(palette.text),
                                            );
                                        });
                                    });
                            }
                        }

                        // Inline viewer GIF/WebP (role-gated, capped).
                        if config.viewer_media_enabled {
                            if let Some(media_url) = &message.media_url {
                                if let Some(anim) = self.media_cache.get(media_url) {
                                    if let Some(texture) = current_emote_texture(anim, config.animate_emotes) {
                                        let tex_size = texture.size_vec2();
                                        let max_w = 140.0 * ui_scale;
                                        let max_h = 90.0 * ui_scale;
                                        let scale = (max_w / tex_size.x.max(1.0)).min(max_h / tex_size.y.max(1.0)).min(1.0);
                                        let size = egui::vec2((tex_size.x * scale).max(1.0), (tex_size.y * scale).max(1.0));
                                        ui.add_space(2.0 * ui_scale);
                                        ui.add(
                                            Image::new(SizedTexture::from_handle(texture))
                                                .fit_to_exact_size(size)
                                                .corner_radius(6.0 * ui_scale),
                                        );
                                    }
                                }
                            }
                        }

                        // Inline Twitch built-in picker GIF (role-gated, capped).
                        if config.twitch_builtin_gifs {
                            if let Some(key) = &message.builtin_gif {
                                if let Some(anim) = self.media_cache.get(key) {
                                    if let Some(texture) = current_emote_texture(anim, config.animate_emotes) {
                                        let tex_size = texture.size_vec2();
                                        let max_w = 140.0 * ui_scale;
                                        let max_h = 90.0 * ui_scale;
                                        let scale = (max_w / tex_size.x.max(1.0)).min(max_h / tex_size.y.max(1.0)).min(1.0);
                                        let size = egui::vec2((tex_size.x * scale).max(1.0), (tex_size.y * scale).max(1.0));
                                        ui.add_space(2.0 * ui_scale);
                                        ui.add(
                                            Image::new(SizedTexture::from_handle(texture))
                                                .fit_to_exact_size(size)
                                                .corner_radius(6.0 * ui_scale),
                                        );
                                    }
                                }
                            }
                        }

                        // Translation sub-block: tinted pill with cyan bar.
                        if let Some(translated) = translation {
                            let trimmed = translated.trim();
                            let unique = !trimmed.is_empty() && trimmed != message.text.trim();
                            if unique {
                                self.draw_translation(ui, trimmed, font.clone(), palette, ui_scale);
                            }
                        }
                    },
                );
            });
        // Known chat bots / promo links get an amber accent bar; reward cards
        // use the reward accent and Twitch highlights a gold accent edge.
        if message.is_bot || accented {
            let rect = frame.response.rect;
            let bar_w = 3.5 * ui_scale;
            let bar_rect = if right_side {
                egui::Rect::from_min_size(egui::pos2(rect.max.x - bar_w, rect.min.y), egui::vec2(bar_w, rect.height()))
            } else {
                egui::Rect::from_min_size(rect.min, egui::vec2(bar_w, rect.height()))
            };
            let bar = if message.is_bot {
                palette.bot_accent
            } else if message.is_reward {
                palette.reward_accent
            } else if palette.dark {
                Color32::from_rgb(255, 215, 0)
            } else {
                Color32::from_rgb(161, 98, 7)
            };
            ui.painter().rect_filled(bar_rect, 1.5 * ui_scale, bar);
        }
        // Soft horizontal accent gradient on highlighted/accented cards.
        if config.card_side_gradient
            && (accented || message.is_bot || message.is_highlighted)
        {
            let accent = if message.is_bot {
                palette.bot_accent
            } else if message.is_reward {
                palette.reward_accent
            } else if message.is_twitch_highlight {
                if palette.dark {
                    Color32::from_rgb(255, 215, 0)
                } else {
                    Color32::from_rgb(161, 98, 7)
                }
            } else {
                let c = hex_color(
                    &config.translation_color,
                    Color32::from_rgb(253, 224, 71),
                );
                if palette.dark {
                    c
                } else {
                    // Saturated but readable tint on bright cards so the glow
                    // stays visible instead of a washed-out pale band.
                    darken_to_max_luminance(c, 150.0)
                }
            };
            draw_side_gradient(
                ui.painter(),
                frame.response.rect,
                accent,
                ui_scale,
                right_side,
                palette.dark,
                message.created_at.elapsed().as_secs_f32(),
            );
        }
        let _ = &message.censored;
        frame.response.rect.height()
    }

    /// Nested quote box: themed backdrop, 3px purple left bar, bold @author,
    /// 12px high-contrast wrapped text (max 3 lines), prefixed with `\u{21B3} `.
    fn draw_reply_quote(&self, ui: &mut Ui, ctx: &crate::model::ReplyContext, palette: OverlayPalette, ui_scale: f32) {
        let resp = egui::Frame::default()
            .fill(palette.card_bg)
            .stroke(egui::Stroke::new(1.0_f32, palette.card_border))
            .corner_radius(6.0 * ui_scale)
            .inner_margin(egui::Margin {
                left: (10.0 * ui_scale).round() as i8,
                right: (7.0 * ui_scale).round() as i8,
                top: (6.0 * ui_scale).round() as i8,
                bottom: (6.0 * ui_scale).round() as i8,
            })
            .show(ui, |ui| {
                ui.with_layout(
                    egui::Layout::top_down(egui::Align::LEFT).with_cross_justify(false),
                    |ui| {
                        let width = ui.available_width().max(40.0 * ui_scale);
                        let mut job = egui::text::LayoutJob::default();
                        job.wrap = egui::text::TextWrapping {
                            max_width: width,
                            max_rows: 3,
                            ..Default::default()
                        };
                        job.break_on_newline = false;
                        let quote_size = 12.0 * ui_scale;
                        let author_format = egui::text::TextFormat {
                            font_id: bold_font(quote_size),
                            color: palette.quote_author,
                            ..Default::default()
                        };
                        let body_format = egui::text::TextFormat {
                            font_id: egui::FontId::new(quote_size, egui::FontFamily::Monospace),
                            color: palette.text,
                            ..Default::default()
                        };
                        job.append(
                            &format!("\u{21B3} @{}: ", ctx.author),
                            0.0,
                            author_format,
                        );
                        let clean = ctx.snippet.replace(['\n', '\r'], " ");
                        job.append(&clean, 0.0, body_format);
                        let galley = ui.painter().layout_job(job);
                        let (rect, _) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
                        ui.painter().galley(rect.min, galley, palette.text);
                    },
                );
            });
        let rect = resp.response.rect;
        ui.painter().rect_filled(
            egui::Rect::from_min_size(rect.min, egui::vec2(3.0 * ui_scale, rect.height())),
            1.0 * ui_scale,
            palette.accent,
        );
    }

    /// Translation sub-block: themed backdrop, 2.5px cyan left bar, link-colored text.
    fn draw_translation(&self, ui: &mut Ui, text: &str, font: FontId, palette: OverlayPalette, ui_scale: f32) {
        let resp = egui::Frame::default()
            .fill(palette.card_bg)
            .stroke(egui::Stroke::new(1.0_f32, palette.card_border))
            .corner_radius(5.0 * ui_scale)
            .inner_margin(egui::Margin {
                left: (9.0 * ui_scale).round() as i8,
                right: (7.0 * ui_scale).round() as i8,
                top: (5.0 * ui_scale).round() as i8,
                bottom: (5.0 * ui_scale).round() as i8,
            })
            .show(ui, |ui| {
                ui.with_layout(
                    egui::Layout::top_down(egui::Align::LEFT).with_cross_justify(false),
                    |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(text).font(font).color(palette.tr_text))
                                .wrap(),
                        );
                    },
                );
            });
        let rect = resp.response.rect;
        ui.painter().rect_filled(
            egui::Rect::from_min_size(rect.min, egui::vec2(2.5 * ui_scale, rect.height())),
            1.0 * ui_scale,
            palette.tr_bar,
        );
    }

    /// Every system/subscription/streak/first-message notification gets the
    /// active theme's opaque rounded card with a 3.5px solid purple left bar.
    fn draw_system_entry(
        &self,
        ui: &mut Ui,
        text: &str,
        style: SystemStyle,
        font: &FontId,
        card_max_width: f32,
        palette: OverlayPalette,
        ui_scale: f32,
        right_side: bool,
        card_side_gradient: bool,
        age: f32,
    ) -> f32 {
        let is_bot = text.to_ascii_lowercase().contains("https://")
            || text.to_ascii_lowercase().contains("http://");
        let bar = if is_bot { palette.bot_accent } else { palette.accent };
        let response = egui::Frame::default()
            .fill(palette.card_bg)
            .stroke(egui::Stroke::new(1.0_f32, palette.card_border))
            .corner_radius(8.0 * ui_scale)
            .inner_margin(egui::Margin {
                left: (11.0 * ui_scale).round() as i8,
                right: (9.0 * ui_scale).round() as i8,
                top: (7.0 * ui_scale).round() as i8,
                bottom: (7.0 * ui_scale).round() as i8,
            })
            .show(ui, |ui| {
                let align = if right_side { egui::Align::Max } else { egui::Align::Min };
                ui.with_layout(
                    egui::Layout::top_down(align).with_cross_justify(false),
                    |ui| {
                        ui.set_max_width((card_max_width - 20.0 * ui_scale).max(40.0 * ui_scale));
                        let (_, style_color, _) = style.visuals();
                        let base_color = if style.is_framed() || is_bot {
                            palette.text
                        } else if palette.dark {
                            hex_color(style_color, palette.text)
                        } else {
                            light_system_text_color(style, style_color, palette.text)
                        };
                        ui.add(egui::Label::new(RichText::new(text).font(font.clone()).color(base_color)).wrap());
                    },
                );
            });
        let rect = response.response.rect;
        let bar_w = 3.5 * ui_scale;
        let bar_rect = if right_side {
            egui::Rect::from_min_size(egui::pos2(rect.max.x - bar_w, rect.min.y), egui::vec2(bar_w, rect.height()))
        } else {
            egui::Rect::from_min_size(rect.min, egui::vec2(bar_w, rect.height()))
        };
        ui.painter().rect_filled(bar_rect, 1.5 * ui_scale, bar);
        if card_side_gradient {
            draw_side_gradient(
                ui.painter(),
                rect,
                bar,
                ui_scale,
                right_side,
                palette.dark,
                age,
            );
        }
        rect.height()
    }

    /// Compact single-line badge sized exactly to its text (never stretched vertically).
    fn draw_pill(
        &self,
        ui: &mut Ui,
        text: &str,
        bg: Color32,
        mut font: FontId,
        size: f32,
        ui_scale: f32,
    ) {
        font.size = size.max(9.0 * ui_scale);
        let luminance = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
        let fg = if luminance < 140.0 {
            Color32::WHITE
        } else {
            Color32::from_rgb(26, 26, 26)
        };
        let galley = ui
            .painter()
            .layout_no_wrap(text.to_owned(), font, fg);
        let pad = egui::vec2(6.0 * ui_scale, 2.0 * ui_scale);
        let desired = galley.size() + pad * 2.0;
        let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
        ui.painter().rect_filled(rect, 4.0 * ui_scale, bg);
        ui.painter().galley(rect.min + pad, galley, fg);
    }

    fn draw_message_text(
        &self,
        ui: &mut Ui,
        message: &ChatMessage,
        config: &OverlayConfig,
        font: FontId,
        color: Color32,
        ui_scale: f32,
    ) {
        if message.emotes.is_empty() {
            ui.label(RichText::new(message.text.clone()).font(font).color(color));
            return;
        }
        let chars: Vec<char> = message.text.chars().collect();
        let mut cursor = 0usize;
        let size = (config.emote_size.clamp(14, 48) as f32 * ui_scale).round();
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
            // Safe fallback: a missing, failed-to-decode or blank/zero-sized
            // emote renders the original plain-text word, never dashes or an
            // empty animated placeholder.
            let texture = self
                .emotes
                .get(id)
                .and_then(|anim| current_emote_texture(anim, config.animate_emotes))
                .filter(|tex| {
                    if !config.safe_emote_fallback {
                        return true;
                    }
                    let s = tex.size_vec2();
                    s.x > 0.0 && s.y > 0.0
                });
            if let Some(texture) = texture {
                let image = Image::new(SizedTexture::from_handle(texture))
                    .fit_to_exact_size(egui::Vec2::splat(size));
                ui.add(image);
            } else {
                let fragment: String = chars[*start..*end].iter().collect();
                if !fragment.is_empty() {
                    ui.label(RichText::new(fragment).font(font.clone()).color(color));
                }
            }
            cursor = *end;
        }
        if cursor < chars.len() {
            let fragment: String = chars[cursor..].iter().collect();
            ui.label(RichText::new(fragment).font(font).color(color));
        }
    }

    /// Compact inline alert sub-card rendered inside the triggering user's chat
    /// card (`\u{2726} <label>` badge + smoothly scaled image/GIF), fading out
    /// over the last 250 ms of its duration while the message stays readable.
    #[allow(clippy::too_many_arguments)]
    fn draw_inline_alert(
        &self,
        ui: &mut Ui,
        alert: &crate::model::ChatAlert,
        config: &OverlayConfig,
        alerts: &AlertsConfig,
        font: FontId,
        palette: OverlayPalette,
        ui_scale: f32,
        right_side: bool,
    ) {
        let Some(def) = alerts.alerts.get(alert.index) else { return; };
        let duration = def.duration.clamp(500, 60_000);
        let elapsed_ms = alert.started_at.elapsed().as_millis();
        if elapsed_ms >= u128::from(duration) {
            return;
        }
        let remaining_ms = (duration as u128 - elapsed_ms) as u64;
        let fade = (remaining_ms as f32 / 250.0).clamp(0.0, 1.0);
        let width = ui.available_width().max(40.0 * ui_scale);
        let align = if right_side { egui::Align::Max } else { egui::Align::Min };
        ui.scope(|ui| {
            ui.multiply_opacity(fade);
            ui.allocate_ui_with_layout(
                egui::vec2(width, 0.0),
                egui::Layout::top_down(align).with_cross_justify(false),
                |ui| {
                    ui.set_max_width(width);
                    self.draw_alert_body(
                        ui,
                        alert.index,
                        alert.token,
                        config,
                        alerts,
                        font,
                        palette,
                        ui_scale,
                        align,
                    );
                },
            );
        });
    }

    /// Compact standalone alert used only by the control panel's "Test alert"
    /// button (there is no triggering chat card). Anchored at the top of the
    /// chat column at card width instead of a large centered popup.
    fn draw_test_alert(
        &self,
        ui: &mut Ui,
        config: &OverlayConfig,
        alerts: &AlertsConfig,
        palette: OverlayPalette,
        ui_scale: f32,
        card_width: f32,
        right_side: bool,
    ) {
        let Some((index, started)) = self.test_alert else { return; };
        let duration = alerts
            .alerts
            .get(index)
            .map_or(4000, |def| def.duration.clamp(500, 60_000));
        let elapsed_ms = started.elapsed().as_millis();
        if elapsed_ms >= u128::from(duration) {
            return;
        }
        let remaining_ms = (duration as u128 - elapsed_ms) as u64;
        let fade = (remaining_ms as f32 / 250.0).clamp(0.0, 1.0);
        let width = card_width.min(ui.available_width()).max(60.0 * ui_scale);
        let align = if right_side { egui::Align::Max } else { egui::Align::Min };
        ui.scope(|ui| {
            ui.multiply_opacity(fade);
            ui.allocate_ui_with_layout(
                egui::vec2(width, 0.0),
                egui::Layout::top_down(align).with_cross_justify(false),
                |ui| {
                    ui.set_max_width(width);
                    self.draw_alert_body(
                        ui,
                        index,
                        0,
                        config,
                        alerts,
                        FontId::monospace((14.0 * ui_scale).round()),
                        palette,
                        ui_scale,
                        align,
                    );
                },
            );
        });
        ui.add_space(6.0 * ui_scale);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_alert_body(
        &self,
        ui: &mut Ui,
        index: usize,
        token: u64,
        config: &OverlayConfig,
        alerts: &AlertsConfig,
        font: FontId,
        palette: OverlayPalette,
        ui_scale: f32,
        align: egui::Align,
    ) {
        let gold = if palette.dark {
            Color32::from_rgb(255, 215, 0)
        } else {
            Color32::from_rgb(161, 98, 7)
        };
        let label = alerts
            .alerts
            .get(index)
            .map(|alert| truncate_two_lines(&alert.label, 40))
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| "ALERT".to_owned());
        egui::Frame::default()
            .fill(palette.card_bg)
            .stroke(egui::Stroke::new(1.2 * ui_scale, gold))
            .corner_radius(6.0 * ui_scale)
            .inner_margin(egui::Margin::symmetric(
                (7.0 * ui_scale).round() as i8,
                (5.0 * ui_scale).round() as i8,
            ))
            .show(ui, |ui| {
                ui.with_layout(egui::Layout::top_down(align).with_cross_justify(false), |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0 * ui_scale;
                    let badge_font = bold_font((font.size * 0.86).max(9.0 * ui_scale));
                    let badge_text = format!("\u{2726} {}", label);
                    let galley = ui.painter().layout_no_wrap(badge_text, badge_font, gold);
                    let pad = egui::vec2(6.0 * ui_scale, 2.0 * ui_scale);
                    let (badge_rect, _) =
                        ui.allocate_exact_size(galley.size() + pad * 2.0, egui::Sense::hover());
                    let tint = Color32::from_rgba_unmultiplied(gold.r(), gold.g(), gold.b(), 28);
                    ui.painter().rect_filled(badge_rect, 4.0 * ui_scale, tint);
                    ui.painter().galley(badge_rect.min + pad, galley, gold);

                    // Smoothly scale the image to the chat card width with a
                    // bounded height so tall or wide alerts never dominate chat.
                    if let Some(anim) = self.alert_anims.get(&token) {
                        if let Some(texture) =
                            current_emote_texture(anim, config.animate_emotes)
                        {
                            let tex_size = texture.size_vec2();
                            let max_w = (ui.available_width() - 4.0 * ui_scale).max(24.0);
                            let max_h = 130.0 * ui_scale;
                            let scale = (max_w / tex_size.x.max(1.0))
                                .min(max_h / tex_size.y.max(1.0))
                                .min(1.5);
                            let size = egui::vec2(
                                (tex_size.x * scale).max(1.0),
                                (tex_size.y * scale).max(1.0),
                            );
                            ui.add(
                                Image::new(SizedTexture::from_handle(texture))
                                    .fit_to_exact_size(size)
                                    .corner_radius(4.0 * ui_scale),
                            );
                        }
                    }
                });
            });
    }
}

fn bold_font(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("overlay_bold".into()))
}

/// Soft horizontal accent gradient on a card's accent edge. Both layers are
/// drawn as a SINGLE hardware-interpolated `egui::Mesh` spanning the card's full
/// height (`rect.min.y..rect.max.y`) and clamped to `rect.min.x..rect.max.x`, so
/// the fades are perfectly linear with zero vertical banding/striping.
///
/// * Static side glow: `alpha = 11` at the accent edge fading to `0` at `35%`
///   of the card width on dark themes; `alpha = 30` fading across `42%` on light
///   themes (so the tint stays visible on bright cards). Mirrored for right cards.
/// * One-shot glass shimmer (`age < ~0.85s`): a diagonal (slanted) glass
///   reflection, tinted 75% accent + 25% white on dark themes and pure saturated
///   `accent` on light themes, built from a soft outer halo plus a crisp narrow
///   inner core (peak `alpha = 14` dark / `36` light) that sweeps smoothly from
///   `rect.min.x` to `rect.max.x`.
#[allow(clippy::too_many_arguments)]
fn draw_side_gradient(
    painter: &egui::Painter,
    card_rect: egui::Rect,
    accent: Color32,
    _ui_scale: f32,
    right_side: bool,
    dark: bool,
    age: f32,
) {
    let card = card_rect;
    if card.width() <= 0.0 || card.height() <= 0.0 {
        return;
    }
    // Clip to the card itself so a swept band can never bleed outside it.
    let painter = painter.with_clip_rect(card);
    let left = card.min.x;
    let right = card.max.x;
    let top = card.min.y;
    let bottom = card.max.y;

    // Static side glow: accent at the outer edge, linear fade to 0 at 35% on
    // dark themes. Light themes need a stronger, wider tint to read against a
    // bright card surface: edge alpha 30 fading across 42% of the width.
    let (glow_peak, glow_frac) = if dark { (11.0, 0.35) } else { (30.0, 0.42) };
    let glow_peak = glow_peak / 255.0;
    let glow_w = card.width() * glow_frac;
    let (edge, fade_end) = if right_side {
        (right, right - glow_w)
    } else {
        (left, left + glow_w)
    };
    let mut mesh = egui::Mesh::default();
    push_h_gradient_quad(
        &mut mesh,
        top,
        bottom,
        accent,
        &[(left, alpha_at_1d(left, edge, fade_end, glow_peak)), (right, alpha_at_1d(right, edge, fade_end, glow_peak))],
    );
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(2, 1, 3);
    painter.add(egui::Shape::mesh(mesh));

    // One-shot diagonal glass reflection sweeping across the card.
    if age >= 0.0 && age < SHIMMER_SWEEP_SECS {
        let t = (age / SHIMMER_SWEEP_SECS).clamp(0.0, 1.0);
        // Smooth glide: ease-in/ease-out from the left edge to the right edge.
        let eased = t * t * (3.0 - 2.0 * t);
        let center = left + (right - left) * eased;
        // Slanted reflection line (~25 degrees): the top edge is shifted right
        // relative to the bottom edge, clamped inside the card bounds.
        let slant = card.height() * 0.45;
        let blend = |lo: u8, hi: u8| -> u8 {
            // 75% accent + 25% white.
            (((lo as u16) * 3 + (hi as u16)) / 4) as u8
        };
        // Light themes use the pure saturated accent so the colored sweep is
        // clearly visible on bright cards; dark themes blend 25% white in.
        let tint = if dark {
            Color32::from_rgba_unmultiplied(
                blend(accent.r(), 255),
                blend(accent.g(), 255),
                blend(accent.b(), 255),
                255,
            )
        } else {
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 255)
        };
        let peak = (if dark { 14.0 } else { 36.0 }) as f32 / 255.0;
        // Soft smoothstep falloff from the reflection center line.
        let alpha_at = |x: f32, half: f32| -> u8 {
            let d = (x - center).abs() / half.max(0.001);
            let f = 1.0 - d.clamp(0.0, 1.0);
            (peak * f * f * (3.0 - 2.0 * f) * 255.0).round().clamp(0.0, 255.0) as u8
        };
        // Build a slanted triangle-strip mesh from `(bottom_x, alpha)` stops.
        let diag_mesh = |half: f32| -> egui::Mesh {
            let lo = (center - half).max(left);
            let hi = (center + half).min(right);
            if hi <= lo {
                return egui::Mesh::default();
            }
            let steps = 14usize;
            let mut xs: Vec<f32> = Vec::with_capacity(steps + 2);
            xs.push(left);
            for i in 0..=steps {
                let x = lo + (hi - lo) * i as f32 / steps as f32;
                if x > left && x < right {
                    xs.push(x);
                }
            }
            xs.push(right);
            let mut mesh = egui::Mesh::default();
            for &xb in &xs {
                let xt = (xb + slant).clamp(left, right);
                let a = alpha_at(xb, half);
                let color = Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), a);
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: egui::pos2(xt, top),
                    uv: egui::epaint::WHITE_UV,
                    color,
                });
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: egui::pos2(xb, bottom),
                    uv: egui::epaint::WHITE_UV,
                    color,
                });
            }
            for i in 0..mesh.vertices.len() / 2 - 1 {
                let base = (i as u32) * 2;
                mesh.add_triangle(base, base + 1, base + 2);
                mesh.add_triangle(base + 2, base + 1, base + 3);
            }
            mesh
        };
        // Soft outer halo (wide, weak) behind the crisp narrow inner core.
        let mut halo = diag_mesh(card.width() * 0.17);
        for v in &mut halo.vertices {
            let a = v.color.a() as u16;
            v.color = Color32::from_rgba_unmultiplied(
                tint.r(),
                tint.g(),
                tint.b(),
                (a * 40 / 100) as u8,
            );
        }
        painter.add(egui::Shape::mesh(halo));
        painter.add(egui::Shape::mesh(diag_mesh(card.width() * 0.05)));
    }
}

/// Alpha (0..=1 peak) for a linear fade from `edge` (peak) to `fade_end` (zero),
/// clamped so anything outside the `edge..fade_end` span is the nearer endpoint.
fn alpha_at_1d(x: f32, edge: f32, fade_end: f32, peak: f32) -> u8 {
    let span = fade_end - edge;
    let t = if span.abs() < f32::EPSILON {
        0.0
    } else {
        ((x - edge) / span).clamp(0.0, 1.0)
    };
    ((1.0 - t) * peak * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Append one full-height quad to `mesh`, with one vertex pair per `(x, alpha)`
/// stop so the GPU interpolates the horizontal fade between stops.
fn push_h_gradient_quad(
    mesh: &mut egui::Mesh,
    top: f32,
    bottom: f32,
    rgb: Color32,
    stops: &[(f32, u8)],
) {
    for &(x, a) in stops {
        let color = Color32::from_rgba_unmultiplied(rgb.r(), rgb.g(), rgb.b(), a);
        mesh.vertices.push(egui::epaint::Vertex {
            pos: egui::pos2(x, top),
            uv: egui::epaint::WHITE_UV,
            color,
        });
        mesh.vertices.push(egui::epaint::Vertex {
            pos: egui::pos2(x, bottom),
            uv: egui::epaint::WHITE_UV,
            color,
        });
    }
}

fn truncate_two_lines(value: &str, max_chars: usize) -> String {
    let clean = value.replace('\n', " ").replace('\r', " ");
    let chars: Vec<char> = clean.chars().collect();
    if chars.len() <= max_chars {
        clean
    } else {
        let mut out: String = chars[..max_chars].iter().collect();
        out.push('\u{2026}');
        out
    }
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

/// Decode a viewer media image (GIF/WebP/PNG/JPG) for inline chat display.
/// Capped to 140x90px (overlay will also scale by ui_scale at draw time).
fn load_media_anim(ctx: &Context, name: &str, bytes: &[u8]) -> Option<EmoteAnim> {
    let is_gif = bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a");
    let is_webp = bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP";
    let mut frames: Vec<EmoteFrame> = Vec::new();
    let push_frame = |frames: &mut Vec<EmoteFrame>, index: usize, img: image::DynamicImage, delay_ms: u64| {
        let img = img.thumbnail(280, 180);
        let (w, h) = img.dimensions();
        if w == 0 || h == 0 {
            return;
        }
        let rgba = img.to_rgba8();
        let color_image = egui::ColorImage::from_rgba_unmultiplied(
            [w as usize, h as usize],
            rgba.as_raw(),
        );
        let texture = ctx.load_texture(
            format!("{}_{}", name, index),
            color_image,
            TextureOptions::LINEAR,
        );
        frames.push(EmoteFrame { texture, delay: Duration::from_millis(delay_ms) });
    };
    if is_gif {
        if let Ok(decoder) = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)) {
            for (i, frame) in decoder.into_frames().take(90).enumerate() {
                let Ok(frame) = frame else { break; };
                let delay_ms = frame_delay_ms(frame.delay());
                push_frame(&mut frames, i, image::DynamicImage::ImageRgba8(frame.into_buffer()), delay_ms);
            }
        }
    } else if is_webp && has_webp_anim_chunks(bytes) {
        if let Ok(decoder) = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)) {
            for (i, frame) in decoder.into_frames().take(90).enumerate() {
                let Ok(frame) = frame else { break; };
                let delay_ms = frame_delay_ms(frame.delay());
                push_frame(&mut frames, i, image::DynamicImage::ImageRgba8(frame.into_buffer()), delay_ms);
            }
        }
    }
    if frames.is_empty() {
        let img = image::load_from_memory(bytes).ok()?;
        push_frame(&mut frames, 0, img, 100);
    }
    if frames.is_empty() {
        return None;
    }
    let total_ms = frames.iter().map(|f| f.delay.as_millis() as u64).sum::<u64>().max(20);
    Some(EmoteAnim { frames, total: Duration::from_millis(total_ms) })
}

/// Decode an alert image/GIF/WebP at display resolution (up to 320x240),
/// preserving frames and delays for animated formats.
fn load_alert_anim(ctx: &Context, name: &str, bytes: &[u8]) -> Option<EmoteAnim> {
    let is_gif = bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a");
    let is_webp = bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP";
    let mut frames: Vec<EmoteFrame> = Vec::new();
    let push_frame = |frames: &mut Vec<EmoteFrame>, index: usize, img: image::DynamicImage, delay_ms: u64| {
        let img = img.thumbnail(320, 240);
        let (w, h) = img.dimensions();
        if w == 0 || h == 0 {
            return;
        }
        let rgba = img.to_rgba8();
        let color_image = egui::ColorImage::from_rgba_unmultiplied(
            [w as usize, h as usize],
            rgba.as_raw(),
        );
        let texture = ctx.load_texture(
            format!("{}_{}", name, index),
            color_image,
            TextureOptions::LINEAR,
        );
        frames.push(EmoteFrame { texture, delay: Duration::from_millis(delay_ms) });
    };
    if is_gif {
        if let Ok(decoder) = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)) {
            for (i, frame) in decoder.into_frames().take(90).enumerate() {
                let Ok(frame) = frame else { break; };
                let delay_ms = frame_delay_ms(frame.delay());
                push_frame(&mut frames, i, image::DynamicImage::ImageRgba8(frame.into_buffer()), delay_ms);
            }
        }
    } else if is_webp && has_webp_anim_chunks(bytes) {
        if let Ok(decoder) = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)) {
            for (i, frame) in decoder.into_frames().take(90).enumerate() {
                let Ok(frame) = frame else { break; };
                let delay_ms = frame_delay_ms(frame.delay());
                push_frame(&mut frames, i, image::DynamicImage::ImageRgba8(frame.into_buffer()), delay_ms);
            }
        }
    }
    if frames.is_empty() {
        let img = image::load_from_memory(bytes).ok()?;
        push_frame(&mut frames, 0, img, 100);
    }
    if frames.is_empty() {
        return None;
    }
    let total_ms = frames.iter().map(|f| f.delay.as_millis() as u64).sum::<u64>().max(20);
    Some(EmoteAnim { frames, total: Duration::from_millis(total_ms) })
}

/// Load a persisted clip thumbnail from the filesystem cache.
pub(crate) fn load_cached_clip_thumbnail(ctx: &Context, slug: &str) -> Option<TextureHandle> {
    let path = crate::config::clip_thumbnail_path(slug)?;
    let bytes = std::fs::read(path).ok()?;
    load_thumbnail(ctx, slug, &bytes)
}

pub(crate) fn load_thumbnail(ctx: &Context, slug: &str, bytes: &[u8]) -> Option<TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?.thumbnail(160, 90);
    let (width, height) = img.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let rgba = img.to_rgba8();
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [width as usize, height as usize],
        rgba.as_raw(),
    );
    Some(ctx.load_texture(
        format!("clip_thumb_{}", slug),
        image,
        TextureOptions::LINEAR,
    ))
}

/// Downscale decoded emote frames to 75% with a 24x24 internal cap using
/// fast triangle (bilinear) sampling. Cuts GPU/CPU fill-rate by default.
fn downscale_rgba(rgba: &image::RgbaImage) -> image::RgbaImage {
    let (w, h) = rgba.dimensions();
    let tw = ((w as f32 * 0.75).round() as u32).clamp(1, 24).min(w);
    let th = ((h as f32 * 0.75).round() as u32).clamp(1, 24).min(h);
    if tw == w && th == h {
        rgba.clone()
    } else {
        image::imageops::resize(rgba, tw, th, image::imageops::FilterType::Triangle)
    }
}

fn load_emote_anim(
    ctx: &Context,
    name: &str,
    bytes: &[u8],
    high_quality: bool,
) -> Option<EmoteAnim> {
    // Detect animated formats by magic bytes (not URL extension).
    let is_gif = bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a");
    let is_webp = bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP";
    let is_animated_webp = is_webp && has_webp_anim_chunks(bytes);
    let mut frames: Vec<EmoteFrame> = Vec::new();
    let tex_name = if high_quality { name.to_owned() } else { format!("{}_lq", name) };

    let push_frame = |frames: &mut Vec<EmoteFrame>,
                      index: usize,
                      rgba: image::RgbaImage,
                      delay_ms: u64| {
        let rgba = if high_quality { rgba } else { downscale_rgba(&rgba) };
        let (w, h) = rgba.dimensions();
        if w == 0 || h == 0 {
            return;
        }
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [w as usize, h as usize],
            rgba.as_raw(),
        );
        let texture = ctx.load_texture(format!("{}_{}", tex_name, index), image, TextureOptions::LINEAR);
        frames.push(EmoteFrame { texture, delay: Duration::from_millis(delay_ms) });
    };

    if is_gif {
        if let Ok(decoder) = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)) {
            for (i, frame) in decoder.into_frames().take(90).enumerate() {
                let Ok(frame) = frame else { break; };
                let delay_ms = frame_delay_ms(frame.delay());
                push_frame(&mut frames, i, frame.into_buffer(), delay_ms);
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
                    push_frame(&mut frames, i, frame.into_buffer(), delay_ms);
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
        push_frame(&mut frames, 0, image, 100);
    }

    let total_ms = frames.iter().map(|f| f.delay.as_millis() as u64).sum::<u64>().max(20);
    Some(EmoteAnim { frames, total: Duration::from_millis(total_ms) })
}

/// Delay in milliseconds from an `image` crate `Delay` (numerator/denominator is already ms).
/// Respect native GIF/WebP frame delays; only literally 0ms delays get the
/// standard browser fallback of 25ms.
fn frame_delay_ms(delay: image::Delay) -> u64 {
    let (numer, denom) = delay.numer_denom_ms();
    let ms = if denom == 0 {
        0
    } else {
        (numer as u64 + (denom as u64 / 2)) / denom as u64
    };
    if ms == 0 { 25 } else { ms }
}

/// Global elapsed clock -> (frame index, exact remaining ms in that frame).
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
            return (index, (d.max(1) - t).max(1));
        }
        t = t.saturating_sub(d.max(1));
    }
    (anim.frames.len() - 1, 1)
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

/// Readable system-message text color for light themes. Neutral status lines
/// (`Info`, plain events) use the dark slate secondary tone, while colored
/// statuses are mapped to deep, legible tones that never wash out on a bright
/// card (e.g. `[OK]` connect green -> `#0F766E`, info gray -> `#334155`).
fn light_system_text_color(
    style: SystemStyle,
    style_color: &str,
    fallback: Color32,
) -> Color32 {
    let deep = match style {
        SystemStyle::Info | SystemStyle::Clear => return fallback,
        SystemStyle::Connect | SystemStyle::Sub => Color32::from_rgb(15, 118, 110),
        SystemStyle::Event | SystemStyle::Announce => Color32::from_rgb(3, 105, 161),
        SystemStyle::Warn => Color32::from_rgb(161, 98, 7),
        SystemStyle::Error | SystemStyle::Ban | SystemStyle::Delete => {
            Color32::from_rgb(185, 28, 28)
        }
        SystemStyle::Timeout | SystemStyle::Raid => Color32::from_rgb(154, 52, 18),
        SystemStyle::Whisper | SystemStyle::FirstMsg => Color32::from_rgb(190, 24, 93),
        SystemStyle::GiftSub => Color32::from_rgb(113, 63, 18),
        SystemStyle::Bits => Color32::from_rgb(107, 33, 168),
    };
    // Clamp the mapped tone as a safety net so no status can ever be pale.
    let _ = style_color;
    darken_to_max_luminance(deep, 150.0)
}

/// Map Twitch role badge strings to crisp colored role pills.
fn role_badge(badge: &str) -> (&'static str, Color32) {
    match badge {
        "[LIVE]" | "LIVE" | "STREAMER" => ("LIVE", Color32::from_rgb(255, 75, 75)),
        "[MOD]" | "MOD" => ("MOD", Color32::from_rgb(0, 173, 3)),
        "[VIP]" | "VIP" => ("VIP", Color32::from_rgb(224, 5, 185)),
        "[SUB]" | "SUB" => ("SUB", Color32::from_rgb(145, 70, 255)),
        _ => ("MOD", Color32::from_rgb(90, 100, 120)),
    }
}

pub fn hex_color(value: &str, fallback: Color32) -> Color32 {
    Color32::from_hex(value).unwrap_or_else(|_| fallback)
}

/// Tint behind the whole chat column. Dark themes honor the user's custom
/// `bg_color`; the light theme uses the soft gray theme veil instead of a dark
/// tint, so a light overlay never shows a harsh black box.
fn backdrop_color(config: &OverlayConfig, palette: &OverlayPalette) -> Color32 {
    let opacity = config.opacity.clamp(0.0, 1.0);
    let max_alpha = palette.backdrop_alpha.max(1) as f32;
    let alpha = (opacity * max_alpha).round().clamp(0.0, 255.0) as u8;
    let bg = if palette.dark {
        hex_color(&config.bg_color, palette.backdrop)
    } else {
        palette.backdrop
    };
    Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), alpha)
}

/// Boost dark Twitch nick colors so they remain readable on dark overlays.
pub fn readable_name_color(color: Color32) -> Color32 {
    let [r, g, b, _] = color.to_array();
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

/// Keep bright accent colors readable on light-theme cards.
pub fn darken_for_light(color: Color32) -> Color32 {
    darken_to_max_luminance(color, 150.0)
}
