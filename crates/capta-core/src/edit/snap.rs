//! Lining things up: a dragged picture jumps to the edges of the others when
//! it comes close, and a sticker lines up with other stickers.

use super::document::GAP;
use crate::geom::{Point, Rect};

/// A line to show where something snapped, from one end to the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Guide {
    pub from: Point,
    pub to: Point,
}

/// A place to snap to along one axis, and what it belongs to.
#[derive(Clone, Copy)]
struct Line {
    at: i32,
    /// The extent of its owner along the other axis, for the guide.
    low: i32,
    high: i32,
}

pub struct Snap {
    /// Edges, middles, and the usual gap beside each picture.
    x: Vec<Line>,
    y: Vec<Line>,
    reach: i32,
}

impl Snap {
    pub fn new(others: &[Rect], reach: i32) -> Snap {
        let lines = |a: i32, b: i32, low: i32, high: i32| [a, b, a - GAP, b + GAP].map(|at| Line { at, low, high });
        Snap {
            x: others.iter().flat_map(|r| lines(r.left, r.right, r.top, r.bottom)).collect(),
            y: others.iter().flat_map(|r| lines(r.top, r.bottom, r.left, r.right)).collect(),
            reach,
        }
    }

    /// The nearest line within reach of any of `edges`, and how far to move.
    fn nearest(lines: &[Line], edges: [i32; 2], reach: i32) -> Option<(i32, Line)> {
        let mut best: Option<(i32, Line)> = None;
        for line in lines {
            for edge in edges {
                let by = line.at - edge;
                if by.abs() <= reach && best.is_none_or(|(b, _)| by.abs() < b.abs()) {
                    best = Some((by, *line));
                }
            }
        }
        best
    }

    /// How far to move `r` so its edges line up, with guides to show it.
    pub fn rect(&self, r: Rect) -> ((i32, i32), Vec<Guide>) {
        let x = Snap::nearest(&self.x, [r.left, r.right], self.reach);
        let y = Snap::nearest(&self.y, [r.top, r.bottom], self.reach);
        let (dx, dy) = (x.map_or(0, |(by, _)| by), y.map_or(0, |(by, _)| by));
        let r = r.offset(dx, dy);
        ((dx, dy), guides(x.map(|(_, l)| l), y.map(|(_, l)| l), r))
    }

    /// Move a single corner or side onto a line.
    pub fn point(&self, p: Point) -> (Point, Vec<Guide>) {
        let x = Snap::nearest(&self.x, [p.x, p.x], self.reach);
        let y = Snap::nearest(&self.y, [p.y, p.y], self.reach);
        let p = Point::new(p.x + x.map_or(0, |(by, _)| by), p.y + y.map_or(0, |(by, _)| by));
        (p, guides(x.map(|(_, l)| l), y.map(|(_, l)| l), Rect::at(p, 0, 0)))
    }

    /// Line `p` up with the nearest of `others`, across or down.
    pub fn points(others: &[Point], reach: i32, p: Point) -> (Point, Vec<Guide>) {
        let snap = Snap {
            x: others.iter().map(|o| Line { at: o.x, low: o.y, high: o.y }).collect(),
            y: others.iter().map(|o| Line { at: o.y, low: o.x, high: o.x }).collect(),
            reach,
        };
        snap.point(p)
    }
}

fn guides(x: Option<Line>, y: Option<Line>, r: Rect) -> Vec<Guide> {
    let down =
        x.map(|l| Guide { from: Point::new(l.at, l.low.min(r.top)), to: Point::new(l.at, l.high.max(r.bottom)) });
    let across =
        y.map(|l| Guide { from: Point::new(l.low.min(r.left), l.at), to: Point::new(l.high.max(r.right), l.at) });
    down.into_iter().chain(across).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_snaps_to_edges_and_to_the_usual_gap() {
        let snap = Snap::new(&[Rect::new(0, 0, 400, 300)], 6);
        let (by, guides) = snap.rect(Rect::new(404, -3, 500, 90));
        assert_eq!(by, (-4, 3), "its left side to the other's right, and the tops together");
        assert_eq!(
            guides,
            [
                Guide { from: Point::new(400, 0), to: Point::new(400, 300) },
                Guide { from: Point::new(0, 0), to: Point::new(496, 0) }
            ]
        );
        assert_eq!(snap.rect(Rect::new(412, 50, 500, 90)).0, (4, 0), "16 px apart, as pasted");
        assert_eq!(snap.rect(Rect::new(408, 50, 500, 90)).0, (0, 0), "neither is close");
        // Equal widths: the right side snaps even when the left does not.
        assert_eq!(snap.point(Point::new(397, 700)).0, Point::new(400, 700));
    }

    #[test]
    fn stickers_line_up() {
        let others = [Point::new(20, 100), Point::new(24, 200)];
        assert_eq!(Snap::points(&others, 4, Point::new(23, 300)).0, Point::new(24, 300));
        assert_eq!(Snap::points(&others, 4, Point::new(60, 102)).0, Point::new(60, 100));
        assert!(Snap::points(&others, 4, Point::new(60, 150)).1.is_empty());
    }
}
