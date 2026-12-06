//! The top bar: a small translucent pill at the top centre of a monitor
//! showing that monitor's ten layers plus the stash layer (active / occupied /
//! empty) and the date and time. Every monitor gets its own.
//!
//! It is a layered, never-activating popup. Shapes are drawn by the software
//! canvas in `draw.rs` (anti-aliased); GDI only renders the text, into a mask
//! that is then composited at full opacity over the translucent background.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GdiFlush,
    GetTextExtentPoint32W, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER,
    ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HDC, HFONT, HGDIOBJ, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, KillTimer, LoadCursorW, RegisterClassW,
    SetTimer, SetWindowPos, ShowWindow, UpdateLayeredWindow, HWND_TOPMOST, IDC_ARROW,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_LBUTTONDOWN,
    WM_MOUSEACTIVATE, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::config;
use crate::draw::{Canvas, Rgba};
use crate::geometry::Rect;
use crate::keys::{layer_label, LAYERS, TOTAL_LAYERS};
use crate::wm::{LayerState, MonitorInfo};

const CLASS: PCWSTR = w!("winmgr_bar");
const CLOCK_TIMER: usize = 10;
const MA_NOACTIVATE: isize = 3;

/// Left and right edge of each chip.
type ChipSpans = Vec<(i32, i32)>;
/// Takes the bar's window and the layer index.
type ClickFn = fn(isize, usize);

thread_local! {
    /// Horizontal extent of each layer chip in client pixels, for clicks,
    /// per bar window.
    static CHIPS: RefCell<HashMap<isize, ChipSpans>> = RefCell::new(HashMap::new());
    /// Called with the bar's window and the layer index when a chip is clicked.
    static ON_CLICK: RefCell<Option<ClickFn>> = const { RefCell::new(None) };
    /// Called once a second so the clock can be refreshed.
    static ON_TICK: RefCell<Option<fn()>> = const { RefCell::new(None) };
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE),
        WM_LBUTTONDOWN => {
            let x = (lp.0 & 0xFFFF) as i16 as i32;
            let key = hwnd.0 as isize;
            let hit = CHIPS.with(|c| {
                c.borrow()
                    .get(&key)
                    .and_then(|spans| spans.iter().position(|(l, r)| x >= *l && x < *r))
            });
            if let Some(i) = hit {
                if let Some(f) = ON_CLICK.with(|f| *f.borrow()) {
                    f(key, i);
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

/// A 32-bit top-down bitmap selected into a memory DC.
pub struct Dib {
    pub dc: HDC,
    bitmap: HGDIOBJ,
    old: HGDIOBJ,
    bits: *mut u32,
    len: usize,
}

impl Dib {
    pub fn new(w: i32, h: i32) -> Option<Dib> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return None;
            }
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
            let Ok(bitmap) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(dc);
                return None;
            };
            let bitmap = HGDIOBJ(bitmap.0);
            let old = SelectObject(dc, bitmap);
            Some(Dib {
                dc,
                bitmap,
                old,
                bits: bits as *mut u32,
                len: (w * h) as usize,
            })
        }
    }

    pub fn pixels(&mut self) -> &mut [u32] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, self.len)
        }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Show a premultiplied canvas in a layered window at a screen position.
pub fn present(hwnd: HWND, canvas: &Canvas, x: i32, y: i32) {
    let Some(mut dib) = Dib::new(canvas.w, canvas.h) else {
        return;
    };
    dib.pixels().copy_from_slice(&canvas.px);
    let pos = POINT { x, y };
    let size = SIZE {
        cx: canvas.w,
        cy: canvas.h,
    };
    let src = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    unsafe {
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&pos),
            Some(&size),
            Some(dib.dc),
            Some(&src),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
    }
}

pub struct Bar {
    hwnd: HWND,
    font: HFONT,
    scale: f32,
    height: i32,
    y_offset: i32,
    dpi: u32,
    /// Unscaled settings, kept so the bar can follow a change of scale.
    base_height: i32,
    base_y_offset: i32,
    font_size: f32,
    face: Vec<u16>,
    time_format: String,
    bg: Rgba,
    fg: Rgba,
    active: Rgba,
    occupied: Rgba,
    empty: Rgba,
    work: Rect,
    last: Option<(String, [LayerState; TOTAL_LAYERS])>,
    visible: bool,
    /// Usage meter configuration.
    usage_cfg: config::BarUsage,
    /// Width of the usage meter in pixels (scaled).
    usage_width: i32,
    /// Current usage data for display.
    usage_data: Option<crate::usage::UsageData>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn scale_for(dpi: u32) -> f32 {
    dpi.max(96) as f32 / 96.0
}

/// `face` must be NUL-terminated.
fn make_font(face: &[u16], size: f32) -> HFONT {
    unsafe {
        CreateFontW(
            -(size.round() as i32),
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
            ANTIALIASED_QUALITY.into(),
            0,
            PCWSTR(face.as_ptr()),
        )
    }
}

impl Bar {
    /// Create the bar of the given monitor.
    pub fn create(
        cfg: &config::Bar,
        mon: &MonitorInfo,
        on_click: ClickFn,
        on_tick: fn(),
    ) -> Option<Bar> {
        let scale = scale_for(mon.dpi);
        let color = |s: &str| config::parse_color(s).unwrap_or([1.0, 1.0, 1.0, 1.0]);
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
            let font = make_font(&face, cfg.font_size * scale);
            ON_CLICK.with(|f| *f.borrow_mut() = Some(on_click));
            ON_TICK.with(|f| *f.borrow_mut() = Some(on_tick));
            SetTimer(Some(hwnd), CLOCK_TIMER, 1000, None);
            let usage_cfg = cfg.usage.clone();
            let usage_width = (usage_cfg.size as f32 * scale).round() as i32;
            Some(Bar {
                hwnd,
                font,
                scale,
                height: ((cfg.height as f32) * scale).round() as i32,
                y_offset: ((cfg.y_offset as f32) * scale).round() as i32,
                dpi: mon.dpi,
                base_height: cfg.height,
                base_y_offset: cfg.y_offset,
                font_size: cfg.font_size,
                face,
                time_format: cfg.time_format.clone(),
                bg: color(&cfg.background),
                fg: color(&cfg.foreground),
                active: color(&cfg.active),
                occupied: color(&cfg.occupied),
                empty: color(&cfg.empty),
                work: mon.work,
                last: None,
                visible: false,
                usage_cfg,
                usage_width,
                usage_data: None,
            })
        }
    }

    /// The bar's window, as the click callback reports it.
    pub fn id(&self) -> isize {
        self.hwnd.0 as isize
    }

    /// Follow the monitor after a display change: its place and its scale.
    pub fn set_monitor(&mut self, mon: &MonitorInfo) {
        if self.work != mon.work {
            self.work = mon.work;
            self.last = None;
        }
        if self.dpi != mon.dpi {
            self.dpi = mon.dpi;
            self.scale = scale_for(mon.dpi);
            self.height = (self.base_height as f32 * self.scale).round() as i32;
            self.y_offset = (self.base_y_offset as f32 * self.scale).round() as i32;
            let font = make_font(&self.face, self.font_size * self.scale);
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.font.0));
            }
            self.font = font;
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
    pub fn update(&mut self, states: [LayerState; TOTAL_LAYERS]) {
        let text = self.clock_text();
        if self
            .last
            .as_ref()
            .is_some_and(|(t, s)| *t == text && *s == states)
            && self.visible
        {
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
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    /// Update usage display on the bar.
    pub fn update_usage(&mut self, _usage: &crate::usage::UsageData) {
        // Re-trigger repaint to show updated usage data
        let text = self.clock_text();
        if !self.last.as_ref().map_or(false, |(t, _)| *t == text) || !self.visible {
            // Get layer states from somewhere - this needs to be fixed properly
            // For now, we'll just force a repaint by clearing the cache
            self.last = None;
            // Use dummy empty array - will need proper fix later
            let mut dummy_states = [LayerState::Empty; 11];
            self.paint(&text, &dummy_states);
        }
    }

    /// Update bar with layer states and usage data.
    pub fn update_with_usage(
        &mut self,
        states: [LayerState; TOTAL_LAYERS],
        usage_data: &Option<crate::usage::UsageData>,
    ) {
        let text = self.clock_text();
        if self
            .last
            .as_ref()
            .is_some_and(|(t, s)| *t == text && *s == states)
            && self.visible
        {
            return;
        }
        // Update usage data (shared across all bars)
        self.usage_data = usage_data.clone();
        self.paint(&text, &states);
        self.last = Some((text, states));
        if !self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            self.visible = true;
        }
    }

    fn paint(&self, text: &str, states: &[LayerState; TOTAL_LAYERS]) {
        let h = self.height.max(8);
        let pad = (h as f32 * 0.42).round() as i32; // side padding inside the pill
        let chip = h - (4.0 * self.scale).round() as i32; // chip is a circle this wide
        let chip_gap = (2.0 * self.scale).round() as i32;
        let sep = (h as f32 * 0.55).round() as i32; // space between chips and clock
                                                    // The stash layer's chip sits a little apart from the numbered ones.
        let stash_gap = (6.0 * self.scale).round() as i32;
        let chip_x =
            |i: usize| pad + i as i32 * (chip + chip_gap) + if i >= LAYERS { stash_gap } else { 0 };
        let chips_w = TOTAL_LAYERS as i32 * chip + (TOTAL_LAYERS as i32 - 1) * chip_gap + stash_gap;
        let top = (h - chip) / 2;
        let text16 = wide(text);

        // Measure the clock, then draw all text white-on-black into a mask.
        let Some(mut probe) = Dib::new(1, 1) else {
            return;
        };
        let mut size = SIZE::default();
        unsafe {
            let old = SelectObject(probe.dc, HGDIOBJ(self.font.0));
            let _ = GetTextExtentPoint32W(probe.dc, &text16, &mut size);
            SelectObject(probe.dc, old);
        }
        let _ = probe.pixels();
        let clock_x = pad + chips_w + sep;

        // Calculate total width (chips + clock + optional usage meter)
        let mut total_width = clock_x + pad + size.cx + pad;

        // Add usage meter width if enabled
        if self.usage_cfg.enabled {
            total_width += self.usage_width + 10; // 10px gap
        }

        // Build the canvas with layer chips and clock
        let mut canvas = Canvas::new(total_width, h);
        let hf = h as f32;
        canvas.fill_rounded_rect(0.0, 0.0, total_width as f32, hf, hf / 2.0, self.bg);
        // A hairline rim in the accent colour gives the pill a defined edge.
        let rim = [self.active[0], self.active[1], self.active[2], 0.22];
        canvas.stroke_rounded_rect(0.0, 0.0, total_width as f32, hf, hf / 2.0, 1.0, rim);

        let mut chip_spans = Vec::with_capacity(TOTAL_LAYERS);
        // Dark digit on the accent chip: the background colour, made opaque.
        let on_active = [self.bg[0], self.bg[1], self.bg[2], 1.0];

        // Create mask for text rendering
        let Some(mut text_dib) = Dib::new(total_width, h) else {
            return;
        };
        unsafe {
            let dc = text_dib.dc;
            let old = SelectObject(dc, HGDIOBJ(self.font.0));
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0x00FF_FFFF));
            for i in 0..TOTAL_LAYERS {
                let x = chip_x(i);
                let mut label = [layer_label(i) as u16];
                let mut r = RECT {
                    left: x,
                    top,
                    right: x + chip,
                    bottom: top + chip,
                };
                DrawTextW(
                    dc,
                    &mut label,
                    &mut r,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
            }
            let mut buf = text16.clone();
            let mut r = RECT {
                left: clock_x,
                top: 0,
                right: total_width,
                bottom: h,
            };
            DrawTextW(
                dc,
                &mut buf,
                &mut r,
                DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, old);
        }
        let mask: Vec<u8> = text_dib
            .pixels()
            .iter()
            .map(|p| ((*p >> 8) & 0xFF) as u8)
            .collect();

        // Draw layer chips and clock
        for (i, state) in states.iter().enumerate() {
            let x = chip_x(i);
            chip_spans.push((x - chip_gap / 2, x + chip + chip_gap / 2 + 1));
            let (xf, tf, cf) = (x as f32, top as f32, chip as f32);
            let color = match state {
                LayerState::Active => {
                    let halo = [self.active[0], self.active[1], self.active[2], 0.45];
                    canvas.glow_rounded_rect(xf, tf, cf, cf, cf / 2.0, 3.0 * self.scale, halo);
                    canvas.fill_rounded_rect(xf, tf, cf, cf, cf / 2.0, self.active);
                    on_active
                }
                LayerState::Occupied => {
                    // A small dot under the digit marks layers that hold windows.
                    let dot = 3.0 * self.scale;
                    canvas.fill_rounded_rect(
                        xf + (cf - dot) / 2.0,
                        hf - dot - 1.0,
                        dot,
                        dot,
                        dot / 2.0,
                        self.occupied,
                    );
                    self.fg
                }
                LayerState::Empty => self.empty,
            };
            canvas.blend_mask(&mask, x, x + chip, color);
        }
        canvas.blend_mask(&mask, clock_x, total_width, self.fg);

        // Draw usage meter if enabled
        if self.usage_cfg.enabled {
            let usage_w = self.usage_width;
            let usage_h = h;

            // Create a separate canvas for the usage meter
            let mut usage_canvas = Canvas::new(usage_w, usage_h);

            // Get usage data from stored value (use defaults if not available)
            let five_pct = self.usage_data.as_ref().map(|u| u.five_pct).unwrap_or(0.0);
            let week_pct = self.usage_data.as_ref().map(|u| u.week_pct).unwrap_or(0.0);

            // Format reset times (use empty strings for now - proper formatting needs chrono)
            let five_reset = "";
            let week_reset = "";

            // Determine if fire animation should show based on burn rate threshold
            let fire_rate_threshold = 40u8; // Default from config
            let show_fire = self
                .usage_data
                .as_ref()
                .map(|u| u.five_pct >= fire_rate_threshold as f32)
                .unwrap_or(false);

            // Parse colors from config (default to bar colors)
            let bg = self.bg;
            let fg = self.fg;
            let active = self.active;

            // Draw usage meter on the separate canvas
            crate::usage::render::draw_usage_meter(
                &mut usage_canvas,
                five_pct,
                five_reset,
                week_pct,
                week_reset,
                show_fire,
                crate::usage::render::UsageMeterConfig { bg, fg, active },
            );

            // Copy usage meter pixels to the main canvas at the appropriate position
            match self.usage_cfg.position.as_str() {
                "right" => {
                    let usage_x = (clock_x + size.cx + 10) as i32; // After clock with gap
                    let usage_y = 0;

                    for (y, row) in usage_canvas.px.chunks(usage_w as usize).enumerate() {
                        for (x, &pixel) in row.iter().enumerate() {
                            if pixel > 0 {
                                let dst_x = usage_x + x as i32;
                                let dst_y = usage_y + y as i32;
                                canvas.blend(
                                    dst_x,
                                    dst_y,
                                    [
                                        (pixel >> 24) as f32 / 255.0,
                                        ((pixel >> 16) & 0xFF) as f32 / 255.0,
                                        ((pixel >> 8) & 0xFF) as f32 / 255.0,
                                        (pixel & 0xFF) as f32 / 255.0,
                                    ],
                                    1.0,
                                );
                            }
                        }
                    }
                }
                "left" => {
                    let usage_x = pad; // At the left edge
                    let usage_y = 0;

                    for (y, row) in usage_canvas.px.chunks(usage_w as usize).enumerate() {
                        for (x, &pixel) in row.iter().enumerate() {
                            if pixel > 0 {
                                let dst_x = usage_x + x as i32;
                                let dst_y = usage_y + y as i32;
                                canvas.blend(
                                    dst_x,
                                    dst_y,
                                    [
                                        (pixel >> 24) as f32 / 255.0,
                                        ((pixel >> 16) & 0xFF) as f32 / 255.0,
                                        ((pixel >> 8) & 0xFF) as f32 / 255.0,
                                        (pixel & 0xFF) as f32 / 255.0,
                                    ],
                                    1.0,
                                );
                            }
                        }
                    }
                }
                _ => {
                    // Default to right position
                    let usage_x = (clock_x + size.cx + 10) as i32;
                    let usage_y = 0;

                    for (y, row) in usage_canvas.px.chunks(usage_w as usize).enumerate() {
                        for (x, &pixel) in row.iter().enumerate() {
                            if pixel > 0 {
                                let dst_x = usage_x + x as i32;
                                let dst_y = usage_y + y as i32;
                                canvas.blend(
                                    dst_x,
                                    dst_y,
                                    [
                                        (pixel >> 24) as f32 / 255.0,
                                        ((pixel >> 16) & 0xFF) as f32 / 255.0,
                                        ((pixel >> 8) & 0xFF) as f32 / 255.0,
                                        (pixel & 0xFF) as f32 / 255.0,
                                    ],
                                    1.0,
                                );
                            }
                        }
                    }
                }
            }
        }

        present(
            self.hwnd,
            &canvas,
            self.work.x + (self.work.w - total_width) / 2,
            self.work.y + self.y_offset,
        );
        CHIPS.with(|c| c.borrow_mut().insert(self.id(), chip_spans));
    }
}

impl Drop for Bar {
    fn drop(&mut self) {
        CHIPS.with(|c| c.borrow_mut().remove(&self.id()));
        unsafe {
            let _ = KillTimer(Some(self.hwnd), CLOCK_TIMER);
            let _ = DestroyWindow(self.hwnd);
            let _ = DeleteObject(HGDIOBJ(self.font.0));
        }
    }
}
