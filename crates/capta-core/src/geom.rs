//! Points and rectangles in physical pixels on the virtual desktop.
//!
//! Coordinates can be negative when a monitor sits left of or above the main
//! one. Rectangles are half-open: a pixel `(x, y)` is inside when
//! `left <= x < right` and `top <= y < bottom`.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }

    /// A rectangle of `width` by `height` pixels whose top-left pixel is `origin`.
    pub const fn at(origin: Point, width: i32, height: i32) -> Self {
        Self::new(origin.x, origin.y, origin.x + width, origin.y + height)
    }

    /// The smallest rectangle holding both pixels, in any order. Both corner
    /// pixels are inside it, so the same point twice gives a 1 x 1 rectangle.
    pub fn spanning(a: Point, b: Point) -> Self {
        Self::new(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x) + 1, a.y.max(b.y) + 1)
    }

    pub const fn width(&self) -> i32 {
        self.right - self.left
    }

    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub const fn top_left(&self) -> Point {
        Point::new(self.left, self.top)
    }

    pub const fn center(&self) -> Point {
        Point::new(self.left + self.width() / 2, self.top + self.height() / 2)
    }

    pub const fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    pub const fn contains(&self, p: Point) -> bool {
        p.x >= self.left && p.x < self.right && p.y >= self.top && p.y < self.bottom
    }

    /// Whether `inner` lies wholly inside this rectangle.
    pub const fn encloses(&self, inner: &Rect) -> bool {
        inner.left >= self.left && inner.top >= self.top && inner.right <= self.right && inner.bottom <= self.bottom
    }

    /// The shared area, or `None` when the rectangles do not overlap.
    pub fn intersect(&self, other: &Rect) -> Option<Rect> {
        let r = Rect::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        );
        (!r.is_empty()).then_some(r)
    }

    /// The smallest rectangle covering both.
    #[must_use]
    pub fn union(&self, other: &Rect) -> Rect {
        Rect::new(
            self.left.min(other.left),
            self.top.min(other.top),
            self.right.max(other.right),
            self.bottom.max(other.bottom),
        )
    }

    /// Grow every edge outwards by `d`, or shrink it when `d` is negative.
    #[must_use]
    pub const fn inflate(&self, d: i32) -> Rect {
        Rect::new(self.left - d, self.top - d, self.right + d, self.bottom + d)
    }

    #[must_use]
    pub const fn offset(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(self.left + dx, self.top + dy, self.right + dx, self.bottom + dy)
    }

    /// The parts of this rectangle outside `hole`: up to four rectangles that do
    /// not overlap each other. Used to repaint only what changed.
    pub fn subtract(&self, hole: &Rect) -> Vec<Rect> {
        let Some(h) = self.intersect(hole) else {
            return if self.is_empty() { Vec::new() } else { vec![*self] };
        };
        let pieces = [
            Rect::new(self.left, self.top, self.right, h.top),
            Rect::new(self.left, h.bottom, self.right, self.bottom),
            Rect::new(self.left, h.top, h.left, h.bottom),
            Rect::new(h.right, h.top, self.right, h.bottom),
        ];
        pieces.into_iter().filter(|r| !r.is_empty()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(rects: &[Rect]) -> i64 {
        rects.iter().map(|r| i64::from(r.width()) * i64::from(r.height())).sum()
    }

    #[test]
    fn spanning_includes_both_corner_pixels_in_any_order() {
        let r = Rect::new(-20, -10, 31, 6);
        assert_eq!(Rect::spanning(Point::new(-20, -10), Point::new(30, 5)), r);
        assert_eq!(Rect::spanning(Point::new(30, 5), Point::new(-20, -10)), r);
        assert_eq!(Rect::spanning(Point::new(30, -10), Point::new(-20, 5)), r);
        assert_eq!(Rect::spanning(Point::new(-3, -3), Point::new(-3, -3)), Rect::new(-3, -3, -2, -2));
    }

    #[test]
    fn contains_is_half_open() {
        let r = Rect::new(-10, -10, 10, 10);
        assert!(r.contains(Point::new(-10, -10)));
        assert!(r.contains(Point::new(9, 9)));
        assert!(!r.contains(Point::new(10, 0)));
        assert!(!r.contains(Point::new(0, 10)));
    }

    #[test]
    fn intersect_and_union_with_negative_coordinates() {
        let a = Rect::new(-1920, 0, 0, 1080);
        let b = Rect::new(-100, -50, 100, 50);
        assert_eq!(a.intersect(&b), Some(Rect::new(-100, 0, 0, 50)));
        assert_eq!(a.union(&b), Rect::new(-1920, -50, 100, 1080));
        // Touching edges do not overlap.
        assert_eq!(a.intersect(&Rect::new(0, 0, 10, 10)), None);
    }

    #[test]
    fn subtract_covers_exactly_the_remaining_area() {
        let outer = Rect::new(-10, -10, 10, 10);
        let pieces = outer.subtract(&Rect::new(-2, -3, 4, 5));
        assert_eq!(pieces.len(), 4);
        assert_eq!(area(&pieces), 400 - 6 * 8);
        for (i, a) in pieces.iter().enumerate() {
            assert!(outer.encloses(a));
            for b in &pieces[i + 1..] {
                assert_eq!(a.intersect(b), None, "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn subtract_edge_cases() {
        let r = Rect::new(0, 0, 10, 10);
        assert_eq!(r.subtract(&Rect::new(20, 20, 30, 30)), vec![r], "no overlap keeps it whole");
        assert!(r.subtract(&Rect::new(-1, -1, 11, 11)).is_empty(), "a covering hole leaves nothing");
        assert_eq!(r.subtract(&Rect::new(0, 0, 10, 4)), vec![Rect::new(0, 4, 10, 10)]);
        assert!(Rect::new(5, 5, 5, 9).subtract(&r).is_empty(), "empty stays empty");
    }
}
