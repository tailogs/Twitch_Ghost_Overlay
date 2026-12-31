//! eframe application: transparent overlay viewport plus control panel viewport.

use crate::config::{
    AppState, FiltersConfig, OverlayConfig, OverlaySide, APP_STATE_FILE, FILTERS_CONFIG_FILE,
    OVERLAY_CONFIG_FILE,
};
use crate::i18n::{tr, Lang};
use crate::links;
use crate::log::{log as write_log, Level};
use crate::model::{AppHandle, ControlCommand, UiEvent};
use crate::overlay::{hex_color, load_thumbnail, OverlayView};
use crate::theme;
use crate::ui_common::{animated_tab_button, elevated_card, rich_tooltip, scroll_gutter, ThemePalette};
use egui::{
    Color32, Context, Id, Pos2, RichText, TextureHandle, Ui, Vec2, ViewportBuilder, ViewportClass,
    ViewportCommand, ViewportId,
};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub(crate) fn control_viewport() -> ViewportId {
    ViewportId::from_hash_of("twitch_ghost_control")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Connection,
    Links,
    Logs,
    Settings,
    Statistics,
    Filters,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinksFilter {
    All,
    ClipsOnly,
}

#[derive(Clone, Debug)]
pub(crate) enum UpdateCheck {
    Idle,
    Checking,
    Latest { version: String, url: String },
    Available { latest: String, current: String, url: String },
    Error { message: String, url: String },
}

/// Progress of the pre-connect Twitch channel existence probe.
#[derive(Clone, Debug)]
pub(crate) enum ChannelCheck {
    Idle,
    Checking { channel: String, since: Instant },
    NotFound { channel: String },
}

/// Colour coding of the transient bottom status banner.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StatusKind {
    Info,
    Ok,
    Error,
}

/// A transient status line shown in a centered pill at the bottom of the panel.
#[derive(Clone)]
pub(crate) struct StatusLine {
    pub(crate) text: String,
    pub(crate) kind: StatusKind,
    pub(crate) at: Instant,
}

#[derive(Clone)]
pub(crate) struct Draft {
    pub(crate) overlay: OverlayConfig,
    pub(crate) app: AppState,
    pub(crate) filters: FiltersConfig,
}

pub struct OverlayApp {
    handle: AppHandle,
    events: Mutex<mpsc::Receiver<UiEvent>>,
    overlay_view: OverlayView,
    control: ControlUi,
    last_geometry: Option<(i32, i32, i32, i32)>,
    last_root_visible_cmd: Option<bool>,
    last_min_inner_size_sent: bool,
    last_viewport_passthrough: Option<bool>,
    last_opacity: f32,
    last_click_through: bool,
    last_overlay_visible: bool,
    last_topmost_assert: Instant,
    /// Last known physical bounds of the target monitor plus the monitor index
    /// they belong to. A mismatch means the display/game resolution changed and
    /// the overlay geometry has to be recomputed.
    last_monitor_bounds: Option<(usize, (i32, i32, i32, i32))>,
    /// While set, the overlay draws a 2px accent border so resize changes are
    /// clearly visible, and keeps repainting until the highlight expires.
    resize_highlight_until: Option<Instant>,
    last_overlay_unlocked: bool,
    control_position_initialized: bool,
    /// True on the frame the Settings viewport was reopened from the tray, so a
    /// stale `close_requested()` from the previous X press is never re-processed
    /// (which would instantly re-hide the freshly shown window).
    control_just_opened: bool,
    #[cfg(windows)]
    hwnd: Option<isize>,
    /// Cached HWND of the Settings viewport (resolved through `EnumWindows`).
    #[cfg(windows)]
    control_hwnd: Option<isize>,
}

impl OverlayApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        handle: AppHandle,
        events: mpsc::Receiver<UiEvent>,
    ) -> Self {
        let (overlay, app, filters) = {
            let state = handle.state();
            (
                state.overlay.clone(),
                state.app.clone(),
                state.filters.clone(),
            )
        };
        let opacity = overlay.opacity;
        let geometry = (overlay.x, overlay.y, overlay.width, overlay.height);

        let mut app_struct = Self {
            control: ControlUi::new(Draft {
                overlay: overlay.clone(),
                app,
                filters,
            }),
            handle: handle.clone(),
            events: Mutex::new(events),
            overlay_view: OverlayView::new(),
            last_geometry: Some(geometry),
            last_root_visible_cmd: None,
            last_min_inner_size_sent: false,
            last_viewport_passthrough: None,
            last_opacity: -1.0,
            last_click_through: !overlay.click_through,
            last_overlay_visible: !overlay.overlay_visible,
            last_topmost_assert: Instant::now(),
            last_monitor_bounds: None,
            resize_highlight_until: None,
            last_overlay_unlocked: overlay.overlay_unlocked,
            // Always center once at startup, regardless of persisted position.
            control_position_initialized: false,
            control_just_opened: false,
            #[cfg(windows)]
            hwnd: None,
            #[cfg(windows)]
            control_hwnd: None,
        };

        configure_fonts(&cc.egui_ctx);

        if let Ok(mut guard) = handle.ui_ctx.lock() {
            *guard = Some(cc.egui_ctx.clone());
        }
        if let Ok(mut guard) = handle.overlay_ctx.lock() {
            *guard = Some(cc.egui_ctx.clone());
        }

        // Check for updates automatically, exactly once per launch (never on
        // every Settings window reopen).
        app_struct.control.trigger_update_check(&handle);

        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
            if let Ok(window_handle) = cc.window_handle() {
                if let RawWindowHandle::Win32(win32) = window_handle.as_raw() {
                    let hwnd = win32.hwnd.get() as isize;
                    configure_overlay_hwnd(
                        hwnd,
                        opacity,
                        overlay.click_through && !overlay.overlay_unlocked,
                    );
                    app_struct.hwnd = Some(hwnd);
                } else {
                    write_log(&handle.logs, Level::Warn, "unexpected window handle type");
                }
            } else {
                write_log(&handle.logs, Level::Warn, "cannot obtain overlay window handle");
            }
        }

        app_struct
    }

    fn control_builder(&mut self, language: Lang) -> ViewportBuilder {
        // Visibility is driven purely by egui viewport commands
        // (`ViewportCommand::Visible`) so winit/eframe and the glow swapchain stay
        // in sync. Raw Win32 `ShowWindow(SW_HIDE)` desynchronises them and makes
        // the Settings window freeze black on the second close.
        let visible = self.handle.is_control_visible();
        let mut builder = ViewportBuilder::default()
            .with_title(tr(language, "app_title"))
            .with_inner_size(Vec2::new(580.0, 560.0))
            .with_min_inner_size(Vec2::new(480.0, 420.0))
            // The viewport itself is kept alive for the whole process lifetime;
            // showing/hiding goes through `ViewportCommand::Visible`, and this
            // flag keeps the builder consistent with that state.
            .with_visible(visible)
            .with_resizable(true)
            // Hidden to the tray: the Settings window must never occupy a
            // taskbar button or an Alt+Tab slot (see `set_control_window_style`).
            .with_taskbar(false);
        // Center on the primary monitor once at startup, then let the window
        // manager remember where the user moves it on subsequent re-opens.
        if !self.control_position_initialized {
            builder = builder.with_position(initial_control_position());
            self.control_position_initialized = true;
            if let Ok(mut state) = self.handle.state.lock() {
                state.app.control_position_set = true;
            }
        }
        builder
    }

    fn process_tray_actions(&mut self, ctx: &Context) {
        // Tray unlock/lock uses an atomic request (no model enum change needed).
        // Apply it here on the UI thread so the Settings draft and shared config
        // never disagree.
        if crate::tray::take_unlock_toggle_request() {
            let unlocked = !self.control.draft.overlay.overlay_unlocked;
            self.control.draft.overlay.overlay_unlocked = unlocked;
            crate::tray::set_overlay_unlocked(unlocked);
            let (mut overlay, app, filters) = {
                let st = self.handle.state();
                (st.overlay.clone(), st.app.clone(), st.filters.clone())
            };
            overlay.overlay_unlocked = unlocked;
            {
                let mut state = self.handle.state();
                state.overlay.overlay_unlocked = unlocked;
            }
            std::thread::spawn(move || {
                crate::config::save(OVERLAY_CONFIG_FILE, &overlay);
                crate::config::save(APP_STATE_FILE, &app);
                crate::config::save(FILTERS_CONFIG_FILE, &filters);
            });
            self.control.last_saved_signature = Some(config_signature(&self.control.draft));
            ctx.request_repaint_of(ViewportId::ROOT);
            ctx.request_repaint();
        }

        // Drain tray actions on UI thread to avoid tray/UI deadlocks.
        let mut actions = Vec::new();
        if let Ok(rx) = self.handle.tray_actions_rx.lock() {
            while let Ok(action) = rx.try_recv() {
                actions.push(action);
            }
        }
        for action in actions {
            match action {
                crate::model::TrayAction::OpenControl => {
                    self.handle.show_control();
                    // Purely egui-driven restore: the Settings viewport is never
                    // destroyed, so `Visible(true)` + `Minimized(false)` + `Focus`
                    // re-shows it instantly without touching the glow swapchain.
                    let control_id = control_viewport();
                    ctx.send_viewport_cmd_to(control_id, ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd_to(control_id, ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd_to(control_id, ViewportCommand::Focus);
                    ctx.request_repaint_of(control_id);
                    ctx.request_repaint();
                    // Suppress the stale `close_requested()` left over from the
                    // previous X press so the window is not re-hidden this frame.
                    self.control_just_opened = true;
                }
                crate::model::TrayAction::ToggleOverlay => {
                    let visible = self.handle.toggle_overlay_visible();
                    // Apply immediately for reliability. Do NOT use ViewportCommand::Visible(false)
                    // on Windows root viewport: it can stop the eframe/winit event loop and freeze tray handling.
                    // We keep the viewport alive and "hide" via geometry/alpha/passthrough in apply_geometry().
                    if visible {
                        // Restore viewport presence; actual geometry/alpha are applied by apply_geometry().
                        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Visible(true));
                    }
                    // Persist immediately (background) so tray-only toggles survive restarts.
                    let (mut overlay, app, filters) = {
                        let st = self.handle.state();
                        (st.overlay.clone(), st.app.clone(), st.filters.clone())
                    };
                    overlay.overlay_visible = visible;
                    overlay.click_through = self.handle.click_through.load(Ordering::Relaxed);
                    std::thread::spawn(move || {
                        crate::config::save(OVERLAY_CONFIG_FILE, &overlay);
                        crate::config::save(APP_STATE_FILE, &app);
                        crate::config::save(FILTERS_CONFIG_FILE, &filters);
                    });
                    // Keep control draft/autosave signature in sync.
                    self.control.draft.overlay.overlay_visible = visible;
                    self.control.last_saved_overlay_visible = visible;
                    self.control.last_saved_signature = Some(config_signature(&self.control.draft));
                    // Wake the overlay viewport immediately so showing it (and its
                    // backdrop, even with no messages) is visible without delay.
                    ctx.request_repaint_of(ViewportId::ROOT);
                    ctx.request_repaint();
                }
                crate::model::TrayAction::ToggleClickThrough => {
                    let click_through = self.handle.toggle_click_through();
                    let passthrough = click_through && !self.control.draft.overlay.overlay_unlocked;
                    ctx.send_viewport_cmd_to(
                        ViewportId::ROOT,
                        ViewportCommand::MousePassthrough(passthrough),
                    );
                    #[cfg(windows)]
                    if let Some(hwnd) = self.hwnd {
                        set_click_through(hwnd, passthrough);
                    }
                    // Persist immediately (background) so tray-only toggles survive restarts.
                    let (mut overlay, app, filters) = {
                        let st = self.handle.state();
                        (st.overlay.clone(), st.app.clone(), st.filters.clone())
                    };
                    overlay.click_through = click_through;
                    overlay.overlay_visible = self.handle.overlay_visible.load(Ordering::Relaxed);
                    std::thread::spawn(move || {
                        crate::config::save(OVERLAY_CONFIG_FILE, &overlay);
                        crate::config::save(APP_STATE_FILE, &app);
                        crate::config::save(FILTERS_CONFIG_FILE, &filters);
                    });
                    self.control.draft.overlay.click_through = click_through;
                    self.control.last_saved_click_through = click_through;
                    self.control.last_saved_signature = Some(config_signature(&self.control.draft));
                    ctx.request_repaint();
                }
                crate::model::TrayAction::ToggleTheme => {
                    // Route through the exact same function as the Settings
                    // Light/Dark buttons so both paths apply the same theme file
                    // and refresh both viewports identically.
                    let dark_theme = {
                        let state = self.handle.state();
                        !state.app.dark_theme
                    };
                    self.control.draft.app.dark_theme = dark_theme;
                    self.control.draft.app.theme_name = theme::theme_name_for(dark_theme).to_owned();
                    theme::apply_theme(&self.handle, dark_theme);
                    let (overlay, app, filters) = {
                        let st = self.handle.state();
                        (st.overlay.clone(), st.app.clone(), st.filters.clone())
                    };
                    std::thread::spawn(move || {
                        crate::config::save(OVERLAY_CONFIG_FILE, &overlay);
                        crate::config::save(APP_STATE_FILE, &app);
                        crate::config::save(FILTERS_CONFIG_FILE, &filters);
                    });
                    self.control.last_saved_signature = Some(config_signature(&self.control.draft));
                    // Force-refresh both viewports so the new palette is visible
                    // immediately, even while the app is otherwise idle.
                    ctx.request_repaint_of(ViewportId::ROOT);
                    ctx.request_repaint_of(control_viewport());
                    ctx.request_repaint();
                }
                crate::model::TrayAction::ClearChat => {
                    self.overlay_view.clear();
                    ctx.request_repaint();
                }
                crate::model::TrayAction::ToggleConnection => {
                    // Dynamic tray item: disconnect when a session is live,
                    // otherwise validate and connect the remembered channel.
                    let (connected, connecting, active_channel) = {
                        let state = self.handle.state();
                        (
                            state.connection.connected,
                            state.connection.connecting,
                            state.connection.channel.clone(),
                        )
                    };
                    if connected || connecting {
                        self.handle.send_command(ControlCommand::Disconnect);
                        self.control
                            .set_notice(tr(self.language(), "log_disconnect_request"));
                    } else {
                        let channel = tray_target_channel(self, active_channel.as_deref());
                        if channel.is_empty() {
                            self.control
                                .set_error(tr(self.language(), "err_empty"));
                        } else {
                            self.control.channel = channel;
                            self.control.begin_connect(&self.handle, self.language());
                        }
                    }
                    ctx.request_repaint();
                }
                crate::model::TrayAction::Quit => {
                    crate::log::log(
                        &self.handle.logs,
                        crate::log::Level::Info,
                        "quit requested from tray",
                    );
                    self.handle.request_shutdown();
                }
            }
        }
    }

    /// Current UI language from the shared state (never a stale startup copy).
    fn language(&self) -> Lang {
        let state = self.handle.state();
        Lang::from_str(&state.app.language)
    }

    /// Re-apply the Win32 ex-styles that keep the overlay out of the taskbar and
    /// out of Alt+Tab (`WS_EX_TOOLWINDOW`, `WS_EX_NOACTIVATE`).
    #[cfg(windows)]
    fn enforce_overlay_styles(&mut self) {
        if let Some(hwnd) = self.hwnd {
            if crate::win32::is_window(hwnd) {
                apply_overlay_ex_styles(hwnd);
            }
        }
    }

    #[cfg(not(windows))]
    fn enforce_overlay_styles(&mut self) {}

    /// Resolve (once) and restyle the Settings viewport HWND so it never shows
    /// up in the taskbar or Alt+Tab.
    #[cfg(windows)]
    fn sync_control_window_style(&mut self) {
        let overlay_hwnd = self.hwnd.unwrap_or(0);
        let valid = self
            .control_hwnd
            .is_some_and(|hwnd| crate::win32::is_window(hwnd));
        if !valid {
            self.control_hwnd = crate::win32::find_process_window(overlay_hwnd);
        }
        if let Some(hwnd) = self.control_hwnd {
            set_control_window_style(hwnd);
        }
    }

    #[cfg(not(windows))]
    fn sync_control_window_style(&mut self) {}

    /// Detect a display/resolution change of the target monitor and re-fit the
    /// overlay, so switching the game to another resolution never leaves the
    /// chat column clipped or floating in the wrong place.
    ///
    /// The monitor cache is re-enumerated first (it is cached otherwise), then
    /// compared with the last known bounds: a mismatch means the game changed
    /// resolution, the display was unplugged, or the target monitor moved.
    fn track_target_monitor(&mut self, ctx: &Context) {
        let (monitor_index, overlay_unlocked) = {
            let state = self.handle.state();
            (state.overlay.monitor_index, state.overlay.overlay_unlocked)
        };
        let _ = crate::win32::refresh_monitors();
        let Some(bounds) = crate::win32::monitor_bounds(monitor_index) else {
            return;
        };
        let current = (monitor_index, bounds);
        let previous = self.last_monitor_bounds.replace(current);
        let Some(previous) = previous else {
            // First observation: adopt the current layout and apply the
            // resolution factor once, so 4K/720p displays are right immediately.
            self.apply_resolution_scale(ctx, monitor_index, bounds);
            return;
        };
        if previous == current {
            return;
        }
        self.apply_resolution_scale(ctx, monitor_index, bounds);
        // Re-fit the saved height into the new work area, keeping the user's
        // side, width and scale preferences intact.
        let config = {
            let mut state = self.handle.state();
            let (_, top, _, bottom) = bounds;
            let max_height = (bottom - top).max(crate::config::MIN_OVERLAY_HEIGHT);
            let height = state.overlay.height.min(max_height);
            if height != state.overlay.height {
                state.overlay.height = height;
            }
            state.overlay.clone()
        };
        if !overlay_unlocked {
            self.control.draft.overlay = config.clone();
            apply_overlay_geometry_now(ctx, &config);
            self.last_geometry = None;
        }
        write_log(
            &self.handle.logs,
            Level::Info,
            format!(
                "display change detected on monitor {}: {}x{}",
                monitor_index,
                bounds.2 - bounds.0,
                bounds.3 - bounds.1
            ),
        );
        ctx.request_repaint_of(ViewportId::ROOT);
        ctx.request_repaint_of(control_viewport());
        ctx.request_repaint();
    }

    /// Store the automatic resolution factor derived from the target monitor
    /// height (1080p = 1.0). It is kept separate from the user `ui_scale`, so
    /// repeated display changes never compound the factor.
    fn apply_resolution_scale(
        &mut self,
        ctx: &Context,
        monitor_index: usize,
        bounds: (i32, i32, i32, i32),
    ) {
        let monitor_height = crate::win32::monitor_height(monitor_index)
            .unwrap_or_else(|| (bounds.3 - bounds.1).max(1));
        let resolution_scale = (monitor_height as f32 / 1080.0).clamp(0.6, 2.0);
        let changed = {
            let mut state = self.handle.state();
            if (state.overlay.resolution_scale - resolution_scale).abs() > 0.001 {
                state.overlay.resolution_scale = resolution_scale;
                true
            } else {
                false
            }
        };
        if changed {
            self.control.draft.overlay.resolution_scale = resolution_scale;
            // Recompute the window size for the new effective scale.
            self.last_geometry = None;
            ctx.request_repaint_of(ViewportId::ROOT);
            ctx.request_repaint();
        }
    }

    fn apply_geometry(&mut self, ctx: &Context) {
        let config = self.handle.state().overlay.clone();
        let overlay_visible = self.handle.overlay_visible.load(Ordering::Relaxed);
        let click_through = self.handle.click_through.load(Ordering::Relaxed);
        let overlay_unlocked = config.overlay_unlocked;

        // IMPORTANT: keep root viewport visible to avoid winit/eframe event-loop sleep on Windows.
        // Send this command once only: egui's send_viewport_cmd_to ALWAYS requests a repaint,
        // so repeating it every frame causes a permanent idle repaint loop (~30% CPU).
        if self.last_root_visible_cmd != Some(true) {
            self.last_root_visible_cmd = Some(true);
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Visible(true));
        }

        // Enforce the safe minimum inner size at the native window level too, so
        // dragging any edge while unlocked can never collapse past the handles.
        if !self.last_min_inner_size_sent {
            self.last_min_inner_size_sent = true;
            ctx.send_viewport_cmd_to(
                ViewportId::ROOT,
                ViewportCommand::MinInnerSize(Vec2::new(
                    crate::overlay::MIN_SAFE_OVERLAY_WIDTH,
                    crate::overlay::MIN_SAFE_OVERLAY_HEIGHT,
                )),
            );
        }

        // Window-level alpha stays 255 while visible: individual card backdrops
        // own their >=200 alpha so 0% global background never hides chat text.
        let (apply_x, apply_y, apply_w, apply_h, apply_alpha, apply_passthrough) = if overlay_visible {
            let (x, y, w, h) =
                compact_overlay_geometry(&config, ctx.pixels_per_point(), config.monitor_index);
            (x, y, w, h, 1.0, click_through && !overlay_unlocked)
        } else {
            // Offscreen + transparent + passthrough keeps the app responsive and non-intrusive.
            (-32_000, -32_000, 1, 1, 0.0, true)
        };

        if overlay_unlocked && overlay_visible {
            // While unlocked the native window owns position and size. Sync its
            // real geometry back into OverlayConfig so Settings sliders update
            // live, and do NOT push config-driven geometry over the user's drag.
            self.sync_geometry_from_window(ctx);
            self.last_geometry = None;
        } else {
            let applied_geometry = (apply_x, apply_y, apply_w, apply_h);
            if self.last_geometry != Some(applied_geometry) {
                ctx.send_viewport_cmd_to(
                    ViewportId::ROOT,
                    ViewportCommand::OuterPosition(Pos2::new(apply_x as f32, apply_y as f32)),
                );
                ctx.send_viewport_cmd_to(
                    ViewportId::ROOT,
                    ViewportCommand::InnerSize(Vec2::new(apply_w as f32, apply_h as f32)),
                );
                // Store real geometry as "last requested" marker only when visible; when hidden we still track applied.
                self.last_geometry = Some(applied_geometry);
                // Re-render at the new size/position so the overlay's font atlas is
                // never left frozen at an uninitialized first-frame size.
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }

        // Keep mouse passthrough in sync at egui viewport level, only on change.
        if self.last_viewport_passthrough != Some(apply_passthrough) {
            self.last_viewport_passthrough = Some(apply_passthrough);
            ctx.send_viewport_cmd_to(
                ViewportId::ROOT,
                ViewportCommand::MousePassthrough(apply_passthrough),
            );
        }

        if (self.last_opacity - apply_alpha).abs() > 0.001
            || self.last_click_through != apply_passthrough
            || self.last_overlay_visible != overlay_visible
            || self.last_overlay_unlocked != overlay_unlocked
        {
            #[cfg(windows)]
            if let Some(hwnd) = self.hwnd {
                set_window_alpha(hwnd, apply_alpha);
                set_click_through(hwnd, apply_passthrough);
            }
            self.last_opacity = apply_alpha;
            self.last_click_through = apply_passthrough;
            self.last_overlay_visible = overlay_visible;
            self.last_overlay_unlocked = overlay_unlocked;
        }

        // Detect game resolution / monitor layout changes on the same 2s tick as
        // the topmost re-assert, so the overlay always fits the current display
        // without polling the monitor cache every frame.
        if self.last_topmost_assert.elapsed() >= Duration::from_secs(2) {
            self.last_topmost_assert = Instant::now();
            self.track_target_monitor(ctx);

            // Gently re-assert topmost every 2s so stubborn games cannot cover us.
            // Uses only SetWindowPos (no hooks / OpenProcess): anti-cheat safe.
            #[cfg(windows)]
            if let Some(hwnd) = self.hwnd {
                if overlay_visible {
                    // Games may re-add WS_EX_APPWINDOW while changing resolution:
                    // re-assert the tool-window styles together with topmost.
                    self.enforce_overlay_styles();
                    assert_topmost(hwnd);
                }
            }
            #[cfg(not(windows))]
            let _ = overlay_visible;
        } else if overlay_visible {
            // Keep the display/topmost tick alive while the overlay idle-sleeps.
            // When the overlay is hidden there is nothing to keep topmost or
            // re-fit, so the app may sleep indefinitely again.
            let remaining = Duration::from_secs(2)
                .saturating_sub(self.last_topmost_assert.elapsed())
                .max(Duration::from_millis(50));
            ctx.request_repaint_after(remaining);
        }
    }

    /// Read the real Win32 window rect while unlocked and mirror it back into
    /// `OverlayConfig` (monitor index, side, position, width, height, scale).
    fn sync_geometry_from_window(&mut self, ctx: &Context) {
        #[cfg(windows)]
        {
            let Some(hwnd) = self.hwnd else { return; };
            self.sync_geometry_from_hwnd(ctx, hwnd);
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    #[cfg(windows)]
    fn sync_geometry_from_hwnd(&mut self, ctx: &Context, hwnd: isize) {
        let Some((left, top, right, bottom)) = crate::win32::window_rect(hwnd) else {
            return;
        };
        let (x, y, right_pts, bottom_pts) =
            crate::overlay::monitor_bounds_to_points((left, top, right, bottom), ctx.pixels_per_point());
        // Match the native MinInnerSize floor so a narrow unlocked resize never
        // collapses past the resize handles or feeds an invalid width to config.
        let w = (right_pts - x).max(crate::overlay::MIN_SAFE_OVERLAY_WIDTH.ceil() as i32);
        let h = (bottom_pts - y).max(crate::overlay::MIN_SAFE_OVERLAY_HEIGHT.ceil() as i32);
        let cx = ((left as i64 + right as i64) / 2) as i32;
        let cy = ((top as i64 + bottom as i64) / 2) as i32;

        let monitors = crate::win32::enumerate_monitors();
        let Some(monitor) = monitors
            .iter()
            .find(|m| cx >= m.left && cx < m.right && cy >= m.top && cy < m.bottom)
            .or_else(|| monitors.iter().find(|m| m.is_primary))
            .or_else(|| monitors.first())
        else {
            return;
        };
        let side = if cx >= (monitor.left + monitor.right) / 2 {
            OverlaySide::Right
        } else {
            OverlaySide::Left
        };

        let (changed, font_factor, resolution_scale) = {
            let mut state = self.handle.state();
            let o = &mut state.overlay;
            let mut changed = false;
            if o.monitor_index != monitor.index {
                o.monitor_index = monitor.index;
                changed = true;
            }
            if o.overlay_side != side {
                o.overlay_side = side;
                changed = true;
            }
            if o.x != x {
                o.x = x;
                changed = true;
            }
            if o.y != y {
                o.y = y;
                changed = true;
            }
            if o.width != w {
                o.width = w;
                changed = true;
            }
            if o.height != h {
                o.height = h;
                changed = true;
            }
            let font_factor = (o.font_size.clamp(6, 72) as f32 / 14.0).max(0.1);
            // `compact_overlay_geometry` sizes the column from the combined
            // scale (font * ui_scale * resolution_scale), so both factors must
            // be divided out to recover the user-controlled `ui_scale`.
            let resolution_scale = if o.resolution_scale.is_finite() && o.resolution_scale > 0.0 {
                o.resolution_scale.clamp(0.6, 2.0)
            } else {
                1.0
            };
            let target_scale = (w as f32
                / (crate::overlay::OVERLAY_MIN_VIEWPORT_WIDTH * font_factor * resolution_scale))
                .clamp(0.75, 1.5);
            if (o.ui_scale - target_scale).abs() > 0.002 {
                o.ui_scale = target_scale;
                changed = true;
            }
            (changed, font_factor, resolution_scale)
        };
        if changed {
            let draft = &mut self.control.draft.overlay;
            draft.monitor_index = monitor.index;
            draft.overlay_side = side;
            draft.x = x;
            draft.y = y;
            draft.width = w;
            draft.height = h;
            draft.ui_scale = (w as f32
                / (crate::overlay::OVERLAY_MIN_VIEWPORT_WIDTH * font_factor * resolution_scale))
                .clamp(0.75, 1.5);
            // Keep autosave signature stale so the new geometry is persisted.
            ctx.request_repaint_of(control_viewport());
            ctx.request_repaint();
        }
    }
}

impl eframe::App for OverlayApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if self.handle.is_shutting_down() {
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
            return;
        }
        self.process_tray_actions(ctx);

        let (language, max_messages, _dark_theme, animation_mode, theme_name) = {
            let state = self.handle.state();
            (
                Lang::from_str(&state.app.language),
                state.overlay.max_messages,
                state.app.dark_theme,
                state.app.animation_mode,
                state.app.theme_name.clone(),
            )
        };
        let active_theme = theme::load_theme(&theme_name);

        let events = match self.events.lock() {
            Ok(mut receiver) => {
                let mut collected = Vec::new();
                while let Ok(event) = receiver.try_recv() {
                    collected.push(event);
                }
                collected
            }
            Err(poisoned) => {
                let mut receiver = poisoned.into_inner();
                let mut collected = Vec::new();
                while let Ok(event) = receiver.try_recv() {
                    collected.push(event);
                }
                collected
            }
        };
        for event in events {
            // The bottom banner turns green once the IRC session is established.
            if let UiEvent::Status {
                connected: true,
                channel: Some(channel),
                ..
            } = &event
            {
                self.control.set_status(crate::i18n::fmt(
                    language,
                    "log_connected",
                    &[channel.as_str()],
                ));
            }
            // Any overlay-visible event (chat, system, translation, emote,
            // media) must wake the secondary viewport so its font atlas
            // is never left stale on an uninitialized first frame.
            let repaint_overlay = matches!(
                event,
                UiEvent::Chat(_)
                    | UiEvent::System { .. }
                    | UiEvent::Translation { .. }
                    | UiEvent::Clear
                    | UiEvent::Delete { .. }
                    | UiEvent::Emote { .. }
                    | UiEvent::ViewerMedia { .. }
                    | UiEvent::Fatal(_)
                    | UiEvent::Status { .. }
            );
            match &event {
                UiEvent::UpdateStatus { latest, url, newer, error } => {
                    self.control.apply_update_status(latest.clone(), url.clone(), *newer, error.clone());
                }
                UiEvent::ChannelCheck { channel, exists } => {
                    self.control
                        .apply_channel_check(&self.handle, language, channel, *exists);
                }
                UiEvent::ClipPreview { .. } | UiEvent::LinkDownload { .. } => {
                    links::apply_ui_event(&self.handle, &event);
                    if let UiEvent::ClipPreview {
                        slug,
                        thumbnail_bytes: Some(bytes),
                        ..
                    } = &event
                    {
                        if let Some(texture) = load_thumbnail(ctx, slug, bytes) {
                            self.control.clip_thumbnails.insert(slug.clone(), texture);
                        }
                    }
                    self.overlay_view
                        .apply_event(ctx, event, max_messages, language, animation_mode);
                }
                _ => {
                    self.overlay_view
                        .apply_event(ctx, event, max_messages, language, animation_mode);
                }
            }
            if repaint_overlay {
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }
        self.apply_geometry(ctx);

        let overlay_visible = self.handle.overlay_visible.load(Ordering::Relaxed);
        let mut animate_emotes = false;
        let overlay_empty = self.overlay_view.is_empty();
        // Even with no messages, an enabled backdrop must render so showing the
        // overlay from the tray immediately reveals the tinted panel.
        let backdrop_enabled = {
            let state = self.handle.state();
            state.overlay.bg_enabled && state.overlay.opacity > 0.0
        };
        let chrome_visible = {
            let state = self.handle.state();
            state.overlay.overlay_unlocked
        } || self.resize_highlight_until.is_some();
        if overlay_visible {
            if overlay_empty && !backdrop_enabled && !chrome_visible {
                // Nothing to render: keep framebuffer transparent and skip layout/repaint timers.
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |_ui| {});
            } else {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        // Overlay is display-only: never capture/select text with mouse.
                        ui.style_mut().interaction.selectable_labels = false;
                        let config = self.handle.state().overlay.clone();
                        animate_emotes = config.animate_emotes;
                        self.overlay_view.ui(
                            ui,
                            &config,
                            &active_theme,
                            language,
                            animation_mode,
                            self.resize_highlight_until,
                            &self.handle,
                        );
                    });
            }
        } else {
            // Keep a tiny transparent frame alive so the event loop stays active.
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |_ui| {});
        }

        // The Settings viewport is shown on EVERY frame (even while "hidden")
        // so that its native window is created once and never destroyed by the
        // idle-sleeper or by egui pruning. Pressing X never closes it: the close
        // request is intercepted below, cancelled and turned into a clean
        // `ViewportCommand::Visible(false)` so winit/eframe and the glow
        // swapchain stay in sync (a raw `ShowWindow(SW_HIDE)` desynchronises
        // them and freezes the window black on the second close).
        {
            let builder = self.control_builder(language);
            let control = &mut self.control;
            let handle = self.handle.clone();
            // Consume the one-shot "just reopened" flag so a stale close request
            // from the previous X press cannot immediately hide the window again.
            let just_opened = self.control_just_opened;
            self.control_just_opened = false;
            ctx.show_viewport_immediate(control_viewport(), builder, |ctx, class| {
                if class == ViewportClass::Embedded {
                    egui::Window::new(tr(language, "app_title"))
                        .resizable(true)
                        .show(ctx, |ui| control.render(ui, &handle, language));
                    // Draw the modal inside the control window so it is never
                    // rendered into the tiny transparent overlay viewport.
                    if control.about_open {
                        control.draw_about_window(ctx);
                    }
                } else {
                    if ctx.input(|input| input.viewport().close_requested()) {
                        if just_opened || !handle.is_control_visible() {
                            // Stale close request from the previous X press:
                            // swallow it instead of hiding the reopened window.
                            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                            return;
                        }
                        // Pressing X must NOT destroy the Settings viewport or
                        // tear down its graphics context. Cancel the close and
                        // hide via egui so the swapchain stays valid.
                        handle.hide_control();
                        control.about_open = false;
                        control.about_closing = false;
                        control.about_visible = 0.0;
                        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                        // Skip drawing while hidden: glow must not render into a
                        // hidden window, which is what caused the black freeze.
                        return;
                    }
                    if !handle.is_control_visible() {
                        // Hidden: keep the viewport alive but render nothing.
                        return;
                    }
                    control.update(ctx, &handle, language);
                    // Draw the modal inside the control window so it is never
                    // rendered into the tiny transparent overlay viewport.
                    if control.about_open {
                        control.draw_about_window(ctx);
                    }
                }
            });
            // Keep the Settings window out of the taskbar and out of Alt+Tab
            // (its HWND is resolved once and cached).
            self.sync_control_window_style();
        }

        if self.control.take_geometry_slider_changed() {
            self.resize_highlight_until = Some(Instant::now() + Duration::from_millis(1200));
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        if let Some(until) = self.resize_highlight_until {
            if Instant::now() < until {
                let wait = until
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(50));
                ctx.request_repaint_after(wait);
            } else {
                self.resize_highlight_until = None;
            }
        }

        // Smart repaint scheduler: capped at 30 FPS (or 60 FPS when selected)
        // only while entrance/exit animations run or a visible message contains
        // a multi-frame animated GIF/WebP emote. Static messages schedule no
        // timer at all, and an empty overlay schedules no timer either.
        let (fps_30, side_gradient) = {
            let state = self.handle.state();
            (state.overlay.fps_30, state.overlay.card_side_gradient)
        };
        let min_frame = Duration::from_millis(if fps_30 { 33 } else { 16 });
        let next_wake = if overlay_visible {
            self.overlay_view.next_wake(
                animation_mode,
                animate_emotes,
                min_frame,
                side_gradient,
            )
        } else {
            None
        };
        let animating_entries = overlay_visible
            && !self.overlay_view.is_empty()
            && self.overlay_view.has_active_entry_animation(animation_mode);
        let animating_emotes = overlay_visible
            && animate_emotes
            && self.overlay_view.has_visible_animated_emote();
        self.handle
            .animation_ticker
            .store(animating_entries || animating_emotes, Ordering::Relaxed);
        if let Some(wait) = next_wake {
            ctx.request_repaint_after(wait);
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Fully transparent framebuffer: overlay background is controlled only by
        // per-message drawing. This allows a fully invisible overlay.
        egui::Color32::TRANSPARENT.to_normalized_gamma_f32()
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn auto_save_interval(&self) -> Duration {
        Duration::from_secs(3600)
    }
}

pub(crate) struct ControlUi {
    pub(crate) tab: Tab,
    pub(crate) channel: String,
    pub(crate) draft: Draft,
    pub(crate) status: Option<StatusLine>,
    pub(crate) channel_check: ChannelCheck,
    pub(crate) ignored_input: String,
    pub(crate) highlight_input: String,
    pub(crate) update_check: UpdateCheck,
    pub(crate) links_filter: LinksFilter,
    pub(crate) clip_thumbnails: HashMap<String, TextureHandle>,
    pub(crate) about_open: bool,
    /// 0..1 progress of the About modal open/close animation.
    pub(crate) about_visible: f32,
    /// True while the reverse (closing) animation is running.
    pub(crate) about_closing: bool,
    /// Last position of the About modal (kept while the user drags it).
    pub(crate) about_pos: Option<Pos2>,
    pub(crate) about_btc_copied_at: Option<Instant>,
    pub(crate) last_auto_save: Instant,
    pub(crate) last_saved_signature: Option<String>,
    pub(crate) last_saved_overlay_visible: bool,
    pub(crate) last_saved_click_through: bool,
    /// Set when the width/height/scale sliders change so the overlay flashes a
    /// resize border for ~1.2s.
    pub(crate) geometry_slider_changed: bool,
}

impl ControlUi {
    fn new(draft: Draft) -> Self {
        let highlight_input = draft.filters.highlight_keywords.join(", ");
        let sig = config_signature(&draft);
        Self {
            tab: Tab::Connection,
            channel: draft.app.last_channel.clone(),
            last_saved_overlay_visible: draft.overlay.overlay_visible,
            last_saved_click_through: draft.overlay.click_through,
            draft,
            status: None,
            channel_check: ChannelCheck::Idle,
            ignored_input: String::new(),
            highlight_input,
            update_check: UpdateCheck::Idle,
            links_filter: LinksFilter::All,
            clip_thumbnails: HashMap::new(),
            about_open: false,
            about_visible: 0.0,
            about_closing: false,
            about_pos: None,
            about_btc_copied_at: None,
            last_auto_save: Instant::now(),
            last_saved_signature: Some(sig),
            geometry_slider_changed: false,
        }
    }

    fn take_geometry_slider_changed(&mut self) -> bool {
        std::mem::take(&mut self.geometry_slider_changed)
    }

    /// Validate the current `channel` field and start the background Twitch
    /// existence probe. Shared by the Connection tab and the tray menu.
    pub(crate) fn begin_connect(&mut self, handle: &AppHandle, language: Lang) {
        self.channel = self.channel.trim().to_owned();
        match crate::sanitize::validate_channel(&self.channel) {
            Ok(_) => {
                // Keep the typed casing for the UI/error text; the lookup and
                // the IRC join normalise it to lowercase themselves.
                let typed = self.channel.clone();
                write_log(
                    &handle.logs,
                    Level::Info,
                    format!("validating channel: #{}", typed.to_lowercase()),
                );
                self.channel_check = ChannelCheck::Checking {
                    channel: typed.clone(),
                    since: Instant::now(),
                };
                self.set_notice(tr(language, "connect_checking"));
                handle.send_command(ControlCommand::CheckChannel { channel: typed });
            }
            Err(error) => self.set_error(tr(language, error)),
        }
    }

    fn trigger_update_check(&mut self, handle: &AppHandle) {
        self.update_check = UpdateCheck::Checking;
        handle.send_command(ControlCommand::CheckUpdates);
    }

    fn apply_update_status(&mut self, latest: String, url: String, newer: bool, error: Option<String>) {
        self.update_check = if let Some(message) = error {
            UpdateCheck::Error { message, url }
        } else if newer {
            UpdateCheck::Available {
                latest,
                current: env!("CARGO_PKG_VERSION").to_owned(),
                url,
            }
        } else {
            UpdateCheck::Latest {
                version: if latest.is_empty() { env!("CARGO_PKG_VERSION").to_owned() } else { latest },
                url,
            }
        };
    }

    fn maybe_auto_save(&mut self, handle: &AppHandle) {
        // Debounced autosave: no UI blocking (save runs on a tiny background thread).
        let sig = config_signature(&self.draft);
        let overlay_visible = handle.overlay_visible.load(Ordering::Relaxed);
        let click_through = handle.click_through.load(Ordering::Relaxed);
        let changed = self.last_saved_signature.as_deref() != Some(sig.as_str())
            || self.last_saved_overlay_visible != overlay_visible
            || self.last_saved_click_through != click_through;
        if !changed {
            return;
        }
        if self.last_auto_save.elapsed() < Duration::from_millis(900) {
            return;
        }
        self.last_auto_save = Instant::now();
        self.last_saved_signature = Some(sig);
        self.last_saved_overlay_visible = overlay_visible;
        self.last_saved_click_through = click_through;

        let mut overlay = self.draft.overlay.clone();
        let mut app = self.draft.app.clone();
        let mut filters = self.draft.filters.clone();
        overlay.overlay_visible = overlay_visible;
        overlay.click_through = click_through;
        overlay.clamp();
        app.clamp();
        filters.clamp();

        std::thread::spawn(move || {
            crate::config::save(OVERLAY_CONFIG_FILE, &overlay);
            crate::config::save(APP_STATE_FILE, &app);
            crate::config::save(FILTERS_CONFIG_FILE, &filters);
        });
    }

    pub(crate) fn set_status(&mut self, text: impl Into<String>) {
        self.status = Some(StatusLine {
            text: text.into(),
            kind: StatusKind::Ok,
            at: Instant::now(),
        });
    }

    /// Error variant of the bottom banner (red tint + border).
    pub(crate) fn set_error(&mut self, text: impl Into<String>) {
        self.status = Some(StatusLine {
            text: text.into(),
            kind: StatusKind::Error,
            at: Instant::now(),
        });
    }

    /// Neutral variant of the bottom banner (in-progress notice).
    pub(crate) fn set_notice(&mut self, text: impl Into<String>) {
        self.status = Some(StatusLine {
            text: text.into(),
            kind: StatusKind::Info,
            at: Instant::now(),
        });
    }

    /// Applies the result of the background Twitch channel existence probe.
    /// Only a definitive "user does not exist" blocks the IRC connection; a
    /// failed lookup (offline/timeout) lets the connection proceed normally.
    pub(crate) fn apply_channel_check(
        &mut self,
        handle: &AppHandle,
        language: Lang,
        channel: &str,
        exists: Option<bool>,
    ) {
        let pending = match &self.channel_check {
            ChannelCheck::Checking { channel, .. } => channel.clone(),
            _ => return,
        };
        if !pending.eq_ignore_ascii_case(channel) {
            return;
        }
        self.channel_check = ChannelCheck::Idle;
        if exists == Some(false) {
            self.channel_check = ChannelCheck::NotFound {
                channel: channel.to_owned(),
            };
            write_log(
                &handle.logs,
                Level::Warn,
                format!("channel does not exist on Twitch: {}", channel),
            );
            self.set_error(crate::i18n::fmt(language, "channel_not_found", &[channel]));
            return;
        }
        self.connect_channel(handle, language, channel);
    }

    /// Sends the validated channel to the IRC task and reports it in the banner.
    pub(crate) fn connect_channel(&mut self, handle: &AppHandle, language: Lang, channel: &str) {
        // IRC/API always use the canonical lowercase login; the input field keeps
        // whatever the user typed (uppercase letters are allowed there).
        let channel = channel
            .trim()
            .trim_start_matches('#')
            .to_lowercase();
        self.draft.app.last_channel = channel.clone();
        if let Ok(mut state) = handle.state.lock() {
            // Mirror immediately: the tray thread reads this for its dynamic
            // connect item, and the Settings draft is not flushed yet.
            state.app.last_channel = channel.clone();
        }
        write_log(
            &handle.logs,
            Level::Info,
            format!("connect requested: #{}", channel),
        );
        handle.send_command(ControlCommand::Connect(channel.clone()));
        self.set_status(crate::i18n::fmt(language, "connect_ok", &[&channel]));
    }

    fn update(&mut self, ctx: &Context, handle: &AppHandle, language: Lang) {
        ThemePalette::from_theme(&theme::load_theme(&self.draft.app.theme_name)).apply_to_ctx(ctx);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::default()
                    .fill(ThemePalette::from_theme(&theme::load_theme(&self.draft.app.theme_name)).window_bg)
                    .inner_margin(egui::Margin::symmetric(12, 12)),
            )
            .show(ctx, |ui| {
                ui.set_max_width(ui.available_width());
                self.render(ui, handle, language)
            });
    }

    fn render(&mut self, ui: &mut Ui, handle: &AppHandle, language: Lang) {
        self.geometry_slider_changed = false;
        self.draft.filters.highlight_keywords = split_keywords(&self.highlight_input);
        self.draft.filters.clamp();
        self.draft.overlay.clamp();
        self.draft.app.clamp();
        // Tray toggles are the source of truth for these runtime flags.
        self.draft.overlay.overlay_visible = handle.overlay_visible.load(Ordering::Relaxed);
        self.draft.overlay.click_through = handle.click_through.load(Ordering::Relaxed);
        {
            let mut state = handle.state();
            state.overlay = self.draft.overlay.clone();
            state.app = self.draft.app.clone();
            state.filters = self.draft.filters.clone();
            // Mirror the channel field so the tray thread can label its dynamic
            // connect/disconnect item without touching the UI-owned draft.
            let typed = self.channel.trim().trim_start_matches('#').to_owned();
            if state.tray_channel != typed {
                state.tray_channel = typed;
            }
        }
        self.maybe_auto_save(handle);

        let theme = ThemePalette::from_theme(&theme::load_theme(&self.draft.app.theme_name));
        theme.apply_to_ctx(ui.ctx());

        // Clean typographic header: title + version/developer on the left,
        // quick theme toggle and live #channel status pill on the right.
        let (status_text, status_bg, status_fg) = {
            let state = handle.state();
            if state.connection.connected {
                let channel = state.connection.channel.as_deref().unwrap_or("");
                (
                    if channel.is_empty() {
                        tr(language, "status_connected").to_owned()
                    } else {
                        format!("#{} \u{2022} {}", channel, tr(language, "status_connected"))
                    },
                    theme.ok_bg,
                    theme.ok_fg,
                )
            } else if state.connection.connecting {
                (tr(language, "status_connecting").to_owned(), theme.warn_bg, theme.warn_fg)
            } else {
                (tr(language, "status_disconnected").to_owned(), theme.neutral_bg, theme.neutral_fg)
            }
        };
        scroll_gutter(ui, |ui| {
            let header_width = ui.available_width();
            egui::Frame::default()
                .fill(theme.window_bg)
                .stroke(egui::Stroke::new(1.0_f32, theme.card_border))
                .corner_radius(10.0)
                .inner_margin(egui::Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_min_width((header_width - 26.0).max(0.0));
                    ui.set_max_width((header_width - 26.0).max(0.0));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            egui::Frame::default()
                                .fill(status_bg)
                                .corner_radius(6.0)
                                .inner_margin(egui::Margin::symmetric(10, 4))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(status_text)
                                            .size(12.0)
                                            .strong()
                                            .color(status_fg),
                                    );
                                });
                            ui.add_space(6.0);
                            let about_btn = egui::Button::new(RichText::new(tr(language, "about_open")).size(11.5).color(theme.link))
                                .fill(Color32::TRANSPARENT)
                                .stroke(egui::Stroke::NONE)
                                .corner_radius(4.0);
                            let about_resp = ui.add(about_btn).on_hover_cursor(egui::CursorIcon::PointingHand);
                            if about_resp.clicked() {
                                self.open_about();
                            }
                            ui.add_space(2.0);
                            let theme_hint = if self.draft.app.dark_theme {
                                tr(language, "theme_dark")
                            } else {
                                tr(language, "theme_light")
                            };
                            let icon = if self.draft.app.dark_theme { "\u{263D}" } else { "\u{2600}" };
                            let theme_btn = egui::Button::new(
                                RichText::new(format!("{} {}", icon, theme_hint)).size(11.5),
                            );
                            let theme_resp = ui.add(theme_btn).on_hover_cursor(egui::CursorIcon::PointingHand);
                            rich_tooltip(
                                &theme_resp,
                                tr(language, "tip_settings_theme_title"),
                                tr(language, "tip_settings_theme_desc"),
                            );
                            if theme_resp.clicked() {
                                let next_dark = !self.draft.app.dark_theme;
                                self.draft.app.dark_theme = next_dark;
                                self.draft.app.theme_name = theme::theme_name_for(next_dark).to_owned();
                                theme::apply_theme(handle, next_dark);
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.set_max_width(ui.available_width());
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(tr(language, "app_title"))
                                                .size(17.0)
                                                .strong()
                                                .color(theme.text),
                                        )
                                        .truncate(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "v{} \u{2022} {}",
                                                env!("CARGO_PKG_VERSION"),
                                                tr(language, "developer")
                                            ))
                                            .size(11.0)
                                            .color(theme.muted),
                                        )
                                        .truncate(),
                                    );
                                });
                            });
                        });
                    });
                });
            ui.add_space(10.0);

            let tabs = [
                (Tab::Connection, tr(language, "tab_connection")),
                (Tab::Links, tr(language, "tab_links")),
                (Tab::Logs, tr(language, "tab_logs")),
                (Tab::Settings, tr(language, "tab_settings")),
                (Tab::Filters, tr(language, "tab_filters")),
                (Tab::Statistics, tr(language, "tab_stats")),
            ];
            let tabs_width = ui.available_width();
            egui::Frame::default()
                .fill(theme.tab_bg)
                .stroke(egui::Stroke::new(1.0_f32, theme.card_border))
                .corner_radius(8.0)
                .inner_margin(egui::Margin::symmetric(4, 3))
                .show(ui, |ui| {
                    ui.set_min_width((tabs_width - 10.0).max(0.0));
                    ui.set_max_width((tabs_width - 10.0).max(0.0));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
                        for (tab, label) in tabs {
                            let active = self.tab == tab;
                            let id = Id::new("tab_nav").with(tab as u8);
                            if animated_tab_button(ui, id, label, active, theme).clicked() {
                                self.tab = tab;
                            }
                        }
                    });
                });
        });
        ui.add_space(10.0);

        // Reserve room for the transient status line *before* the scroll area
        // so its fixed height never squeezes the text off the bottom edge.
        let status_line = self.status.as_ref().and_then(|status| {
            (status.at.elapsed() < Duration::from_secs(5)).then(|| status.clone())
        });
        let status_height = if status_line.is_some() { 40.0 } else { 0.0 };
        let scroll_height = (ui.available_height() - status_height).max(0.0);
        let content_width = ui.available_width();
        // Smooth tab-content transition: fade + subtle slide while switching,
        // with no extra repaints once the animated value reaches its target.
        let tab_index = match self.tab {
            Tab::Connection => 0.0_f32,
            Tab::Links => 1.0,
            Tab::Logs => 2.0,
            Tab::Settings => 3.0,
            Tab::Statistics => 4.0,
            Tab::Filters => 5.0,
        };
        let ctx = ui.ctx().clone();
        let transition = ctx.animate_value_with_time(Id::new("tab_transition"), tab_index, 0.22);
        let distance = (tab_index - transition).abs().clamp(0.0, 1.0);
        if distance > 0.001 {
            ctx.request_repaint();
        }
        let alpha = 1.0 - distance;
        let slide = distance * 6.0;
        ui.allocate_ui_with_layout(
            egui::vec2(content_width, scroll_height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_width(content_width);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_opacity(alpha);
                        if slide.abs() > 0.01 {
                            ui.add_space(slide);
                        }
                        scroll_gutter(ui, |ui| {
                            elevated_card(ui, theme, |ui| match self.tab {
                                Tab::Connection => self.connection_tab(ui, handle, language, theme),
                                Tab::Links => self.links_tab(ui, handle, language, theme),
                                Tab::Logs => self.logs_tab(ui, handle, language, theme),
                                Tab::Settings => self.settings_tab(ui, handle, language, theme),
                                Tab::Statistics => self.stats_tab(ui, handle, language, theme),
                                Tab::Filters => self.filters_tab(ui, handle, language, theme),
                            });
                        });
                        ui.add_space(6.0);
                    });
            },
        );
        if let Some(status) = status_line {
            // Centered bottom pill with clear color coding: red tint + border
            // for errors (empty field, unknown channel), green tint when the
            // action succeeded (connected / saved).
            let (bg, border, fg) = match status.kind {
                StatusKind::Error => (
                    Color32::from_rgba_unmultiplied(127, 29, 29, 150),
                    Color32::from_rgb(239, 68, 68),
                    Color32::from_rgb(254, 202, 202),
                ),
                StatusKind::Ok => (
                    Color32::from_rgba_unmultiplied(20, 83, 45, 150),
                    theme.ok_fg,
                    Color32::from_rgb(220, 252, 231),
                ),
                StatusKind::Info => (theme.neutral_bg, theme.card_border, theme.text),
            };
            ui.add_space(4.0);
            ui.vertical_centered(|ui| {
                egui::Frame::default()
                    .fill(bg)
                    .stroke(egui::Stroke::new(1.0_f32, border))
                    .corner_radius(8.0)
                    .inner_margin(egui::Margin::symmetric(12, 5))
                    .show(ui, |ui| {
                        ui.label(RichText::new(&status.text).size(12.0).strong().color(fg));
                    });
            });
            ui.add_space(8.0);
        }
    }
}


pub(crate) fn sanitize_ui_text(value: &str, max_len: usize) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if ch.is_control() && ch != ' ' {
            continue;
        }
        out.push(ch);
        if out.chars().count() >= max_len {
            break;
        }
    }
    out
}

pub(crate) fn config_signature(draft: &Draft) -> String {
    // Stable signature for autosave debounce; includes settings that must persist reliably.
    fn norm(s: &str) -> String { s.trim().to_owned() }
    let mut parts = Vec::new();
    let o = &draft.overlay;
    parts.push(format!(
        "o:{}:{}:{}:{}:{:.4}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{:.3}:{:?}:{}:{}:{}:{}:{}:{}:{}",
        o.x, o.y, o.width, o.height, o.opacity, o.font_size, norm(&o.font_family),
        norm(&o.text_color), o.max_messages, norm(&o.bg_color), o.bg_enabled,
        norm(&o.translation_color), o.emote_size, o.show_timestamps, o.animate_emotes,
        o.fps_30, o.high_quality_emotes, o.ui_scale, o.overlay_side,
        o.viewer_media_enabled, o.card_side_gradient, o.twitch_builtin_gifs,
        o.safe_emote_fallback, o.monitor_index, o.overlay_unlocked, o.graphical_emojis
    ));
    let a = &draft.app;
    parts.push(format!("a:{}:{}:{}:{}:{}:{}:{}:{:?}:{}", norm(&a.last_channel), norm(&a.language), a.show_events, a.auto_translate, a.censor_enabled, a.control_position_set, a.dark_theme, a.animation_mode, norm(&a.theme_name)));
    let f = &draft.filters;
    parts.push(format!("f:{}:{}:{}:{}", f.auto_filter_bots, norm(&f.highlight_color), f.highlight_enabled, f.highlight_keywords.join("|")));
    parts.push(format!("iu:{}", f.ignored_users.join("|")));
    parts.join("\n")
}

pub(crate) fn split_keywords(value: &str) -> Vec<String> {
    value
        .split(|c| c == ',' || c == ';')
        .map(str::trim)
        .filter(|word| !word.is_empty())
        .take(100)
        .map(str::to_owned)
        .collect()
}

pub(crate) fn hex_to_srgb(value: &str) -> [u8; 3] {
    let color = hex_color(value, Color32::from_gray(255));
    [color.r(), color.g(), color.b()]
}

pub(crate) fn srgb_to_hex(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

fn configure_fonts(ctx: &Context) {
    use egui::{FontData, FontDefinitions, FontFamily};

    let mut fonts = FontDefinitions::default();
    // Load Windows fonts so Cyrillic and common symbols render without tofu.
    let candidates: &[(&str, &str)] = &[
        ("segoeui", "C:\\Windows\\Fonts\\segoeui.ttf"),
        ("arial", "C:\\Windows\\Fonts\\arial.ttf"),
        ("consola", "C:\\Windows\\Fonts\\consola.ttf"),
        // Symbol/emoji fallbacks (full Unicode emoji coverage where available).
        ("seguiemj", "C:\\Windows\\Fonts\\seguiemj.ttf"),
        ("seguisym", "C:\\Windows\\Fonts\\seguisym.ttf"),
        ("segoeuib", "C:\\Windows\\Fonts\\segoeuib.ttf"),
        ("arialbd", "C:\\Windows\\Fonts\\arialbd.ttf"),
    ];

    let mut installed = Vec::new();
    for (key, path) in candidates {
        let bytes = read_windows_font(path);
        if bytes.is_empty() {
            continue;
        }
        fonts
            .font_data
            .insert((*key).to_owned(), FontData::from_owned(bytes).into());
        installed.push((*key).to_owned());
    }

    if !installed.is_empty() {
        // Text fonts first, emoji/symbol fonts as fallbacks.
        let text_fonts: Vec<String> = installed
            .iter()
            .filter(|k| !matches!(k.as_str(), "seguiemj" | "seguisym" | "segoeuib" | "arialbd"))
            .cloned()
            .collect();
        let emoji_fonts: Vec<String> = installed
            .iter()
            .filter(|k| matches!(k.as_str(), "seguiemj" | "seguisym"))
            .cloned()
            .collect();

        let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
        proportional.splice(0..0, text_fonts.iter().cloned());
        for key in &emoji_fonts {
            if !proportional.iter().any(|v| v == key) {
                proportional.push(key.clone());
            }
        }

        let monospace = fonts.families.entry(FontFamily::Monospace).or_default();
        monospace.splice(0..0, text_fonts.iter().cloned());
        for key in &emoji_fonts {
            if !monospace.iter().any(|v| v == key) {
                monospace.push(key.clone());
            }
        }
        let bold_names: Vec<String> = ["segoeuib", "arialbd"]
            .iter()
            .filter(|k| installed.iter().any(|v| v == *k))
            .map(|k| (*k).to_owned())
            .collect();
        if !bold_names.is_empty() {
            let mut named = bold_names;
            named.extend(text_fonts.iter().cloned());
            fonts
                .families
                .insert(FontFamily::Name("overlay_bold".into()), named);
        }
        ctx.set_fonts(fonts);
    }
}

fn read_windows_font(path: &str) -> Vec<u8> {
    // Read at startup from system fonts; missing files are tolerated.
    // This avoids bundling copyrighted font binaries into the executable.
    std::fs::read(path).unwrap_or_default()
}

fn initial_control_position() -> Pos2 {
    // Center the control panel on the primary monitor at startup, so it never
    // lands in an off-screen corner. Screen bounds come from the virtual screen
    // (physical pixels); at 100% DPI scaling physical == logical points, which
    // is the correct denomination for `ViewportBuilder::with_position`. The OS
    // additionally clamps the window into the visible work area, so centering
    // remains correct even at non-integer DPI scales.
    let (phys_x, phys_y, phys_w, phys_h) = overlay_screen_bounds();
    let x = phys_x.saturating_add((phys_w.saturating_sub(580) / 2).max(0));
    let y = phys_y.saturating_add((phys_h.saturating_sub(560) / 2).max(0));
    Pos2::new((x.max(phys_x)) as f32, (y.max(phys_y)) as f32)
}

/// Compute the overlay viewport geometry (logical points) for the monitor
/// selected by `monitor_index` (`0` = Primary / Auto, `1..=N` = a specific
/// 1-based monitor from `crate::win32::monitors()`).
///
/// Monitor bounds come back from Win32 in *physical* pixels and are divided by
/// `pixels_per_point`, so the column pins itself to the left or right edge of
/// that one monitor instead of spanning the combined virtual desktop. A saved
/// index that is no longer connected degrades gracefully: the helper falls back
/// to the primary monitor, then to the virtual screen rect.
pub(crate) fn compact_overlay_geometry(
    config: &OverlayConfig,
    pixels_per_point: f32,
    monitor_index: usize,
) -> (i32, i32, i32, i32) {
    // Match the single combined scale used by overlay.rs so card width and
    // viewport width always agree at every font size / ui_scale combination.
    let combined = crate::overlay::combined_scale(config);
    // `ViewportCommand::{InnerSize,OuterPosition}` and `with_inner_size` are all
    // denominated in egui *logical points*, while the Win32 monitor rects below
    // are *physical* pixels. Normalise screen geometry with the device pixel
    // ratio and keep the width floor in logical points - the backend scales
    // physical pixels by this ratio automatically, which is what keeps glyphs
    // crisp on high-DPI.
    let ppp = if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
        pixels_per_point.clamp(0.5, 4.0)
    } else {
        1.0
    };

    // Safe floor that always fits the 8 resize handles inside the window.
    let min_w = (crate::overlay::MIN_SAFE_OVERLAY_WIDTH.ceil() as i32)
        .max(crate::config::MIN_OVERLAY_WIDTH);
    let min_h = crate::config::MIN_OVERLAY_HEIGHT
        .max(crate::overlay::MIN_SAFE_OVERLAY_HEIGHT.ceil() as i32);

    // Full-width card column: max card width + 16px side margins + safety padding.
    // Floored at least at OVERLAY_MIN_VIEWPORT_WIDTH (380 logical points) so cards
    // can never be squished into a narrow vertical strip, scaled by ui_scale.
    let content_w = ((crate::overlay::CARD_MAX_WIDTH + 32.0) * combined).ceil() as i32;
    let width = content_w
        .max((crate::overlay::OVERLAY_MIN_VIEWPORT_WIDTH * combined).ceil() as i32)
        .clamp(min_w, 8000);

    // Chosen monitor bounds in physical pixels; `0`/stale index falls back to
    // the primary monitor and finally to the virtual screen rect.
    let phys_bounds = crate::win32::monitor_bounds(monitor_index).unwrap_or_else(|| {
        let (x, y, w, h) = overlay_screen_bounds();
        (x, y, x.saturating_add(w), y.saturating_add(h))
    });
    // Win32 rects are physical pixels; viewport commands take logical points.
    let (screen_x, screen_y, screen_right, screen_bottom) =
        crate::overlay::monitor_bounds_to_points(phys_bounds, ppp);
    let screen_w = (screen_right - screen_x).max(min_w);
    let screen_h = (screen_bottom - screen_y).max(min_h);

    // Never wider/taller than the chosen monitor: the column must stay inside it.
    let width = width.min(screen_w).max(crate::overlay::MIN_SAFE_OVERLAY_WIDTH.ceil() as i32);
    let height = config.height.clamp(min_h, screen_h);
    // Pin the column strictly to the chosen monitor's left/right edge.
    let x = match config.overlay_side {
        OverlaySide::Left => screen_x,
        OverlaySide::Right => screen_right - width,
    };
    // Keep a user-chosen Y only while it still lands inside this monitor;
    // otherwise anchor to the top of the selected monitor.
    let y = if config.y <= -30_000
        || config.y >= 30_000
        || config.y < screen_y
        || config.y > (screen_bottom - 20)
    {
        screen_y
    } else {
        config.y
    };
    (x, y, width, height)
}

#[cfg(windows)]
fn overlay_screen_bounds() -> (i32, i32, i32, i32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if w > 0 && h > 0 {
            (x, y, w, h)
        } else {
            (0, 0, 1920, 1080)
        }
    }
}

#[cfg(not(windows))]
fn overlay_screen_bounds() -> (i32, i32, i32, i32) {
    (0, 0, 1920, 1080)
}

/// Immediately move/resize the overlay root viewport to the geometry implied by
/// `config` (including its selected `monitor_index`). Used when the user picks a
/// different monitor in Settings so the column jumps to the new screen without
/// waiting for the next config-driven `apply_geometry` pass.
pub(crate) fn apply_overlay_geometry_now(ctx: &Context, config: &OverlayConfig) {
    let (x, y, w, h) = compact_overlay_geometry(config, ctx.pixels_per_point(), config.monitor_index);
    ctx.send_viewport_cmd_to(
        ViewportId::ROOT,
        ViewportCommand::OuterPosition(Pos2::new(x as f32, y as f32)),
    );
    ctx.send_viewport_cmd_to(
        ViewportId::ROOT,
        ViewportCommand::InnerSize(Vec2::new(w.max(1) as f32, h.max(1) as f32)),
    );
    ctx.request_repaint_of(ViewportId::ROOT);
    ctx.request_repaint();
}

#[cfg(windows)]
fn configure_overlay_hwnd(hwnd: isize, opacity: f32, click_through: bool) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_TOPMOST,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_APPWINDOW,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };
    unsafe {
        let handle = hwnd as HWND;
        let previous = GetWindowLongPtrW(handle, GWL_EXSTYLE) as u32;
        // WS_EX_TOOLWINDOW hides the overlay from the taskbar AND from Alt+Tab;
        // WS_EX_APPWINDOW must be cleared, otherwise it forces a taskbar button
        // and wins over the tool-window style.
        let mut style = (previous | WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW)
            & !WS_EX_APPWINDOW;
        if click_through {
            style |= WS_EX_TRANSPARENT;
        } else {
            style &= !WS_EX_TRANSPARENT;
        }
        SetWindowLongPtrW(handle, GWL_EXSTYLE, style as isize);
        // SWP_FRAMECHANGED makes the shell re-evaluate the window (taskbar /
        // Alt+Tab list) immediately after the ex-style change.
        SetWindowPos(
            handle,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        set_window_alpha(hwnd, opacity);
    }
}

#[cfg(windows)]
fn apply_overlay_ex_styles(hwnd: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_EX_APPWINDOW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };
    unsafe {
        let handle = hwnd as HWND;
        let previous = GetWindowLongPtrW(handle, GWL_EXSTYLE) as u32;
        let style = (previous | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
        if style == previous {
            return;
        }
        SetWindowLongPtrW(handle, GWL_EXSTYLE, style as isize);
        SetWindowPos(
            handle,
            0 as HWND,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );
    }
}

#[cfg(not(windows))]
fn apply_overlay_ex_styles(_hwnd: isize) {}

#[cfg(windows)]
fn set_click_through(hwnd: isize, enabled: bool) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_EX_APPWINDOW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };
    unsafe {
        let handle = hwnd as HWND;
        let previous = GetWindowLongPtrW(handle, GWL_EXSTYLE) as u32;
        // Re-assert the tool-window/no-activate styles on every passthrough
        // toggle so the overlay never regains a taskbar/Alt+Tab entry.
        let base = (previous | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
        let next = if enabled {
            base | WS_EX_TRANSPARENT
        } else {
            base & !WS_EX_TRANSPARENT
        };
        if next != previous {
            SetWindowLongPtrW(handle, GWL_EXSTYLE, next as isize);
            SetWindowPos(
                handle,
                0 as HWND,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );
        }
    }
}

#[cfg(not(windows))]
fn set_click_through(_hwnd: isize, _enabled: bool) {}

/// Lightweight anti-cheat-safe topmost re-assertion (no hooks, no OpenProcess).
#[cfg(windows)]
fn assert_topmost(hwnd: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_TOPMOST,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_APPWINDOW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };
    unsafe {
        let handle = hwnd as HWND;
        // Re-assert the taskbar/Alt+Tab hiding styles as well: some games reset
        // window styles while switching resolution or focus mode.
        let previous = GetWindowLongPtrW(handle, GWL_EXSTYLE) as u32;
        let style = (previous | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
        let mut flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        if style != previous {
            SetWindowLongPtrW(handle, GWL_EXSTYLE, style as isize);
            // Only force a frame recalculation when the styles really changed,
            // so the steady-state 2s tick never flickers the layered window.
            flags |= SWP_FRAMECHANGED;
        }
        SetWindowPos(handle, HWND_TOPMOST, 0, 0, 0, 0, flags);
    }
}

#[cfg(not(windows))]
fn assert_topmost(_hwnd: isize) {}

#[cfg(windows)]
fn set_window_alpha(hwnd: isize, opacity: f32) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetLayeredWindowAttributes, LWA_ALPHA};
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0) as u8;
    unsafe {
        SetLayeredWindowAttributes(hwnd as HWND, 0, alpha, LWA_ALPHA);
    }
}

#[cfg(not(windows))]
fn set_window_alpha(_hwnd: isize, _opacity: f32) {}

/// Hide the Settings window from the taskbar and from Alt+Tab.
///
/// The window stays a normal, focusable top-level window (it must accept typing
/// and be restored from the tray), so only the shell-visible styles are touched:
/// `WS_EX_APPWINDOW` is removed and `WS_EX_TOOLWINDOW` is added. It is applied
/// both while hidden and while shown, so re-opening never re-adds a taskbar tab.
#[cfg(windows)]
fn set_control_window_style(hwnd: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_EX_APPWINDOW,
        WS_EX_TOOLWINDOW,
    };
    unsafe {
        let handle = hwnd as HWND;
        let previous = GetWindowLongPtrW(handle, GWL_EXSTYLE) as u32;
        let style = (previous | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
        if style == previous {
            return;
        }
        SetWindowLongPtrW(handle, GWL_EXSTYLE, style as isize);
        SetWindowPos(
            handle,
            0 as HWND,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );
    }
}

#[cfg(not(windows))]
fn set_control_window_style(_hwnd: isize) {}

/// Channel the tray connect action should use: the live/remembered channel,
/// then the channel currently typed in the Settings panel.
fn tray_target_channel(app: &OverlayApp, active_channel: Option<&str>) -> String {
    let (remembered, typed) = {
        let state = app.handle.state();
        (state.app.last_channel.clone(), state.tray_channel.clone())
    };
    let candidates = [
        active_channel.unwrap_or(""),
        typed.as_str(),
        remembered.as_str(),
        app.control.channel.as_str(),
    ];
    for candidate in candidates {
        let trimmed = candidate.trim().trim_start_matches('#');
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    String::new()
}
