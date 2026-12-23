#![windows_subsystem = "windows"]
// Instant Win32 splash launcher for the Python build. No GUI framework overhead.

use std::env;
use std::ffi::OsStr;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::time::Instant;

use windows_sys::Win32::Foundation::{
    COLORREF, CloseHandle, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM, WAIT_OBJECT_0,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetStockObject, InvalidateRect, Rectangle, SelectObject, SetBkMode, SetTextColor,
    DT_CENTER, DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HGDIOBJ, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateProcessW, GetExitCodeProcess, WaitForSingleObject, PROCESS_INFORMATION,
    STARTUPINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, DrawIconEx, GetClientRect,
    GetMessageW, GetSystemMetrics, KillTimer, LoadCursorW, LoadIconW, MessageBoxW, PostQuitMessage,
    RegisterClassExW, SetTimer, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, DI_NORMAL,
    IDC_ARROW, MB_ICONERROR, MB_OK, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, WM_CLOSE,
    WM_DESTROY, WM_PAINT, WM_TIMER, WNDCLASSEXW, WS_EX_TOPMOST, WS_POPUP,
};

const CLASS_NAME: &str = "TwitchGhostOverlaySplash";
const TITLE: &str = "Twitch Ghost Overlay";
const STATUS: &str = "Starting...\u{2014} Preparing chat overlay";
const CORE_EXE: &str = "twitch_overlay_core.exe";
const TIMER_ID: usize = 1;
const TIMER_MS: u32 = 30;
const TIMEOUT_MS: u128 = 15_000;
const WIN_W: i32 = 420;
const WIN_H: i32 = 188;
const STILL_ACTIVE: u32 = 259;

static START_TICK: OnceLock<Instant> = OnceLock::new();
static mut PROGRESS: i32 = 0;
static mut CHILD_PROCESS: HANDLE = null_mut();
static mut READY_EVENT: HANDLE = null_mut();

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn text(
    hdc: HDC,
    s: &str,
    font_height: i32,
    weight: i32,
    color: COLORREF,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
) {
    unsafe {
        let face = to_wide("Segoe UI");
        let font = CreateFontW(
            font_height, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 0, 0, face.as_ptr(),
        );
        let old = SelectObject(hdc, font as HGDIOBJ);
        SetTextColor(hdc, color);
        let mut rc = RECT { left, top, right, bottom };
        let mut wide = to_wide(s);
        DrawTextW(
            hdc,
            wide.as_mut_ptr(),
            -1,
            &mut rc,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER,
        );
        SelectObject(hdc, old);
        DeleteObject(font as HGDIOBJ);
    }
}

unsafe fn draw(hwnd: HWND, hinstance: HINSTANCE) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    if hdc.is_null() {
        return;
    }
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;

    // Dark card background
    let bg = CreateSolidBrush(rgb(24, 24, 30));
    FillRect(hdc, &rc, bg);
    DeleteObject(bg as HGDIOBJ);

    // Purple accent top bar
    let accent = CreateSolidBrush(rgb(145, 70, 255));
    let top = RECT { left: 0, top: 0, right: w, bottom: 4 };
    FillRect(hdc, &top, accent);
    DeleteObject(accent as HGDIOBJ);

    // Subtle border
    let pen = CreatePen(PS_SOLID, 1, rgb(64, 64, 76));
    let old_pen = SelectObject(hdc, pen as HGDIOBJ);
    let old_brush = SelectObject(hdc, GetStockObject(5)); // HOLLOW_BRUSH
    Rectangle(hdc, 0, 0, w, h);
    SelectObject(hdc, old_pen);
    SelectObject(hdc, old_brush);
    DeleteObject(pen as HGDIOBJ);
    SetBkMode(hdc, TRANSPARENT as i32);

    // Embedded app icon from VERSIONINFO resource id 1
    let icon = LoadIconW(hinstance, 1 as *const u16);
    if !icon.is_null() {
        // LoadIconW with a resource id returns a shared icon handle.
        DrawIconEx(hdc, 24, 24, icon, 40, 40, 0, null_mut(), DI_NORMAL);
    }

    // Title and status text
    text(hdc, TITLE, 26, 700, rgb(255, 255, 255), 76, 20, w - 20, 52);
    text(hdc, STATUS, 16, 400, rgb(180, 180, 195), 76, 52, w - 20, 82);

    // Indeterminate progress bar
    let bar_left = 24;
    let bar_right = w - 24;
    let bar_top = 110;
    let bar_bottom = 124;
    let bar_bg = CreateSolidBrush(rgb(50, 50, 60));
    let bar_rect = RECT { left: bar_left, top: bar_top, right: bar_right, bottom: bar_bottom };
    FillRect(hdc, &bar_rect, bar_bg);
    DeleteObject(bar_bg as HGDIOBJ);

    let bar_w = bar_right - bar_left;
    let fill_w = (bar_w as f32 * 0.28) as i32;
    let travel = (bar_w + fill_w).max(1);
    let pos = (PROGRESS % travel) - fill_w;
    let fill_left = (bar_left + pos).max(bar_left);
    let fill_right = (bar_left + pos + fill_w).min(bar_right);
    if fill_right > fill_left {
        let fill = CreateSolidBrush(rgb(145, 70, 255));
        let fill_rect = RECT { left: fill_left, top: bar_top, right: fill_right, bottom: bar_bottom };
        FillRect(hdc, &fill_rect, fill);
        DeleteObject(fill as HGDIOBJ);
    }

    text(
        hdc,
        "Loading Python backend...",
        14,
        400,
        rgb(125, 125, 140),
        24,
        138,
        w - 24,
        170,
    );
    EndPaint(hwnd, &ps);
}

unsafe fn ready_signaled() -> bool {
    !READY_EVENT.is_null() && WaitForSingleObject(READY_EVENT, 0) == WAIT_OBJECT_0
}

unsafe fn child_exited() -> bool {
    if CHILD_PROCESS.is_null() {
        return true;
    }
    let mut code: u32 = 0;
    GetExitCodeProcess(CHILD_PROCESS, &mut code as *mut u32) != 0 && code != STILL_ACTIVE
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            let hinstance: HINSTANCE = GetModuleHandleW(null());
            draw(hwnd, hinstance);
            0
        }
        WM_TIMER => {
            if wparam == TIMER_ID {
                PROGRESS += 10;
                let elapsed = START_TICK
                    .get()
                    .map(|t| t.elapsed().as_millis())
                    .unwrap_or(0);
                if ready_signaled() || child_exited() || elapsed >= TIMEOUT_MS {
                    DestroyWindow(hwnd);
                    return 0;
                }
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_ID);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn show_error(msg: &str) {
    let title = to_wide(TITLE);
    let body = to_wide(msg);
    unsafe {
        MessageBoxW(null_mut(), body.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

fn exe_dir() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

fn quote_arg(arg: &str) -> String {
    if arg.is_empty() {
        return "\"\"".to_string();
    }
    if !arg.chars().any(|c| c == ' ' || c == '\t' || c == '"') {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut bs = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => bs += 1,
            '"' => {
                out.push_str(&"\\".repeat(bs * 2 + 1));
                out.push('"');
                bs = 0;
            }
            _ => {
                if bs > 0 {
                    out.push_str(&"\\".repeat(bs));
                    bs = 0;
                }
                out.push(ch);
            }
        }
    }
    if bs > 0 {
        out.push_str(&"\\".repeat(bs * 2));
    }
    out.push('"');
    out
}

fn build_command_line(core: &PathBuf, hwnd: HWND, event_name: &str) -> Vec<u16> {
    let mut parts: Vec<String> = vec![quote_arg(&core.to_string_lossy())];
    // Forward user args (channel, --test, etc.) to the core process.
    for arg in env::args().skip(1) {
        parts.push(quote_arg(&arg));
    }
    parts.push("--splash-hwnd".to_string());
    parts.push(format!("{}", hwnd as usize));
    parts.push("--splash-event".to_string());
    parts.push(quote_arg(event_name));
    to_wide(&parts.join(" "))
}

unsafe fn spawn_core(hwnd: HWND, event_name: &str) -> bool {
    let core = exe_dir().join(CORE_EXE);
    if !core.exists() {
        show_error(&format!(
            "\u{041D}\u{0435} \u{043D}\u{0430}\u{0439}\u{0434}\u{0435}\u{043D} \u{0444}\u{0430}\u{0439}\u{043B}: {}\n\n\u{0423}\u{0431}\u{0435}\u{0434}\u{0438}\u{0442}\u{0435}\u{0441}\u{044C}, \u{0447}\u{0442}\u{043E} twitch_overlay_core.exe \u{043D}\u{0430}\u{0445}\u{043E}\u{0434}\u{0438}\u{0442}\u{0441}\u{044F} \u{0440}\u{044F}\u{0434}\u{043E}\u{043C} \u{0441} \u{043B}\u{0430}\u{0443}\u{043D}\u{0447}\u{0435}\u{0440}\u{043E}\u{043C}.",
            core.to_string_lossy()
        ));
        return false;
    }
    let mut cmd = build_command_line(&core, hwnd, event_name);
    let mut si: STARTUPINFOW = zeroed();
    si.cb = size_of::<STARTUPINFOW>() as u32;
    let mut pi: PROCESS_INFORMATION = zeroed();
    let ok = CreateProcessW(
        null(),
        cmd.as_mut_ptr(),
        null_mut(),
        null_mut(),
        0,
        0,
        null_mut(),
        null(),
        &si,
        &mut pi,
    );
    if ok == 0 {
        show_error(
            "\u{041D}\u{0435} \u{0443}\u{0434}\u{0430}\u{043B}\u{043E}\u{0441}\u{044C} \u{0437}\u{0430}\u{043F}\u{0443}\u{0441}\u{0442}\u{0438}\u{0442}\u{044C} twitch_overlay_core.exe.",
        );
        return false;
    }
    if !pi.hThread.is_null() {
        CloseHandle(pi.hThread);
    }
    CHILD_PROCESS = pi.hProcess;
    true
}

fn main() {
    unsafe {
        START_TICK.set(Instant::now()).ok();
        let hinstance: HINSTANCE = GetModuleHandleW(null());
        let class_name = to_wide(CLASS_NAME);

        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: LoadIconW(hinstance, 1 as *const u16),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: 0 as HBRUSH,
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: LoadIconW(hinstance, 1 as *const u16),
        };
        RegisterClassExW(&wc);

        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let x = (screen_w - WIN_W) / 2;
        let y = (screen_h - WIN_H) / 2;
        let title = to_wide(TITLE);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            x,
            y,
            WIN_W,
            WIN_H,
            null_mut(),
            null_mut(),
            hinstance,
            null(),
        );
        if hwnd.is_null() {
            show_error(
                "\u{041D}\u{0435} \u{0443}\u{0434}\u{0430}\u{043B}\u{043E}\u{0441}\u{044C} \u{0441}\u{043E}\u{0437}\u{0434}\u{0430}\u{0442}\u{044C} \u{043E}\u{043A}\u{043D}\u{043E} \u{0437}\u{0430}\u{043F}\u{0443}\u{0441}\u{043A}\u{0430}.",
            );
            return;
        }

        // Show instantly before any child spawn or disk access.
        ShowWindow(hwnd, SW_SHOW);
        InvalidateRect(hwnd, null(), 1);

        let event_name = format!(
            "Local\\TwitchGhostOverlaySplashReady-{}",
            std::process::id()
        );
        let event_name_w = to_wide(&event_name);
        READY_EVENT = CreateEventW(null_mut(), 1, 0, event_name_w.as_ptr());

        SetTimer(hwnd, TIMER_ID, TIMER_MS, None);
        spawn_core(hwnd, &event_name);

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if !READY_EVENT.is_null() {
            CloseHandle(READY_EVENT);
        }
        if !CHILD_PROCESS.is_null() {
            // Leave the healthy backend running independently of the splash.
            CloseHandle(CHILD_PROCESS);
        }
    }
}
