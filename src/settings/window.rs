//! The settings window: plain Win32 controls for the options in
//! `settings::Values`. It lives on the main thread, beside the bar, and is
//! fed by the main message loop (`is_dialog_message`). Save writes the
//! configuration file and asks for a reload; nothing is applied before that.

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateFontW, DeleteObject, HBRUSH, HFONT, HGDIOBJ};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetDlgItem, GetMessageW,
    GetWindow, GetWindowTextW, IsDialogMessageW, MessageBoxW, PostQuitMessage, RegisterClassW, SendMessageW, SetForegroundWindow, SetWindowPos,
    SetWindowTextW, ShowWindow, TranslateMessage, GW_CHILD, HMENU, MB_ICONWARNING, MB_OK, MSG, SWP_NOACTIVATE,
    SWP_NOZORDER, SW_SHOWNORMAL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_DESTROY,
    WM_DPICHANGED, WM_SETFONT, WNDCLASSW, WS_CAPTION, WS_CHILD, WS_EX_CLIENTEDGE,
    WS_EX_CONTROLPARENT, WS_EX_TOPMOST, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use super::{apply_to_toml, Values};
use crate::config::Config;
use crate::platform;
use crate::wm::Sys;

const CLASS: PCWSTR = w!("rtwm_settings");
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0);
/// Topmost, or a float raised above the tiles would cover it.
const EX_STYLE: WINDOW_EX_STYLE = WINDOW_EX_STYLE(WS_EX_TOPMOST.0 | WS_EX_CONTROLPARENT.0);
// Control styles and messages, as plain numbers.
const BS_DEFPUSHBUTTON: u32 = 0x1;
const BS_AUTOCHECKBOX: u32 = 0x3;
const ES_AUTOHSCROLL: u32 = 0x80;
const ES_NUMBER: u32 = 0x2000;
const BM_GETCHECK: u32 = 0xF0;
const BM_SETCHECK: u32 = 0xF1;
/// COLOR_BTNFACE + 1: the usual dialog background.
const DIALOG_BRUSH: isize = 16;
/// The ids Enter and Esc are turned into by `IsDialogMessageW`.
const ID_SAVE: i32 = 1;
const ID_CLOSE: i32 = 2;

// Layout at 100% scaling.
const WIDTH: i32 = 380;
const MARGIN: i32 = 14;
const ROW: i32 = 26;
const FIELD_W: i32 = 110;
const BUTTON_W: i32 = 84;

/// One line of the window.
#[derive(Clone, Copy)]
enum Row {
    Heading(&'static str),
    Check(i32, &'static str),
    /// A whole number.
    Int(i32, &'static str),
    /// A number that may have decimals.
    Number(i32, &'static str),
    Text(i32, &'static str),
}

// Control ids. Anything from 100 up is free; 1 and 2 are Save and Close.
const INNER_GAP: i32 = 100;
const OUTER_GAP: i32 = 101;
const SQUARE_CORNERS: i32 = 102;
const RESIZE_CLICK: i32 = 103;
const BAR_ENABLED: i32 = 110;
const BAR_SQUARE: i32 = 111;
const BAR_BOLD: i32 = 112;
const OCCUPIED_DOT: i32 = 113;
const BAR_HEIGHT: i32 = 114;
const BAR_FONT: i32 = 115;
const BAR_FONT_SIZE: i32 = 116;
const HL_ENABLED: i32 = 120;
const HL_SQUARE: i32 = 121;
const HL_WIDTH: i32 = 122;
const HL_GLOW: i32 = 123;
const USAGE_ENABLED: i32 = 130;
const SHOW_5H: i32 = 131;
const SHOW_7D: i32 = 132;
const SHOW_LABEL: i32 = 133;
const SHOW_PERCENT: i32 = 134;
const SHOW_GAUGE: i32 = 135;

const ROWS: &[Row] = &[
    Row::Heading("Windows"),
    Row::Check(SQUARE_CORNERS, "Square window corners"),
    Row::Check(RESIZE_CLICK, "Alt+Shift+click resizes the focused window"),
    Row::Int(INNER_GAP, "Gap between windows"),
    Row::Int(OUTER_GAP, "Gap at the screen edge"),
    Row::Heading("Bar"),
    Row::Check(BAR_ENABLED, "Show the bar"),
    Row::Check(BAR_SQUARE, "Square bar"),
    Row::Check(BAR_BOLD, "Bold text"),
    Row::Check(OCCUPIED_DOT, "Dots under occupied layers (off: coloured number)"),
    Row::Int(BAR_HEIGHT, "Height"),
    Row::Text(BAR_FONT, "Font"),
    Row::Number(BAR_FONT_SIZE, "Font size"),
    Row::Heading("Focus highlight"),
    Row::Check(HL_ENABLED, "Outline the focused window"),
    Row::Check(HL_SQUARE, "Square outline"),
    Row::Int(HL_WIDTH, "Line width"),
    Row::Int(HL_GLOW, "Glow"),
    Row::Heading("Claude usage meter"),
    Row::Check(USAGE_ENABLED, "Show Claude usage in the bar"),
    Row::Check(SHOW_5H, "5-hour figure"),
    Row::Check(SHOW_7D, "7-day figure"),
    Row::Check(SHOW_LABEL, "Name of each figure (5h, 7d)"),
    Row::Check(SHOW_PERCENT, "Percentage (25%)"),
    Row::Check(SHOW_GAUGE, "Level bar"),
];

struct State {
    hwnd: HWND,
    path: PathBuf,
    on_saved: fn(),
    font: HFONT,
    bold: HFONT,
    /// The window is all this process is for: closing it ends the process.
    standalone: bool,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn warn(owner: HWND, text: &str) {
    let text = wide(text);
    unsafe {
        MessageBoxW(
            Some(owner),
            PCWSTR(text.as_ptr()),
            w!("rtwm settings"),
            MB_OK | MB_ICONWARNING,
        );
    }
}

fn ui_font(dpi: u32, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -(12 * dpi as i32 / 96),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            Default::default(),
            Default::default(),
            Default::default(),
            Default::default(),
            0,
            w!("Segoe UI"),
        )
    }
}

fn delete_font(font: HFONT) {
    unsafe {
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
}

/// The window's outer size at a scale.
fn outer_size(dpi: u32) -> (i32, i32) {
    let px = |v: i32| v * dpi as i32 / 96;
    let mut r = RECT {
        left: 0,
        top: 0,
        right: px(WIDTH),
        bottom: px(client_height()),
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut r, STYLE, false, EX_STYLE, dpi);
    }
    (r.right - r.left, r.bottom - r.top)
}

/// Client height at 100% scaling.
fn client_height() -> i32 {
    MARGIN + ROWS.len() as i32 * ROW + MARGIN + ROW + MARGIN
}

fn item(hwnd: HWND, id: i32) -> Option<HWND> {
    unsafe { GetDlgItem(Some(hwnd), id).ok() }
}

fn checked(hwnd: HWND, id: i32) -> bool {
    item(hwnd, id).is_some_and(|c| unsafe { SendMessageW(c, BM_GETCHECK, None, None).0 == 1 })
}

fn text_of(hwnd: HWND, id: i32) -> String {
    let mut buf = [0u16; 128];
    let n = item(hwnd, id).map_or(0, |c| unsafe { GetWindowTextW(c, &mut buf) });
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
        .trim()
        .to_string()
}

fn label_of(id: i32) -> &'static str {
    ROWS.iter()
        .find_map(|r| match r {
            Row::Int(i, l) | Row::Number(i, l) | Row::Text(i, l) | Row::Check(i, l) if *i == id => {
                Some(*l)
            }
            _ => None,
        })
        .unwrap_or("")
}

/// What the controls say right now. The error names the field at fault.
fn read(hwnd: HWND) -> Result<Values, String> {
    let int = |id: i32| {
        text_of(hwnd, id)
            .parse::<i64>()
            .map_err(|_| format!("\"{}\" must be a whole number.", label_of(id)))
    };
    let size = text_of(hwnd, BAR_FONT_SIZE).replace(',', ".");
    Ok(Values {
        inner_gap: int(INNER_GAP)?,
        outer_gap: int(OUTER_GAP)?,
        square_corners: checked(hwnd, SQUARE_CORNERS),
        resize_click: checked(hwnd, RESIZE_CLICK),
        bar_enabled: checked(hwnd, BAR_ENABLED),
        bar_square: checked(hwnd, BAR_SQUARE),
        bar_bold: checked(hwnd, BAR_BOLD),
        occupied_dot: checked(hwnd, OCCUPIED_DOT),
        bar_height: int(BAR_HEIGHT)?,
        bar_font: text_of(hwnd, BAR_FONT),
        bar_font_size: size
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("\"{}\" must be a number.", label_of(BAR_FONT_SIZE)))?,
        highlight_enabled: checked(hwnd, HL_ENABLED),
        highlight_square: checked(hwnd, HL_SQUARE),
        highlight_width: int(HL_WIDTH)?,
        highlight_glow: int(HL_GLOW)?,
        usage_enabled: checked(hwnd, USAGE_ENABLED),
        show_5h: checked(hwnd, SHOW_5H),
        show_7d: checked(hwnd, SHOW_7D),
        show_label: checked(hwnd, SHOW_LABEL),
        show_percent: checked(hwnd, SHOW_PERCENT),
        show_gauge: checked(hwnd, SHOW_GAUGE),
    })
}

/// Put `v` into the controls.
fn fill(hwnd: HWND, v: &Values) {
    let check = |id: i32, on: bool| {
        if let Some(c) = item(hwnd, id) {
            unsafe {
                SendMessageW(c, BM_SETCHECK, Some(WPARAM(on as usize)), None);
            }
        }
    };
    let text = |id: i32, s: String| {
        if let Some(c) = item(hwnd, id) {
            let s = wide(&s);
            unsafe {
                let _ = SetWindowTextW(c, PCWSTR(s.as_ptr()));
            }
        }
    };
    check(SQUARE_CORNERS, v.square_corners);
    check(RESIZE_CLICK, v.resize_click);
    text(INNER_GAP, v.inner_gap.to_string());
    text(OUTER_GAP, v.outer_gap.to_string());
    check(BAR_ENABLED, v.bar_enabled);
    check(BAR_SQUARE, v.bar_square);
    check(BAR_BOLD, v.bar_bold);
    check(OCCUPIED_DOT, v.occupied_dot);
    text(BAR_HEIGHT, v.bar_height.to_string());
    text(BAR_FONT, v.bar_font.clone());
    text(BAR_FONT_SIZE, v.bar_font_size.to_string());
    check(HL_ENABLED, v.highlight_enabled);
    check(HL_SQUARE, v.highlight_square);
    text(HL_WIDTH, v.highlight_width.to_string());
    text(HL_GLOW, v.highlight_glow.to_string());
    check(USAGE_ENABLED, v.usage_enabled);
    check(SHOW_5H, v.show_5h);
    check(SHOW_7D, v.show_7d);
    check(SHOW_LABEL, v.show_label);
    check(SHOW_PERCENT, v.show_percent);
    check(SHOW_GAUGE, v.show_gauge);
}

/// Create the controls for the given scale. Tab order is creation order.
unsafe fn build(hwnd: HWND, dpi: u32, font: HFONT, bold: HFONT) {
    let Ok(hinst) = GetModuleHandleW(None) else {
        return;
    };
    let px = |v: i32| v * dpi as i32 / 96;
    let child = |class: PCWSTR,
                 text: &str,
                 style: u32,
                 ex: WINDOW_EX_STYLE,
                 id: i32,
                 (x, y, w, h): (i32, i32, i32, i32),
                 font: HFONT| {
        let text = wide(text);
        let made = CreateWindowExW(
            ex,
            class,
            PCWSTR(text.as_ptr()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
            px(x),
            px(y),
            px(w),
            px(h),
            Some(hwnd),
            // A child window's "menu" is its control id.
            Some(HMENU(id as isize as *mut c_void)),
            Some(hinst.into()),
            None,
        );
        if let Ok(c) = made {
            SendMessageW(c, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        }
    };
    let none = WINDOW_EX_STYLE(0);
    let tab = WS_TABSTOP.0;
    let inner = WIDTH - 2 * MARGIN;
    let mut y = MARGIN;
    for row in ROWS {
        match *row {
            Row::Heading(text) => {
                child(w!("STATIC"), text, 0, none, -1, (MARGIN, y + 6, inner, ROW - 8), bold)
            }
            Row::Check(id, text) => child(
                w!("BUTTON"),
                text,
                BS_AUTOCHECKBOX | tab,
                none,
                id,
                (MARGIN + 8, y, inner - 8, ROW - 4),
                font,
            ),
            Row::Int(id, text) | Row::Number(id, text) | Row::Text(id, text) => {
                let label_w = inner - 8 - FIELD_W - 8;
                child(w!("STATIC"), text, 0, none, -1, (MARGIN + 8, y + 3, label_w, ROW - 8), font);
                let digits = if matches!(row, Row::Int(..)) { ES_NUMBER } else { 0 };
                child(
                    w!("EDIT"),
                    "",
                    ES_AUTOHSCROLL | digits | tab,
                    WS_EX_CLIENTEDGE,
                    id,
                    (WIDTH - MARGIN - FIELD_W, y, FIELD_W, ROW - 4),
                    font,
                );
            }
        }
        y += ROW;
    }
    y += MARGIN;
    let close_x = WIDTH - MARGIN - BUTTON_W;
    let button = |text: &str, id: i32, style: u32, x: i32| {
        child(w!("BUTTON"), text, style | tab, none, id, (x, y, BUTTON_W, ROW), font)
    };
    button("Save", ID_SAVE, BS_DEFPUSHBUTTON, close_x - 8 - BUTTON_W);
    button("Close", ID_CLOSE, 0, close_x);
}

/// Write the controls' values into the configuration file and have rtwm
/// reload it. Anything wrong is shown and nothing is written.
fn save(hwnd: HWND) {
    let Some((path, on_saved)) =
        STATE.with(|s| s.borrow().as_ref().map(|s| (s.path.clone(), s.on_saved)))
    else {
        return;
    };
    let result = read(hwnd).and_then(|wanted| {
        // Read the file again: it may have been edited since the window opened.
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let new = apply_to_toml(&text, &wanted)?;
        if new != text {
            // Through a temporary file, so a failed write cannot leave half a
            // configuration behind.
            let tmp = path.with_extension("toml.tmp");
            std::fs::write(&tmp, &new)
                .and_then(|_| std::fs::rename(&tmp, &path))
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(())
    });
    match result {
        Ok(()) => on_saved(),
        Err(e) => warn(hwnd, &format!("Nothing was saved:\n\n{e}")),
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            match (wp.0 & 0xFFFF) as i32 {
                ID_SAVE => save(hwnd),
                ID_CLOSE => {
                    let _ = DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            // Moved to a monitor with another scale: resize for it and lay the
            // controls out again, keeping what they hold. Windows suggests
            // where to put the window; the size is worked out here.
            let dpi = (wp.0 & 0xFFFF) as u32;
            let values = read(hwnd).ok();
            while let Ok(c) = GetWindow(hwnd, GW_CHILD) {
                if DestroyWindow(c).is_err() {
                    break;
                }
            }
            let (font, bold) = (ui_font(dpi, 400), ui_font(dpi, 600));
            if let Some(r) = (lp.0 as *const RECT).as_ref() {
                let (w, h) = outer_size(dpi);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            build(hwnd, dpi, font, bold);
            let old = STATE.with(|s| {
                s.borrow_mut()
                    .as_mut()
                    .map(|s| (std::mem::replace(&mut s.font, font), std::mem::replace(&mut s.bold, bold)))
            });
            if let Some((f, b)) = old {
                delete_font(f);
                delete_font(b);
            }
            if let Some(v) = values {
                fill(hwnd, &v);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Some(s) = STATE.with(|s| s.borrow_mut().take()) {
                delete_font(s.font);
                delete_font(s.bold);
                if s.standalone {
                    PostQuitMessage(0);
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Open the settings window for the configuration at `path`, or bring it to
/// the front if it is open. `on_saved` runs after the file has been written.
/// Returns an error when the file cannot be shown as settings (it has a
/// mistake in it, say); the caller should offer the file itself instead.
pub fn open(path: &Path, on_saved: fn()) -> Result<(), String> {
    if let Some(hwnd) = STATE.with(|s| s.borrow().as_ref().map(|s| s.hwnd)) {
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        return Ok(());
    }
    let values = Values::from_config(&Config::load(path)?);
    unsafe {
        let hinst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: CLASS,
            hbrBackground: HBRUSH(DIALOG_BRUSH as *mut c_void),
            hIcon: crate::tray::icon(),
            ..Default::default()
        };
        RegisterClassW(&wc); // fails harmlessly if already registered
        let hwnd = CreateWindowExW(
            EX_STYLE,
            CLASS,
            w!("rtwm settings"),
            STYLE,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| format!("could not create the settings window: {e}"))?;

        // Centre it on the monitor the pointer is on, at that monitor's scale.
        let mons = platform::monitors();
        let at = platform::WinSys.cursor_pos();
        let mon = mons
            .iter()
            .find(|m| at.is_some_and(|(x, y)| m.rect.contains(x, y)))
            .or(mons.iter().find(|m| m.primary))
            .or(mons.first());
        let (work, dpi) = match mon {
            Some(m) => (m.work, m.dpi.max(96)),
            None => (crate::geometry::Rect::new(0, 0, 1280, 720), GetDpiForWindow(hwnd).max(96)),
        };
        let (w, h) = outer_size(dpi);
        let (x, y) = (work.x + (work.w - w) / 2, work.y + (work.h - h) / 2);

        let (font, bold) = (ui_font(dpi, 400), ui_font(dpi, 600));
        STATE.with(|s| {
            *s.borrow_mut() = Some(State {
                hwnd,
                path: path.to_path_buf(),
                on_saved,
                font,
                bold,
                standalone: false,
            })
        });
        // Placing it may cross to a monitor with another scale; the state is
        // in place by now, so the relayout that follows finds its fonts.
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        if GetWindow(hwnd, GW_CHILD).is_err() {
            build(hwnd, dpi, font, bold);
        }
        fill(hwnd, &values);
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(hwnd);
        if let Some(first) = item(hwnd, SQUARE_CORNERS) {
            let _ = SetFocus(Some(first));
        }
    }
    Ok(())
}

/// Show the settings window as a program of its own (`rtwm settings`) and
/// return when it is closed.
pub fn run_standalone(path: &Path, on_saved: fn()) -> Result<(), String> {
    open(path, on_saved)?;
    STATE.with(|s| {
        if let Some(s) = s.borrow_mut().as_mut() {
            s.standalone = true;
        }
    });
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if is_dialog_message(&msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

/// Let the settings window have a message first, for Tab, Enter and Esc.
/// True when it took the message.
pub fn is_dialog_message(msg: &MSG) -> bool {
    STATE
        .with(|s| s.borrow().as_ref().map(|s| s.hwnd))
        .is_some_and(|hwnd| unsafe { IsDialogMessageW(hwnd, msg).as_bool() })
}

/// Close the window if it is open.
pub fn close() {
    if let Some(hwnd) = STATE.with(|s| s.borrow().as_ref().map(|s| s.hwnd)) {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}
