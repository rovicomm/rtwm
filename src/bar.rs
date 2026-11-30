//! The top bar: a small pill at the top centre of the primary monitor showing
//! the ten layers (active / occupied / empty) and the date and time.
//!
//! It is a layered, click-through-to-nothing, never-activating popup drawn
//! with GDI into a 32-bit bitmap and pushed with `UpdateLayeredWindow`.

use std::cell::RefCell;
use std::ffi::c_void;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW,
    FillRect, GdiFlush, GetStockObject, GetTextExtentPoint32W, RoundRect, SelectObject, SetBkMode, SetTextColor,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, DT_CENTER,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HFONT, HGDIOBJ, NULL_PEN, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, KillTimer, LoadCursorW, RegisterClassW, SetTimer,
    SetWindowPos, ShowWindow, UpdateLayeredWindow, HWND_TOPMOST, IDC_ARROW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_TIMER, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::config;
use crate::geometry::Rect;
use crate::keys::{layer_label, LAYERS};
use crate::wm::{LayerState, MonitorInfo};

const CLASS: PCWSTR = w!("winmgr_bar");
const CLOCK_TIMER: usize = 10;
const MA_NOACTIVATE: isize = 3;

thread_local! {
    /// Horizontal extent of each layer chip in client pixels, for clicks.
    static CHIPS: RefCell<Vec<(i32, i32)>> = const { RefCell::new(Vec::new()) };
    /// Called with the layer index when a chip is clicked.
    static ON_CLICK: RefCell<Option<fn(usize)>> = const { RefCell::new(None) };
    /// Called once a second so the clock can be refreshed.
    static ON_TICK: RefCell<Option<fn()>> = const { RefCell::new(None) };
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE),
        WM_LBUTTONDOWN => {
            let x = (lp.0 & 0xFFFF) as i16 as i32;
            let hit = CHIPS.with(|c| c.borrow().iter().position(|(l, r)| x >= *l && x < *r));
            if let Some(i) = hit {
                if let Some(f) = ON_CLICK.with(|f| *f.borrow()) {
                    f(i);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if let Some(f) = ON_TICK.with(|f| *f.borrow()) {
                f();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[derive(Clone, Copy)]
struct Rgb(u8, u8, u8);

impl Rgb {
    fn from(c: [f32; 4]) -> Self {
        Rgb((c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8)
    }
    fn colorref(self) -> COLORREF {
        COLORREF(self.0 as u32 | (self.1 as u32) << 8 | (self.2 as u32) << 16)
    }
}

pub struct Bar {
    hwnd: HWND,
    font: HFONT,
    scale: f32,
    height: i32,
    y_offset: i32,
    time_format: String,
    bg: Rgb,
    bg_alpha: f32,
    fg: Rgb,
    active: Rgb,
    occupied: Rgb,
    empty: Rgb,
    work: Rect,
    last: Option<(String, [LayerState; LAYERS])>,
    visible: bool,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

impl Bar {
    /// Create the bar on the given (primary) monitor.
    pub fn create(cfg: &config::Bar, primary: &MonitorInfo, on_click: fn(usize), on_tick: fn()) -> Option<Bar> {
        let scale = primary.dpi.max(96) as f32 / 96.0;
        let color = |s: &str| config::parse_color(s).unwrap_or([1.0, 1.0, 1.0, 1.0]);
        let bg = color(&cfg.background);
        unsafe {
            let hinst = GetModuleHandleW(None).ok()?;
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                lpszClassName: CLASS,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                ..Default::default()
            };
            RegisterClassW(&wc); // fails harmlessly if already registered
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                CLASS,
                w!("winmgr bar"),
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .ok()?;
            let face: Vec<u16> = cfg.font.encode_utf16().chain(std::iter::once(0)).collect();
            let font = CreateFontW(
                -((cfg.font_size * scale).round() as i32),
                0,
                0,
                0,
                600, // semi-bold
                0,
                0,
                0,
                Default::default(), // DEFAULT_CHARSET
                Default::default(),
                Default::default(),
                windows::Win32::Graphics::Gdi::ANTIALIASED_QUALITY,
                0,
                PCWSTR(face.as_ptr()),
            );
            ON_CLICK.with(|f| *f.borrow_mut() = Some(on_click));
            ON_TICK.with(|f| *f.borrow_mut() = Some(on_tick));
            SetTimer(Some(hwnd), CLOCK_TIMER, 1000, None);
            Some(Bar {
                hwnd,
                font,
                scale,
                height: ((cfg.height as f32) * scale).round() as i32,
                y_offset: ((cfg.y_offset as f32) * scale).round() as i32,
                time_format: cfg.time_format.clone(),
                bg: Rgb::from(bg),
                bg_alpha: bg[3],
                fg: Rgb::from(color(&cfg.foreground)),
                active: Rgb::from(color(&cfg.active)),
                occupied: Rgb::from(color(&cfg.occupied)),
                empty: Rgb::from(color(&cfg.empty)),
                work: primary.work,
                last: None,
                visible: false,
            })
        }
    }

    /// Follow the primary monitor after a display change.
    pub fn set_monitor(&mut self, primary: &MonitorInfo) {
        if self.work != primary.work {
            self.work = primary.work;
            self.last = None;
        }
    }

    fn clock_text(&self) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        // A bad format string must not take the bar down.
        if write!(out, "{}", chrono::Local::now().format(&self.time_format)).is_err() {
            out = chrono::Local::now().format("%H:%M").to_string();
        }
        out
    }

    /// Redraw if the layers or the clock text changed.
    pub fn update(&mut self, states: [LayerState; LAYERS]) {
        let text = self.clock_text();
        if self.last.as_ref().is_some_and(|(t, s)| *t == text && *s == states) && self.visible {
            return;
        }
        self.paint(&text, &states);
        self.last = Some((text, states));
        if !self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            self.visible = true;
        }
    }

    /// Hide the bar (for example while a fullscreen window is in front).
    pub fn hide(&mut self) {
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }

    /// Keep the bar above other topmost windows.
    pub fn raise(&self) {
        if self.visible {
            unsafe {
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    fn paint(&self, text: &str, states: &[LayerState; LAYERS]) {
        let h = self.height.max(8);
        let pad = (h as f32 * 0.42).round() as i32; // side padding inside the pill
        let chip = h - (4.0 * self.scale).round() as i32; // chip is a circle this wide
        let chip_gap = (2.0 * self.scale).round() as i32;
        let sep = (h as f32 * 0.55).round() as i32; // space between chips and clock
        let text_w16 = wide(text);
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return;
            }
            let old_font = SelectObject(dc, HGDIOBJ(self.font.0));
            let mut size = SIZE::default();
            let _ = GetTextExtentPoint32W(dc, &text_w16, &mut size);
            let chips_w = LAYERS as i32 * chip + (LAYERS as i32 - 1) * chip_gap;
            let w = pad + chips_w + sep + size.cx + pad;

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                SelectObject(dc, old_font);
                let _ = DeleteDC(dc);
                return;
            };
            let old_bitmap = SelectObject(dc, HGDIOBJ(bitmap.0));

            // Background.
            let bg_brush = CreateSolidBrush(self.bg.colorref());
            FillRect(dc, &RECT { left: 0, top: 0, right: w, bottom: h }, bg_brush);
            let _ = DeleteObject(HGDIOBJ(bg_brush.0));

            SetBkMode(dc, TRANSPARENT);
            let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
            let mut chip_spans = Vec::with_capacity(LAYERS);
            let top = (h - chip) / 2;
            for (i, state) in states.iter().enumerate() {
                let x = pad + i as i32 * (chip + chip_gap);
                chip_spans.push((x - chip_gap / 2, x + chip + chip_gap / 2 + 1));
                let color = match state {
                    LayerState::Active => {
                        let brush = CreateSolidBrush(self.active.colorref());
                        let old_brush = SelectObject(dc, HGDIOBJ(brush.0));
                        let _ = RoundRect(dc, x, top, x + chip + 1, top + chip + 1, chip, chip);
                        SelectObject(dc, old_brush);
                        let _ = DeleteObject(HGDIOBJ(brush.0));
                        self.bg // dark digit on the accent chip
                    }
                    LayerState::Occupied => self.fg,
                    LayerState::Empty => self.empty,
                };
                if *state == LayerState::Occupied {
                    // A small dot under the digit marks layers that hold windows.
                    let dot = (3.0 * self.scale).round() as i32;
                    let brush = CreateSolidBrush(self.occupied.colorref());
                    let old_brush = SelectObject(dc, HGDIOBJ(brush.0));
                    let cx = x + chip / 2;
                    let _ = RoundRect(dc, cx - dot / 2, h - dot - 1, cx - dot / 2 + dot + 1, h, dot, dot);
                    SelectObject(dc, old_brush);
                    let _ = DeleteObject(HGDIOBJ(brush.0));
                }
                SetTextColor(dc, color.colorref());
                let mut label = [layer_label(i) as u16];
                let mut r = RECT { left: x, top, right: x + chip, bottom: top + chip };
                DrawTextW(dc, &mut label, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            }
            SelectObject(dc, old_pen);

            // Clock.
            SetTextColor(dc, self.fg.colorref());
            let mut text_buf = text_w16.clone();
            let mut r = RECT { left: pad + chips_w + sep, top: 0, right: w - pad + 2, bottom: h };
            DrawTextW(dc, &mut text_buf, &mut r, DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            let _ = GdiFlush();

            // GDI leaves the alpha channel at zero. Give every pixel the pill
            // shape's coverage times the background opacity, premultiplied.
            let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
            let radius = h as f32 / 2.0;
            for y in 0..h {
                for x in 0..w {
                    let fx = x as f32 + 0.5;
                    let fy = y as f32 + 0.5;
                    let dx = (radius - fx).max(fx - (w as f32 - radius)).max(0.0);
                    let dy = (radius - fy).max(fy - (h as f32 - radius)).max(0.0);
                    let cover = (radius + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
                    let a = cover * self.bg_alpha;
                    let p = &mut pixels[(y * w + x) as usize];
                    let (b, g, r) = ((*p & 0xFF) as f32, ((*p >> 8) & 0xFF) as f32, ((*p >> 16) & 0xFF) as f32);
                    *p = ((a * 255.0) as u32) << 24
                        | ((r * a) as u32) << 16
                        | ((g * a) as u32) << 8
                        | (b * a) as u32;
                }
            }

            let pos = POINT { x: self.work.x + (self.work.w - w) / 2, y: self.work.y + self.y_offset };
            let size = SIZE { cx: w, cy: h };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&pos),
                Some(&size),
                Some(dc),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            CHIPS.with(|c| *c.borrow_mut() = chip_spans);

            SelectObject(dc, old_bitmap);
            SelectObject(dc, old_font);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(dc);
        }
    }
}

impl Drop for Bar {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), CLOCK_TIMER);
            let _ = DestroyWindow(self.hwnd);
            let _ = DeleteObject(HGDIOBJ(self.font.0));
        }
    }
}
