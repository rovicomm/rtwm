//! Decide what rtwm does with a top-level window: tile it, leave it floating,
//! or ignore it entirely. Pure logic over a plain `WindowInfo` so it is testable
//! without Win32.
//!
//! Policy: only real, resizable main windows are tiled. Dialogs, popups,
//! installers, splash screens and save/close prompts keep their own size and
//! position and stay on top. When in doubt, float.

use crate::geometry::Rect;

// Window style bits (subset of WS_* / WS_EX_*), duplicated here so this module
// stays free of the `windows` crate.
pub const WS_POPUP: u32 = 0x8000_0000;
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_CAPTION: u32 = 0x00C0_0000;
pub const WS_THICKFRAME: u32 = 0x0004_0000;
pub const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
pub const WS_EX_DLGMODALFRAME: u32 = 0x0000_0001;
pub const WS_EX_TOPMOST: u32 = 0x0000_0008;
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

/// Everything the classifier needs to know about a window.
#[derive(Debug, Clone, Default)]
pub struct WindowInfo {
    pub class: String,
    /// Full path of the owning process image, empty if it could not be read
    /// (for example an elevated process).
    pub exe: String,
    /// Taskbar app id (AppUserModelID) of the window, empty if it has none.
    pub app_id: String,
    pub title: String,
    pub style: u32,
    pub ex_style: u32,
    pub has_owner: bool,
    /// Handle of the owner window, 0 if none.
    pub owner: isize,
    pub visible: bool,
    /// Cloaked by the shell or another virtual desktop (not by rtwm).
    pub cloaked: bool,
    pub rect: Rect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Tile,
    Float(&'static str),
    Ignore(&'static str),
}

impl Verdict {
    pub fn is_tile(&self) -> bool {
        matches!(self, Verdict::Tile)
    }
    pub fn is_float(&self) -> bool {
        matches!(self, Verdict::Float(_))
    }
    pub fn is_ignore(&self) -> bool {
        matches!(self, Verdict::Ignore(_))
    }
    pub fn reason(&self) -> &'static str {
        match self {
            Verdict::Tile => "main window",
            Verdict::Float(r) | Verdict::Ignore(r) => r,
        }
    }
}

/// Tunables for the float heuristics.
#[derive(Debug, Clone)]
pub struct Policy {
    /// Windows initially smaller than this (width, height) float.
    pub min_tile_size: (i32, i32),
    pub extra_float_classes: Vec<String>,
    pub extra_float_exes: Vec<String>,
    pub extra_ignore_classes: Vec<String>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            min_tile_size: (500, 350),
            extra_float_classes: Vec::new(),
            extra_float_exes: Vec::new(),
            extra_ignore_classes: Vec::new(),
        }
    }
}

/// Shell and system surfaces that are never windows the user manages.
const IGNORE_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
    "XamlExplorerHostIslandWindow",
    "Xaml_WindowedPopupClass",
    "TopLevelWindowForOverflowXamlIsland",
    "TaskListThumbnailWnd",
    "MultitaskingViewFrame",
    "ForegroundStaging",
    "ApplicationManager_DesktopShellWindow",
    "Shell_InputSwitchTopLevelWindow",
    "IME",
    "MSCTFIME UI",
    "tooltips_class32",
    "NotifyIconOverflowWindow",
    "Windows.UI.Composition.DesktopWindowContentBridge",
    "EdgeUiInputTopWndClass",
    "LockScreenBackstopFrame",
    "rtwm_bar",
    "rtwm_highlight",
    "rtwm_msg",
    "rtwm_settings",
];

/// Dialog and installer window classes that always float.
const FLOAT_CLASSES: &[&str] = &[
    "#32770", // standard dialog: message boxes, file pickers, NSIS
    "MsiDialogCloseClass",
    "MsiDialogNoCloseClass",
    "TWizardForm", // Inno Setup
    "TSetupForm",
    "TSelectLanguageForm",
    "OperationStatusWindow", // Explorer copy/move progress
    "NativeHWNDHost",
    "Credential Dialog Xaml Host",
];

fn eq_ci(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// File name part of a path, lower-cased.
pub fn exe_name(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn is_installer_exe(exe: &str) -> bool {
    let name = exe_name(exe);
    if name.is_empty() {
        return false;
    }
    name == "msiexec.exe"
        || name.ends_with(".tmp") // Inno Setup unpacks itself to is-XXXXX.tmp
        || name.contains("setup")
        || name.contains("install")
        || name.contains("unins")
        || name.contains("updater")
}

/// Classify a window. Order matters: ignore checks first, then float
/// heuristics, and only what survives all of them is tiled.
pub fn classify(w: &WindowInfo, policy: &Policy) -> Verdict {
    // --- Ignore: not something rtwm tracks at all ---
    if !w.visible {
        return Verdict::Ignore("not visible");
    }
    if w.style & WS_CHILD != 0 {
        return Verdict::Ignore("child window");
    }
    if w.ex_style & WS_EX_TOOLWINDOW != 0 {
        return Verdict::Ignore("tool window");
    }
    if w.ex_style & WS_EX_NOACTIVATE != 0 {
        return Verdict::Ignore("no-activate window");
    }
    if w.cloaked {
        return Verdict::Ignore("cloaked by shell");
    }
    if IGNORE_CLASSES.iter().any(|c| eq_ci(c, &w.class))
        || policy
            .extra_ignore_classes
            .iter()
            .any(|c| eq_ci(c, &w.class))
    {
        return Verdict::Ignore("shell/system class");
    }
    if w.rect.is_empty() {
        return Verdict::Ignore("zero size");
    }
    if w.title.is_empty() && !w.has_owner {
        return Verdict::Ignore("untitled top-level window");
    }

    // --- Float: tracked for layer membership, never moved or resized ---
    if w.has_owner {
        return Verdict::Float("owned window (dialog/prompt)");
    }
    if FLOAT_CLASSES.iter().any(|c| eq_ci(c, &w.class))
        || policy
            .extra_float_classes
            .iter()
            .any(|c| eq_ci(c, &w.class))
    {
        return Verdict::Float("dialog/installer class");
    }
    if w.ex_style & WS_EX_DLGMODALFRAME != 0 {
        return Verdict::Float("modal dialog frame");
    }
    if w.ex_style & WS_EX_TOPMOST != 0 {
        return Verdict::Float("always-on-top window");
    }
    if w.style & WS_POPUP != 0 && w.style & WS_CAPTION != WS_CAPTION && w.style & WS_THICKFRAME == 0
    {
        return Verdict::Float("captionless popup");
    }
    if w.style & WS_THICKFRAME == 0 {
        return Verdict::Float("not resizable");
    }
    if w.style & WS_MAXIMIZEBOX == 0 {
        return Verdict::Float("no maximize box");
    }
    if is_installer_exe(&w.exe) {
        return Verdict::Float("installer process");
    }
    let name = exe_name(&w.exe);
    if !name.is_empty()
        && policy
            .extra_float_exes
            .iter()
            .any(|e| eq_ci(&exe_name(e), &name))
    {
        return Verdict::Float("configured float exe");
    }
    if w.rect.w < policy.min_tile_size.0 || w.rect.h < policy.min_tile_size.1 {
        return Verdict::Float("small window");
    }

    Verdict::Tile
}

#[cfg(test)]
mod tests {
    use super::*;

    const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000; // caption|sysmenu|thickframe|min|max

    fn main_window() -> WindowInfo {
        WindowInfo {
            class: "Notepad".into(),
            exe: r"C:\Windows\System32\notepad.exe".into(),
            app_id: String::new(),
            title: "Untitled - Notepad".into(),
            style: WS_OVERLAPPEDWINDOW,
            ex_style: 0,
            has_owner: false,
            owner: 0,
            visible: true,
            cloaked: false,
            rect: Rect::new(100, 100, 1200, 800),
        }
    }

    fn c(w: &WindowInfo) -> Verdict {
        classify(w, &Policy::default())
    }

    #[test]
    fn plain_resizable_main_window_tiles() {
        assert_eq!(c(&main_window()), Verdict::Tile);
    }

    #[test]
    fn save_changes_prompt_floats() {
        // "Do you want to save changes?" is an owned #32770 dialog.
        let mut w = main_window();
        w.class = "#32770".into();
        w.title = "Notepad".into();
        w.has_owner = true;
        w.style = WS_POPUP | WS_CAPTION;
        w.rect = Rect::new(500, 400, 420, 180);
        assert!(c(&w).is_float());
    }

    #[test]
    fn owned_window_floats_even_if_large_and_resizable() {
        // File picker: owned, resizable, big.
        let mut w = main_window();
        w.has_owner = true;
        assert_eq!(c(&w), Verdict::Float("owned window (dialog/prompt)"));
    }

    #[test]
    fn unowned_dialog_class_floats() {
        let mut w = main_window();
        w.class = "#32770".into();
        assert!(c(&w).is_float());
    }

    #[test]
    fn non_resizable_window_floats() {
        let mut w = main_window();
        w.style &= !WS_THICKFRAME;
        assert_eq!(c(&w), Verdict::Float("not resizable"));
    }

    #[test]
    fn no_maximize_box_floats() {
        let mut w = main_window();
        w.style &= !WS_MAXIMIZEBOX;
        assert_eq!(c(&w), Verdict::Float("no maximize box"));
    }

    #[test]
    fn small_window_floats() {
        let mut w = main_window();
        w.rect = Rect::new(0, 0, 400, 300);
        assert_eq!(c(&w), Verdict::Float("small window"));
    }

    #[test]
    fn installers_float() {
        for exe in [
            r"C:\Windows\System32\msiexec.exe",
            r"C:\Users\x\Downloads\VSCodeSetup-x64.exe",
            r"C:\Users\x\AppData\Local\Temp\is-ABC12.tmp\is-DEF34.tmp",
            r"C:\Temp\rustup-init-installer.exe",
            r"C:\Program Files\App\unins000.exe",
        ] {
            let mut w = main_window();
            w.exe = exe.into();
            assert!(c(&w).is_float(), "{exe} should float");
        }
        let mut w = main_window();
        w.class = "TWizardForm".into();
        assert!(c(&w).is_float());
    }

    #[test]
    fn topmost_and_modal_frame_float() {
        let mut w = main_window();
        w.ex_style = WS_EX_TOPMOST;
        assert!(c(&w).is_float());
        let mut w = main_window();
        w.ex_style = WS_EX_DLGMODALFRAME;
        assert!(c(&w).is_float());
    }

    #[test]
    fn captionless_popup_floats() {
        let mut w = main_window();
        w.style = WS_POPUP;
        assert!(c(&w).is_float());
    }

    #[test]
    fn shell_and_invisible_windows_ignored() {
        let mut w = main_window();
        w.class = "Shell_TrayWnd".into();
        assert!(c(&w).is_ignore());

        let mut w = main_window();
        w.visible = false;
        assert!(c(&w).is_ignore());

        let mut w = main_window();
        w.ex_style = WS_EX_TOOLWINDOW;
        assert!(c(&w).is_ignore());

        let mut w = main_window();
        w.cloaked = true;
        assert!(c(&w).is_ignore());

        let mut w = main_window();
        w.title.clear();
        assert!(c(&w).is_ignore());

        let mut w = main_window();
        w.style |= WS_CHILD;
        assert!(c(&w).is_ignore());
    }

    #[test]
    fn unknown_exe_still_tiles() {
        // Elevated processes hide their image path; a normal main window still tiles.
        let mut w = main_window();
        w.exe.clear();
        assert_eq!(c(&w), Verdict::Tile);
    }

    #[test]
    fn policy_extras_apply() {
        let policy = Policy {
            extra_float_classes: vec!["MyFloatClass".into()],
            extra_float_exes: vec!["calc.exe".into()],
            extra_ignore_classes: vec!["NoiseClass".into()],
            ..Policy::default()
        };
        let mut w = main_window();
        w.class = "myfloatclass".into();
        assert!(classify(&w, &policy).is_float());
        let mut w = main_window();
        w.exe = r"C:\Windows\Calc.EXE".into();
        assert!(classify(&w, &policy).is_float());
        let mut w = main_window();
        w.class = "NoiseClass".into();
        assert!(classify(&w, &policy).is_ignore());
    }

    #[test]
    fn exe_name_extraction() {
        assert_eq!(exe_name(r"C:\A\B\MsEdge.exe"), "msedge.exe");
        assert_eq!(exe_name("notepad.exe"), "notepad.exe");
        assert_eq!(exe_name(""), "");
    }
}
