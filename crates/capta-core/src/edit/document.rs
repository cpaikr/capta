//! What an edited image consists of, and the rules for changing it.
//!
//! Coordinates count pixels of the finished image and mark the lines between
//! pixels, so a rectangle from 0 to 10 covers pixels 0 to 9. They can be
//! negative: pasting or drawing left of or above the first picture moves the
//! canvas's edge, not everything else.
//!
//! Pictures lie below all marks. A black-out can therefore never end up under
//! a picture, and pasting never covers a mark.

use serde::{Deserialize, Serialize};

use crate::geom::{Point, Rect};

/// Space left between a pasted picture and what is already there.
pub const GAP: i32 = 16;
/// The seam a cut-out leaves when it is shown.
pub const TEAR: i32 = 14;
/// A mark may stick out of the pictures by this much and be clipped, so a box
/// drawn along an edge does not add a thin white strip.
const SLACK: i32 = 8;
/// White space around a mark that does make the canvas grow.
const MARGIN: i32 = 8;
/// Space between a balloon's edge and its text.
pub const PADDING: i32 = 12;
/// Text wraps here until the balloon's width is set by hand.
pub const MAX_LINE: i32 = 320;
/// The narrowest a balloon's text can be made.
pub const MIN_LINE: i32 = 40;

/// Which stored image a picture shows. The first capture is 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImageId(pub u32);

/// An opaque colour, `0xRRGGBB`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Color(pub u32);

/// A screenshot or pasted image.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    pub image: ImageId,
    /// Where the whole image lies, including any part trimmed away. A size
    /// other than the image's own means it is shown scaled.
    pub place: Rect,
    /// The part that is visible, inside `place`.
    pub clip: Rect,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub shape: Shape,
    pub color: Color,
    /// Line width of a box or arrow, diameter of a sticker, or text size of a
    /// balloon. The other shapes ignore it.
    pub size: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    Box {
        area: Rect,
    },
    /// The head is at `to`.
    Arrow {
        from: Point,
        to: Point,
    },
    Sticker {
        at: Point,
        label: Label,
    },
    Balloon {
        area: Rect,
        /// What it points at. Without it, this is a plain text box.
        tip: Option<Point>,
        text: String,
        /// Line length set by hand; otherwise the balloon follows its text.
        line: Option<i32>,
    },
    Highlight {
        area: Rect,
    },
    Redact {
        area: Rect,
        cover: Cover,
    },
    /// The seam where rows (or columns) were cut out.
    Tear {
        area: Rect,
        axis: Axis,
    },
}

/// What a sticker shows. Numbers and letters count up in the order the
/// stickers were placed, so deleting 2 turns 3 into 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Label {
    Number,
    Letter,
    Check,
}

/// How a black-out hides what is under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cover {
    Black,
    Pixelate,
    Blur,
}

/// What a cut-out removes: rows across the image, or columns down it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Axis {
    Rows,
    Columns,
}

/// Something that can be selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Picture(usize),
    Mark(usize),
}

/// The image being edited. It is small and is copied whole for undo; the
/// pixels are kept elsewhere and never change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    /// The part that is copied and saved. Uncovered parts of it are white.
    pub canvas: Rect,
    /// Bottom to top.
    pub pictures: Vec<Picture>,
    /// Bottom to top, all above the pictures.
    pub marks: Vec<Mark>,
    /// What the first number sticker shows.
    pub first_number: i32,
    /// A thin line around the canvas.
    pub border: bool,
}

impl Picture {
    /// `rect` of the finished image after the picture's visible part moves or
    /// scales from `from` to `to`.
    fn mapped(rect: Rect, from: Rect, to: Rect) -> Rect {
        let a = map(rect.top_left(), from, to);
        let b = map(Point::new(rect.right, rect.bottom), from, to);
        Rect::new(a.x, a.y, b.x, b.y)
    }

    /// Move and scale the picture so its visible part fills `to`.
    #[must_use]
    pub fn fitted(&self, to: Rect) -> Picture {
        Picture { image: self.image, place: Picture::mapped(self.place, self.clip, to), clip: to }
    }
}

/// Where `p` lands when `from` is moved and scaled onto `to`.
fn map(p: Point, from: Rect, to: Rect) -> Point {
    let axis = |v: i32, f0: i32, f1: i32, t0: i32, t1: i32| {
        if f1 - f0 == t1 - t0 {
            return v - f0 + t0; // exact when only moved
        }
        let scale = f64::from(t1 - t0) / f64::from((f1 - f0).max(1));
        round(f64::from(t0) + f64::from(v - f0) * scale)
    };
    Point::new(axis(p.x, from.left, from.right, to.left, to.right), axis(p.y, from.top, from.bottom, to.top, to.bottom))
}

/// The nearest whole pixel.
#[expect(clippy::cast_possible_truncation, reason = "clamped to what fits")]
pub fn round(v: f64) -> i32 {
    v.round().clamp(-1e9, 1e9) as i32
}

impl Mark {
    /// The rectangle a rectangular mark covers.
    pub const fn area(&self) -> Option<Rect> {
        match self.shape {
            Shape::Box { area }
            | Shape::Balloon { area, .. }
            | Shape::Highlight { area }
            | Shape::Redact { area, .. }
            | Shape::Tear { area, .. } => Some(area),
            Shape::Arrow { .. } | Shape::Sticker { .. } => None,
        }
    }

    /// Every pixel the mark may draw on, shadows included.
    pub fn bounds(&self) -> Rect {
        match &self.shape {
            Shape::Box { area } => area.inflate(self.size / 2 + 2),
            Shape::Arrow { from, to } => span(*from, *to).inflate(self.size * 2 + 2),
            Shape::Sticker { at, .. } => Rect::new(at.x, at.y, at.x, at.y).inflate(self.size * 3 / 4 + 8),
            Shape::Balloon { area, tip, .. } => tip.map_or(*area, |t| area.union(&span(t, t))).inflate(18),
            Shape::Highlight { area } | Shape::Redact { area, .. } | Shape::Tear { area, .. } => *area,
        }
    }

    /// What must stay on the canvas for the mark to be readable, or `None`
    /// for marks that only colour what is under them.
    fn extent(&self) -> Option<Rect> {
        match &self.shape {
            Shape::Box { area } => Some(area.inflate(self.size / 2)),
            Shape::Arrow { from, to } => Some(span(*from, *to).inflate(self.size)),
            Shape::Sticker { at, .. } => Some(Rect::new(at.x, at.y, at.x, at.y).inflate(self.size / 2 + 2)),
            Shape::Balloon { area, tip, .. } => Some(tip.map_or(*area, |t| area.union(&span(t, t))).inflate(1)),
            Shape::Highlight { .. } | Shape::Redact { .. } | Shape::Tear { .. } => None,
        }
    }

    pub fn shift(&mut self, dx: i32, dy: i32) {
        let point = |p: &mut Point| *p = Point::new(p.x + dx, p.y + dy);
        match &mut self.shape {
            Shape::Arrow { from, to } => {
                point(from);
                point(to);
            }
            Shape::Sticker { at, .. } => point(at),
            Shape::Balloon { area, tip, .. } => {
                *area = area.offset(dx, dy);
                if let Some(tip) = tip {
                    point(tip);
                }
            }
            Shape::Box { area } | Shape::Highlight { area } | Shape::Redact { area, .. } | Shape::Tear { area, .. } => {
                *area = area.offset(dx, dy);
            }
        }
    }

    /// Follow a picture whose visible part goes from `from` to `to`, if the
    /// mark lies on it according to `on`. Each end of an arrow or balloon
    /// follows what it is on. Rectangles scale with the picture; stickers and
    /// text keep their size. Black-outs are split instead, see `move_cover`.
    fn follow(&mut self, from: Rect, to: Rect, on: impl Fn(Point) -> Option<bool>) {
        let moved = |p: Point| map(p, from, to);
        // Whether each of two ends moves. One that lies on no picture goes
        // along with the other.
        let ends = |a: Point, b: Point| match (on(a), on(b)) {
            (Some(a), Some(b)) => (a, b),
            (Some(a), None) => (a, a),
            (None, Some(b)) => (b, b),
            (None, None) => (false, false),
        };
        match &mut self.shape {
            Shape::Box { area } | Shape::Highlight { area } | Shape::Tear { area, .. } => {
                if on(area.center()) == Some(true) {
                    *area = Picture::mapped(*area, from, to);
                }
            }
            Shape::Arrow { from: tail, to: head } => {
                let (a, b) = ends(*tail, *head);
                if a {
                    *tail = moved(*tail);
                }
                if b {
                    *head = moved(*head);
                }
            }
            Shape::Sticker { at, .. } => {
                if on(*at) == Some(true) {
                    *at = moved(*at);
                }
            }
            Shape::Balloon { area, tip, .. } => {
                let mid = area.center();
                let (body, point) = ends(mid, tip.unwrap_or(mid));
                if body {
                    // Beside what it points at, at the same distance as before.
                    let (old, new) = tip.map_or((mid, moved(mid)), |t| (t, moved(t)));
                    *area = area.offset(new.x - old.x, new.y - old.y);
                }
                if point {
                    *tip = tip.map(moved);
                }
            }
            Shape::Redact { .. } => {}
        }
    }
}

/// The rectangle between two points, in any order. It can be empty.
pub fn span(a: Point, b: Point) -> Rect {
    Rect::new(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))
}

impl Document {
    /// An empty document. The first picture added gives it a size.
    pub const fn new() -> Document {
        Document {
            canvas: Rect::new(0, 0, 0, 0),
            pictures: Vec::new(),
            marks: Vec::new(),
            first_number: 1,
            border: false,
        }
    }

    /// The text on each sticker, by mark; `None` for everything else and for
    /// check marks, which are drawn.
    pub fn labels(&self) -> Vec<Option<String>> {
        let (mut number, mut letter) = (self.first_number, 0_u32);
        let text = |mark: &Mark| match mark.shape {
            Shape::Sticker { label: Label::Number, .. } => {
                number += 1;
                Some((number - 1).to_string())
            }
            Shape::Sticker { label: Label::Letter, .. } => {
                letter += 1;
                Some(letters(letter - 1))
            }
            _ => None,
        };
        self.marks.iter().map(text).collect()
    }

    /// The canvas that just holds the pictures, and the marks that stick out
    /// of them. `None` without pictures.
    fn content(&self) -> Option<Rect> {
        let pictures = self.pictures.iter().map(|p| p.clip).reduce(|a, b| a.union(&b))?;
        let mut all = pictures;
        for extent in self.marks.iter().filter_map(Mark::extent) {
            all = all.union(&grown(pictures, extent));
        }
        Some(all)
    }

    /// Whether the canvas just holds its content. If so it keeps doing that
    /// when things move; a cropped canvas only grows for what is changed.
    fn is_tight(&self) -> bool {
        self.pictures.is_empty() || self.content() == Some(self.canvas)
    }

    /// Bring the canvas up to date after changing `items` of `before`.
    pub(super) fn settle(&mut self, before: &Document, items: &[Item]) {
        if before.is_tight() {
            if let Some(content) = self.content() {
                self.canvas = content;
            }
            return;
        }
        self.canvas = before.canvas;
        for item in items {
            self.canvas = match *item {
                Item::Picture(i) => self.pictures.get(i).map_or(self.canvas, |p| self.canvas.union(&p.clip)),
                Item::Mark(i) => {
                    let extent = self.marks.get(i).and_then(Mark::extent);
                    extent.map_or(self.canvas, |e| self.canvas.union(&grown(self.canvas, e)))
                }
            };
        }
    }

    /// Add a picture of `width` by `height` below what is there, on top of the
    /// other pictures. Returns its place in the list.
    pub(super) fn add_picture(&mut self, image: ImageId, width: i32, height: i32) -> usize {
        let before = self.clone();
        let at = if self.canvas.is_empty() {
            Point::default()
        } else {
            Point::new(self.canvas.left, self.canvas.bottom + GAP)
        };
        let place = Rect::at(at, width, height);
        self.pictures.push(Picture { image, place, clip: place });
        let index = self.pictures.len() - 1;
        self.settle(&before, &[Item::Picture(index)]);
        index
    }

    /// Move or scale a picture so its visible part fills `to`. What is marked
    /// on it goes with it, so a black-out stays over what it hides.
    pub(super) fn fit_picture(&mut self, index: usize, to: Rect) {
        let from = self.pictures[index].clip;
        let mut marks = Vec::with_capacity(self.marks.len());
        for mut mark in std::mem::take(&mut self.marks) {
            if let Shape::Redact { area, cover } = mark.shape {
                let covers = self.move_cover(area, index, to).into_iter();
                marks.extend(covers.map(|area| Mark { shape: Shape::Redact { area, cover }, ..mark.clone() }));
            } else {
                mark.follow(from, to, |p| self.picture_at(p).map(|i| i == index));
                marks.push(mark);
            }
        }
        self.marks = marks;
        self.pictures[index] = self.pictures[index].fitted(to);
    }

    /// What a black-out of `area` becomes when a picture goes to `to`: the
    /// part over the picture moves along and the rest stays.
    fn move_cover(&self, area: Rect, picture: usize, to: Rect) -> Vec<Rect> {
        let from = self.pictures[picture].clip;
        let Some(over) = area.intersect(&from) else { return vec![area] };
        let shared = self.pictures.iter().enumerate().any(|(i, p)| i != picture && p.clip.intersect(&over).is_some());
        // Where pictures overlap, both keep the cover: too much black is
        // better than too little.
        let mut covers = if shared { vec![area] } else { area.subtract(&from) };
        let scaled = from.width() != to.width() || from.height() != to.height();
        // Rounding must never uncover a row of pixels.
        covers.push(Picture::mapped(over, from, to).inflate(i32::from(scaled)));
        covers
    }

    pub fn picture_at(&self, at: Point) -> Option<usize> {
        self.pictures.iter().rposition(|p| p.clip.contains(at))
    }

    /// Keep only `area`. What lies outside is dropped, not hidden, so pasting
    /// something there later cannot bring it back.
    pub(super) fn crop(&mut self, area: Rect) {
        let Some(area) = self.canvas.intersect(&area) else { return };
        self.canvas = area;
        self.pictures.retain_mut(|p| p.clip.intersect(&area).map(|clip| p.clip = clip).is_some());
        self.marks.retain_mut(|m| match &mut m.shape {
            Shape::Highlight { area: a } | Shape::Redact { area: a, .. } | Shape::Tear { area: a, .. } => {
                a.intersect(&area).map(|inside| *a = inside).is_some()
            }
            _ => m.bounds().intersect(&area).is_some(),
        });
    }

    /// Take out the rows or columns from `from` to `to` and close the gap,
    /// leaving a visible seam if `tear` is set.
    pub(super) fn cut_out(&mut self, axis: Axis, from: i32, to: i32, tear: bool) {
        let c = self.canvas;
        let (low, high) = match axis {
            Axis::Rows => (c.top, c.bottom),
            Axis::Columns => (c.left, c.right),
        };
        let (from, to) = (from.max(low), to.min(high));
        // Something must be left on at least one side.
        if from >= to || (from == low && to == high) {
            return;
        }
        // At the edge of the image there is nothing on the far side to join.
        let seam = if tear && from > low && to < high { TEAR } else { 0 };
        let cut = Cut { axis, from, to, close: to - from - seam };

        let mut pictures = Vec::with_capacity(self.pictures.len() + 1);
        for p in &self.pictures {
            for (side, shift) in [(cut.before(p.clip), 0), (cut.after(p.clip), cut.close)] {
                if side.is_empty() {
                    continue;
                }
                let (dx, dy) = cut.along(-shift);
                pictures.push(Picture { image: p.image, place: p.place.offset(dx, dy), clip: side.offset(dx, dy) });
            }
        }
        self.pictures = pictures;
        self.marks.retain_mut(|m| cut.apply(m));
        self.canvas = cut.rect(c);
        if seam > 0 {
            let area = match axis {
                Axis::Rows => Rect::new(c.left, from, c.right, from + seam),
                Axis::Columns => Rect::new(from, c.top, from + seam, c.bottom),
            };
            let shape = Shape::Tear { area, axis };
            // Under the other marks, which may cross it.
            self.marks.insert(0, Mark { shape, color: Color(0x009E_9E9E), size: 0 });
        }
    }

    /// Give every balloon the size its text needs. `measure` returns the size
    /// of a text wrapped at a line length.
    pub(super) fn fit_balloons(&mut self, mut measure: impl FnMut(&str, i32, i32) -> (i32, i32)) {
        for mark in &mut self.marks {
            let size = mark.size;
            let Shape::Balloon { area, tip, text, line } = &mut mark.shape else { continue };
            let (w, h) = measure(text, size, line.unwrap_or(MAX_LINE));
            let width = line.unwrap_or(w.max(size)) + 2 * PADDING;
            *area = resized(*area, *tip, width, h + 2 * PADDING);
        }
    }
}

impl Default for Document {
    fn default() -> Document {
        Document::new()
    }
}

/// A balloon's area at a new size. It grows away from what it points at; a
/// text box grows to the right and down, as text does.
fn resized(area: Rect, tip: Option<Point>, width: i32, height: i32) -> Rect {
    let mid = area.center();
    let left = if tip.is_some_and(|t| t.x > mid.x) { area.right - width } else { area.left };
    let top = if tip.is_some_and(|t| t.y > mid.y) { area.bottom - height } else { area.top };
    Rect::at(Point::new(left, top), width, height)
}

/// `inner` with every side moved out to give `extent` room, where that sticks
/// out by more than the slack.
fn grown(inner: Rect, extent: Rect) -> Rect {
    let mut out = inner;
    if extent.left < inner.left - SLACK {
        out.left = extent.left - MARGIN;
    }
    if extent.top < inner.top - SLACK {
        out.top = extent.top - MARGIN;
    }
    if extent.right > inner.right + SLACK {
        out.right = extent.right + MARGIN;
    }
    if extent.bottom > inner.bottom + SLACK {
        out.bottom = extent.bottom + MARGIN;
    }
    out
}

/// A cut-out: `from..to` along `axis` disappears, and what follows moves back
/// by `close`.
#[derive(Clone, Copy)]
struct Cut {
    axis: Axis,
    from: i32,
    to: i32,
    close: i32,
}

impl Cut {
    const fn along(self, by: i32) -> (i32, i32) {
        match self.axis {
            Axis::Rows => (0, by),
            Axis::Columns => (by, 0),
        }
    }

    /// Where a line at `v` ends up.
    const fn line(self, v: i32) -> i32 {
        if v <= self.from {
            v
        } else if v >= self.to {
            v - self.close
        } else {
            self.from
        }
    }

    fn rect(self, r: Rect) -> Rect {
        match self.axis {
            Axis::Rows => Rect::new(r.left, self.line(r.top), r.right, self.line(r.bottom)),
            Axis::Columns => Rect::new(self.line(r.left), r.top, self.line(r.right), r.bottom),
        }
    }

    fn before(self, r: Rect) -> Rect {
        match self.axis {
            Axis::Rows => Rect { bottom: r.bottom.min(self.from), ..r },
            Axis::Columns => Rect { right: r.right.min(self.from), ..r },
        }
    }

    fn after(self, r: Rect) -> Rect {
        match self.axis {
            Axis::Rows => Rect { top: r.top.max(self.to), ..r },
            Axis::Columns => Rect { left: r.left.max(self.to), ..r },
        }
    }

    const fn position(self, p: Point) -> i32 {
        match self.axis {
            Axis::Rows => p.y,
            Axis::Columns => p.x,
        }
    }

    fn point(self, p: Point) -> Point {
        let r = self.rect(Rect::new(p.x, p.y, p.x, p.y));
        r.top_left()
    }

    /// Move a mark along with what it lies on. Returns whether it is still
    /// there: marks on the removed part go with it.
    fn apply(self, mark: &mut Mark) -> bool {
        let inside = |v: i32| v > self.from && v < self.to;
        match &mut mark.shape {
            Shape::Box { area } | Shape::Highlight { area } | Shape::Redact { area, .. } | Shape::Tear { area, .. } => {
                let gone = match self.axis {
                    Axis::Rows => area.top >= self.from && area.bottom <= self.to,
                    Axis::Columns => area.left >= self.from && area.right <= self.to,
                };
                *area = self.rect(*area);
                !gone && !area.is_empty()
            }
            Shape::Arrow { from, to } => {
                let gone = inside(self.position(*from)) && inside(self.position(*to));
                *from = self.point(*from);
                *to = self.point(*to);
                !gone
            }
            Shape::Sticker { at, .. } => {
                let gone = inside(self.position(*at));
                *at = self.point(*at);
                !gone
            }
            Shape::Balloon { area, tip, .. } => {
                let mid = area.center();
                let gone = inside(self.position(mid)) && tip.is_none_or(|t| inside(self.position(t)));
                let new = self.point(mid);
                *area = area.offset(new.x - mid.x, new.y - mid.y);
                *tip = tip.map(|t| self.point(t));
                !gone
            }
        }
    }
}

/// A, B, ... Z, AA, AB, as spreadsheet columns count.
fn letters(mut n: u32) -> String {
    let mut out = Vec::new();
    loop {
        out.push(char::from_digit(n % 26 + 10, 36).expect("a letter").to_ascii_uppercase());
        if n < 26 {
            return out.into_iter().rev().collect();
        }
        n = n / 26 - 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color(0x00E5_3935);

    fn mark(shape: Shape) -> Mark {
        Mark { shape, color: RED, size: 4 }
    }

    fn sticker(x: i32, y: i32, label: Label) -> Mark {
        Mark { shape: Shape::Sticker { at: Point::new(x, y), label }, color: RED, size: 28 }
    }

    fn redact(area: Rect) -> Mark {
        mark(Shape::Redact { area, cover: Cover::Black })
    }

    /// One 400 x 300 picture.
    fn one() -> Document {
        let mut d = Document::new();
        d.add_picture(ImageId(0), 400, 300);
        d
    }

    #[test]
    fn the_first_picture_gives_the_canvas_and_the_next_goes_below() {
        let mut d = one();
        assert_eq!(d.canvas, Rect::new(0, 0, 400, 300));
        let second = d.add_picture(ImageId(1), 500, 100);
        assert_eq!(d.pictures[second].clip, Rect::new(0, 316, 500, 416));
        assert_eq!(d.canvas, Rect::new(0, 0, 500, 416));
    }

    #[test]
    fn deleting_a_sticker_renumbers_the_ones_after_it() {
        let mut d = one();
        d.marks = vec![
            sticker(10, 10, Label::Number),
            sticker(10, 40, Label::Letter),
            sticker(10, 70, Label::Number),
            sticker(10, 100, Label::Check),
            sticker(10, 130, Label::Number),
            sticker(10, 160, Label::Letter),
        ];
        let shown = |d: &Document| d.labels().into_iter().map(Option::unwrap_or_default).collect::<Vec<_>>();
        assert_eq!(shown(&d), ["1", "A", "2", "", "3", "B"]);
        d.marks.remove(2);
        assert_eq!(shown(&d), ["1", "A", "", "2", "B"]);
        d.first_number = 7;
        assert_eq!(shown(&d), ["7", "A", "", "8", "B"]);
        assert_eq!([0, 25, 26, 51, 52, 701, 702].map(letters), ["A", "Z", "AA", "AZ", "BA", "ZZ", "AAA"]);
    }

    #[test]
    fn the_canvas_grows_for_marks_that_stick_out_but_not_for_a_line_on_the_edge() {
        let before = one();
        let mut d = before.clone();
        d.marks.push(mark(Shape::Box { area: Rect::new(0, 0, 400, 50) }));
        d.settle(&before, &[Item::Mark(0)]);
        assert_eq!(d.canvas, before.canvas, "half a line width is clipped");
        d.marks.push(sticker(-10, 100, Label::Number));
        d.settle(&before, &[Item::Mark(1)]);
        assert_eq!(d.canvas, Rect::new(-34, 0, 400, 300), "only the left side grows");
        // Covering past the edge is how one covers all of it.
        let mut covered = before.clone();
        covered.marks.push(redact(Rect::new(-50, 100, 450, 120)));
        covered.settle(&before, &[Item::Mark(0)]);
        assert_eq!(covered.canvas, before.canvas);
    }

    #[test]
    fn a_moved_picture_takes_its_marks_and_the_canvas_follows() {
        let mut d = one();
        d.add_picture(ImageId(1), 200, 100); // 0, 316 to 200, 416
        d.marks = vec![
            sticker(50, 50, Label::Number),
            redact(Rect::new(20, 330, 60, 350)),
            mark(Shape::Arrow { from: Point::new(300, 200), to: Point::new(100, 360) }),
        ];
        let before = d.clone();
        d.fit_picture(1, Rect::new(400, 0, 600, 100));
        d.settle(&before, &[Item::Picture(1)]);
        assert_eq!(d.canvas, Rect::new(0, 0, 600, 300), "no empty space left below");
        assert_eq!(d.marks[0], before.marks[0]);
        assert_eq!(d.marks[1], redact(Rect::new(420, 14, 460, 34)));
        assert_eq!(
            d.marks[2],
            mark(Shape::Arrow { from: Point::new(300, 200), to: Point::new(500, 44) }),
            "each end stays on its own picture"
        );
    }

    #[test]
    fn a_black_out_over_two_pictures_still_covers_both_after_one_moves() {
        let mut d = one();
        d.pictures.push(Picture {
            image: ImageId(1),
            place: Rect::new(400, 0, 800, 300),
            clip: Rect::new(400, 0, 800, 300),
        });
        d.canvas = Rect::new(0, 0, 800, 300);
        d.marks = vec![redact(Rect::new(350, 100, 500, 120))];
        d.fit_picture(1, Rect::new(400, 400, 800, 700));
        let areas: Vec<_> = d.marks.iter().filter_map(Mark::area).collect();
        assert_eq!(areas, [Rect::new(350, 100, 400, 120), Rect::new(400, 500, 500, 520)]);
    }

    #[test]
    fn where_pictures_overlap_a_black_out_stays_and_goes() {
        let mut d = one();
        d.pictures.push(Picture {
            image: ImageId(1),
            place: Rect::new(100, 100, 200, 200),
            clip: Rect::new(100, 100, 200, 200),
        });
        let cover = Rect::new(110, 110, 150, 130);
        d.marks = vec![redact(cover)];
        d.fit_picture(1, Rect::new(500, 100, 600, 200));
        let areas: Vec<_> = d.marks.iter().filter_map(Mark::area).collect();
        assert!(areas.contains(&cover), "the picture below is still covered: {areas:?}");
        assert!(areas.contains(&cover.offset(400, 0)), "and so is the one that moved: {areas:?}");
    }

    #[test]
    fn a_scaled_picture_scales_its_black_outs_without_uncovering_an_edge() {
        let mut d = one();
        let cover = Rect::new(33, 47, 101, 60);
        d.marks = vec![redact(cover)];
        for (w, h) in [(200, 150), (133, 100), (777, 583)] {
            let mut s = d.clone();
            s.fit_picture(0, Rect::new(0, 0, w, h));
            let area = s.marks[0].area().expect("a rectangle");
            let exact = |v: i32, to: i32, of: i32| f64::from(v) * f64::from(to) / f64::from(of);
            assert!(
                f64::from(area.left) <= exact(cover.left, w, 400)
                    && f64::from(area.right) >= exact(cover.right, w, 400)
            );
            assert!(
                f64::from(area.top) <= exact(cover.top, h, 300)
                    && f64::from(area.bottom) >= exact(cover.bottom, h, 300)
            );
        }
    }

    #[test]
    fn cropping_drops_what_is_outside_for_good() {
        let mut d = one();
        d.marks = vec![redact(Rect::new(0, 200, 400, 260)), sticker(50, 280, Label::Number)];
        d.crop(Rect::new(-50, -50, 300, 230));
        assert_eq!(d.canvas, Rect::new(0, 0, 300, 230));
        assert_eq!(d.pictures[0].clip, d.canvas);
        assert_eq!(d.pictures[0].place, Rect::new(0, 0, 400, 300), "the pixels stay where they were");
        assert_eq!(d.marks, [redact(Rect::new(0, 200, 300, 230))]);
        // The space below is free again: nothing old shows beside a new picture.
        let pasted = d.add_picture(ImageId(1), 300, 50);
        assert_eq!(d.pictures[pasted].clip, Rect::new(0, 246, 300, 296));
        assert!(d.pictures.iter().take(pasted).all(|p| p.clip.bottom <= 230));
    }

    #[test]
    fn a_cropped_canvas_keeps_its_edges_until_something_leaves_it() {
        let mut d = one();
        d.marks = vec![mark(Shape::Box { area: Rect::new(100, 100, 350, 200) })];
        d.crop(Rect::new(0, 0, 200, 300));
        let cropped = d.clone();
        d.marks.push(sticker(50, 50, Label::Number));
        d.settle(&cropped, &[Item::Mark(1)]);
        assert_eq!(d.canvas, cropped.canvas, "the box cut by the crop does not bring it back");
        d.marks[1] = sticker(230, 50, Label::Number);
        d.settle(&cropped, &[Item::Mark(1)]);
        assert_eq!(d.canvas, Rect::new(0, 0, 254, 300));
    }

    #[test]
    fn cutting_out_rows_joins_the_rest_with_a_seam() {
        let mut d = one();
        d.marks = vec![
            sticker(20, 50, Label::Number),
            sticker(20, 150, Label::Number),
            sticker(20, 250, Label::Number),
            redact(Rect::new(0, 90, 400, 220)),
            mark(Shape::Arrow { from: Point::new(10, 20), to: Point::new(10, 280) }),
        ];
        d.cut_out(Axis::Rows, 100, 200, true);
        assert_eq!(d.canvas, Rect::new(0, 0, 400, 214));
        let clips: Vec<_> = d.pictures.iter().map(|p| p.clip).collect();
        assert_eq!(clips, [Rect::new(0, 0, 400, 100), Rect::new(0, 114, 400, 214)]);
        assert_eq!(d.pictures[1].place, Rect::new(0, -86, 400, 214), "row 200 of the image is now at 114");
        assert_eq!(
            d.marks,
            [
                Mark {
                    shape: Shape::Tear { area: Rect::new(0, 100, 400, 114), axis: Axis::Rows },
                    color: Color(0x009E_9E9E),
                    size: 0
                },
                sticker(20, 50, Label::Number),
                sticker(20, 164, Label::Number),
                redact(Rect::new(0, 90, 400, 134)),
                mark(Shape::Arrow { from: Point::new(10, 20), to: Point::new(10, 194) }),
            ]
        );
    }

    #[test]
    fn cutting_out_at_the_edge_or_everything() {
        let mut d = one();
        d.cut_out(Axis::Columns, 300, 900, true);
        assert_eq!(d.canvas, Rect::new(0, 0, 300, 300));
        assert!(d.marks.is_empty(), "nothing to join at the edge, so no seam");
        let same = d.clone();
        d.cut_out(Axis::Columns, -5, 900, true);
        d.cut_out(Axis::Rows, 50, 50, true);
        assert_eq!(d, same, "removing everything or nothing does nothing");
    }

    #[test]
    fn balloons_follow_their_text_and_grow_away_from_the_tip() {
        let balloon = |area, tip, line| {
            let shape = Shape::Balloon { area, tip, text: "text".into(), line };
            Mark { shape, color: RED, size: 16 }
        };
        let mut d = one();
        d.marks = vec![
            balloon(Rect::new(200, 200, 260, 240), None, None),
            balloon(Rect::new(200, 200, 260, 240), Some(Point::new(300, 280)), None),
            balloon(Rect::new(200, 200, 260, 240), Some(Point::new(20, 20)), Some(150)),
        ];
        d.fit_balloons(|text, size, line| {
            assert_eq!((text, size), ("text", 16));
            (line.min(100), 56)
        });
        let areas: Vec<_> = d.marks.iter().filter_map(Mark::area).collect();
        assert_eq!(
            areas,
            [Rect::new(200, 200, 324, 280), Rect::new(136, 160, 260, 240), Rect::new(200, 200, 374, 280)]
        );
    }

    #[test]
    fn a_document_survives_being_stored() {
        let mut d = one();
        d.marks = vec![
            sticker(-3, 5, Label::Letter),
            mark(Shape::Balloon {
                area: Rect::new(1, 2, 3, 4),
                tip: Some(Point::new(-5, 6)),
                text: "확인 \"필요\"\n둘째 줄".into(),
                line: Some(80),
            }),
        ];
        let stored = serde_json::to_string(&d).expect("serialises");
        assert_eq!(serde_json::from_str::<Document>(&stored).expect("reads back"), d);
    }
}
