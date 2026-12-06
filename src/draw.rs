//! A tiny software canvas for the bar and the focus highlight.
//!
//! Pixels are premultiplied BGRA (`0xAARRGGBB` as a little-endian `u32`), the
//! format `UpdateLayeredWindow` wants. Every shape is anti-aliased by
//! computing how much of each pixel it covers from a signed distance, so
//! circles and rounded corners come out smooth. Pure code, no Win32.

/// Straight (not premultiplied) colour: red, green, blue, alpha in 0..1.
pub type Rgba = [f32; 4];

pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

/// Signed distance from a point to a rounded rectangle's edge: negative
/// inside, positive outside.
fn rounded_rect_distance(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, radius: f32) -> f32 {
    let r = radius.min(w / 2.0).min(h / 2.0).max(0.0);
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let qx = (px - cx).abs() - (w / 2.0 - r);
    let qy = (py - cy).abs() - (h / 2.0 - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

/// Fraction of a pixel covered by a shape whose edge is `d` pixels away.
fn coverage(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

impl Canvas {
    /// A fully transparent canvas.
    pub fn new(w: i32, h: i32) -> Self {
        let (w, h) = (w.max(1), h.max(1));
        Self {
            w,
            h,
            px: vec![0; (w * h) as usize],
        }
    }

    #[cfg(test)]
    fn alpha_at(&self, x: i32, y: i32) -> f32 {
        (self.px[(y * self.w + x) as usize] >> 24) as f32 / 255.0
    }

    /// Source-over blend of `color` scaled by `cover` onto one pixel.
    fn blend(&mut self, x: i32, y: i32, color: Rgba, cover: f32) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        let a = (color[3] * cover).clamp(0.0, 1.0);
        if a <= 0.0 {
            return;
        }
        let p = &mut self.px[(y * self.w + x) as usize];
        let (da, dr, dg, db) = (
            (*p >> 24) as f32 / 255.0,
            ((*p >> 16) & 0xFF) as f32 / 255.0,
            ((*p >> 8) & 0xFF) as f32 / 255.0,
            (*p & 0xFF) as f32 / 255.0,
        );
        let inv = 1.0 - a;
        let (oa, or, og, ob) = (
            a + da * inv,
            color[0] * a + dr * inv,
            color[1] * a + dg * inv,
            color[2] * a + db * inv,
        );
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        *p = q(oa) << 24 | q(or) << 16 | q(og) << 8 | q(ob);
    }

    /// Visit the pixels within `band` of the edge of the box (x, y, w, h)
    /// grown by `grow`. Skipping the interior keeps large outlines cheap.
    #[allow(clippy::too_many_arguments)]
    fn for_edge_pixels(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        grow: f32,
        band: f32,
        mut f: impl FnMut(&mut Self, i32, i32),
    ) {
        let x0 = ((x - grow).floor() as i32).max(0);
        let y0 = ((y - grow).floor() as i32).max(0);
        let x1 = ((x + w + grow).ceil() as i32).min(self.w);
        let y1 = ((y + h + grow).ceil() as i32).min(self.h);
        let band = band.ceil() as i32 + 1;
        for py in y0..y1 {
            let near_row = py - y0 < band || y1 - py <= band;
            if near_row || x1 - x0 <= 2 * band {
                for px in x0..x1 {
                    f(self, px, py);
                }
            } else {
                for px in (x0..x0 + band).chain(x1 - band..x1) {
                    f(self, px, py);
                }
            }
        }
    }

    /// Fill a rounded rectangle. A radius of half the size gives a circle or pill.
    pub fn fill_rounded_rect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Rgba) {
        let x0 = (x.floor() as i32).max(0);
        let y0 = (y.floor() as i32).max(0);
        let x1 = ((x + w).ceil() as i32).min(self.w);
        let y1 = ((y + h).ceil() as i32).min(self.h);
        for py in y0..y1 {
            for px in x0..x1 {
                let d = rounded_rect_distance(px as f32 + 0.5, py as f32 + 0.5, x, y, w, h, radius);
                self.blend(px, py, color, coverage(d));
            }
        }
    }

    /// Draw an outline `width` pixels thick just inside the rounded rectangle.
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        width: f32,
        color: Rgba,
    ) {
        self.for_edge_pixels(x, y, w, h, 0.0, width + radius, |c, px, py| {
            let d = rounded_rect_distance(px as f32 + 0.5, py as f32 + 0.5, x, y, w, h, radius);
            // Covered by the outer shape but not by the shape shrunk by `width`.
            let cover = coverage(d) - coverage(d + width);
            c.blend(px, py, color, cover);
        });
    }

    /// A soft glow outside the rounded rectangle, fading to nothing `spread`
    /// pixels away.
    #[allow(clippy::too_many_arguments)]
    pub fn glow_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        spread: f32,
        color: Rgba,
    ) {
        if spread <= 0.0 {
            return;
        }
        self.for_edge_pixels(x, y, w, h, spread, spread + radius, |c, px, py| {
            let d = rounded_rect_distance(px as f32 + 0.5, py as f32 + 0.5, x, y, w, h, radius);
            if d <= 0.0 || d >= spread {
                return;
            }
            let t = 1.0 - d / spread;
            c.blend(px, py, color, t * t);
        });
    }

    /// Paint `color` through a coverage mask (0..255 per pixel, same size as
    /// the canvas), limited to the columns `x0..x1`. Used for text.
    pub fn blend_mask(&mut self, mask: &[u8], x0: i32, x1: i32, color: Rgba) {
        if mask.len() != self.px.len() {
            return;
        }
        for py in 0..self.h {
            for px in x0.max(0)..x1.min(self.w) {
                let m = mask[(py * self.w + px) as usize];
                if m != 0 {
                    self.blend(px, py, color, m as f32 / 255.0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLUE: Rgba = [0.0, 0.5, 1.0, 1.0];

    #[test]
    fn circle_is_opaque_inside_clear_outside_and_soft_at_the_edge() {
        let mut c = Canvas::new(21, 21);
        c.fill_rounded_rect(0.5, 0.5, 20.0, 20.0, 10.0, BLUE);
        assert_eq!(c.alpha_at(10, 10), 1.0, "centre");
        assert_eq!(
            c.alpha_at(0, 0),
            0.0,
            "corner of the bounding box is outside the circle"
        );
        // Somewhere along the rim there must be partially covered pixels.
        let partial = (0..21)
            .flat_map(|y| (0..21).map(move |x| (x, y)))
            .filter(|(x, y)| {
                let a = c.alpha_at(*x, *y);
                a > 0.05 && a < 0.95
            });
        assert!(partial.count() >= 20, "the edge is anti-aliased");
    }

    #[test]
    fn premultiplied_colour_is_stored() {
        let mut c = Canvas::new(4, 4);
        c.fill_rounded_rect(0.0, 0.0, 4.0, 4.0, 0.0, [1.0, 0.0, 0.0, 0.5]);
        let p = c.px[5];
        assert_eq!(p >> 24, 128);
        assert_eq!((p >> 16) & 0xFF, 128, "red is multiplied by alpha");
        assert_eq!(p & 0xFFFF, 0);
    }

    #[test]
    fn stroke_leaves_the_interior_untouched() {
        let mut c = Canvas::new(60, 40);
        c.stroke_rounded_rect(2.0, 2.0, 56.0, 36.0, 6.0, 2.0, BLUE);
        assert_eq!(c.alpha_at(30, 20), 0.0, "middle stays transparent");
        assert_eq!(c.alpha_at(30, 2), 1.0, "top edge is drawn");
        assert_eq!(c.alpha_at(30, 3), 1.0);
        assert_eq!(c.alpha_at(30, 5), 0.0, "only two pixels thick");
        assert_eq!(c.alpha_at(2, 20), 1.0, "left edge is drawn");
        assert_eq!(c.alpha_at(57, 20), 1.0, "right edge is drawn");
        assert_eq!(c.alpha_at(30, 37), 1.0, "bottom edge is drawn");
        assert_eq!(c.alpha_at(30, 0), 0.0, "nothing outside");
    }

    #[test]
    fn glow_fades_with_distance_and_stays_outside() {
        let mut c = Canvas::new(80, 60);
        c.glow_rounded_rect(20.0, 20.0, 40.0, 20.0, 4.0, 10.0, BLUE);
        let (near, mid, far) = (c.alpha_at(40, 18), c.alpha_at(40, 15), c.alpha_at(40, 11));
        assert!(near > mid && mid > far && far > 0.0, "{near} {mid} {far}");
        assert_eq!(c.alpha_at(40, 5), 0.0, "beyond the spread");
        assert_eq!(c.alpha_at(40, 30), 0.0, "inside the rectangle");
    }

    #[test]
    fn large_outline_matches_a_full_scan_at_the_edges() {
        // The edge-only walk must draw the same outline as touching every pixel.
        let mut c = Canvas::new(400, 300);
        c.stroke_rounded_rect(10.0, 10.0, 380.0, 280.0, 8.0, 2.0, BLUE);
        for (x, y) in [(200, 10), (200, 289), (10, 150), (389, 150)] {
            assert_eq!(c.alpha_at(x, y), 1.0, "edge at {x},{y}");
        }
        assert_eq!(c.alpha_at(200, 150), 0.0);
        // Corners are rounded: the very corner pixel of the box is empty.
        assert_eq!(c.alpha_at(10, 10), 0.0);
    }

    #[test]
    fn text_mask_stays_opaque_over_a_translucent_background() {
        let mut c = Canvas::new(4, 1);
        c.fill_rounded_rect(0.0, 0.0, 4.0, 1.0, 0.0, [0.0, 0.0, 0.0, 0.5]);
        let mask = [0u8, 255, 128, 255];
        c.blend_mask(&mask, 0, 3, [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(c.px[0] >> 24, 128, "no text: background alpha");
        assert_eq!(c.px[1], 0xFFFF_FFFF, "full text pixel is opaque white");
        let a = c.px[2] >> 24;
        assert!(a > 128 && a < 255, "soft text edge sits between the two");
        assert_eq!(c.px[3] >> 24, 128, "outside the column range");
    }

    #[test]
    fn drawing_outside_the_canvas_is_ignored() {
        let mut c = Canvas::new(10, 10);
        c.fill_rounded_rect(-50.0, -50.0, 20.0, 20.0, 5.0, BLUE);
        c.glow_rounded_rect(100.0, 100.0, 20.0, 20.0, 5.0, 8.0, BLUE);
        assert!(c.px.iter().all(|p| *p == 0));
    }
}
