//! Win32 implementation of the `Sys` trait plus the raw window/monitor helpers.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::Mutex;

use windows::core::{BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, E_ACCESSDENIED, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_DONOTROUND,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetShellWindow, GetWindow, GetWindowLongPtrW,
    GetWindowPlacement, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsHungAppWindow,
    IsIconic, IsWindow, IsWindowVisible, IsZoomed, PostMessageW, SetForegroundWindow,
    SetWindowPlacement, SetWindowPos, ShowWindow, GWL_EXSTYLE, GWL_STYLE, GW_OWNER, HWND_BOTTOM,
    HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOCOPYBITS, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SW_HIDE, SW_SHOWMAXIMIZED, SW_SHOWMINNOACTIVE, SW_SHOWNA, SW_SHOWNOACTIVATE,
    WINDOWPLACEMENT, WM_CLOSE,
};

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};

use crate::classify::WindowInfo;
use crate::geometry::Rect;
use crate::tree::WinId;
use crate::wm::{MonitorInfo, Sys};

const MONITORINFOF_PRIMARY: u32 = 1;
/// PKEY_AppUserModel_ID
const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
    pid: 5,
};
const SW_MAXIMIZE_CMD: u32 = 3;
const SW_MINIMIZE_CMDS: [u32; 3] = [2, 6, 7];

/// Placement of each window when rtwm first saw it, for restore on exit.
/// Global so the panic hook can reach it.
static PLACEMENTS: Mutex<Option<HashMap<isize, WINDOWPLACEMENT>>> = Mutex::new(None);
/// Windows rtwm has moved at least once (only those are put back).
static MOVED: Mutex<Option<HashSet<isize>>> = Mutex::new(None);
/// Windows rtwm has made topmost (centred floats).
static RAISED: Mutex<Option<HashSet<isize>>> = Mutex::new(None);
/// Windows rtwm has asked to be drawn with square corners.
static SQUARED: Mutex<Option<HashSet<isize>>> = Mutex::new(None);
/// Windows rtwm is currently hiding.
static HIDDEN: Mutex<Option<HashSet<isize>>> = Mutex::new(None);
/// Of those, the ones hidden with `SW_HIDE`, which must be shown again.
static UNSHOWN: Mutex<Option<HashSet<isize>>> = Mutex::new(None);

fn with<T, R>(m: &Mutex<Option<T>>, f: impl FnOnce(&mut T) -> R) -> R
where
    T: Default,
{
    let mut guard = m.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(T::default))
}

pub fn hwnd(id: WinId) -> HWND {
    HWND(id as *mut c_void)
}

pub fn id(h: HWND) -> WinId {
    h.0 as isize
}

fn to_rect(r: RECT) -> Rect {
    Rect::from_ltrb(r.left, r.top, r.right, r.bottom)
}

pub fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

// ------------------------------------------------------------------ monitors

pub fn monitors() -> Vec<MonitorInfo> {
    unsafe extern "system" fn cb(hm: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        let out = &mut *(lp.0 as *mut Vec<MonitorInfo>);
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hm, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            let len = mi
                .szDevice
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(mi.szDevice.len());
            let (mut dx, mut dy) = (96u32, 96u32);
            let _ = GetDpiForMonitor(hm, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            out.push(MonitorInfo {
                device: String::from_utf16_lossy(&mi.szDevice[..len]),
                rect: to_rect(mi.monitorInfo.rcMonitor),
                work: to_rect(mi.monitorInfo.rcWork),
                primary: mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                dpi: dx,
            });
        }
        BOOL(1)
    }
    let mut out: Vec<MonitorInfo> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut out as *mut _ as isize));
    }
    // Primary first keeps indexes stable and predictable.
    out.sort_by_key(|m| (!m.primary, m.rect.x, m.rect.y));
    out
}

// ------------------------------------------------------------------- windows

pub fn top_level_windows() -> Vec<WinId> {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        let out = &mut *(lp.0 as *mut Vec<WinId>);
        out.push(h.0 as isize);
        BOOL(1)
    }
    let mut out: Vec<WinId> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut out as *mut _ as isize));
    }
    out
}

pub fn is_window(win: WinId) -> bool {
    unsafe { IsWindow(Some(hwnd(win))).as_bool() }
}

pub fn class_name(win: WinId) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd(win), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn title(win: WinId) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd(win), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn process_id(win: WinId) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd(win), Some(&mut pid)) };
    pid
}

/// Full path of the process that owns the window; empty if it cannot be read
/// (elevated or protected processes).
pub fn exe_path(win: WinId) -> String {
    let pid = process_id(win);
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if ok {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        }
    }
}

/// The taskbar app id (AppUserModelID) a window is grouped under, when it or
/// its package declares one. Empty for ordinary desktop apps, which the
/// taskbar groups by exe path.
pub fn app_id(win: WinId) -> String {
    unsafe {
        // 1. Set explicitly on the window (browsers do this per profile).
        if let Ok(store) = SHGetPropertyStoreForWindow::<IPropertyStore>(hwnd(win)) {
            if let Ok(value) = store.GetValue(&PKEY_APP_USER_MODEL_ID) {
                let s = value.to_string();
                if !s.is_empty() {
                    return s;
                }
            }
        }
        // 2. Packaged (Store / MSIX) apps carry one per process.
        let pid = process_id(win);
        if pid != 0 {
            if let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let mut buf = [0u16; 256];
                let mut len = buf.len() as u32;
                let rc = GetApplicationUserModelId(handle, &mut len, Some(PWSTR(buf.as_mut_ptr())));
                let _ = CloseHandle(handle);
                if rc.0 == 0 && len > 1 {
                    return String::from_utf16_lossy(&buf[..len as usize - 1]);
                }
            }
        }
    }
    String::new()
}

pub fn window_rect(win: WinId) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd(win), &mut r).ok()? };
    Some(to_rect(r))
}

/// Visible frame, excluding the invisible resize borders Windows adds. For a
/// window parked off-screen this is where it will be when shown again.
pub fn frame_rect(win: WinId) -> Option<Rect> {
    if let Some(p) = parked(win) {
        return Some(p.frame);
    }
    frame_rect_raw(win)
}

/// The frame as it is on screen right now.
pub fn frame_rect_raw(win: WinId) -> Option<Rect> {
    let mut r = RECT::default();
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd(win),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok()
    };
    if ok && r.right > r.left {
        Some(to_rect(r))
    } else {
        window_rect(win)
    }
}

/// Non-zero when the shell (or anyone) has cloaked the window.
pub fn dwm_cloaked(win: WinId) -> u32 {
    let mut v = 0u32;
    unsafe {
        let _ = DwmGetWindowAttribute(
            hwnd(win),
            DWMWA_CLOAKED,
            &mut v as *mut u32 as *mut c_void,
            4,
        );
    }
    v
}

pub fn styles(win: WinId) -> (u32, u32) {
    unsafe {
        (
            GetWindowLongPtrW(hwnd(win), GWL_STYLE) as u32,
            GetWindowLongPtrW(hwnd(win), GWL_EXSTYLE) as u32,
        )
    }
}

pub fn owner(win: WinId) -> WinId {
    unsafe { GetWindow(hwnd(win), GW_OWNER).map(id).unwrap_or(0) }
}

pub fn info(win: WinId) -> Option<WindowInfo> {
    if !is_window(win) {
        return None;
    }
    let (style, ex_style) = styles(win);
    let owner = owner(win);
    // Only a window rtwm took off the screen with SW_HIDE counts as visible
    // while it is not. A parked or sunk window is still shown, so if it is
    // not visible the app hid it.
    let hidden_by_us = with(&UNSHOWN, |u| u.contains(&win));
    Some(WindowInfo {
        class: class_name(win),
        exe: exe_path(win),
        app_id: app_id(win),
        title: title(win),
        style,
        ex_style,
        has_owner: owner != 0,
        owner,
        visible: unsafe { IsWindowVisible(hwnd(win)).as_bool() } || hidden_by_us,
        cloaked: dwm_cloaked(win) != 0,
        rect: normal_rect(win).unwrap_or_default(),
    })
}

/// The window rectangle, or for a minimized window the rectangle it will
/// have when restored.
pub fn normal_rect(win: WinId) -> Option<Rect> {
    if is_minimized(win) {
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if unsafe { GetWindowPlacement(hwnd(win), &mut wp).is_ok() } {
            return Some(to_rect(wp.rcNormalPosition));
        }
    }
    window_rect(win)
}

pub fn is_minimized(win: WinId) -> bool {
    unsafe { IsIconic(hwnd(win)).as_bool() }
}

pub fn is_maximized(win: WinId) -> bool {
    unsafe { IsZoomed(hwnd(win)).as_bool() }
}

pub fn foreground() -> WinId {
    id(unsafe { GetForegroundWindow() })
}

/// Move a window so its visible frame is exactly `rect`. Returns false when
/// Windows denies access to the window (it belongs to an elevated process).
pub fn set_frame_rect(win: WinId, rect: Rect) -> bool {
    let h = hwnd(win);
    with(&MOVED, |m| {
        m.insert(win);
    });
    unsafe {
        if IsHungAppWindow(h).as_bool() {
            return true; // a hung app would block us; try again later
        }
        if IsZoomed(h).as_bool() {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        if parked(win).is_some() {
            // Hidden off-screen: resize it where it is and remember the new
            // home, so it is already the right size when it is shown.
            let (Some(wr), Some(fr)) = (window_rect(win), frame_rect_raw(win)) else {
                return true;
            };
            let (l, t, r, b) = (
                fr.x - wr.x,
                fr.y - wr.y,
                wr.right() - fr.right(),
                wr.bottom() - fr.bottom(),
            );
            let target = rect.expand_ltrb(l, t, r, b);
            let _ = SetWindowPos(
                h,
                None,
                0,
                0,
                target.w,
                target.h,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            // The app may refuse the size (minimum width); record what it took.
            let got = window_rect(win).unwrap_or(target);
            let window = Rect::new(target.x, target.y, got.w, got.h);
            let frame = window.shrink_ltrb(l, t, r, b);
            with(&PARKED, |p| {
                p.insert(win, Parked { window, frame });
            });
            return true;
        }
        // Two passes: the invisible border size can change when the window
        // lands on a monitor with a different scale factor.
        for _ in 0..2 {
            let (Some(wr), Some(fr)) = (window_rect(win), frame_rect_raw(win)) else {
                return true;
            };
            let target = rect.expand_ltrb(
                fr.x - wr.x,
                fr.y - wr.y,
                wr.right() - fr.right(),
                wr.bottom() - fr.bottom(),
            );
            if let Err(e) = SetWindowPos(
                h,
                None,
                target.x,
                target.y,
                target.w,
                target.h,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS,
            ) {
                if e.code() == E_ACCESSDENIED {
                    with(&MOVED, |m| {
                        m.remove(&win);
                    });
                    return false;
                }
            }
            if frame_rect_raw(win) == Some(rect) {
                break;
            }
        }
    }
    true
}

pub fn remember(win: WinId) {
    let mut wp = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    if unsafe { GetWindowPlacement(hwnd(win), &mut wp).is_ok() } {
        with(&PLACEMENTS, |p| {
            p.entry(win).or_insert(wp);
        });
    }
}

fn restore_placement(win: WinId, wp: &WINDOWPLACEMENT) {
    let mut wp = *wp;
    wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
    wp.flags = Default::default();
    wp.showCmd = if wp.showCmd == SW_MAXIMIZE_CMD {
        SW_SHOWMAXIMIZED.0 as u32
    } else if SW_MINIMIZE_CMDS.contains(&wp.showCmd) {
        SW_SHOWMINNOACTIVE.0 as u32
    } else {
        SW_SHOWNOACTIVATE.0 as u32
    };
    unsafe {
        let _ = SetWindowPlacement(hwnd(win), &wp);
    }
}

/// Put a window back where it was when rtwm first saw it, if rtwm moved it.
pub fn restore(win: WinId) {
    unpark(win);
    if !with(&MOVED, |m| m.remove(&win)) {
        return;
    }
    if let Some(wp) = with(&PLACEMENTS, |p| p.remove(&win)) {
        if is_window(win) {
            restore_placement(win, &wp);
        }
    }
}

pub fn forget(win: WinId) {
    with(&PLACEMENTS, |p| p.remove(&win));
    with(&MOVED, |m| m.remove(&win));
    with(&HIDDEN, |h| h.remove(&win));
    with(&UNSHOWN, |u| u.remove(&win));
    with(&PARKED, |p| p.remove(&win));
    with(&RAISED, |r| r.remove(&win));
    with(&SQUARED, |s| s.remove(&win));
}

/// How windows on hidden layers are hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HideMethod {
    /// Sink the window to the bottom of the stack. It keeps its place on
    /// screen, so it shows wherever the visible layer does not cover it. It
    /// stays in the taskbar and Alt-Tab; activating it brings its layer back.
    Behind,
    /// Park the window just outside the screen. It stays in the taskbar and
    /// Alt-Tab, so activating it there brings its layer back.
    Offscreen,
    /// `ShowWindow(SW_HIDE)`: the window leaves the taskbar while hidden.
    Hide,
}

static HIDE_METHOD: Mutex<Option<HideMethod>> = Mutex::new(None);

pub fn set_hide_method(m: HideMethod) {
    *HIDE_METHOD.lock().unwrap_or_else(|e| e.into_inner()) = Some(m);
}

fn hide_method() -> HideMethod {
    HIDE_METHOD
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .unwrap_or(HideMethod::Behind)
}

/// A window parked off-screen: where it really belongs.
#[derive(Debug, Clone, Copy)]
struct Parked {
    /// Full window rectangle (including invisible borders) to return to.
    window: Rect,
    /// The matching visible frame.
    frame: Rect,
}

static PARKED: Mutex<Option<HashMap<isize, Parked>>> = Mutex::new(None);

fn parked(win: WinId) -> Option<Parked> {
    with(&PARKED, |p| p.get(&win).copied())
}

fn intersects(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

/// Distance in pixels between two rectangles; 0 when they touch or overlap.
fn gap(a: Rect, b: Rect) -> f64 {
    let dx = (b.x - a.right()).max(a.x - b.right()).max(0) as f64;
    let dy = (b.y - a.bottom()).max(a.y - b.bottom()).max(0) as f64;
    dx.hypot(dy)
}

/// Where to park a window: just past an edge of its own monitor, at a spot
/// that is clearly nearer to that monitor than to any other. Windows gives an
/// off-screen window the scale factor of the nearest monitor, so a spot that
/// is merely empty is not enough: beside a neighbour with a different scale
/// the window would resize itself (or be moved) while hidden.
fn park_position(wr: Rect, mons: &[MonitorInfo]) -> (i32, i32) {
    const MARGIN: i32 = 200;
    /// How much farther every other monitor must be than the home monitor.
    const CLEAR: f64 = 100.0;
    let (cx, cy) = wr.center();
    let home = mons
        .iter()
        .find(|m| m.rect.contains(cx, cy))
        .or_else(|| mons.iter().find(|m| m.primary))
        .map(|m| m.rect)
        .unwrap_or(Rect::new(0, 0, 1920, 1080));
    let (below, above) = (home.bottom() + MARGIN, home.y - MARGIN - wr.h);
    let (right, left) = (home.right() + MARGIN, home.x - MARGIN - wr.w);
    // Centred on the home monitor along the edge, away from its corners.
    let (mid_x, mid_y) = (home.x + (home.w - wr.w) / 2, home.y + (home.h - wr.h) / 2);
    let candidates = [
        (wr.x, below),
        (wr.x, above),
        (right, wr.y),
        (left, wr.y),
        (mid_x, below),
        (mid_x, above),
        (right, mid_y),
        (left, mid_y),
    ];
    // How much nearer the spot is to home than to the nearest other monitor.
    let mut best: Option<(f64, (i32, i32))> = None;
    for (x, y) in candidates {
        let r = Rect::new(x, y, wr.w, wr.h);
        if mons.iter().any(|m| intersects(r, m.rect)) {
            continue;
        }
        let others = mons
            .iter()
            .filter(|m| m.rect != home)
            .map(|m| gap(r, m.rect))
            .fold(f64::INFINITY, f64::min);
        let lead = others - gap(r, home);
        if lead >= CLEAR {
            return (x, y);
        }
        if best.is_none_or(|(b, _)| lead > b) {
            best = Some((lead, (x, y)));
        }
    }
    if let Some((_, spot)) = best {
        return spot;
    }
    let bottom = mons.iter().map(|m| m.rect.bottom()).max().unwrap_or(1080);
    (wr.x, bottom + MARGIN)
}

fn debug() -> bool {
    std::env::var_os("RTWM_DEBUG").is_some()
}

fn window_dpi(win: WinId) -> u32 {
    unsafe { GetDpiForWindow(hwnd(win)) }
}

fn park(win: WinId) {
    if parked(win).is_some() || is_minimized(win) {
        return;
    }
    let (Some(wr), Some(fr)) = (window_rect(win), frame_rect_raw(win)) else {
        return;
    };
    let mons = monitors();
    let (x, y) = park_position(wr, &mons);
    let dpi = window_dpi(win);
    with(&PARKED, |p| {
        p.insert(
            win,
            Parked {
                window: wr,
                frame: fr,
            },
        );
    });
    unsafe {
        let _ = SetWindowPos(
            hwnd(win),
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    // The window may not be where it was put (it was resized or moved as it
    // landed). Out of sight is what matters: try once more for what it is now.
    let mut now = window_rect(win);
    if let Some(r) = now.filter(|r| mons.iter().any(|m| intersects(*r, m.rect))) {
        let (x, y) = park_position(r, &mons);
        unsafe {
            let _ = SetWindowPos(
                hwnd(win),
                None,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        now = window_rect(win);
    }
    if debug() {
        crate::log!(
            "park({win:#x}) from {wr:?} to ({x},{y}), now {now:?}, dpi {dpi} -> {}",
            window_dpi(win)
        );
    }
}

fn unpark(win: WinId) {
    let Some(p) = with(&PARKED, |p| p.remove(&win)) else {
        return;
    };
    if !is_window(win) {
        return;
    }
    let dpi = window_dpi(win);
    // Two passes: a window that changed scale factor on the way back sizes
    // itself for the new one, which undoes the size it was just given.
    let mut passes = 0;
    for _ in 0..2 {
        passes += 1;
        unsafe {
            let _ = SetWindowPos(
                hwnd(win),
                None,
                p.window.x,
                p.window.y,
                p.window.w,
                p.window.h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        if window_rect(win) == Some(p.window) {
            break;
        }
    }
    if debug() {
        crate::log!(
            "unpark({win:#x}) to {:?} in {passes} pass(es), now {:?}, dpi {dpi} -> {}",
            p.window,
            window_rect(win),
            window_dpi(win)
        );
    }
}

/// The monitor layout changed (or Windows shuffled windows because of it):
/// put every parked window where it is out of sight for the monitors as they
/// are now. A spot chosen for the old layout can lie on a monitor of the new.
pub fn repark_all() {
    let all: Vec<(isize, Parked)> = with(&PARKED, |p| p.iter().map(|(w, p)| (*w, *p)).collect());
    if all.is_empty() {
        return;
    }
    let mons = monitors();
    for (win, p) in all {
        if !is_window(win) || is_minimized(win) {
            continue;
        }
        let (x, y) = park_position(p.window, &mons);
        if window_rect(win).is_some_and(|r| (r.x, r.y) == (x, y)) {
            continue;
        }
        unsafe {
            let _ = SetWindowPos(
                hwnd(win),
                None,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

pub fn set_hidden(win: WinId, on: bool) {
    let h = hwnd(win);
    with(&HIDDEN, |s| {
        if on {
            s.insert(win);
        } else {
            s.remove(&win);
        }
    });
    if !on {
        // Undo what was actually done to this window, which need not be the
        // method configured now: the config may have been reloaded since.
        unpark(win);
        if with(&UNSHOWN, |u| u.remove(&win)) {
            unsafe {
                let _ = ShowWindow(h, SW_SHOWNA);
            }
        }
        if hide_method() == HideMethod::Behind {
            restack(win, true);
        }
        return;
    }
    match hide_method() {
        HideMethod::Behind => restack(win, false),
        HideMethod::Offscreen => park(win),
        HideMethod::Hide => {
            with(&UNSHOWN, |u| u.insert(win));
            unsafe {
                let _ = ShowWindow(h, SW_HIDE);
            }
        }
    }
}

/// Lift a window to the top of the stack or sink it to the bottom, without
/// moving or activating it.
fn restack(win: WinId, up: bool) {
    // Sinking a topmost window makes it an ordinary one, so a window rtwm
    // keeps on top is put back there rather than just on top of the others.
    let after = match (up, with(&RAISED, |r| r.contains(&win))) {
        (false, _) => HWND_BOTTOM,
        (true, true) => HWND_TOPMOST,
        (true, false) => HWND_TOP,
    };
    unsafe {
        let r = SetWindowPos(
            hwnd(win),
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        if debug() {
            crate::log!("restack({win:#x}, up {up}) -> {r:?}");
        }
    }
}

/// Undo everything rtwm did to windows. Safe to call from a panic hook.
pub fn emergency_restore() {
    let hidden: Vec<isize> = with(&HIDDEN, |h| h.drain().collect());
    for win in hidden {
        if is_window(win) {
            unpark(win);
            unsafe {
                if !IsWindowVisible(hwnd(win)).as_bool() {
                    let _ = ShowWindow(hwnd(win), SW_SHOWNA);
                }
            }
        }
    }
    let raised: Vec<isize> = with(&RAISED, |r| r.iter().copied().collect());
    for win in raised {
        if is_window(win) {
            set_topmost(win, false);
        }
    }
    let squared: Vec<isize> = with(&SQUARED, |s| s.iter().copied().collect());
    for win in squared {
        if is_window(win) {
            set_square_corners(win, false);
        }
    }
    let moved: Vec<isize> = with(&MOVED, |m| m.drain().collect());
    let placements: HashMap<isize, WINDOWPLACEMENT> = with(&PLACEMENTS, std::mem::take);
    for win in moved {
        if let Some(wp) = placements.get(&win) {
            if is_window(win) {
                restore_placement(win, wp);
            }
        }
    }
}

/// Bring back any window that sits completely outside every monitor (for
/// example after rtwm was killed while windows were parked). Returns how
/// many windows were moved.
pub fn rescue_offscreen() -> usize {
    let mons = monitors();
    let Some(primary) = mons.iter().find(|m| m.primary).or(mons.first()) else {
        return 0;
    };
    let policy = crate::classify::Policy::default();
    let mut n = 0;
    for win in top_level_windows() {
        let Some(i) = info(win) else { continue };
        if crate::classify::classify(&i, &policy).is_ignore() || is_minimized(win) {
            continue;
        }
        let Some(wr) = window_rect(win) else { continue };
        if mons.iter().any(|m| intersects(wr, m.rect)) {
            continue;
        }
        let x = primary.work.x + 60 + 30 * (n as i32 % 10);
        let y = primary.work.y + 60 + 30 * (n as i32 % 10);
        unsafe {
            let _ = SetWindowPos(
                hwnd(win),
                None,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        println!("rescued {:#x} {:?}", win, i.title);
        n += 1;
    }
    n
}

/// Windows refuses `SetForegroundWindow` from a background process unless it
/// recently received input. A no-op synthetic input satisfies that rule.
fn unlock_foreground() {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT::default(),
        },
    };
    unsafe {
        SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

pub fn focus(win: WinId) {
    let h = hwnd(win);
    unsafe {
        if GetForegroundWindow() == h {
            return;
        }
        unlock_foreground();
        if SetForegroundWindow(h).as_bool() {
            return;
        }
        // Last resort: borrow the foreground thread's input queue.
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        if fg_thread != 0 && fg_thread != me {
            let _ = AttachThreadInput(me, fg_thread, true);
            let _ = SetForegroundWindow(h);
            let _ = AttachThreadInput(me, fg_thread, false);
        }
    }
}

/// Ask Windows to draw a window with square corners, or hand the choice
/// back to the system. Windows refuses for windows of elevated processes;
/// those keep their rounded corners. Only a window rtwm squared is reset, so
/// an app's own choice is never overwritten.
pub fn set_square_corners(win: WinId, on: bool) {
    let was = with(&SQUARED, |s| if on { !s.insert(win) } else { s.remove(&win) });
    if !on && !was {
        return;
    }
    let pref = if on { DWMWCP_DONOTROUND } else { DWMWCP_DEFAULT };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd(win),
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const c_void,
            std::mem::size_of_val(&pref) as u32,
        );
    }
}

/// Keep a window above all normal windows, or stop doing so.
pub fn set_topmost(win: WinId, on: bool) {
    with(&RAISED, |r| {
        if on {
            r.insert(win);
        } else {
            r.remove(&win);
        }
    });
    unsafe {
        let r = SetWindowPos(
            hwnd(win),
            Some(if on { HWND_TOPMOST } else { HWND_NOTOPMOST }),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        if std::env::var_os("RTWM_DEBUG").is_some() {
            crate::log!(
                "set_topmost({win:#x}, {on}) -> {r:?}, ex now {:#x}, foreground {:#x} ({})",
                styles(win).1,
                foreground(),
                class_name(foreground())
            );
        }
    }
}

pub fn focus_desktop() {
    let shell = unsafe { GetShellWindow() };
    if !shell.is_invalid() {
        focus(id(shell));
    }
}

pub fn close(win: WinId) {
    unsafe {
        let _ = PostMessageW(Some(hwnd(win)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// Split a command line into the program and the rest. The program may be
/// quoted if its path contains spaces.
pub fn split_command(command: &str) -> (String, String) {
    let c = command.trim();
    if let Some(rest) = c.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return (rest[..end].to_string(), rest[end + 1..].trim().to_string());
        }
    }
    match c.split_once(char::is_whitespace) {
        Some((file, args)) => (file.to_string(), args.trim().to_string()),
        None => (c.to_string(), String::new()),
    }
}

/// Start a program the way the Run dialog would (PATH and app aliases work).
pub fn launch(command: &str) {
    let (file, args) = split_command(command);
    if file.is_empty() {
        return;
    }
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let (wfile, wargs) = (wide(&file), wide(&args));
    unsafe {
        let result = ShellExecuteW(
            None,
            windows::core::w!("open"),
            PCWSTR(wfile.as_ptr()),
            PCWSTR(wargs.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        if result.0 as isize <= 32 {
            crate::log!("could not start '{command}' (code {})", result.0 as isize);
        }
    }
}

// ------------------------------------------------------------------ Sys impl

pub struct WinSys;

impl Sys for WinSys {
    fn now_ms(&self) -> u64 {
        now_ms()
    }
    fn info(&self, win: WinId) -> Option<WindowInfo> {
        info(win)
    }
    fn frame_rect(&self, win: WinId) -> Option<Rect> {
        frame_rect(win)
    }
    fn is_minimized(&self, win: WinId) -> bool {
        is_minimized(win)
    }
    fn is_maximized(&self, win: WinId) -> bool {
        is_maximized(win)
    }
    fn foreground(&self) -> WinId {
        foreground()
    }
    fn cursor_pos(&self) -> Option<(i32, i32)> {
        let mut p = windows::Win32::Foundation::POINT::default();
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p).ok()? };
        Some((p.x, p.y))
    }
    fn monitors(&self) -> Vec<MonitorInfo> {
        monitors()
    }
    fn top_level_windows(&self) -> Vec<WinId> {
        top_level_windows()
    }
    fn remember(&mut self, win: WinId) {
        remember(win)
    }
    fn set_rect(&mut self, win: WinId, rect: Rect) -> bool {
        set_frame_rect(win, rect)
    }
    fn cloak(&mut self, win: WinId, on: bool) {
        set_hidden(win, on)
    }
    fn reseat_hidden(&mut self) {
        repark_all()
    }
    fn focus(&mut self, win: WinId) {
        focus(win)
    }
    fn set_topmost(&mut self, win: WinId, on: bool) {
        set_topmost(win, on)
    }
    fn focus_desktop(&mut self) {
        focus_desktop()
    }
    fn close(&mut self, win: WinId) {
        close(win)
    }
    fn launch(&mut self, command: &str) {
        launch(command)
    }
    fn restore(&mut self, win: WinId) {
        restore(win)
    }
    fn set_square_corners(&mut self, win: WinId, on: bool) {
        set_square_corners(win, on)
    }
}

#[cfg(test)]
mod tests {
    use super::{gap, intersects, park_position, split_command};
    use crate::geometry::Rect;
    use crate::wm::MonitorInfo;

    fn mon(x: i32, y: i32, w: i32, h: i32, primary: bool) -> MonitorInfo {
        let rect = Rect::new(x, y, w, h);
        MonitorInfo {
            device: format!("M{x},{y}"),
            rect,
            work: rect,
            primary,
            dpi: 96,
        }
    }

    /// Park `wr` (a window on `mons[home]`) and check the spot is out of sight
    /// and clearly nearest to the home monitor.
    fn assert_parks_by_home(wr: Rect, mons: &[MonitorInfo], home: usize) {
        let (x, y) = park_position(wr, mons);
        let r = Rect::new(x, y, wr.w, wr.h);
        for m in mons {
            assert!(!intersects(r, m.rect), "{r:?} is visible on {:?}", m.rect);
        }
        let to_home = gap(r, mons[home].rect);
        for (i, m) in mons.iter().enumerate() {
            if i != home {
                assert!(
                    gap(r, m.rect) >= to_home + 100.0,
                    "{r:?} is too near {:?}",
                    m.rect
                );
            }
        }
    }

    #[test]
    fn single_monitor_parks_below_at_the_same_x() {
        let mons = [mon(0, 0, 1920, 1080, true)];
        assert_eq!(
            park_position(Rect::new(100, 50, 800, 600), &mons),
            (100, 1280)
        );
    }

    #[test]
    fn parking_stays_nearest_to_the_home_monitor_beside_a_portrait_one() {
        // A portrait monitor right of the main reaches below it, so a spot
        // under the main's right half is nearer to the portrait monitor.
        for top in [0, -240, -480] {
            let mons = [
                mon(0, 0, 2560, 1440, true),
                mon(2560, top, 1080, 1920, false),
            ];
            assert_parks_by_home(Rect::new(1, 1, 2558, 1438), &mons, 0); // full width
            assert_parks_by_home(Rect::new(1277, 1, 1282, 1438), &mons, 0); // right half
            assert_parks_by_home(Rect::new(1, 1, 1282, 1438), &mons, 0); // left half
            assert_parks_by_home(Rect::new(2561, top + 1, 1078, 1918), &mons, 1);
            assert_parks_by_home(Rect::new(2561, top + 961, 1078, 958), &mons, 1);
        }
    }

    #[test]
    fn parking_stays_nearest_to_a_smaller_monitor_left_of_the_main() {
        let mons = [
            mon(0, 0, 2560, 1440, true),
            mon(-1920, 0, 1920, 1080, false),
        ];
        assert_parks_by_home(Rect::new(-1919, 1, 1918, 1078), &mons, 1);
        assert_parks_by_home(Rect::new(-959, 1, 958, 1078), &mons, 1);
        assert_parks_by_home(Rect::new(1, 1, 2558, 1438), &mons, 0);
    }

    #[test]
    fn command_lines_split_into_program_and_arguments() {
        assert_eq!(
            split_command("wt.exe -w new"),
            ("wt.exe".into(), "-w new".into())
        );
        assert_eq!(
            split_command("  alacritty.exe  "),
            ("alacritty.exe".into(), String::new())
        );
        assert_eq!(
            split_command(r#""C:\Program Files\Term\term.exe" --flag "a b""#),
            (
                r"C:\Program Files\Term\term.exe".into(),
                r#"--flag "a b""#.into()
            )
        );
        assert_eq!(split_command(""), (String::new(), String::new()));
    }
}
