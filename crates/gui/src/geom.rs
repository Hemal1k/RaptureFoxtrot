//! Rectangles and points in UI units (1 unit = 1 px at 96 DPI and zoom 1).

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    /// Smaller on every side by `d` (never negative size).
    pub fn inset(&self, d: f32) -> Rect {
        self.inset_xy(d, d)
    }
    pub fn inset_xy(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(
            self.x + dx,
            self.y + dy,
            (self.w - 2.0 * dx).max(0.0),
            (self.h - 2.0 * dy).max(0.0),
        )
    }
    pub fn grow(&self, d: f32) -> Rect {
        Rect::new(self.x - d, self.y - d, self.w + 2.0 * d, self.h + 2.0 * d)
    }
    /// The overlap of two rectangles (empty when they do not meet).
    pub fn clip(&self, o: &Rect) -> Rect {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        Rect::new(x, y, (r - x).max(0.0), (b - y).max(0.0))
    }
    /// The first `w` units from the left, and the rest after `gap`.
    pub fn split_left(&self, w: f32, gap: f32) -> (Rect, Rect) {
        let w = w.min(self.w).max(0.0);
        (
            Rect::new(self.x, self.y, w, self.h),
            Rect::new(
                self.x + w + gap,
                self.y,
                (self.w - w - gap).max(0.0),
                self.h,
            ),
        )
    }
    /// The last `w` units on the right, and the rest before `gap`.
    pub fn split_right(&self, w: f32, gap: f32) -> (Rect, Rect) {
        let w = w.min(self.w).max(0.0);
        (
            Rect::new(self.right() - w, self.y, w, self.h),
            Rect::new(self.x, self.y, (self.w - w - gap).max(0.0), self.h),
        )
    }
    pub fn with_w(&self, w: f32) -> Rect {
        Rect::new(self.x, self.y, w, self.h)
    }
    pub fn offset(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitting() {
        let r = Rect::new(0.0, 0.0, 100.0, 50.0);
        let (a, b) = r.split_left(30.0, 10.0);
        assert_eq!(a.w, 30.0);
        assert_eq!(b.x, 40.0);
        assert_eq!(b.w, 60.0);
        let (right, rest) = r.split_right(30.0, 10.0);
        assert_eq!((right.x, rest.w), (70.0, 60.0));
        assert!(r.contains(99.9, 49.9) && !r.contains(100.0, 0.0));
        assert_eq!(
            r.clip(&Rect::new(90.0, 40.0, 50.0, 50.0)),
            Rect::new(90.0, 40.0, 10.0, 10.0)
        );
    }
}
