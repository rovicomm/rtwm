//! The focus highlight: a thin glowing outline around the active window.
//!
//! A separate layered window that is transparent in the middle and ignores
//! the mouse entirely. It sits directly above the window it outlines, so it
//! never covers anything else, and is drawn just outside the window's frame
//! so it does not hide any of the window's own pixels.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindow, RegisterClassW, SetWindowPos,
    ShowWindow, GW_HWNDPREV, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::bar::present;
use crate::config;
use crate::draw::{Canvas, Rgba};
use crate::geometry::Rect;
use crate::platform;
use crate::tree::WinId;

const CLASS: PCWSTR = w!("rtwm_highlight");
const WS_EX_TOPMOST_BIT: u32 = 0x0000_0008;
/// Corner radius of Windows 11 windows at 100% scaling.
const CORNER_RADIUS: f32 = 8.0;

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wp, lp)
}

pub struct Highlight {
    hwnd: HWND,
    color: Rgba,
    width: f32,
    glow: f32,
    /// Square corners instead of Windows 11's rounded ones.
    square: bool,
    /// What is currently outlined: window and its frame.
    shown: Option<(WinId, Rect)>,
    /// Size the outline was last rendered for.
    rendered: Option<(i32, i32, u32)>,
    topmost: bool,
}

impl Highlight {
    /// `square` draws the outline with square corners.
    pub fn create(cfg: &config::Highlight, square: bool) -> Option<Highlight> {
        unsafe {
            let hinst = GetModuleHandleW(None).ok()?;
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                CLASS,
                w!("rtwm highlight"),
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
            Some(Highlight {
                hwnd,
                color: config::parse_color(&cfg.color).unwrap_or([0.16, 0.71, 1.0, 1.0]),
                width: cfg.width.max(1) as f32,
                glow: cfg.glow.max(0) as f32,
                square,
                shown: None,
                rendered: None,
                topmost: false,
            })
        }
    }

    /// Outline `target` (a window and its visible frame), or hide.
    pub fn update(&mut self, target: Option<(WinId, Rect, u32)>) {
        let Some((win, frame, dpi)) = target else {
            if self.shown.take().is_some() {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
            }
            return;
        };
        let was_hidden = self.shown.is_none();
        let changed = self.shown != Some((win, frame));
        let scale = dpi.max(96) as f32 / 96.0;
        let stroke = (self.width * scale).round().max(1.0);
        let glow = (self.glow * scale).round();
        let margin = (stroke + glow).ceil() as i32 + 1;
        let (w, h) = (frame.w + 2 * margin, frame.h + 2 * margin);
        let (x, y) = (frame.x - margin, frame.y - margin);

        if self.rendered != Some((w, h, dpi)) {
            // The outline hugs the frame from outside, overlapping it by one
            // pixel so no seam shows at the rounded corners.
            let m = margin as f32;
            let grow = stroke - 1.0;
            let (ox, oy) = (m - grow, m - grow);
            let (ow, oh) = (frame.w as f32 + 2.0 * grow, frame.h as f32 + 2.0 * grow);
            let radius = if self.square {
                0.0
            } else {
                CORNER_RADIUS * scale + grow
            };
            let mut canvas = Canvas::new(w, h);
            let halo = [
                self.color[0],
                self.color[1],
                self.color[2],
                self.color[3] * 0.55,
            ];
            canvas.glow_rounded_rect(ox, oy, ow, oh, radius, glow, halo);
            canvas.stroke_rounded_rect(ox, oy, ow, oh, radius, stroke, self.color);
            // A lighter inner line makes the edge read as lit rather than flat.
            let core = [
                self.color[0] * 0.5 + 0.5,
                self.color[1] * 0.5 + 0.5,
                self.color[2] * 0.5 + 0.5,
                self.color[3] * 0.6,
            ];
            canvas.stroke_rounded_rect(
                ox + stroke - 1.0,
                oy + stroke - 1.0,
                ow - 2.0 * (stroke - 1.0),
                oh - 2.0 * (stroke - 1.0),
                (radius - (stroke - 1.0)).max(0.0),
                1.0,
                core,
            );
            present(self.hwnd, &canvas, x, y);
            self.rendered = Some((w, h, dpi));
        }

        if changed || was_hidden {
            unsafe {
                // Sit directly above the outlined window in the z-order.
                let target_topmost = platform::styles(win).1 & WS_EX_TOPMOST_BIT != 0;
                if self.topmost && !target_topmost {
                    let _ = SetWindowPos(
                        self.hwnd,
                        Some(HWND_NOTOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                self.topmost = target_topmost;
                let above = GetWindow(platform::hwnd(win), GW_HWNDPREV)
                    .ok()
                    .filter(|p| !p.is_invalid());
                let (after, flags) = if target_topmost {
                    (Some(HWND_TOPMOST), SWP_NOACTIVATE)
                } else {
                    match above {
                        Some(p) if p == self.hwnd => (None, SWP_NOACTIVATE | SWP_NOZORDER),
                        // Never slot in below a topmost window: that would
                        // lift the outline into the topmost band.
                        Some(p) if platform::styles(p.0 as isize).1 & WS_EX_TOPMOST_BIT == 0 => {
                            (Some(p), SWP_NOACTIVATE)
                        }
                        _ => (Some(HWND_TOP), SWP_NOACTIVATE),
                    }
                };
                let _ = SetWindowPos(self.hwnd, after, x, y, w, h, flags);
                if was_hidden {
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                }
            }
            self.shown = Some((win, frame));
        }
    }
}

impl Drop for Highlight {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
