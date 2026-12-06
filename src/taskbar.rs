//! Reads the Windows taskbar: which app sits at which position, and which exe
//! each pinned shortcut starts. Used to route pinned apps to their layer.
//!
//! Everything here is read-only and best effort. If the taskbar cannot be
//! read, pinned routing still works through the Win+N launch hint.

use std::path::PathBuf;

use windows::core::BOOL;
use windows::core::{Interface, BSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_ClassNamePropertyId,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, FindWindowW};

use crate::pinned::{button_is_pinned, exe_from_app_id, match_button_to_shortcut, Pin};

/// One app button on the taskbar, left to right.
#[derive(Debug, Clone)]
pub struct TaskbarButton {
    pub name: String,
    pub automation_id: String,
}

/// A pinned shortcut: display name and the exe it launches.
#[derive(Debug, Clone)]
pub struct PinnedShortcut {
    pub name: String,
    pub target: String,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// App buttons on the primary taskbar in visual order.
///
/// The Windows 11 taskbar is a XAML island hosted in a child window of
/// `Shell_TrayWnd`, so each child window is searched until one has buttons.
pub fn buttons() -> Result<Vec<TaskbarButton>, String> {
    unsafe {
        let windows = taskbar_windows();
        if windows.is_empty() {
            return Err("taskbar window not found".into());
        }
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("UI Automation unavailable: {e}"))?;
        let class = VARIANT::from(BSTR::from("Taskbar.TaskListButtonAutomationPeer"));
        let cond = uia
            .CreatePropertyCondition(UIA_ClassNamePropertyId, &class)
            .map_err(|e| format!("condition: {e}"))?;
        for h in windows {
            let Ok(root) = uia.ElementFromHandle(h) else {
                continue;
            };
            let Ok(found) = root.FindAll(TreeScope_Descendants, &cond) else {
                continue;
            };
            let n = found.Length().unwrap_or(0);
            if n == 0 {
                continue;
            }
            let mut out = Vec::with_capacity(n as usize);
            for i in 0..n {
                let Ok(el) = found.GetElement(i) else {
                    continue;
                };
                let name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                let automation_id = el
                    .CurrentAutomationId()
                    .map(|b| b.to_string())
                    .unwrap_or_default();
                out.push(TaskbarButton {
                    name,
                    automation_id,
                });
            }
            return Ok(out);
        }
        Ok(Vec::new())
    }
}

/// Child windows of the taskbar, the taskbar itself first.
fn taskbar_windows() -> Vec<HWND> {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        let out = &mut *(lp.0 as *mut Vec<HWND>);
        out.push(h);
        BOOL(1)
    }
    let mut out = Vec::new();
    unsafe {
        if let Ok(tray) = FindWindowW(PCWSTR(wide("Shell_TrayWnd").as_ptr()), PCWSTR::null()) {
            out.push(tray);
            let _ = EnumChildWindows(Some(tray), Some(cb), LPARAM(&mut out as *mut _ as isize));
        }
    }
    out
}

/// Debug aid: every element under the taskbar window and its child windows.
pub fn dump_tree() -> Result<Vec<String>, String> {
    unsafe {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("UI Automation unavailable: {e}"))?;
        let cond = uia
            .CreateTrueCondition()
            .map_err(|e| format!("condition: {e}"))?;
        let mut out = Vec::new();
        for h in taskbar_windows() {
            out.push(format!(
                "WINDOW {:#x} class={:?}",
                h.0 as isize,
                crate::platform::class_name(h.0 as isize)
            ));
            let Ok(root) = uia.ElementFromHandle(h) else {
                continue;
            };
            let Ok(found) = root.FindAll(TreeScope_Descendants, &cond) else {
                continue;
            };
            let n = found.Length().unwrap_or(0);
            for i in 0..n {
                let Ok(el) = found.GetElement(i) else {
                    continue;
                };
                out.push(format!(
                    "    class={:?} type={} id={:?} name={:?}",
                    el.CurrentClassName()
                        .map(|b| b.to_string())
                        .unwrap_or_default(),
                    el.CurrentControlType().map(|t| t.0).unwrap_or(0),
                    el.CurrentAutomationId()
                        .map(|b| b.to_string())
                        .unwrap_or_default(),
                    el.CurrentName().map(|b| b.to_string()).unwrap_or_default(),
                ));
            }
        }
        Ok(out)
    }
}

fn pinned_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(appdata)
            .join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"),
    )
}

/// Resolve a .lnk file to the path it launches.
fn resolve_shortcut(path: &std::path::Path) -> Option<String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        let wpath = wide(&path.to_string_lossy());
        file.Load(PCWSTR(wpath.as_ptr()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let len = buf.iter().position(|c| *c == 0).unwrap_or(0);
        if len == 0 {
            None
        } else {
            Some(String::from_utf16_lossy(&buf[..len]))
        }
    }
}

/// The shortcuts in the user's pinned-taskbar folder.
pub fn pinned_shortcuts() -> Vec<PinnedShortcut> {
    let Some(dir) = pinned_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let path = e.path();
        if !path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("lnk"))
        {
            continue;
        }
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(target) = resolve_shortcut(&path) {
            out.push(PinnedShortcut { name, target });
        }
    }
    out
}

impl TaskbarButton {
    /// The taskbar app id carried in the automation id (`Appid: <id>`).
    pub fn app_id(&self) -> &str {
        self.automation_id
            .strip_prefix("Appid: ")
            .unwrap_or(&self.automation_id)
            .trim()
    }
}

/// Every taskbar button in position order, with what it launches where that
/// could be worked out.
pub fn pins() -> Result<Vec<(TaskbarButton, Pin)>, String> {
    let buttons = buttons()?;
    let shortcuts: Vec<(String, String)> = pinned_shortcuts()
        .into_iter()
        .map(|s| (s.name, s.target))
        .collect();
    // The " pinned" suffix is English; if no button has it, treat all as pinned.
    let any_marked = buttons.iter().any(|b| button_is_pinned(&b.name));
    Ok(buttons
        .into_iter()
        .map(|b| {
            let app_id = b.app_id().to_string();
            let exe = match_button_to_shortcut(&b.name, &shortcuts)
                .map(str::to_string)
                .or_else(|| exe_from_app_id(&app_id));
            let pinned = !any_marked || button_is_pinned(&b.name);
            let pin = Pin {
                app_id,
                exe,
                pinned,
            };
            (b, pin)
        })
        .collect())
}
