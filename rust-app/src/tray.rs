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
use tray_icon::{Icon, TrayIconBuilder, TrayIconEvent};

const ICON_BYTES: &[u8] = include_bytes!("../icon.ico");

pub fn spawn(handle: AppHandle) {
    let _ = thread::Builder::new()
        .name("tray".to_owned())
        .spawn(move || run(handle));
}

fn run(handle: AppHandle) {
    let language = match handle.state().app.language.as_str() {
        "ru" => Lang::Ru,
        _ => Lang::En,
    };

    let menu = Menu::new();
    let open = MenuItem::with_id("open", tr(language, "tray_open"), true, None);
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
    let clear = MenuItem::with_id("clear", tr(language, "tray_clear"), true, None);
    let check_updates = MenuItem::with_id(
        "check_updates",
        tr(language, "tray_check_updates"),
        true,
        None,
    );
    let about = MenuItem::with_id("about", tr(language, "tray_about"), true, None);
    let separator = PredefinedMenuItem::separator();
    let quit = MenuItem::with_id("quit", tr(language, "tray_quit"), true, None);
    let _ = menu.append_items(&[
        &open,
        &toggle_overlay,
        &toggle_click,
        &clear,
        &check_updates,
        &about,
        &separator,
        &quit,
    ]);

    let icon = match load_icon() {
        Some(icon) => icon,
        None => {
            write_log(&handle.logs, Level::Warn, "cannot load tray icon");
            return;
        }
    };

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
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

    while !handle.shutdown.load(Ordering::Relaxed) {
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            let action = match event.id.as_ref() {
                "open" => Some(TrayAction::OpenControl),
                "toggle_overlay" => Some(TrayAction::ToggleOverlay),
                "toggle_click" => Some(TrayAction::ToggleClickThrough),
                "clear" => Some(TrayAction::ClearChat),
                "check_updates" => Some(TrayAction::CheckUpdates),
                "about" => Some(TrayAction::About),
                "quit" => Some(TrayAction::Quit),
                _ => None,
            };
            if let Some(action) = action {
                let _ = handle.tray_actions.send(action);
            }
        }
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if matches!(event, TrayIconEvent::DoubleClick { .. }) {
                let _ = handle.tray_actions.send(TrayAction::OpenControl);
            }
        }

        // Keep labels in sync even when toggled from the control panel.
        toggle_overlay.set_text(overlay_label(
            language,
            handle.overlay_visible.load(Ordering::Relaxed),
        ));
        toggle_click.set_text(click_label(
            language,
            handle.click_through.load(Ordering::Relaxed),
        ));

        if !pump_messages() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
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

#[cfg(windows)]
pub(crate) fn show_about_dialog() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK};
    let title: Vec<u16> = "Twitch Ghost Overlay\0".encode_utf16().collect();
    let text: Vec<u16> = "Twitch Ghost Overlay v2.1.3\n\n\u{0420}\u{0430}\u{0437}\u{0440}\u{0430}\u{0431}\u{043E}\u{0442}\u{0447}\u{0438}\u{043A}: Tailogs, 2026\n\u{041F}\u{0440}\u{043E}\u{0437}\u{0440}\u{0430}\u{0447}\u{043D}\u{044B}\u{0439} \u{0447}\u{0430}\u{0442}-\u{043E}\u{0432}\u{0435}\u{0440}\u{043B}\u{0435}\u{0439} \u{0434}\u{043B}\u{044F} Twitch.\0"
        .encode_utf16()
        .collect();
    unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION);
    }
}

#[cfg(not(windows))]
pub(crate) fn show_about_dialog() {}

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
