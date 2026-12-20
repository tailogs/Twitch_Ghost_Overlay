//! System tray icon and menu on a dedicated thread.
//!
//! The tray thread owns its Win32 message pump and never blocks GUI/network
//! work. Exit is delivered through the shared shutdown flag, so the main
//! window can close gracefully.

use crate::i18n::{tr, Lang};
use crate::log::{log as write_log, Level};
use crate::model::{AppHandle, SystemStyle, UiEvent};
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIconBuilder, TrayIconEvent};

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
    let about = MenuItem::with_id("about", tr(language, "about"), true, None);
    let separator = PredefinedMenuItem::separator();
    let quit = MenuItem::with_id("quit", tr(language, "tray_quit"), true, None);
    let _ = menu.append_items(&[&open, &about, &separator, &quit]);

    let icon = match make_icon() {
        Some(icon) => icon,
        None => {
            write_log(&handle.logs, Level::Warn, "cannot create tray icon");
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
            match event.id.as_ref() {
                "open" => handle.show_control(),
                "about" => {
                    handle.send_event(UiEvent::System {
                        text: tr(language, "about_text").replace('\n', " | "),
                        style: SystemStyle::Info,
                    });
                    handle.show_control();
                }
                "quit" => {
                    write_log(&handle.logs, Level::Info, "quit requested from tray");
                    handle.request_shutdown();
                    return;
                }
                _ => {}
            }
        }
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if matches!(event, TrayIconEvent::DoubleClick { .. }) {
                handle.show_control();
            }
        }
        if !pump_messages() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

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

fn make_icon() -> Option<Icon> {
    const SIZE: u32 = 32;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - 15.5;
            let dy = y as f32 - 16.0;
            let ghost_body = (dx * dx) / 120.0 + (dy * dy) / 170.0 <= 1.0;
            let eyes = (x == 11 || x == 12 || x == 19 || x == 20)
                && (y >= 12 && y <= 16);
            let index = ((y * SIZE + x) * 4) as usize;
            if ghost_body && !eyes {
                rgba[index] = 0x91;
                rgba[index + 1] = 0x46;
                rgba[index + 2] = 0xFF;
                rgba[index + 3] = 0xFF;
            } else if ghost_body && eyes {
                rgba[index] = 0x12;
                rgba[index + 1] = 0x06;
                rgba[index + 2] = 0x22;
                rgba[index + 3] = 0xFF;
            }
        }
    }
    Icon::from_rgba(rgba, SIZE, SIZE).ok()
}
