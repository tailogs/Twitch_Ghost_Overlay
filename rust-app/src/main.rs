#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Twitch Ghost Overlay \u{2014} Rust rewrite.
//!
//! The process contains four independent execution contexts:
//! 1. Tokio network runtime (IRC + HTTP),
//! 2. eframe/egui UI thread (overlay + control panel),
//! 3. tray thread with its own Win32 message pump,
//! 4. short-lived worker callbacks from egui texture loading.
//! None of them blocks another one, and shutdown is cooperative.

mod app;
mod config;
mod http;
mod i18n;
mod irc;
mod irc_handlers;
mod irc_parse;
mod links;
mod log;
mod model;
mod overlay;
mod sanitize;
mod stats;
mod theme;
mod tray;
mod ui_about;
mod ui_common;
mod ui_connection;
mod ui_filters;
mod ui_links;
mod ui_logs;
mod ui_settings;
mod ui_stats;
mod win32;

use eframe::egui::ViewportBuilder;
use model::{AppHandle, ControlCommand};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

fn main() -> eframe::Result<()> {
    log::init_tracing();
    config::ensure_dirs();

    let mut overlay_config = config::load::<config::OverlayConfig>(config::OVERLAY_CONFIG_FILE);
    overlay_config.clamp();
    // Apply the automatic resolution factor before the first frame so a 4K or
    // 720p display gets the correct column size immediately (1080p = 1.0).
    {
        let monitor_index = overlay_config.monitor_index;
        if let Some(bounds) = win32::monitor_bounds(monitor_index) {
            let height = win32::monitor_height(monitor_index)
                .unwrap_or_else(|| (bounds.3 - bounds.1).max(1));
            overlay_config.resolution_scale = (height as f32 / 1080.0).clamp(0.6, 2.0);
        }
    }
    let mut app_state = config::load::<config::AppState>(config::APP_STATE_FILE);
    app_state.clamp();
    let mut filters = config::load::<config::FiltersConfig>(config::FILTERS_CONFIG_FILE);
    filters.clamp();

    let (event_tx, event_rx) = mpsc::channel(256);
    let (command_tx, command_rx) = mpsc::channel(64);
    let (irc_tx, irc_rx) = mpsc::channel(64);
    let (http_tx, http_rx) = mpsc::channel(64);

    let (tray_action_tx, tray_action_rx) = std::sync::mpsc::channel();
    let handle = AppHandle {
        shutdown: Arc::new(AtomicBool::new(false)),
        control_visible: Arc::new(AtomicBool::new(true)),
        overlay_visible: Arc::new(AtomicBool::new(overlay_config.overlay_visible)),
        click_through: Arc::new(AtomicBool::new(overlay_config.click_through)),
        animation_ticker: Arc::new(AtomicBool::new(false)),
        batch_pending: Arc::new((Mutex::new(false), std::sync::Condvar::new())),
        events: event_tx,
        commands: command_tx,
        tray_actions: tray_action_tx,
        tray_actions_rx: Arc::new(Mutex::new(tray_action_rx)),
        state: Arc::new(Mutex::new(model::SharedState::new(
            overlay_config.clone(),
            app_state,
            filters,
            links::load_recent_links(),
        ))),
        logs: Arc::new(Mutex::new(log::LogBuffer::new())),
        ui_ctx: Arc::new(Mutex::new(None)),
        overlay_ctx: Arc::new(Mutex::new(None)),
    };

    log::log(&handle.logs, log::Level::Info, "program started");

    let network_handle = handle.clone();
    let _network_thread = std::thread::Builder::new()
        .name("network".to_owned())
        .spawn(move || run_network(network_handle, command_rx, irc_tx, irc_rx, http_tx, http_rx));

    #[cfg(windows)]
    tray::apply_windows_theme(handle.state().app.dark_theme);
    tray::spawn(handle.clone());

    let ticker_handle = handle.clone();
    let _animation_ticker_thread = std::thread::Builder::new()
        .name("emote-animation".to_owned())
        .spawn(move || run_animation_ticker(ticker_handle));

    let batch_handle = handle.clone();
    let _event_batcher_thread = std::thread::Builder::new()
        .name("event-batcher".to_owned())
        .spawn(move || run_event_batcher(batch_handle));

    let mut viewport = ViewportBuilder::default()
        .with_title("Twitch Ghost Overlay")
        // Never allow the unlocked overlay to collapse narrower/shorter than its
        // 8 edge/corner resize handles.
        .with_min_inner_size(egui::vec2(
            crate::overlay::MIN_SAFE_OVERLAY_WIDTH,
            crate::overlay::MIN_SAFE_OVERLAY_HEIGHT,
        ));
    // Seed the overlay viewport with the exact first-frame geometry produced by
    // `compact_overlay_geometry()`, so the secondary transparent viewport and
    // its font atlas are sized correctly from the very first rendered frame.
    {
        let (x, y, w, h) =
            app::compact_overlay_geometry(&overlay_config, 1.0, overlay_config.monitor_index);
        viewport = viewport
            .with_inner_size(egui::vec2(w.max(1) as f32, h.max(1) as f32))
            .with_position(egui::pos2(x as f32, y as f32));
    }
    viewport = viewport
        .with_transparent(true)
        .with_decorations(false)
        .with_taskbar(false)
        .with_visible(overlay_config.overlay_visible)
        .with_window_level(egui::viewport::WindowLevel::AlwaysOnTop);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        vsync: true,
        ..Default::default()
    };

    let ui_handle = handle.clone();
    eframe::run_native(
        "Twitch Ghost Overlay",
        options,
        Box::new(move |cc| {
            Ok(Box::new(app::OverlayApp::new(
                cc,
                ui_handle,
                event_rx,
            )) as Box<dyn eframe::App>)
        }),
    )
}

fn load_app_icon() -> Option<egui::viewport::IconData> {
    let bytes = include_bytes!("../icon.ico");
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    Some(egui::viewport::IconData {
        rgba: image.into_raw(),
        width,
        height,
    })
}

fn run_network(
    handle: AppHandle,
    mut commands: mpsc::Receiver<ControlCommand>,
    irc_tx: mpsc::Sender<ControlCommand>,
    irc_rx: mpsc::Receiver<ControlCommand>,
    http_tx: mpsc::Sender<ControlCommand>,
    http_rx: mpsc::Receiver<ControlCommand>,
) {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("network-worker")
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            log::log(
                &handle.logs,
                log::Level::Error,
                format!("cannot start network runtime: {}", error),
            );
            return;
        }
    };

    runtime.block_on(async move {
        let irc_handle = handle.clone();
        let http_handle = handle.clone();
        tokio::spawn(async move { irc::run(irc_handle, irc_rx).await });
        tokio::spawn(async move { http::run(http_handle, http_rx).await });

        while let Some(command) = commands.recv().await {
            let stop = matches!(command, ControlCommand::Stop);
            let result = match command {
                ControlCommand::Connect(_) | ControlCommand::Disconnect | ControlCommand::Stop => {
                    irc_tx.send(command).await
                }
                ControlCommand::Translate { .. }
                | ControlCommand::FetchEmote { .. }
                | ControlCommand::FetchChannelEmotes { .. }
                | ControlCommand::FetchViewerMedia { .. }
                | ControlCommand::ResolveBuiltinGif { .. }
                | ControlCommand::FetchClipPreview { .. }
                | ControlCommand::DownloadClip { .. }
                | ControlCommand::CheckChannel { .. }
                | ControlCommand::CheckUpdates => http_tx.send(command).await,
            };
            if result.is_err() || stop {
                break;
            }
        }

        let _ = irc_tx.send(ControlCommand::Stop).await;
        let _ = http_tx.send(ControlCommand::Stop).await;
    });
}

/// Drive repaints from a background thread ONLY while animated emotes are visible.
/// On Windows an unfocused MousePassthrough(true) viewport can ignore egui's
/// request_repaint_after after 1-2 frames, freezing GIF/WebP emote playback.
/// When idle this thread never touches the shared state or request repaints.
fn run_animation_ticker(handle: AppHandle) {
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    while !handle.is_shutting_down() {
        if !handle.animation_ticker.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        let frame_ms = if handle.state().overlay.fps_30 { 33 } else { 16 };
        std::thread::sleep(Duration::from_millis(frame_ms));
        if handle.is_shutting_down() || !handle.animation_ticker.load(Ordering::Relaxed) {
            continue;
        }
        if let Ok(guard) = handle.ui_ctx.lock() {
            if let Some(ctx) = guard.as_ref() {
                ctx.request_repaint();
            }
        }
    }
}

/// Coalesce bursts of incoming chat/system events into one UI repaint.
/// Blocks on a condvar until a real event arrives (zero idle wakeups).
fn run_event_batcher(handle: AppHandle) {
    use std::time::Duration;
    while !handle.is_shutting_down() {
        let (lock, cvar) = &*handle.batch_pending;
        let mut pending = match lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if !*pending {
            let (guard, _) = cvar
                .wait_timeout(pending, Duration::from_millis(250))
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            pending = guard;
        }
        if handle.is_shutting_down() {
            break;
        }
        if *pending {
            *pending = false;
            drop(pending);
            handle.repaint_all();
        }
    }
}
