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
use crate::usage::Meter;
use crate::wm::{LayerState, MonitorInfo};

const CLASS: PCWSTR = w!("rtwm_bar");
const CLOCK_TIMER: usize = 10;
const MA_NOACTIVATE: isize = 3;

/// Left and right edge of each chip.
type ChipSpans = Vec<(i32, i32)>;
/// Takes the bar's window and the layer index.
type ClickFn = fn(isize, usize);
/// What the bar last drew: clock text, layer states, usage meter.
type Painted = (String, [LayerState; TOTAL_LAYERS], Option<Meter>);
/// Orange, for a usage figure that is running out.
const WARN: Rgba = [1.0, 0.62, 0.2, 1.0];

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
    warn: Rgba,
    /// A usage figure at or above this percentage is drawn in `warn`.
    warn_percent: u8,
    /// Which of the usage meter's figures are drawn.
    show_5h: bool,
    show_7d: bool,
    show_label: bool,
    show_percent: bool,
    show_gauge: bool,
    /// Rectangular bar, chip and gauges instead of pills.
    square: bool,
    /// Font weight, kept so the font can be rebuilt at another scale.
    weight: i32,
    /// Dot under occupied layers; off, their digit takes the colour instead.
    occupied_dot: bool,
    work: Rect,
    last: Option<Painted>,
    visible: bool,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn scale_for(dpi: u32) -> f32 {
    dpi.max(96) as f32 / 96.0
}

/// `face` must be NUL-terminated.
fn make_font(face: &[u16], size: f32, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -(size.round() as i32),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            Default::default(), // DEFAULT_CHARSET
            Default::default(),
            Default::default(),
            ANTIALIASED_QUALITY,
            0,
            PCWSTR(face.as_ptr()),
        )
    }
}

impl Bar {
    /// Create the bar of the given monitor.
    pub fn create(
        cfg: &config::Bar,
        usage: &config::Usage,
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
                w!("rtwm bar"),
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
            // Semi-bold is the look rtwm has always had; regular otherwise.
            let weight = if cfg.bold { 600 } else { 400 };
            let font = make_font(&face, cfg.font_size * scale, weight);
            ON_CLICK.with(|f| *f.borrow_mut() = Some(on_click));
            ON_TICK.with(|f| *f.borrow_mut() = Some(on_tick));
            SetTimer(Some(hwnd), CLOCK_TIMER, 1000, None);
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
                warn: WARN,
                warn_percent: usage.warn_percent,
                show_5h: usage.show_5h,
                show_7d: usage.show_7d,
                show_label: usage.show_label,
                show_percent: usage.show_percent,
                show_gauge: usage.show_gauge,
                square: cfg.square,
                weight,
                occupied_dot: cfg.occupied_dot,
                work: mon.work,
                last: None,
                visible: false,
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
            let font = make_font(&self.face, self.font_size * self.scale, self.weight);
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

    /// Redraw if the layers, the clock text or the usage meter changed.
    /// `meter` is `None` when the usage meter is switched off.
    pub fn update(&mut self, states: [LayerState; TOTAL_LAYERS], meter: Option<Meter>) {
        let now = (self.clock_text(), states, meter);
        if self.visible && self.last.as_ref() == Some(&now) {
            return;
        }
        self.paint(&now.0, &states, meter);
        self.last = Some(now);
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

    fn paint(&self, text: &str, states: &[LayerState; TOTAL_LAYERS], meter: Option<Meter>) {
        let h = self.height.max(8);
        let px = |v: f32| (v * self.scale).round() as i32;
        let pad = (h as f32 * 0.42).round() as i32; // side padding inside the pill
        let chip = h - px(4.0); // chip is a circle this wide
        let chip_gap = px(2.0);
        let sep = (h as f32 * 0.55).round() as i32; // space between the bar's sections
                                                    // The stash layer's chip sits a little apart from the numbered ones.
        let stash_gap = px(6.0);
        let chip_x =
            |i: usize| pad + i as i32 * (chip + chip_gap) + if i >= LAYERS { stash_gap } else { 0 };
        let chips_w = TOTAL_LAYERS as i32 * chip + (TOTAL_LAYERS as i32 - 1) * chip_gap + stash_gap;
        let top = (h - chip) / 2;
        let text16 = wide(text);
        let segments = meter.map(|m| self.meter_segments(m)).unwrap_or_default();
        let labels: Vec<Vec<u16>> = segments.iter().map(|s| wide(&s.label)).collect();

        // Measure the clock and the meter's labels.
        let Some(probe) = Dib::new(1, 1) else {
            return;
        };
        let measure = |s: &[u16]| {
            if s.is_empty() {
                return 0;
            }
            let mut size = SIZE::default();
            unsafe {
                let _ = GetTextExtentPoint32W(probe.dc, s, &mut size);
            }
            size.cx
        };
        let (clock_w, label_w): (i32, Vec<i32>) = unsafe {
            let old = SelectObject(probe.dc, HGDIOBJ(self.font.0));
            let sizes = (
                measure(&text16),
                labels.iter().map(|l| measure(l)).collect(),
            );
            SelectObject(probe.dc, old);
            sizes
        };
        drop(probe);

        // Lay out left to right: chips, clock, then the meter's segments, each
        // a label followed by a small level gauge.
        let clock_x = pad + chips_w + sep;
        let gauge_w = px(26.0);
        let gauge_h = px(5.0).max(3);
        let gauge_gap = px(5.0);
        let mut x = clock_x + clock_w;
        let mut placed = Vec::with_capacity(segments.len()); // (label x, gauge x)
        for (seg, lw) in segments.iter().zip(&label_w) {
            x += sep;
            let label_x = x;
            x += lw;
            // A gauge with no text before it starts where the text would.
            let gauge_x = if *lw > 0 { x + gauge_gap } else { x };
            if seg.level.is_some() {
                x = gauge_x + gauge_w;
            }
            placed.push((label_x, gauge_x));
        }
        let w = x + pad;

        // Draw all text white-on-black into a mask.
        let Some(mut text_dib) = Dib::new(w, h) else {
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
            let line = |text: &[u16], left: i32, width: i32| {
                // DrawTextW reads through the pointer even for no characters,
                // and an empty buffer's pointer leads nowhere: it crashes.
                if text.is_empty() {
                    return;
                }
                let mut buf = text.to_vec();
                let mut r = RECT {
                    left,
                    top: 0,
                    right: left + width,
                    bottom: h,
                };
                DrawTextW(
                    dc,
                    &mut buf,
                    &mut r,
                    DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
            };
            line(&text16, clock_x, clock_w);
            for ((label, lw), (label_x, _)) in labels.iter().zip(&label_w).zip(&placed) {
                line(label, *label_x, *lw);
            }
            SelectObject(dc, old);
        }
        let mask: Vec<u8> = text_dib
            .pixels()
            .iter()
            .map(|p| ((*p >> 8) & 0xFF) as u8)
            .collect();

        let mut canvas = Canvas::new(w, h);
        let hf = h as f32;
        // Every shape is a pill unless the bar is set to square.
        let round = |r: f32| if self.square { 0.0 } else { r };
        canvas.fill_rounded_rect(0.0, 0.0, w as f32, hf, round(hf / 2.0), self.bg);
        // A hairline rim in the accent colour gives the pill a defined edge.
        let rim = [self.active[0], self.active[1], self.active[2], 0.22];
        canvas.stroke_rounded_rect(0.0, 0.0, w as f32, hf, round(hf / 2.0), 1.0, rim);

        let mut chip_spans = Vec::with_capacity(TOTAL_LAYERS);
        // Dark digit on the accent chip: the background colour, made opaque.
        let on_active = [self.bg[0], self.bg[1], self.bg[2], 1.0];
        for (i, state) in states.iter().enumerate() {
            let x = chip_x(i);
            chip_spans.push((x - chip_gap / 2, x + chip + chip_gap / 2 + 1));
            let (xf, tf, cf) = (x as f32, top as f32, chip as f32);
            let color = match state {
                LayerState::Active => {
                    let halo = [self.active[0], self.active[1], self.active[2], 0.45];
                    // A square box is drawn smaller: at the chip's full size
                    // it and its halo fill the bar from top to bottom.
                    let inset = if self.square { 2.0 * self.scale } else { 0.0 };
                    let (xf, tf, cf) = (xf + inset, tf + inset, cf - 2.0 * inset);
                    let r = round(cf / 2.0);
                    canvas.glow_rounded_rect(xf, tf, cf, cf, r, 3.0 * self.scale, halo);
                    canvas.fill_rounded_rect(xf, tf, cf, cf, r, self.active);
                    on_active
                }
                // Without the dot, the digit's colour marks the layer.
                LayerState::Occupied if !self.occupied_dot => self.occupied,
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
        canvas.blend_mask(&mask, clock_x, clock_x + clock_w, self.fg);

        for ((seg, lw), (label_x, gauge_x)) in segments.iter().zip(&label_w).zip(&placed) {
            canvas.blend_mask(&mask, *label_x, label_x + lw, seg.color);
            let Some(level) = seg.level else { continue };
            let (gx, gy) = (*gauge_x as f32, (h - gauge_h) as f32 / 2.0);
            let (gw, gh) = (gauge_w as f32, gauge_h as f32);
            let track = [self.empty[0], self.empty[1], self.empty[2], 0.45];
            canvas.fill_rounded_rect(gx, gy, gw, gh, round(gh / 2.0), track);
            if level > 0.0 {
                // Never narrower than a dot, so a small figure still shows.
                let filled = (gw * level).clamp(gh, gw);
                canvas.fill_rounded_rect(gx, gy, filled, gh, round(gh / 2.0), seg.color);
            }
        }

        present(
            self.hwnd,
            &canvas,
            self.work.x + (self.work.w - w) / 2,
            self.work.y + self.y_offset,
        );
        CHIPS.with(|c| c.borrow_mut().insert(self.id(), chip_spans));
    }

    /// A figure's text: its name and its value, whichever are switched on.
    fn meter_label(&self, name: &str, value: &str) -> String {
        match (self.show_label, self.show_percent) {
            (true, true) => format!("{name} {value}"),
            (true, false) => name.into(),
            (false, true) => value.into(),
            (false, false) => String::new(),
        }
    }

    /// The usage meter's parts, left to right.
    fn meter_segments(&self, meter: Meter) -> Vec<Segment> {
        match meter {
            Meter::Values { five, week } => [("5h", five, self.show_5h), ("7d", week, self.show_7d)]
                .into_iter()
                .filter(|(_, _, show)| *show)
                .map(|(name, pct, _)| Segment {
                    label: self.meter_label(name, &format!("{pct}%")),
                    color: if pct >= self.warn_percent {
                        self.warn
                    } else {
                        self.fg
                    },
                    level: self.show_gauge.then_some(pct as f32 / 100.0),
                })
                .collect(),
            Meter::Waiting => [("5h", self.show_5h), ("7d", self.show_7d)]
                .into_iter()
                .filter(|(_, show)| *show)
                .map(|(name, _)| Segment {
                    label: self.meter_label(name, "--"),
                    color: self.empty,
                    level: self.show_gauge.then_some(0.0),
                })
                .collect(),
            // Dim and without gauges: switched on, but nothing to show.
            Meter::Failed => vec![Segment {
                label: "usage ?".into(),
                color: self.empty,
                level: None,
            }],
        }
    }
}

/// One part of the usage meter: a label and, after it, a gauge filled to
/// `level` (0..1).
struct Segment {
    label: String,
    color: Rgba,
    level: Option<f32>,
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
