//! Pure rectangle math. No Win32 dependencies so it can be unit-tested anywhere.

/// A rectangle in signed virtual-screen physical pixels.
/// Monitors left of the primary have negative `x`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Children sit side by side (split along a vertical line).
    Horizontal,
    /// Children are stacked top/bottom.
    Vertical,
}

impl Direction {
    pub fn flipped(self) -> Self {
        match self {
            Direction::Horizontal => Direction::Vertical,
            Direction::Vertical => Direction::Horizontal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn from_ltrb(l: i32, t: i32, r: i32, b: i32) -> Self {
        Self {
            x: l,
            y: t,
            w: r - l,
            h: b - t,
        }
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn center(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }

    /// Shrink by `n` pixels on every side (clamped so size never goes negative).
    pub fn shrink(&self, n: i32) -> Rect {
        self.shrink_ltrb(n, n, n, n)
    }

    pub fn shrink_ltrb(&self, l: i32, t: i32, r: i32, b: i32) -> Rect {
        let w = (self.w - l - r).max(0);
        let h = (self.h - t - b).max(0);
        Rect {
            x: self.x + l,
            y: self.y + t,
            w,
            h,
        }
    }

    /// Grow by per-side amounts (used to compensate invisible window borders).
    pub fn expand_ltrb(&self, l: i32, t: i32, r: i32, b: i32) -> Rect {
        Rect {
            x: self.x - l,
            y: self.y - t,
            w: self.w + l + r,
            h: self.h + t + b,
        }
    }

    /// Split into two along `dir` at `ratio` (fraction given to the first part),
    /// leaving `gap` pixels between the parts. The two parts plus the gap always
    /// add up exactly to the original extent.
    pub fn split(&self, dir: Direction, ratio: f32, gap: i32) -> (Rect, Rect) {
        let ratio = ratio.clamp(0.05, 0.95);
        match dir {
            Direction::Horizontal => {
                let avail = (self.w - gap).max(0);
                let first = (avail as f32 * ratio).round() as i32;
                let second = avail - first;
                (
                    Rect::new(self.x, self.y, first, self.h),
                    Rect::new(self.x + first + gap.min(self.w), self.y, second, self.h),
                )
            }
            Direction::Vertical => {
                let avail = (self.h - gap).max(0);
                let first = (avail as f32 * ratio).round() as i32;
                let second = avail - first;
                (
                    Rect::new(self.x, self.y, self.w, first),
                    Rect::new(self.x, self.y + first + gap.min(self.h), self.w, second),
                )
            }
        }
    }

    /// Length of the overlap of the two rects' projections on the x axis.
    pub fn overlap_x(&self, o: &Rect) -> i32 {
        (self.right().min(o.right()) - self.x.max(o.x)).max(0)
    }

    pub fn overlap_y(&self, o: &Rect) -> i32 {
        (self.bottom().min(o.bottom()) - self.y.max(o.y)).max(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_horizontal_equal_halves_with_gap() {
        let r = Rect::new(0, 0, 1008, 500);
        let (a, b) = r.split(Direction::Horizontal, 0.5, 8);
        assert_eq!(a.w, 500);
        assert_eq!(b.w, 500);
        assert_eq!(a.w + 8 + b.w, r.w);
        assert_eq!(b.x, 508);
        assert_eq!(a.h, 500);
        assert_eq!(b.h, 500);
    }

    #[test]
    fn split_vertical_sums_exactly_with_odd_extent() {
        let r = Rect::new(-1920, 10, 700, 1001);
        let (a, b) = r.split(Direction::Vertical, 0.5, 8);
        assert_eq!(a.h + 8 + b.h, r.h);
        assert!((a.h - b.h).abs() <= 1);
        assert_eq!(a.x, -1920);
        assert_eq!(b.y, a.bottom() + 8);
    }

    #[test]
    fn shrink_never_negative() {
        let r = Rect::new(0, 0, 10, 10).shrink(20);
        assert_eq!((r.w, r.h), (0, 0));
        assert!(r.is_empty());
    }

    #[test]
    fn expand_is_inverse_of_shrink() {
        let r = Rect::new(5, 5, 100, 100);
        assert_eq!(r.shrink_ltrb(7, 0, 7, 7).expand_ltrb(7, 0, 7, 7), r);
    }

    #[test]
    fn contains_and_overlap() {
        let a = Rect::new(-100, 0, 100, 100);
        assert!(a.contains(-1, 50));
        assert!(!a.contains(0, 50));
        let b = Rect::new(0, 50, 100, 100);
        assert_eq!(a.overlap_y(&b), 50);
        assert_eq!(a.overlap_x(&b), 0);
    }
}
