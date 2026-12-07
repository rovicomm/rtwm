//! Notification-area icon with a small menu (reload, settings, edit config,
//! about, exit).

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, GetSystemMetrics, LoadIconW,
    LoadImageW, SetForegroundWindow, TrackPopupMenu, HICON, IDI_APPLICATION, IMAGE_ICON, LR_SHARED,
    MF_DISABLED, MF_POPUP, MF_SEPARATOR, MF_STRING, SM_CXSMICON, SM_CYSMICON, SW_SHOWNORMAL, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP,
};

/// Message the icon sends to the main window.
pub const WM_TRAY: u32 = WM_APP + 2;
const ICON_ID: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Reload,
    Retile,
    Settings,
    EditConfig,
    OpenLog,
    OpenRepository,
    Exit,
}

const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// rtwm's own icon (resource 1 in the exe, see build.rs) at the small-icon
/// size, or the stock application icon if it cannot be loaded.
pub fn icon() -> HICON {
    unsafe {
        let own = GetModuleHandleW(None).ok().and_then(|hinst| {
            LoadImageW(
                Some(hinst.into()),
                PCWSTR(std::ptr::without_provenance(1)),
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_SHARED,
            )
            .ok()
        });
        match own {
            Some(h) => HICON(h.0),
            None => LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
        }
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon(),
        ..Default::default()
    };
    for (i, c) in format!("rtwm {VERSION}").encode_utf16().enumerate() {
        nid.szTip[i] = c;
    }
    nid
}

/// Add the icon (also call again after Explorer restarts).
pub fn add(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &data(hwnd));
    }
}

pub fn remove(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
    }
}

/// Show the menu at the cursor and return what was picked.
pub fn menu(hwnd: HWND) -> Option<Choice> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("Reload configuration\talt+shift+r"));
        let _ = AppendMenuW(menu, MF_STRING, 2, w!("Retile all windows\talt+shift+t"));
        let _ = AppendMenuW(menu, MF_STRING, 7, w!("Settings..."));
        let _ = AppendMenuW(menu, MF_STRING, 3, w!("Edit configuration file"));
        let _ = AppendMenuW(menu, MF_STRING, 4, w!("Open log"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        // About: name and version to read, and the repository to open.
        // Destroying the menu below also destroys this submenu.
        if let Ok(about) = CreatePopupMenu() {
            let version = wide(&format!("rtwm {VERSION}"));
            let _ = AppendMenuW(about, MF_STRING | MF_DISABLED, 0, PCWSTR(version.as_ptr()));
            let _ = AppendMenuW(
                about,
                MF_STRING | MF_DISABLED,
                0,
                w!("Rovicomm Tiling Window Manager"),
            );
            let _ = AppendMenuW(about, MF_SEPARATOR, 0, PCWSTR::null());
            let link = wide(&format!(
                "Open {}",
                REPOSITORY.trim_start_matches("https://")
            ));
            let _ = AppendMenuW(about, MF_STRING, 6, PCWSTR(link.as_ptr()));
            let _ = AppendMenuW(menu, MF_POPUP, about.0 as usize, w!("About"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            5,
            w!("Exit and restore windows\talt+shift+e"),
        );
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Required so the menu closes when the user clicks elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        match picked.0 {
            1 => Some(Choice::Reload),
            2 => Some(Choice::Retile),
            3 => Some(Choice::EditConfig),
            4 => Some(Choice::OpenLog),
            5 => Some(Choice::Exit),
            6 => Some(Choice::OpenRepository),
            7 => Some(Choice::Settings),
            _ => None,
        }
    }
}

/// Open a file with its default program.
pub fn open_file(path: &std::path::Path) {
    shell_open(&path.to_string_lossy());
}

/// Open the project's repository page in the default browser.
pub fn open_repository() {
    shell_open(REPOSITORY);
}

fn shell_open(target: &str) {
    let wide = wide(target);
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}
