//! The lines of arrows, and of notes to what they point at. A pen bends them.

use serde::{Deserialize, Serialize};

use super::document::{Style, round, span};
use crate::geom::{Point, Rect};

/// How many straight pieces stand for a bent line, close enough to find it and
/// to outline it.
const PIECES: u8 = 16;
/// How far beside the middle a bent arrow aims: a part of its length, and at
/// most so many pixels. The line itself passes at half of that.
const BOW: (f64, f64) = (0.2, 60.0);
/// A note's line leaves its side at least this far from the corners.
const CORNER: i32 = 16;
/// The space between a note and the line that a pen draws from it.
const GAP: i32 = 2;

/// Which way an arrow bends, seen along its direction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Bend {
    #[default]
    Straight,
    Left,
    Right,
}

/// A line that leaves `from` towards `by` and reaches `to` from there: a
/// quadratic curve, or a straight line if `by` lies in the middle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub from: Point,
    pub by: Point,
    pub to: Point,
}

impl Bend {
    /// The way to bend so that the arrow rises and stays in `room`. If it
    /// cannot rise it dips, and if it cannot do that either it is straight.
    /// One that goes nearly straight up or down keeps bending as it does, or
    /// it would flip with every movement of the hand.
    pub(super) fn within(self, from: Point, to: Point, room: Rect) -> Bend {
        let (dx, dy) = (to.x - from.x, to.y - from.y);
        let rising = if dx < 0 { Bend::Right } else { Bend::Left };
        let steep = dx.abs() < dy.abs() / 4;
        let first = if steep && self != Bend::Straight { self } else { rising };
        let other = if first == Bend::Left { Bend::Right } else { Bend::Left };
        let fits = |bend: &Bend| room.encloses(&Line::arrow(from, to, *bend).bounds());
        [first, other].into_iter().find(fits).unwrap_or(Bend::Straight)
    }
}

impl Line {
    pub(super) fn arrow(from: Point, to: Point, bend: Bend) -> Line {
        let (dx, dy) = (f64::from(to.x - from.x), f64::from(to.y - from.y));
        let side = match bend {
            Bend::Straight => 0.0,
            Bend::Left => -1.0,
            Bend::Right => 1.0,
        };
        let out = side * BOW.0.min(BOW.1 / dx.hypot(dy).max(1.0));
        let middle = |a: i32, b: i32| f64::from(a) + f64::from(b - a) / 2.0;
        let by = Point::new(round(middle(from.x, to.x) - dy * out), round(middle(from.y, to.y) + dx * out));
        Line { from, by, to }
    }

    /// The line from a note to its tip. It leaves the side that the tip lies
    /// furthest beyond. `None` for a tip on the note itself.
    pub(super) fn leader(area: Rect, tip: Point, style: Style) -> Option<Line> {
        // From near the tip, but leaning towards the middle of the side.
        let lean = if style == Style::Pen { 0.4 } else { 0.55 };
        let foot = |tip: i32, low: i32, high: i32| {
            let (middle, keep) = (low + (high - low) / 2, CORNER.min((high - low) / 2));
            round(f64::from(middle) + f64::from(tip - middle) * lean).clamp(low + keep, high - keep)
        };
        let (x, y) = (foot(tip.x, area.left, area.right), foot(tip.y, area.top, area.bottom));
        let sides = [
            (area.top - tip.y, Point::new(x, area.top), (0, -1)),
            (tip.x - area.right, Point::new(area.right, y), (1, 0)),
            (tip.y - area.bottom, Point::new(x, area.bottom), (0, 1)),
            (area.left - tip.x, Point::new(area.left, y), (-1, 0)),
        ];
        let (beyond, foot, out) = sides.into_iter().max_by_key(|(beyond, ..)| *beyond)?;
        if beyond <= 0 {
            return None;
        }
        if style == Style::Solid {
            return Some(Line::arrow(foot, tip, Bend::Straight));
        }
        // It sets off square to the side, but no further than the tip is.
        let along = |by: i32| Point::new(foot.x + out.0 * by, foot.y + out.1 * by);
        let from = along(GAP.min(beyond));
        let length = f64::from(tip.x - from.x).hypot(f64::from(tip.y - from.y));
        Some(Line { from, by: along((GAP + round(length * 0.55)).min(beyond)), to: tip })
    }

    /// Points along the line, from one end to the other.
    pub fn points(&self) -> impl Iterator<Item = (f64, f64)> {
        let Line { from, by, to } = *self;
        (0..=PIECES).map(move |i| {
            let t = f64::from(i) / f64::from(PIECES);
            let part = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
            let axis = |v: [i32; 3]| part.iter().zip(v).map(|(part, v)| part * f64::from(v)).sum();
            (axis([from.x, by.x, to.x]), axis([from.y, by.y, to.y]))
        })
    }

    /// The rectangle around the line. It can be empty.
    pub fn bounds(&self) -> Rect {
        let near = |(x, y)| Point::new(round(x), round(y));
        self.points().map(near).fold(span(self.from, self.to), |all, p| all.union(&span(p, p)))
    }

    /// How far `p` is from the line.
    pub(super) fn distance(&self, p: Point) -> f64 {
        let points: Vec<_> = self.points().collect();
        let nearest = points.array_windows().map(|[a, b]| distance((f64::from(p.x), f64::from(p.y)), *a, *b));
        nearest.fold(f64::INFINITY, f64::min)
    }
}

/// From `p` to the nearest point of the straight line from `a` to `b`.
fn distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let ((px, py), (dx, dy)) = ((p.0 - a.0, p.1 - a.1), (b.0 - a.0, b.1 - a.1));
    let length = dx * dx + dy * dy;
    let along = if length > 0.0 { ((px * dx + py * dy) / length).clamp(0.0, 1.0) } else { 0.0 };
    (px - along * dx).hypot(py - along * dy)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(x: i32, y: i32) -> Point {
        Point::new(x, y)
    }

    #[test]
    fn a_bent_arrow_bows_out_and_is_found_there() {
        let line = Line::arrow(at(0, 0), at(200, 0), Bend::Left);
        assert_eq!(line.bounds(), Rect::new(0, -20, 200, 0), "a tenth of its length, upwards");
        assert!(line.distance(at(100, -20)) < 0.5 && line.distance(at(100, 0)) > 15.0);
        assert!(line.distance(at(0, 0)) < 0.5 && line.distance(at(200, 0)) < 0.5);
        let long = Line::arrow(at(0, 0), at(3000, 0), Bend::Right);
        assert_eq!(long.bounds(), Rect::new(0, 0, 3000, 30), "but no further than this");
        let straight = Line::arrow(at(10, 10), at(50, 90), Bend::Straight);
        assert_eq!((straight.by, straight.bounds()), (at(30, 50), Rect::new(10, 10, 50, 90)));
        assert!(Line::arrow(at(5, 5), at(5, 5), Bend::Left).distance(at(5, 9)) - 4.0 < 1e-9, "without any length");
    }

    #[test]
    fn an_arrow_rises_unless_that_takes_it_out_of_the_room() {
        let room = Rect::new(0, 0, 400, 300);
        let bend = |from, to| Bend::Straight.within(from, to, room);
        assert_eq!(bend(at(50, 200), at(350, 200)), Bend::Left);
        assert_eq!(bend(at(350, 200), at(50, 200)), Bend::Right, "up as well, seen the other way");
        assert_eq!(bend(at(50, 5), at(350, 5)), Bend::Right, "down, along the upper edge");
        let low = Rect::new(0, 0, 400, 20);
        assert_eq!(Bend::Straight.within(at(50, 10), at(350, 10), low), Bend::Straight);
        // Straight down, with a hand that is not quite steady.
        for x in [198, 200, 203] {
            assert_eq!(Bend::Left.within(at(200, 50), at(x, 250), room), Bend::Left);
            assert_eq!(Bend::Right.within(at(200, 50), at(x, 250), room), Bend::Right);
        }
    }

    #[test]
    fn a_notes_line_stays_between_the_note_and_its_tip() {
        let area = Rect::new(100, 100, 260, 150);
        for style in [Style::Pen, Style::Solid] {
            for tip in (-20..400).step_by(7).flat_map(|x| (-60..400).step_by(9).map(move |y| at(x, y))) {
                let Some(line) = Line::leader(area, tip, style) else {
                    assert!(area.inflate(1).contains(tip), "no line to {tip:?}");
                    continue;
                };
                assert_eq!(line.to, tip);
                assert!(area.union(&span(tip, tip)).encloses(&line.bounds()), "{style:?} to {tip:?}: {line:?}");
                assert!(!area.inflate(-1).contains(line.from) && area.inflate(GAP + 1).contains(line.from));
            }
            assert_eq!(Line::leader(area, at(150, 120), style), None);
        }
        // It leaves square to the side, and then turns.
        let line = Line::leader(area, at(240, 300), Style::Pen).expect("a line");
        assert_eq!((line.from, line.by.x), (at(204, 152), 204), "out of the lower side");
        assert!(line.by.y > line.from.y && line.by.y < 300);
    }
}
