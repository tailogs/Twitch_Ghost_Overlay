//! System tray icon and menu on a dedicated thread.
//!
//! The tray thread owns its Win32 message pump and never blocks GUI/network
//! work. Actions are forwarded through a non-blocking channel and handled by
//! the UI update loop (no shared mutex locking from this thread).

use crate::i18n::{tr, Lang};
use crate::log::{log as write_log, Level};
use crate::model::{AppHandle, TrayAction};
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

const ICON_BYTES: &[u8] = include_bytes!("../icon.ico");

/// Mirrors `OverlayConfig::overlay_unlocked` for the tray thread. The UI thread
/// updates it whenever the flag changes from Settings or the tray menu.
static OVERLAY_UNLOCKED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
/// Set by the tray "Unlock/Lock overlay" item and consumed once by the UI thread
/// so `OverlayConfig` stays owned by the UI thread.
static UNLOCK_TOGGLE_REQUESTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn set_overlay_unlocked(unlocked: bool) {
    OVERLAY_UNLOCKED.store(unlocked, Ordering::Release);
}

pub fn take_unlock_toggle_request() -> bool {
    UNLOCK_TOGGLE_REQUESTED.swap(false, Ordering::AcqRel)
}

pub fn spawn(handle: AppHandle) {
    let _ = thread::Builder::new()
        .name("tray".to_owned())
        .spawn(move || run(handle));
}

fn run(handle: AppHandle) {
    set_overlay_unlocked(handle.state().overlay.overlay_unlocked);

    let language = current_language(&handle);
    let menu = Menu::new();
    let open = MenuItem::with_id("open", tr(language, "tray_open"), true, None);
    // Dynamic connect/disconnect item: text and enabled state follow the live
    // connection state and the remembered/typed channel.
    let connection = {
        let (label, enabled) = connection_item(&handle, language);
        MenuItem::with_id("connection", label, enabled, None)
    };
    let toggle_overlay = MenuItem::with_id(
        "toggle_overlay",
        overlay_label(language, handle.overlay_visible.load(Ordering::Relaxed)),
        true,
        None,
    );
    let toggle_click = MenuItem::with_id(
        "toggle_click",
        click_label(language, handle.click_through.load(Ordering::Relaxed)),
        true,
        None,
    );
    let toggle_unlock = MenuItem::with_id(
        "toggle_unlock",
        unlock_label(language, OVERLAY_UNLOCKED.load(Ordering::Relaxed)),
        true,
        None,
    );
    let toggle_theme = MenuItem::with_id(
        "toggle_theme",
        theme_label(language, handle.state().app.dark_theme),
        true,
        None,
    );
    let clear = MenuItem::with_id("clear", tr(language, "tray_clear"), true, None);
    let separator = PredefinedMenuItem::separator();
    // Disabled (non-clickable) label so users can see the running version.
    let version_label = MenuItem::new(
        format!("Twitch Ghost Overlay v{}", env!("CARGO_PKG_VERSION")),
        false,
        None,
    );
    let quit_separator = PredefinedMenuItem::separator();
    let quit = MenuItem::with_id("quit", tr(language, "tray_quit"), true, None);
    let _ = menu.append_items(&[
        &open,
        &connection,
        &toggle_overlay,
        &toggle_click,
        &toggle_unlock,
        &toggle_theme,
        &clear,
        &separator,
        &version_label,
        &quit_separator,
        &quit,
    ]);

    let icon = match load_icon() {
        Some(icon) => icon,
        None => {
            write_log(&handle.logs, Level::Warn, "cannot load tray icon");
            return;
        }
    };

    #[cfg(windows)]
    apply_windows_theme(handle.state().app.dark_theme);

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        // Open the context menu on right-click only; a left-click opens the
        // menu by default and would swallow the double-click that restores
        // the Settings window.
        .with_menu_on_left_click(false)
        .with_tooltip("Twitch Ghost Overlay")
        .with_icon(icon)
        .build();

    // The tray icon must stay alive for the whole message-pump loop. Dropping
    // it here would immediately remove the icon from the system tray.
    let _tray_icon = match tray {
        Ok(tray_icon) => {
            write_log(&handle.logs, Level::Info, "tray icon created");
            tray_icon
        }
        Err(error) => {
            write_log(&handle.logs, Level::Warn, format!("tray icon failed: {}", error));
            return;
        }
    };

    // Cached menu labels: the native menu is only touched when a value
    // actually changes, so the 20 ms sync tick stays cheap.
    let mut last_open = String::new();
    let mut last_connection = String::new();
    let mut last_connection_enabled = true;
    let mut last_overlay = String::new();
    let mut last_click = String::new();
    let mut last_unlock = String::new();
    let mut last_theme = String::new();
    let mut last_clear = String::new();
    let mut last_quit = String::new();

    while !handle.shutdown.load(Ordering::Relaxed) {
        // Drain any queued events and, crucially, wake the UI thread the moment
        // a tray click/menu action arrives. The overlay uses a 0-FPS idle repaint
        // loop, so without an explicit `request_repaint` from here the UI could
        // sleep through tray input until some unrelated event wakes it up.
        let mut woken = false;
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            let action = match event.id.as_ref() {
                "open" => Some(TrayAction::OpenControl),
                "connection" => Some(TrayAction::ToggleConnection),
                "toggle_overlay" => Some(TrayAction::ToggleOverlay),
                "toggle_click" => Some(TrayAction::ToggleClickThrough),
                "toggle_unlock" => {
                    UNLOCK_TOGGLE_REQUESTED.store(true, Ordering::Release);
                    woken = true;
                    None
                }
                "toggle_theme" => Some(TrayAction::ToggleTheme),
                "clear" => Some(TrayAction::ClearChat),
                "quit" => Some(TrayAction::Quit),
                _ => None,
            };
            if let Some(action) = action {
                let _ = handle.tray_actions.send(action);
                woken = true;
            }
        }
        // Match all click events, not just the final `Up`: a single left click is
        // emitted as a Down/Up pair, and we must also wake on the Down so the UI
        // applies the action even if the Up is coalesced or missed while asleep.
        let mut forward_click = false;
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            // A single left-click on the tray icon restores/shows the Settings
            // window, exactly like the "Open settings" menu item. The context
            // menu only opens on right-click (menu_on_left_click is disabled).
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Down,
                ..
            } = event
            {
                forward_click = true;
            }
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = handle.tray_actions.send(TrayAction::OpenControl);
                woken = true;
                forward_click = false;
            }
        }
        // Safety net: if we saw a left Down but no matching Up (e.g. the event
        // was dropped because the UI was unresponsive), still open the settings.
        if forward_click {
            let _ = handle.tray_actions.send(TrayAction::OpenControl);
            woken = true;
        }
        if woken {
            if let Ok(guard) = handle.ui_ctx.lock() {
                if let Some(ctx) = guard.as_ref() {
                    ctx.request_repaint();
                }
            }
        }

        // Keep labels in sync even when toggled from the control panel.
        // The language is re-read every tick so switching it in Settings
        // updates the whole menu without a restart.
        let (language, dark_theme) = {
            let state = handle.state();
            (Lang::from_str(&state.app.language), state.app.dark_theme)
        };
        let overlay_text = overlay_label(language, handle.overlay_visible.load(Ordering::Relaxed));
        let click_text = click_label(language, handle.click_through.load(Ordering::Relaxed));
        let unlock_text = unlock_label(language, OVERLAY_UNLOCKED.load(Ordering::Relaxed));
        let theme_text = theme_label(language, dark_theme);
        let (connection_text, connection_enabled) = connection_item(&handle, language);
        let quit_text = tr(language, "tray_quit").to_owned();
        let clear_text = tr(language, "tray_clear").to_owned();
        let open_text = tr(language, "tray_open").to_owned();
        set_label_if_changed(&open, &open_text, &mut last_open);
        set_label_if_changed(&connection, &connection_text, &mut last_connection);
        if connection_enabled != last_connection_enabled {
            last_connection_enabled = connection_enabled;
            connection.set_enabled(connection_enabled);
        }
        set_label_if_changed(&toggle_overlay, overlay_text, &mut last_overlay);
        set_label_if_changed(&toggle_click, click_text, &mut last_click);
        set_label_if_changed(&toggle_unlock, unlock_text, &mut last_unlock);
        set_label_if_changed(&toggle_theme, theme_text, &mut last_theme);
        set_label_if_changed(&clear, &clear_text, &mut last_clear);
        set_label_if_changed(&quit, &quit_text, &mut last_quit);
        #[cfg(windows)]
        apply_windows_theme(dark_theme);

        if !pump_messages() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn set_label_if_changed(item: &MenuItem, text: &str, cache: &mut String) {
    if cache != text {
        cache.clear();
        cache.push_str(text);
        item.set_text(text);
    }
}

/// Current UI language, re-read from the shared state on every sync tick so a
/// language change in Settings relabels the tray menu without a restart.
fn current_language(handle: &AppHandle) -> Lang {
    Lang::from_str(&handle.state().app.language)
}

/// Label and enabled state of the dynamic connect/disconnect menu item.
///
/// * connected            -> enabled `Disconnect (#channel)`
/// * connecting           -> disabled `Connecting (#channel)`
/// * disconnected, channel -> enabled `Connect (#channel)`
/// * disconnected, no channel -> disabled `Connect`
fn connection_item(handle: &AppHandle, language: Lang) -> (String, bool) {
    let (connected, connecting, active_channel, last_channel, tray_channel) = {
        let state = handle.state();
        (
            state.connection.connected,
            state.connection.connecting,
            state.connection.channel.clone(),
            state.app.last_channel.clone(),
            state.tray_channel.clone(),
        )
    };
    let channel = active_channel
        .as_deref()
        .map(|value| value.trim().trim_start_matches('#'))
        .filter(|value| !value.is_empty())
        .map(|value| value.to_owned())
        .or_else(|| {
            // Prefer the channel being typed in Settings (mirrored into shared
            // state) over the last one that actually connected.
            let typed = tray_channel.trim().trim_start_matches('#').to_owned();
            if typed.is_empty() {
                let last = last_channel.trim().trim_start_matches('#').to_owned();
                (!last.is_empty()).then_some(last)
            } else {
                Some(typed)
            }
        })
        .unwrap_or_default();
    let has_channel = !channel.is_empty();
    let base = if connecting {
        tr(language, "connect_checking")
    } else if connected {
        tr(language, "disconnect")
    } else {
        tr(language, "connect")
    };
    let label = if has_channel && !connecting {
        format!("{} (#{})", base, channel)
    } else {
        base.to_owned()
    };
    let enabled = !connecting && (connected || has_channel);
    (label, enabled)
}

fn overlay_label(language: Lang, visible: bool) -> &'static str {
    // Label reflects the action performed on click.
    match (language, visible) {
        (Lang::Ru, true) => "\u{0421}\u{043A}\u{0440}\u{044B}\u{0442}\u{044C} \u{043E}\u{0432}\u{0435}\u{0440}\u{043B}\u{0435}\u{0439}",
        (Lang::Ru, false) => "\u{041F}\u{043E}\u{043A}\u{0430}\u{0437}\u{0430}\u{0442}\u{044C} \u{043E}\u{0432}\u{0435}\u{0440}\u{043B}\u{0435}\u{0439}",
        (Lang::En, true) => "Hide overlay",
        (Lang::En, false) => "Show overlay",
    }
}

fn click_label(language: Lang, click_through: bool) -> &'static str {
    // Label reflects the action performed on click.
    // click_through == true (mouse passes through) => clicking locks clicks to overlay.
    // click_through == false (overlay captures clicks) => clicking unlocks clicks (pass-through).
    match (language, click_through) {
        (Lang::Ru, true) => "\u{0417}\u{0430}\u{0431}\u{043B}\u{043E}\u{043A}\u{0438}\u{0440}\u{043E}\u{0432}\u{0430}\u{0442}\u{044C} \u{043A}\u{043B}\u{0438}\u{043A}\u{0438}",
        (Lang::Ru, false) => "\u{0420}\u{0430}\u{0437}\u{0431}\u{043B}\u{043E}\u{043A}\u{0438}\u{0440}\u{043E}\u{0432}\u{0430}\u{0442}\u{044C} \u{043A}\u{043B}\u{0438}\u{043A}\u{0438}",
        (Lang::En, true) => "Lock clicks",
        (Lang::En, false) => "Unlock clicks",
    }
}

fn unlock_label(language: Lang, unlocked: bool) -> &'static str {
    // Label reflects the action performed on click.
    if unlocked {
        tr(language, "tray_lock_overlay")
    } else {
        tr(language, "tray_unlock_overlay")
    }
}

fn theme_label(language: Lang, dark_theme: bool) -> &'static str {
    match (language, dark_theme) {
        (Lang::Ru, true) => "\u{041F}\u{0435}\u{0440}\u{0435}\u{043A}\u{043B}\u{044E}\u{0447}\u{0438}\u{0442}\u{044C} \u{043D}\u{0430} \u{0441}\u{0432}\u{0435}\u{0442}\u{043B}\u{0443}\u{044E} \u{0442}\u{0435}\u{043C}\u{0443}",
        (Lang::Ru, false) => "\u{041F}\u{0435}\u{0440}\u{0435}\u{043A}\u{043B}\u{044E}\u{0447}\u{0438}\u{0442}\u{044C} \u{043D}\u{0430} \u{0442}\u{0451}\u{043C}\u{043D}\u{0443}\u{044E} \u{0442}\u{0435}\u{043C}\u{0443}",
        (Lang::En, true) => "Switch to Light theme",
        (Lang::En, false) => "Switch to Dark theme",
    }
}

/// Enable native dark/light popup menu theming on Windows via undocumented
/// uxtheme.dll ordinals (135 = SetPreferredAppMode, 136 = FlushMenuThemes).
/// Calling this before creating the tray icon and on theme changes makes the
/// `tray-icon` native context menu follow Dark/Light mode instead of always white.
#[cfg(windows)]
pub fn apply_windows_theme(dark_theme: bool) {
    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    unsafe {
        let name: Vec<u16> = "uxtheme.dll\0".encode_utf16().collect();
        let module: HMODULE = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return;
        }
        // PreferredAppMode: Default=0, AllowDark=1, ForceDark=2, ForceLight=3
        type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
        type FlushMenuThemes = unsafe extern "system" fn();
        let set_mode: Option<SetPreferredAppMode> =
            std::mem::transmute(GetProcAddress(module, 135 as *const u8));
        let flush: Option<FlushMenuThemes> =
            std::mem::transmute(GetProcAddress(module, 136 as *const u8));
        if let Some(set_mode) = set_mode {
            set_mode(if dark_theme { 2 } else { 3 });
        }
        if let Some(flush) = flush {
            flush();
        }
    }
}

#[cfg(not(windows))]
pub fn apply_windows_theme(_dark_theme: bool) {}



#[cfg(windows)]
fn pump_messages() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE, WM_QUIT,
    };
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            if message.message == WM_QUIT {
                return false;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    true
}

#[cfg(not(windows))]
fn pump_messages() -> bool {
    true
}

fn load_icon() -> Option<Icon> {
    let image = image::load_from_memory(ICON_BYTES).ok()?.into_rgba8();
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    Icon::from_rgba(image.into_raw(), width, height).ok()
}
