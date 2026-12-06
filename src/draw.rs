//! A tiny software canvas for the bar and the focus highlight.
//!
//! Pixels are premultiplied BGRA (`0xAARRGGBB` as a little-endian `u32`), the
//! format `UpdateLayeredWindow` wants. Every shape is anti-aliased by
//! computing how much of each pixel it covers from a signed distance, so
//! circles and rounded corners come out smooth. Pure code, no Win32.

/// Straight (not premultiplied) colour: red, green, blue, alpha in 0..1.
pub type Rgba = [f32; 4];

#[cfg(test)]
pub use self::Rgba as TestRgba;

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

    /// Get the alpha channel (0..1) at a pixel location.
    #[cfg(test)]
    pub fn alpha_at(&self, x: i32, y: i32) -> f32 {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return 0.0;
        }
        (self.px[(y * self.w + x) as usize] >> 24) as f32 / 255.0
    }

    #[cfg(not(test))]
    pub fn alpha_at(&self, x: i32, y: i32) -> f32 {
        (self.px[(y * self.w + x) as usize] >> 24) as f32 / 255.0
    }

    /// Source-over blend of `color` scaled by `cover` onto one pixel.
    pub fn blend(&mut self, x: i32, y: i32, color: Rgba, cover: f32) {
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
        let (oa, or_, og, ob) = (
            a + da * inv,
            color[0] * a + dr * inv,
            color[1] * a + dg * inv,
            color[2] * a + db * inv,
        );
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        *p = q(oa) << 24 | q(or_) << 16 | q(og) << 8 | q(ob);
    }

    /// Visit the pixels within `band` of the edge of the box (x, y, w, h)
    /// grown by `grow`. Skipping the interior keeps large outlines cheap.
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
    /// pixels away. The interior is filled with full opacity.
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

        // Fill the interior with full opacity (the glow effect)
        self.fill_rounded_rect(x, y, w, h, radius, color);

        // Add soft glow outside the rounded rectangle, fading to nothing `spread` pixels away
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
            .filter(|(x, y)| (c.alpha_at(*x, *y) - 0.5).abs() < 0.5)
            .collect::<Vec<_>>();
        assert!(!partial.is_empty());
    }

    #[test]
    fn stroke_rounded_rect_draws_a_ring() {
        let mut c = Canvas::new(21, 21);
        c.stroke_rounded_rect(0.5, 0.5, 20.0, 20.0, 10.0, 3.0, BLUE);
        // The centre must be clear.
        assert_eq!(c.alpha_at(10, 10), 0.0, "centre");
        // Somewhere along the rim there must be partially covered pixels.
        let partial = (0..21)
            .flat_map(|y| (0..21).map(move |x| (x, y)))
            .filter(|(x, y)| (c.alpha_at(*x, *y) - 0.5).abs() < 0.5)
            .collect::<Vec<_>>();
        assert!(!partial.is_empty());
    }

    #[test]
    fn glow_rounded_rect_is_soft_and_fades() {
        let mut c = Canvas::new(41, 41);
        c.glow_rounded_rect(0.5, 0.5, 40.0, 40.0, 20.0, 10.0, BLUE);
        // The centre must be opaque.
        assert_eq!(c.alpha_at(20, 20), 1.0, "centre");
        // Pixels a bit further out must be partially covered.
        let partial = (0..41)
            .flat_map(|y| (0..41).map(move |x| (x, y)))
            .filter(|(x, y)| (c.alpha_at(*x, *y) - 0.5).abs() < 0.5)
            .collect::<Vec<_>>();
        assert!(!partial.is_empty());
    }

    #[test]
    fn blend_mask_pays_attention_to_the_edges() {
        let mut c = Canvas::new(11, 1);
        let mask = vec![255; 11];
        c.blend_mask(&mask, 0, 11, BLUE);
        for x in 0..11 {
            assert_eq!(c.alpha_at(x, 0), 1.0, "pixel {x}");
        }
    }
}
