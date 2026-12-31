//! Win32 display helpers: physical monitor enumeration used by the overlay so
//! it can be pinned to one chosen monitor instead of spanning the whole
//! combined virtual desktop.
//!
//! Monitors are enumerated through `EnumDisplayMonitors` + `GetMonitorInfoW`
//! (`MONITORINFOEXW`) and sorted primary-first, then left-to-right / top-down,
//! so the 1-based `Monitor 1`, `Monitor 2`, ... numbering stays stable across
//! runs.

use std::sync::{Mutex, OnceLock};

/// One physical monitor as reported by the OS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    /// 1-based index in the stable enumeration order (`Monitor 1`, ...).
    pub index: usize,
    /// Device name, e.g. `\\.\DISPLAY1`.
    pub device: String,
    /// Work-area width in physical pixels.
    pub width: i32,
    /// Work-area height in physical pixels.
    pub height: i32,
    /// True for the OS primary monitor.
    pub is_primary: bool,
    /// Physical pixel bounds of the work area.
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl MonitorInfo {
    /// Physical `(left, top, right, bottom)` bounds.
    pub fn bounds(&self) -> (i32, i32, i32, i32) {
        (self.left, self.top, self.right, self.bottom)
    }

    /// `"1920x1080"` resolution tag shown in the Settings dropdown.
    pub fn resolution(&self) -> String {
        format!("{}x{}", self.width, self.height)
    }
}

/// Cached list of physical monitors. Enumerating on every frame would be
/// wasteful, so the Win32 scan runs once and only repeats on `refresh_monitors`
/// (i.e. when the user re-scans after plugging/unplugging a display).
static MONITOR_CACHE: OnceLock<Mutex<Vec<MonitorInfo>>> = OnceLock::new();

fn monitor_cache() -> &'static Mutex<Vec<MonitorInfo>> {
    MONITOR_CACHE.get_or_init(|| Mutex::new(enumerate_monitors()))
}

/// Cached monitor list, primary first.
pub fn monitors() -> Vec<MonitorInfo> {
    match monitor_cache().lock() {
        Ok(guard) => guard.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    }
}

/// Re-scan the physical monitors (display plugged/unplugged) and update cache.
pub fn refresh_monitors() -> Vec<MonitorInfo> {
    let fresh = enumerate_monitors();
    match monitor_cache().lock() {
        Ok(mut guard) => *guard = fresh.clone(),
        Err(poisoned) => *poisoned.into_inner() = fresh.clone(),
    }
    fresh
}

/// Physical `(left, top, right, bottom)` bounds of a 1-based monitor index.
///
/// `0` means Primary / Auto. A saved index that is no longer connected falls
/// back to the primary monitor, then to the first enumerated monitor.
///
/// Scans the cached list under the lock without cloning, since this is called
/// from the per-frame geometry pass.
pub fn monitor_bounds(index: usize) -> Option<(i32, i32, i32, i32)> {
    let guard = match monitor_cache().lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let list = &*guard;
    if list.is_empty() {
        return None;
    }
    let primary = list
        .iter()
        .find(|monitor| monitor.is_primary)
        .or_else(|| list.first());
    let chosen = if index == 0 {
        primary
    } else {
        list.iter()
            .find(|monitor| monitor.index == index)
            .or(primary)
    };
    chosen.map(MonitorInfo::bounds)
}

/// Full advertised pixel height of a 1-based monitor index.
///
/// Mirrors `monitor_bounds`: `0` means Primary / Auto, and a stale index falls
/// back to the primary monitor, then to the first enumerated monitor. Used to
/// derive the automatic UI scale factor from the current game resolution.
pub fn monitor_height(index: usize) -> Option<i32> {
    let guard = match monitor_cache().lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let list = &*guard;
    if list.is_empty() {
        return None;
    }
    let primary = list
        .iter()
        .find(|monitor| monitor.is_primary)
        .or_else(|| list.first());
    let chosen = if index == 0 {
        primary
    } else {
        list.iter()
            .find(|monitor| monitor.index == index)
            .or(primary)
    };
    chosen.map(|monitor| monitor.height)
}

/// Find another top-level window owned by this process.
///
/// egui/eframe exposes the raw HWND of the root viewport only, so the Settings
/// viewport handle is located through `EnumWindows` filtered by our process id.
/// `exclude` is the overlay HWND, which must never be returned.
#[cfg(windows)]
pub fn find_process_window(exclude: isize) -> Option<isize> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, TRUE};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowThreadProcessId,
        GWL_EXSTYLE, WS_EX_LAYERED,
    };

    struct Search {
        pid: u32,
        exclude: isize,
        found: Option<isize>,
    }

    unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> BOOL {
        let search = unsafe { &mut *(data as *mut Search) };
        if window as isize == search.exclude {
            return TRUE;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(window, &mut pid) };
        if pid != search.pid {
            return TRUE;
        }
        // Helper/message-only windows (tray icon, IME, DDE) carry no title.
        if unsafe { GetWindowTextLengthW(window) } <= 0 {
            return TRUE;
        }
        // The overlay is always layered; the Settings window never is. This
        // keeps the lookup correct even before the overlay HWND is known.
        let ex_style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
        if ex_style & WS_EX_LAYERED != 0 {
            return TRUE;
        }
        search.found = Some(window as isize);
        // Returning FALSE stops the enumeration on the first match.
        0
    }

    let mut search = Search {
        pid: unsafe { GetCurrentProcessId() },
        exclude,
        found: None,
    };
    unsafe {
        EnumWindows(Some(visit), &mut search as *mut Search as LPARAM);
    }
    search.found
}

#[cfg(not(windows))]
pub fn find_process_window(_exclude: isize) -> Option<isize> {
    None
}

/// True while an HWND still refers to a live window (cached handles go stale
/// when a viewport is recreated).
#[cfg(windows)]
pub fn is_window(hwnd: isize) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindow;
    unsafe { IsWindow(hwnd as HWND) != 0 }
}

#[cfg(not(windows))]
pub fn is_window(_hwnd: isize) -> bool {
    false
}

/// Physical `(left, top, right, bottom)` window rect of an HWND, used when the
/// unlocked overlay is dragged/resized so its geometry can sync back to config.
#[cfg(windows)]
pub fn window_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd as HWND, &mut rect) != 0 {
            Some((rect.left, rect.top, rect.right, rect.bottom))
        } else {
            None
        }
    }
}

#[cfg(not(windows))]
pub fn window_rect(_hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    None
}

/// Enumerate every physical monitor, primary first, then left-to-right / top-down.
#[cfg(windows)]
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    use windows_sys::Win32::Foundation::{BOOL, LPARAM, RECT, TRUE};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
    };

    /// `MONITORINFOF_PRIMARY` (winuser.h): this is the primary monitor.
    const MONITORINFOF_PRIMARY: u32 = 0x0000_0001;

    unsafe extern "system" fn collect_monitor(
        monitor: HMONITOR,
        _hdc: HDC,
        _clip: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let list = &mut *(data as *mut Vec<MonitorInfo>);
        let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe {
            GetMonitorInfoW(
                monitor,
                &mut info as *mut MONITORINFOEXW as *mut _,
            )
        } != 0
        {
            // Bounds come from the work area (taskbar excluded) so the column
            // never sits under the taskbar; the advertised resolution comes from
            // the full monitor rect.
            let work = info.monitorInfo.rcWork;
            let full = info.monitorInfo.rcMonitor;
            list.push(MonitorInfo {
                index: 0,
                device: utf16_to_string(&info.szDevice),
                width: (full.right - full.left).max(0),
                height: (full.bottom - full.top).max(0),
                is_primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                left: work.left,
                top: work.top,
                right: work.right,
                bottom: work.bottom,
            });
        }
        TRUE
    }

    let mut list: Vec<MonitorInfo> = Vec::new();
    let hdc: HDC = 0 as HDC;
    unsafe {
        EnumDisplayMonitors(
            hdc,
            std::ptr::null(),
            Some(collect_monitor),
            &mut list as *mut Vec<MonitorInfo> as LPARAM,
        );
    }

    if list.is_empty() {
        return fallback_monitor();
    }

    // Primary first, then left-to-right, then top-to-bottom: predictable
    // numbering that survives restarts and display re-ordering.
    list.sort_by_key(|monitor| (!monitor.is_primary, monitor.left, monitor.top));
    for (position, monitor) in list.iter_mut().enumerate() {
        monitor.index = position + 1;
    }
    list
}

/// Non-Windows build: a single synthetic monitor keeps the geometry code
/// compiling and behaving sanely.
#[cfg(not(windows))]
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    fallback_monitor()
}

fn fallback_monitor() -> Vec<MonitorInfo> {
    vec![MonitorInfo {
        index: 1,
        device: "DISPLAY1".to_owned(),
        width: 1920,
        height: 1080,
        is_primary: true,
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    }]
}

/// Decode a NUL-terminated UTF-16 Win32 device name.
#[cfg(windows)]
fn utf16_to_string(units: &[u16]) -> String {
    let end = units.iter().position(|unit| *unit == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}
