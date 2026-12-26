//! What an edited image consists of, and the rules for changing it.
//!
//! Coordinates count pixels of the finished image and mark the lines between
//! pixels, so a rectangle from 0 to 10 covers pixels 0 to 9. They can be
//! negative: dragging or drawing something left of or above the first picture
//! moves the canvas's edge, not everything else.

use serde::{Deserialize, Serialize};

use super::line::{Bend, Line};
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
    /// The part of the image that can be shown, in its own pixels. Cropping
    /// and cutting out narrow it, and nothing ever widens it.
    pub source: Rect,
    /// Where `source` lies, including any part trimmed away. A size other than
    /// that of `source` means it is shown scaled.
    pub place: Rect,
    /// The part that is visible, inside `place`. Trimming narrows it, and it
    /// can be widened again.
    pub clip: Rect,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub shape: Shape,
    pub color: Color,
    /// Line width of a box, diameter of a sticker, or text size of a balloon. An
    /// arrow's line is thinner than this. The other shapes ignore it.
    pub size: i32,
    /// The images a black-out hides a part of, noted when a picture moves: it
    /// is not there for one that gets under it later. Without a note, and so
    /// again once it is changed itself, it hides whatever lies under it.
    #[serde(default)]
    pub hides: Option<Vec<ImageId>>,
    /// The crop in pixels relative to the balloon. Text moves with its picture
    /// but keeps its size, even when the picture is scaled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) text_clip: Option<Rect>,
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
        /// Which way a pen bends it.
        bend: Bend,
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

/// How boxes, arrows, stickers and balloons are drawn. The other marks look the
/// same in every style.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Style {
    /// Lines as from a pen, and text without a box around it.
    Pen,
    /// Filled shapes with a white edge, and text on white cards.
    Solid,
}

impl Style {
    /// How round the corners of a box are, if it is large enough for that.
    pub const fn corner(self) -> f64 {
        match self {
            Style::Pen => 12.0,
            Style::Solid => 6.0,
        }
    }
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
    pub style: Style,
    /// A crop or cut-out left the canvas with more or less than its content,
    /// such as half a mark. Another style must not make it follow again.
    pub cropped: bool,
}

impl Picture {
    /// Give up what lies outside `area` for good. `None` if nothing visible
    /// is left.
    fn cut_to(&self, area: Rect) -> Option<Picture> {
        let clip = self.clip.intersect(&area)?;
        let inner = self.place.intersect(&area)?;
        let narrow = |v: i64| i32::try_from(v).expect("no further than the picture");
        // Whole pixels of the image: one that shows in part is kept.
        let axis = |from: i32, to: i32, place: (i32, i32), source: (i32, i32)| {
            let (shown, own) = (i64::from(place.1 - place.0), i64::from(source.1 - source.0));
            let first = (i64::from(from - place.0) * own).div_euclid(shown);
            let last = -(-i64::from(to - place.0) * own).div_euclid(shown);
            let back = |v: i64| place.0 + narrow((v * shown + own / 2).div_euclid(own));
            ((source.0 + narrow(first), source.0 + narrow(last)), (back(first), back(last)))
        };
        let (p, s) = (self.place, self.source);
        let (across, wide) = axis(inner.left, inner.right, (p.left, p.right), (s.left, s.right));
        let (down, high) = axis(inner.top, inner.bottom, (p.top, p.bottom), (s.top, s.bottom));
        Some(Picture {
            image: self.image,
            source: Rect::new(across.0, down.0, across.1, down.1),
            place: Rect::new(wide.0, high.0, wide.1, high.1),
            clip,
        })
    }

    /// How far pixels of this picture may lie from where they were, in `rest`
    /// that was cut from it: a scaled one is put on whole pixels again.
    fn rounding(&self, rest: &Picture) -> i32 {
        let (s, p) = (self.source, self.place);
        i32::from(rest.source != s && (s.width(), s.height()) != (p.width(), p.height()))
    }
}

/// Where `rect` lands when `from` is moved and scaled onto `to`.
fn mapped(rect: Rect, from: Rect, to: Rect) -> Rect {
    let a = map(rect.top_left(), from, to);
    let b = map(Point::new(rect.right, rect.bottom), from, to);
    Rect::new(a.x, a.y, b.x, b.y)
}

/// How far a black-out must reach past what it hides after `from` was scaled
/// onto `to`: a pixel for rounding, and as far as the first pixel beside it is
/// smeared when a picture is enlarged. In a much smaller one the pixel beside it
/// is mixed with hidden ones.
fn seam(from: Rect, to: Rect) -> i32 {
    let grown = |from: i32, to: i32| if from == to { 0 } else { 1 + ((to / from.max(1)).max(1) + 1) / 2 };
    grown(from.width(), to.width()).max(grown(from.height(), to.height()))
}

/// Where `p` lands when `from` is moved and scaled onto `to`.
fn map(p: Point, from: Rect, to: Rect) -> Point {
    let axis = |v: i32, f0: i32, f1: i32, t0: i32, t1: i32| {
        let scale = f64::from(t1 - t0) / f64::from((f1 - f0).max(1));
        round(f64::from(t0) + f64::from(v - f0) * scale)
    };
    Point::new(axis(p.x, from.left, from.right, to.left, to.right), axis(p.y, from.top, from.bottom, to.top, to.bottom))
}

#[expect(clippy::cast_possible_truncation, reason = "clamped to what fits")]
pub fn round(v: f64) -> i32 {
    v.round().clamp(-1e9, 1e9) as i32
}

impl Mark {
    pub const fn new(shape: Shape, color: Color, size: i32) -> Mark {
        Mark { shape, color, size, hides: None, text_clip: None }
    }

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

    /// Where a cropped balloon may still show, in canvas coordinates.
    pub fn balloon_clip(&self) -> Option<Rect> {
        let Shape::Balloon { area, .. } = self.shape else { return None };
        Some(self.text_clip?.offset(area.left, area.top))
    }

    /// The line of an arrow, or from a balloon to what it points at.
    pub fn line(&self, style: Style) -> Option<Line> {
        match self.shape {
            Shape::Arrow { from, to, bend } => {
                Some(Line::arrow(from, to, if style == Style::Pen { bend } else { Bend::Straight }))
            }
            Shape::Balloon { area, tip, .. } => Line::leader(area, tip?, style),
            _ => None,
        }
    }

    /// How far the line of a box reaches past its area.
    const fn rim(&self, style: Style) -> i32 {
        match style {
            // It goes round a little further out each time it turns.
            Style::Pen => (self.size * 8 + 4) / 5,
            Style::Solid => (self.size + 1) / 2,
        }
    }

    /// Whether `at` is on the line of a box around `area`, or within `reach`
    /// of it.
    pub(super) fn is_on_line(&self, area: Rect, style: Style, at: Point, reach: i32) -> bool {
        let corner = style.corner().min(f64::from(area.width().min(area.height())) / 2.0);
        // How far out it is from where the round corners begin.
        let out = |low: i32, high: i32, v: i32| {
            (f64::from(v) - f64::from(low).midpoint(f64::from(high))).abs() - f64::from(high - low) / 2.0 + corner
        };
        let (x, y) = (out(area.left, area.right, at.x), out(area.top, area.bottom, at.y));
        // And from the middle of the line, less than nothing on the inside.
        let past = x.max(0.0).hypot(y.max(0.0)) + x.max(y).min(0.0) - corner;
        (-f64::from(self.size / 2 + 1 + reach)..=f64::from(self.rim(style) + reach)).contains(&past)
    }

    /// Every pixel the mark may draw on in any style, shadows included.
    pub fn bounds(&self) -> Rect {
        match &self.shape {
            Shape::Box { area } => area.inflate(self.size * 2 + 3),
            Shape::Arrow { from, to, bend } => Line::arrow(*from, *to, *bend).bounds().inflate(self.size * 2 + 2),
            Shape::Sticker { at, .. } => span(*at, *at).inflate(self.size * 3 / 4 + 8),
            Shape::Balloon { area, tip, .. } => tip.map_or(*area, |t| area.union(&span(t, t))).inflate(18),
            Shape::Highlight { area } | Shape::Redact { area, .. } | Shape::Tear { area, .. } => *area,
        }
    }

    /// What must stay on the canvas for the mark to be readable, or `None`
    /// for marks that only colour what is under them.
    pub fn extent(&self, style: Style) -> Option<Rect> {
        match &self.shape {
            Shape::Box { area } => Some(area.inflate(self.rim(style))),
            Shape::Arrow { .. } => self.line(style).map(|line| line.bounds().inflate(self.size)),
            Shape::Sticker { at, .. } => Some(span(*at, *at).inflate(self.size / 2 + 2)),
            Shape::Balloon { area, tip, .. } => Some(tip.map_or(*area, |t| area.union(&span(t, t))).inflate(1)),
            Shape::Highlight { .. } | Shape::Redact { .. } | Shape::Tear { .. } => None,
        }
    }

    /// Move a side of a box that is at the edge of `canvas`, or up to `reach`
    /// past it, in until its line shows. The canvas would grow for the line
    /// otherwise. There is room for either style then, so changing it moves
    /// nothing. A side that is still where it was `before` stays there.
    pub(super) fn keep_on(&mut self, canvas: Rect, reach: i32, before: Option<Rect>) {
        let rim = self.rim(Style::Pen).max(self.rim(Style::Solid));
        let Shape::Box { area } = &mut self.shape else { return };
        // Further out it is meant to be beside the image.
        let reach = reach.max(SLACK);
        let low = |v: i32, edge: i32, before| if before == Some(v) || v < edge - reach { v } else { v.max(edge + rim) };
        let high =
            |v: i32, edge: i32, before| if before == Some(v) || v > edge + reach { v } else { v.min(edge - rim) };
        let inside = Rect::new(
            low(area.left, canvas.left, before.map(|b| b.left)),
            low(area.top, canvas.top, before.map(|b| b.top)),
            high(area.right, canvas.right, before.map(|b| b.right)),
            high(area.bottom, canvas.bottom, before.map(|b| b.bottom)),
        );
        // Each way on its own: where the box would lose most of its size there is
        // no room for the line, and the canvas has to make some.
        if 2 * inside.width() > area.width() {
            (area.left, area.right) = (inside.left, inside.right);
        }
        if 2 * inside.height() > area.height() {
            (area.top, area.bottom) = (inside.top, inside.bottom);
        }
    }

    /// Bend an arrow the way that keeps it on `canvas`. Its ends may be
    /// outside, but the bend alone never makes the canvas grow.
    pub(super) fn bend_on(&mut self, canvas: Rect) {
        let room = canvas.inflate(SLACK - self.size);
        if let Shape::Arrow { from, to, bend } = &mut self.shape {
            *bend = bend.within(*from, *to, room.union(&span(*from, *to)));
        }
    }

    /// What a black-out covers, and how.
    const fn hiding(&self) -> Option<(Rect, Cover)> {
        match self.shape {
            Shape::Redact { area, cover } => Some((area, cover)),
            _ => None,
        }
    }

    /// Where the mark shows words that a black-out may be there to hide.
    fn words(&self) -> Option<Rect> {
        match &self.shape {
            Shape::Balloon { area, .. } => Some(*area),
            Shape::Sticker { .. } => self.extent(Style::Pen),
            _ => None,
        }
    }

    pub fn shift(&mut self, dx: i32, dy: i32) {
        let point = |p: Point| Point::new(p.x + dx, p.y + dy);
        match &mut self.shape {
            Shape::Arrow { from, to, .. } => {
                *from = point(*from);
                *to = point(*to);
            }
            Shape::Sticker { at, .. } => *at = point(*at),
            Shape::Balloon { area, tip, .. } => {
                *area = area.offset(dx, dy);
                *tip = tip.map(point);
            }
            Shape::Box { area } | Shape::Highlight { area } | Shape::Redact { area, .. } | Shape::Tear { area, .. } => {
                *area = area.offset(dx, dy);
            }
        }
    }

    /// Follow a picture whose visible part goes from `from` to `to`, if the
    /// mark lies on it according to `on`. Each end of an arrow or balloon
    /// follows what it is on. Rectangles scale with the picture; stickers and
    /// text keep their size. Black-outs have rules of their own, see `move_cover`.
    fn follow(&mut self, from: Rect, to: Rect, on: impl Fn(Point) -> Option<bool>) {
        let moved = |p: Point| map(p, from, to);
        // Whether each of two ends moves. One that lies on no picture goes
        // along with the other.
        let ends = |a: Point, b: Point| {
            let (a, b) = (on(a), on(b));
            (a.or(b) == Some(true), b.or(a) == Some(true))
        };
        match &mut self.shape {
            Shape::Box { area } | Shape::Highlight { area } | Shape::Tear { area, .. } => {
                if on(area.center()) == Some(true) {
                    *area = mapped(*area, from, to);
                }
            }
            Shape::Arrow { from: tail, to: head, .. } => {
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
                    // Beside what it points at, at the same distance as before,
                    // if that is on the same picture.
                    let (old, new) = tip.filter(|_| point).map_or((mid, moved(mid)), |t| (t, moved(t)));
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
            style: Style::Pen,
            cropped: false,
        }
    }

    /// Draw the marks in another style, where they take a little more or less
    /// room. Going back to the first one leads to the same document.
    pub(super) fn set_style(&mut self, style: Style) {
        let before = self.clone();
        self.style = style;
        if !self.cropped {
            self.settle(&before, &[]);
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
    /// of them in this style. `None` without pictures.
    fn content(&self, style: Style) -> Option<Rect> {
        let pictures = self.pictures.iter().map(|p| p.clip).reduce(|a, b| a.union(&b))?;
        let extents = self.marks.iter().filter_map(|m| m.extent(style));
        Some(extents.fold(pictures, |all, extent| all.union(&grown(pictures, extent))))
    }

    /// Whether the canvas just holds its content. If so it keeps doing that
    /// when things move; a cropped canvas only grows for what is changed.
    fn is_tight(&self) -> bool {
        self.canvas.is_empty() || self.content(self.style) == Some(self.canvas)
    }

    /// Note whether the canvas is cropped after a change. What only the other
    /// style draws past the edge is no reason, the canvas can grow for that. But
    /// if it was cut off `before`, it stays so.
    fn note_crop(&mut self, before: &Document) {
        let cuts = |style| self.content(style).is_some_and(|all| !self.canvas.encloses(&all));
        self.cropped = !self.is_tight() || (before.cropped && (cuts(Style::Pen) || cuts(Style::Solid)));
    }

    /// Bring the canvas up to date after changing `items` of `before`.
    pub(super) fn settle(&mut self, before: &Document, items: &[Item]) {
        for item in items {
            if let Item::Mark(i) = *item {
                self.marks[i].hides = None;
            }
        }
        if before.is_tight() {
            self.canvas = self.content(self.style).unwrap_or(self.canvas);
        } else {
            self.canvas = before.canvas;
            for item in items {
                if let Item::Picture(i) = *item {
                    self.canvas = self.canvas.union(&self.whole(i).clip);
                }
            }
            // The marks that went along with a picture changed too.
            for mark in self.marks.iter().filter(|m| !before.marks.contains(m)) {
                self.canvas = mark.extent(self.style).map_or(self.canvas, |e| grown(self.canvas, e));
            }
        }
        self.note_crop(before);
    }

    /// The canvas as it would be without the mark at `index`. The room that a
    /// mark makes for itself is no edge to keep it on.
    pub(super) fn canvas_without(&self, index: usize) -> Rect {
        let mut rest = self.clone();
        if index < rest.marks.len() {
            rest.marks.remove(index);
            rest.settle(self, &[]);
        }
        rest.canvas
    }

    /// Add a picture of `width` by `height` below what is there, on top of the
    /// other pictures.
    pub fn add_picture(&mut self, image: ImageId, width: i32, height: i32) {
        let before = self.clone();
        let at = if self.canvas.is_empty() {
            Point::default()
        } else {
            // Leave room for whole marks, even where a crop cut through them.
            let marks = self.marks.iter().filter_map(|m| m.extent(self.style));
            let below = marks.fold(self.canvas.bottom, |low, e| low.max(grown(self.canvas, e).bottom));
            Point::new(self.canvas.left, self.trim_covers().max(below) + GAP)
        };
        let place = Rect::at(at, width, height);
        self.pictures.push(Picture { image, source: Rect::new(0, 0, width, height), place, clip: place });
        self.settle(&before, &[Item::Picture(self.pictures.len() - 1)]);

        // A crop or edge cut can leave words just outside the old canvas.
        // Keep them out of the new space without changing picture placement.
        if before.cropped {
            for mark in &mut self.marks {
                let Shape::Balloon { area, .. } = mark.shape else { continue };
                if !before.canvas.encloses(&area) {
                    let clip = before.canvas.offset(-area.left, -area.top);
                    mark.text_clip = Some(mark.text_clip.map_or(clip, |old| old.intersect(&clip).unwrap_or_default()));
                }
            }
        }
    }

    /// Cut off highlights, black-outs and seams at the edge of the canvas, so
    /// they do not cover what is added beside it. Returns how far down the ones
    /// reach that still hide something out there.
    fn trim_covers(&mut self) -> i32 {
        let (before, canvas) = (self.clone(), self.canvas);
        let origins = self.keep_marks(|m| match &mut m.shape {
            Shape::Highlight { area } | Shape::Redact { area, .. } | Shape::Tear { area, .. } => {
                area.intersect(&canvas).map(|inside| *area = inside).is_some()
            }
            _ => true,
        });
        let still: Vec<_> = self.pictures.iter().enumerate().map(|(i, p)| Moved::nowhere(i, i, p.clip)).collect();
        self.keep_hidden(&before, origins, &still);
        self.marks.iter().filter_map(Mark::hiding).map(|(area, _)| area.bottom).max().unwrap_or(canvas.bottom)
    }

    /// Drop the marks that `keep`, which may change them, says no to. Returns
    /// where the others were before.
    fn keep_marks(&mut self, mut keep: impl FnMut(&mut Mark) -> bool) -> Vec<usize> {
        let all = std::mem::take(&mut self.marks).into_iter().enumerate();
        let (origins, marks) = all.filter_map(|(i, mut m)| keep(&mut m).then_some((i, m))).unzip();
        self.marks = marks;
        origins
    }

    /// The whole picture that the one at `index` is a part of. A cut-out makes
    /// parts that show the same image, and they stay one picture.
    pub fn whole(&self, index: usize) -> Picture {
        let one = self.pictures[index];
        self.pictures.iter().filter(|p| p.image == one.image).fold(one, |all, p| Picture {
            source: all.source.union(&p.source),
            place: all.place.union(&p.place),
            clip: all.clip.union(&p.clip),
            ..all
        })
    }

    /// Whether there is more than one picture, or it has nowhere to go.
    pub fn has_others(&self) -> bool {
        self.pictures.windows(2).any(|p| p[0].image != p[1].image)
    }

    /// The images a black-out hides a part of.
    fn hidden_by(&self, mark: &Mark, area: Rect) -> Vec<ImageId> {
        let under = || self.pictures.iter().filter(|p| p.place.intersect(&area).is_some()).map(|p| p.image).collect();
        mark.hides.clone().unwrap_or_else(under)
    }

    /// Black that was there only for pictures that are gone now is for what lies
    /// under it.
    pub(super) fn forget_gone(&mut self) {
        let there = |i: &ImageId| self.pictures.iter().any(|p| p.image == *i);
        for mark in &mut self.marks {
            mark.hides.take_if(|images| !images.is_empty() && !images.iter().any(there));
        }
    }

    /// Whether the seam at `area` joins the parts of `whole`.
    pub(super) fn joins(&self, area: Rect, whole: &Picture) -> bool {
        let mut parts = self.pictures.iter().filter(|p| p.image == whole.image);
        whole.place.encloses(&area) && parts.all(|p| p.clip.intersect(&area).is_none())
    }

    /// Move or scale a picture so its visible part fills `to`. What is marked
    /// on it goes with it, so a black-out stays over what it hides.
    pub(super) fn fit_picture(&mut self, index: usize, to: Rect) {
        let before = self.clone();
        let whole = before.whole(index);
        let from = whole.clip;
        if from == to {
            return;
        }
        for part in self.pictures.iter_mut().filter(|p| p.image == whole.image) {
            (part.place, part.clip) = (mapped(part.place, from, to), mapped(part.clip, from, to));
        }
        self.marks.clear();
        let mut origins = Vec::with_capacity(before.marks.len());
        for (origin, mark) in before.marks.iter().enumerate() {
            if let Shape::Redact { area, cover } = mark.shape {
                let (areas, hides) = before.move_cover(area, before.hidden_by(mark, area), &whole, to);
                for area in areas {
                    let (shape, hides) = (Shape::Redact { area, cover }, Some(hides.clone()));
                    self.marks.push(Mark { shape, hides, ..*mark });
                    origins.push(origin);
                }
            } else {
                let on = |p| match mark.shape {
                    Shape::Tear { area, .. } => Some(before.joins(area, &whole)),
                    _ => before.picture_at(p).map(|i| before.pictures[i].image == whole.image),
                };
                let mut mark = mark.clone();
                mark.follow(from, to, on);
                self.marks.push(mark);
                origins.push(origin);
            }
        }
        let went = |(i, p): (usize, &Picture)| {
            if p.image == whole.image {
                Moved { to, reach: seam(from, to), ..Moved::nowhere(i, i, from) }
            } else {
                Moved::nowhere(i, i, p.clip)
            }
        };
        let moves: Vec<_> = before.pictures.iter().enumerate().map(went).collect();
        self.keep_hidden(&before, origins, &moves);
    }

    /// What becomes of a black-out of `area` that hides a part of these images,
    /// when a picture goes to `to`. One that is there for this picture alone
    /// goes along. Of one that is there for others too, what they need stays, for
    /// them alone; `keep_hidden` adds what has moved.
    fn move_cover(&self, area: Rect, mut hides: Vec<ImageId>, whole: &Picture, to: Rect) -> (Vec<Rect>, Vec<ImageId>) {
        let &Picture { image, place, clip, .. } = whole;
        let Some(over) = area.intersect(&place).filter(|_| hides.contains(&image)) else { return (vec![area], hides) };
        hides.retain(|i| *i != image);
        let others =
            |r: Rect| self.pictures.iter().any(|p| hides.contains(&p.image) && p.place.intersect(&r).is_some());
        if others(over) {
            (vec![area], hides)
        } else if others(area) {
            (area.subtract(&place), hides)
        } else {
            (vec![mapped(area, clip, to).inflate(seam(clip, to))], vec![image])
        }
    }

    /// Make sure that what the black-outs of `before` hid is still hidden: the
    /// parts of pictures, trimmed ones included, and the words in balloons and
    /// stickers under them. Everything that moves pictures ends with this.
    /// `origins` has the place in `before` of each mark, and `moves` says
    /// where the pictures went.
    fn keep_hidden(&mut self, before: &Document, mut origins: Vec<usize>, moves: &[Moved]) {
        for (index, mark) in before.marks.iter().enumerate() {
            let Some((area, _)) = mark.hiding() else { continue };
            let hides = before.hidden_by(mark, area);
            for m in moves {
                let Picture { image, place, .. } = before.pictures[m.before];
                if let Some(over) = area.intersect(&place).filter(|_| hides.contains(&image)) {
                    let now = mapped(over, m.from, m.to).inflate(m.reach);
                    if let Some(now) = now.intersect(&self.pictures[m.after].place.inflate(m.reach)) {
                        let like = Mark { hides: Some(vec![image]), ..mark.clone() };
                        self.hide(now, (index, &like), 0, &mut origins);
                    }
                }
            }
            // Something drawn over the black-out was never hidden by it.
            for (origin, under) in before.marks[..index].iter().enumerate() {
                if let Some(old) = under.words()
                    && let Some(over) = area.intersect(&old)
                    && let Some(at) = origins.iter().position(|o| *o == origin)
                    && let Some(new) = self.marks[at].words()
                    && let Some(now) = over.offset(new.left - old.left, new.top - old.top).intersect(&new)
                {
                    // For the picture that the words go along with.
                    let image = before.picture_at(old.center()).map(|i| before.pictures[i].image);
                    let like = Mark { hides: Some(image.into_iter().collect()), ..mark.clone() };
                    self.hide(now, (index, &like), at + 1, &mut origins);
                }
            }
        }
    }

    /// Cover `area` in the way of `like`, the mark that was at `origin`, as far
    /// as the black-outs from `above` on do not cover it yet. Those below hide
    /// nothing of what is there, and one that is there for other pictures would
    /// not go along with this one.
    fn hide(&mut self, area: Rect, (origin, like): (usize, &Mark), above: usize, origins: &mut Vec<usize>) {
        let Some((_, cover)) = like.hiding() else { return };
        let as_good = |c: Cover| c == cover || c == Cover::Black;
        let same = |m: &Mark| m.hides.as_ref().is_none_or(|all| like.hides.iter().flatten().all(|i| all.contains(i)));
        let covers = self.marks[above..].iter().filter(|m| same(m)).filter_map(Mark::hiding);
        let mut open = vec![area];
        for (covered, _) in covers.filter(|(_, c)| as_good(*c)) {
            open = open.iter().flat_map(|o| o.subtract(&covered)).collect();
        }
        if open.is_empty() {
            return;
        }
        // Off by a little, from rounding: widen that one instead.
        for mark in self.marks[above..].iter_mut().filter(|m| same(m)) {
            if let Shape::Redact { area: covered, cover: c } = &mut mark.shape
                && *c == cover
                && covered.inflate(3).encloses(&area)
            {
                *covered = covered.union(&area);
                return;
            }
        }
        // Right above where the old one was, below what was drawn later.
        let at = origins.partition_point(|o| *o <= origin);
        self.marks.insert(at, Mark { shape: Shape::Redact { area, cover }, ..like.clone() });
        origins.insert(at, origin);
    }

    pub fn picture_at(&self, at: Point) -> Option<usize> {
        self.pictures.iter().rposition(|p| p.clip.contains(at))
    }

    /// Keep only `area` and drop the pixels outside for good. Highlights,
    /// black-outs and seams end at its edge; other marks that cross it stay whole.
    pub(super) fn crop(&mut self, area: Rect) {
        let Some(area) = self.canvas.intersect(&area) else { return };
        let before = self.clone();
        self.canvas = area;
        self.pictures.clear();
        let mut moves = Vec::new();
        for (i, p) in before.pictures.iter().enumerate() {
            if let Some(rest) = p.cut_to(area) {
                moves.push(Moved { reach: p.rounding(&rest), ..Moved::nowhere(i, self.pictures.len(), p.clip) });
                self.pictures.push(rest);
            }
        }
        let origins = self.keep_marks(|m| match &mut m.shape {
            Shape::Highlight { area: a } | Shape::Redact { area: a, .. } | Shape::Tear { area: a, .. } => {
                a.intersect(&area).map(|inside| *a = inside).is_some()
            }
            _ => m.extent(before.style).is_some_and(|shown| shown.intersect(&area).is_some()),
        });
        self.keep_hidden(&before, origins, &moves);
        self.forget_gone();
        self.note_crop(&before);
    }

    /// Take out the rows or columns of `area`, which spans the canvas, and close
    /// the gap, leaving a visible seam if `tear` is set.
    pub(super) fn cut_out(&mut self, axis: Axis, area: Rect, tear: bool) {
        let c = self.canvas;
        let (from, to, low, high) = match axis {
            Axis::Rows => (area.top, area.bottom, c.top, c.bottom),
            Axis::Columns => (area.left, area.right, c.left, c.right),
        };
        let (from, to) = (from.max(low), to.min(high));
        // Something must be left on at least one side.
        if from >= to || (from == low && to == high) {
            return;
        }
        // At the edge of the image there is nothing on the far side to join.
        let seam = if tear && from > low && to < high { TEAR } else { 0 };
        let cut = Cut { axis, from, to, close: to - from - seam };

        let before = self.clone();
        self.pictures.clear();
        let mut moves = Vec::new();
        for (i, p) in before.pictures.iter().enumerate() {
            for side in [cut.before(p.place), cut.after(p.place)] {
                let Some(rest) = p.cut_to(side) else { continue };
                let to = cut.rect(side);
                let (dx, dy) = (to.left - side.left, to.top - side.top);
                moves.push(Moved { before: i, after: self.pictures.len(), from: side, to, reach: p.rounding(&rest) });
                self.pictures.push(Picture {
                    place: rest.place.offset(dx, dy),
                    clip: rest.clip.offset(dx, dy),
                    ..rest
                });
            }
        }
        let origins = self.keep_marks(|m| cut.apply(m));
        self.canvas = cut.rect(c);
        self.keep_hidden(&before, origins, &moves);
        self.forget_gone();
        if seam > 0 {
            // One on each picture that was cut in two, to go along with it, or
            // else one where two pictures now meet.
            let wholes = (0..before.pictures.len()).map(|i| before.whole(i).clip);
            let in_two = wholes.filter(|r| !cut.before(*r).is_empty() && !cut.after(*r).is_empty());
            let mut seams: Vec<_> = in_two.filter_map(|r| area.intersect(&r)).collect();
            seams.dedup();
            if seams.is_empty() {
                seams.push(area);
            }
            for area in seams {
                let shape = Shape::Tear { area: cut.rect(area), axis };
                // Under the other marks, which may cross it.
                self.marks.insert(0, Mark::new(shape, Color(0x009E_9E9E), 0));
            }
        }
        self.note_crop(&before);
    }

    /// Give every balloon the size its text needs.
    pub(super) fn fit_balloons(&mut self, mut measure: impl FnMut(&str, i32, i32) -> (i32, i32)) {
        for i in 0..self.marks.len() {
            let blacked_out = self.is_blacked_out(i);
            let mark = &mut self.marks[i];
            let size = mark.size;
            let Shape::Balloon { area, tip, text, line } = &mut mark.shape else { continue };
            let (w, h) = measure(text, size, line.unwrap_or(MAX_LINE));
            let width = line.unwrap_or(w.max(size)) + 2 * PADDING;
            // Its first words must not move out from under the black.
            let tip = tip.filter(|_| !blacked_out);
            *area = resized(*area, tip, width, h + 2 * PADDING);
        }
    }

    /// Whether a black-out lies on some of the words of this mark.
    fn is_blacked_out(&self, mark: usize) -> bool {
        let words = self.marks[mark].words();
        let mut above = self.marks[mark + 1..].iter().filter_map(Mark::hiding);
        words.is_some_and(|words| above.any(|(area, _)| area.intersect(&words).is_some()))
    }

    /// Slide a balloon back inside `canvas` where it has grown past the edge
    /// and there is room. Typing a longer text then does not widen the image.
    /// One with a black-out on it stays where it is.
    pub(super) fn keep_inside(&mut self, mark: usize, canvas: Rect) {
        if self.is_blacked_out(mark) {
            return;
        }
        let Some(Mark { shape: Shape::Balloon { area, .. }, .. }) = self.marks.get_mut(mark) else { return };
        let room = canvas.inflate(-MARGIN);
        let back = |low: i32, high: i32, min: i32, max: i32| {
            if high - low > max - min { 0 } else { (max - high).min(0) + (min - low).max(0) }
        };
        let dx = back(area.left, area.right, room.left, room.right);
        let dy = back(area.top, area.bottom, room.top, room.bottom);
        *area = area.offset(dx, dy);
    }
}

/// Where a picture went: `from` became `to`, and the rest of it moved and
/// scaled along.
#[derive(Clone, Copy)]
struct Moved {
    /// Its place in the list before and after.
    before: usize,
    after: usize,
    from: Rect,
    to: Rect,
    /// How much further a black-out must reach than what it hides.
    reach: i32,
}

impl Moved {
    const fn nowhere(before: usize, after: usize, clip: Rect) -> Moved {
        Moved { before, after, from: clip, to: clip, reach: 0 }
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
    let low = |edge: i32, v: i32| if v < edge - SLACK { v - MARGIN } else { edge };
    let high = |edge: i32, v: i32| if v > edge + SLACK { v + MARGIN } else { edge };
    Rect::new(
        low(inner.left, extent.left),
        low(inner.top, extent.top),
        high(inner.right, extent.right),
        high(inner.bottom, extent.bottom),
    )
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
                let gone = self.before(*area).is_empty() && self.after(*area).is_empty();
                *area = self.rect(*area);
                !gone
            }
            Shape::Arrow { from, to, .. } => {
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
fn letters(n: u32) -> String {
    let mut out = if n < 26 { String::new() } else { letters(n / 26 - 1) };
    out.push(char::from_digit(n % 26 + 10, 36).expect("a letter").to_ascii_uppercase());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color(0x00E5_3935);

    fn mark(shape: Shape) -> Mark {
        Mark::new(shape, RED, 4)
    }

    fn sticker(x: i32, y: i32, label: Label) -> Mark {
        Mark::new(Shape::Sticker { at: Point::new(x, y), label }, RED, 28)
    }

    fn redact(area: Rect) -> Mark {
        mark(Shape::Redact { area, cover: Cover::Black })
    }

    fn arrow(from: (i32, i32), to: (i32, i32), bend: Bend) -> Mark {
        mark(Shape::Arrow { from: Point::new(from.0, from.1), to: Point::new(to.0, to.1), bend })
    }

    /// One 400 x 300 picture.
    fn one() -> Document {
        let mut d = Document::new();
        d.add_picture(ImageId(0), 400, 300);
        d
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
    }

    #[test]
    fn a_box_along_the_edge_moves_in_until_its_line_shows() {
        let canvas = one().canvas;
        for size in [2, 3, 10, 20] {
            let mut m = Mark::new(Shape::Box { area: Rect::new(-3, 1, 407, 150) }, RED, size);
            m.keep_on(canvas, 6, None);
            let [pen, solid] = [Style::Pen, Style::Solid].map(|style| m.extent(style).expect("a line"));
            let line = pen.union(&solid);
            assert_eq!((line.left, line.top, line.right), (0, 0, 400), "{size} wide, with room for either style");
            assert_eq!(m.area().map(|a| a.bottom), Some(150), "this side is not near it");
        }
        // Further out it is meant to be there, and how far depends on the zoom.
        let beside = Rect::new(-15, 100, 200, 130);
        for (reach, left) in [(6, -15), (20, 5)] {
            let mut m = Mark::new(Shape::Box { area: beside }, RED, 3);
            m.keep_on(canvas, reach, None);
            assert_eq!(m.area(), Some(Rect { left, ..beside }));
        }
        // Pulling one side leaves the others where they are.
        let mut m = Mark::new(Shape::Box { area: Rect::new(1, 2, 399, 90) }, RED, 3);
        m.keep_on(canvas, 6, Some(Rect::new(1, 2, 200, 90)));
        assert_eq!(m.area(), Some(Rect::new(1, 2, 395, 90)));
        // Where one would lose most of its size it stays as it was drawn.
        let (corner, row) = (Rect::new(390, 290, 402, 302), Rect::new(0, 0, 400, 25));
        for (size, area, kept) in [(3, corner, corner), (10, row, Rect { left: 16, right: 384, ..row })] {
            let mut m = Mark::new(Shape::Box { area }, RED, size);
            m.keep_on(canvas, 6, None);
            assert_eq!(m.area(), Some(kept));
        }
    }

    #[test]
    fn the_canvas_holds_an_arrow_as_its_style_draws_it() {
        // Moved up there, where it was not drawn.
        let mut d = one();
        d.marks = vec![arrow((50, 8), (350, 8), Bend::Left)];
        let plain = d.clone();
        d.settle(&one(), &[Item::Mark(0)]);
        assert_eq!(d.canvas, Rect::new(0, -34, 400, 300), "the bend shows");
        d.set_style(Style::Solid);
        assert_eq!(d.canvas, plain.canvas, "and takes no room where it is straight");
        d.set_style(Style::Pen);
        assert_eq!(d.canvas, Rect::new(0, -34, 400, 300));
    }

    #[test]
    fn a_crop_through_a_mark_stays_whatever_the_style() {
        let area = Rect::new(0, 90, 400, 300);
        let mut d = one();
        // The pen's bow is cut off, and the solid line is all there.
        d.marks = vec![arrow((50, 100), (350, 100), Bend::Left), arrow((50, 280), (350, 280), Bend::Right)];
        d.settle(&one(), &[Item::Mark(1)]);
        assert!(d.canvas.bottom > 300);
        let whole = d.clone();
        d.crop(area);
        let cropped = d.clone();
        for style in [Style::Solid, Style::Pen] {
            d.set_style(style);
            assert_eq!((d.canvas, d.style), (area, style));
        }
        assert_eq!(d, cropped);
        // Also when the canvas held all of it again for a moment.
        d.marks.extend([sticker(200, 50, Label::Number), sticker(200, 350, Label::Number)]);
        d.settle(&cropped, &[Item::Mark(2), Item::Mark(3)]);
        assert!(!d.cropped);
        d.marks.truncate(2);
        d.settle(&cropped, &[]);
        assert_eq!(d, cropped);
        // Without that mark there is nothing left to remember.
        d.marks.clear();
        d.settle(&cropped, &[]);
        assert_eq!((d.canvas, d.cropped), (area, false));
        // Where a crop took nothing of the solid lines, there still is room to
        // make for the bows: of one that was over the edge before, and of one
        // that only would have been cut off.
        for area in [Rect::new(20, 20, 400, 300), area] {
            let mut d = whole.clone();
            d.set_style(Style::Solid);
            d.crop(area);
            let solid = d.clone();
            d.set_style(Style::Pen);
            assert!(d.canvas.bottom > 300 && d.canvas.top < 70, "{:?}", d.canvas);
            d.set_style(Style::Solid);
            assert_eq!(d, solid);
        }
    }

    #[test]
    fn a_moved_picture_takes_its_marks_and_the_canvas_follows() {
        let mut d = one();
        d.add_picture(ImageId(1), 200, 100); // 0, 316 to 200, 416
        d.marks = vec![
            sticker(50, 50, Label::Number),
            redact(Rect::new(20, 330, 60, 350)),
            arrow((300, 200), (100, 360), Bend::Right),
        ];
        let before = d.clone();
        d.fit_picture(1, Rect::new(400, 0, 600, 100));
        d.settle(&before, &[Item::Picture(1)]);
        assert_eq!(d.canvas, Rect::new(0, 0, 600, 300), "no empty space left below");
        assert_eq!(d.marks[0], before.marks[0]);
        assert_eq!(d.marks[1].area(), Some(Rect::new(420, 14, 460, 34)));
        assert_eq!(d.marks[2], arrow((300, 200), (500, 44), Bend::Right), "each end stays on its own picture");
    }

    #[test]
    fn a_text_that_points_at_another_picture_goes_along_when_its_own_is_scaled() {
        let mut d = one();
        d.add_picture(ImageId(1), 400, 300); // 0, 316 to 400, 616
        let tip = Some(Point::new(200, 100));
        let note = |area| mark(Shape::Balloon { area, tip, text: "here".into(), line: None });
        d.marks = vec![note(Rect::new(150, 446, 250, 486))];
        d.fit_picture(1, Rect::new(0, 316, 800, 916));
        assert_eq!(d.marks, [note(Rect::new(350, 596, 450, 636))]);
    }

    #[test]
    fn a_black_out_over_two_pictures_still_covers_both_after_one_moves() {
        let mut d = one();
        d.add_picture(ImageId(1), 400, 300);
        d.fit_picture(1, Rect::new(400, 0, 800, 300));
        d.marks = vec![redact(Rect::new(350, 100, 500, 120))];
        d.fit_picture(1, Rect::new(400, 400, 800, 700));
        let areas: Vec<_> = d.marks.iter().filter_map(Mark::area).collect();
        assert_eq!(areas, [Rect::new(350, 100, 400, 120), Rect::new(400, 500, 500, 520)]);
    }

    #[test]
    fn where_pictures_overlap_a_black_out_stays_and_goes() {
        let mut d = one();
        d.add_picture(ImageId(1), 100, 100);
        d.fit_picture(1, Rect::new(100, 100, 200, 200));
        let cover = Rect::new(110, 110, 150, 130);
        d.marks = vec![redact(cover)];
        d.fit_picture(1, Rect::new(500, 100, 600, 200));
        let areas: Vec<_> = d.marks.iter().filter_map(Mark::area).collect();
        assert!(areas.contains(&cover), "the picture below is still covered: {areas:?}");
        assert!(areas.contains(&cover.offset(400, 0)), "and so is the one that moved: {areas:?}");
    }

    #[test]
    fn a_picture_that_is_moved_about_over_another_gets_no_more_black() {
        let mut dice = 7_u64;
        let mut by = move || {
            dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            i32::try_from((dice >> 33) % 61).expect("small") - 30
        };
        // Blacked out before it is moved there, and only after that.
        for (first, kept) in [(true, 1), (false, 2)] {
            for run in 0..100 {
                let mut d = one();
                d.marks = vec![redact(Rect::new(250, 40, 380, 60))];
                d.add_picture(ImageId(1), 300, 200);
                let secret = Rect::new(40, 30, 140, 50);
                let there = |d: &Document| secret.offset(d.pictures[1].place.left, d.pictures[1].place.top);
                if !first {
                    d.fit_picture(1, Rect::new(60, 50, 360, 250));
                }
                d.marks.push(redact(there(&d)));
                let mut to = Rect::new(60, 50, 360, 250);
                for step in 0..20 {
                    to = to.offset(by(), by());
                    d.fit_picture(1, to);
                    let black: Vec<_> = d.marks.iter().filter_map(Mark::hiding).map(|(area, _)| area).collect();
                    assert!(black.contains(&there(&d)), "run {run}, step {step}: {black:?}");
                    assert_eq!(black.len(), 1 + kept, "run {run}, step {step}: {black:?}");
                }
            }
        }
    }

    #[test]
    fn a_black_out_that_is_left_behind_is_there_for_what_it_was_moved_to() {
        let mut d = one();
        d.add_picture(ImageId(1), 300, 200);
        d.fit_picture(1, Rect::new(0, 0, 300, 200));
        let cover = Rect::new(20, 20, 60, 40);
        d.marks = vec![redact(cover)];
        // It stays for the picture below, and there is another for this one.
        let before = d.clone();
        d.fit_picture(1, Rect::new(100, 0, 400, 200));
        let areas = |d: &Document| d.marks.iter().filter_map(Mark::area).collect::<Vec<_>>();
        assert_eq!(areas(&d), [cover, cover.offset(100, 0)]);
        // Moved by hand it hides what is under it now, and goes along with it.
        d.marks[0].shift(200, 0);
        d.settle(&before, &[Item::Mark(0)]);
        d.fit_picture(1, Rect::new(100, 100, 400, 300));
        assert!(areas(&d).contains(&cover.offset(200, 100)), "{:?}", areas(&d));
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
        // The second sticker is near enough for its shadow, but does not show.
        let stickers = [sticker(50, 280, Label::Number), sticker(320, 100, Label::Number)];
        d.marks = [&[redact(Rect::new(0, 200, 400, 260))], &stickers[..]].concat();
        d.crop(Rect::new(-50, -50, 300, 230));
        assert_eq!(d.canvas, Rect::new(0, 0, 300, 230));
        assert_eq!(d.pictures[0].clip, d.canvas);
        assert_eq!((d.pictures[0].place, d.pictures[0].source), (d.canvas, d.canvas), "nothing is left to pull out");
        assert_eq!(d.marks, [redact(Rect::new(0, 200, 300, 230))]);
        // The space below is free again: nothing old shows beside a new picture.
        d.add_picture(ImageId(1), 500, 50);
        assert_eq!(d.pictures[1].clip, Rect::new(0, 246, 500, 296));
        assert_eq!(d.canvas, Rect::new(0, 0, 500, 296), "wide enough for both");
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
    fn a_cropped_canvas_grows_for_what_goes_along_with_a_picture() {
        let mut d = one();
        d.marks = vec![sticker(450, 50, Label::Number)];
        d.settle(&one(), &[Item::Mark(0)]);
        d.crop(Rect::new(0, 0, 470, 300));
        d.add_picture(ImageId(1), 100, 100);
        d.marks.push(sticker(95, 366, Label::Number));
        let before = d.clone();
        d.fit_picture(1, Rect::new(400, 316, 500, 416));
        d.settle(&before, &[Item::Picture(1)]);
        assert_eq!(d.canvas, Rect::new(0, 0, 519, 416), "room for the sticker over its side");
    }

    #[test]
    fn a_black_out_whose_picture_is_cropped_away_is_there_for_the_other() {
        let mut d = one();
        d.add_picture(ImageId(1), 400, 300);
        d.marks = vec![redact(Rect::new(350, 100, 450, 130))];
        let before = d.clone();
        d.fit_picture(1, Rect::new(400, 0, 800, 300));
        d.settle(&before, &[Item::Picture(1)]);
        d.crop(Rect::new(400, 0, 800, 300));
        assert_eq!(d.pictures.len(), 1);
        d.fit_picture(0, Rect::new(400, 0, 600, 150));
        assert!(d.marks[0].area().expect("a black-out").encloses(&Rect::new(400, 50, 425, 65)));
    }

    #[test]
    fn a_picture_that_is_added_is_clear_of_what_a_crop_cut_off_a_mark() {
        let mut d = one();
        d.marks = vec![arrow((100, 50), (100, 290), Bend::Straight), sticker(200, 190, Label::Number)];
        d.crop(Rect::new(0, 0, 400, 200));
        d.add_picture(ImageId(1), 200, 100);
        let shown = d.marks.iter().filter_map(|m| m.extent(d.style));
        assert_eq!(shown.filter(|r| r.intersect(&d.pictures[1].clip).is_some()).count(), 0, "{d:?}");
    }

    #[test]
    fn a_second_paste_cannot_widen_the_first_crop_of_a_balloon() {
        let mut d = one();
        let area = Rect::new(60, 110, 260, 270);
        d.marks.push(mark(Shape::Balloon { area, tip: None, text: "here".into(), line: None }));
        d.crop(Rect::new(0, 0, 400, 200));
        d.add_picture(ImageId(1), 400, 100);
        assert_eq!(d.pictures[1].clip.top, 295, "same clearance as before");
        d.crop(Rect::new(0, 0, 200, 395));
        d.add_picture(ImageId(2), 400, 100);
        let stored = serde_json::to_string(&d).expect("serialises");
        let mut reopened: Document = serde_json::from_str(&stored).expect("reads back");
        let balloon = &mut reopened.marks[0];
        balloon.shift(5, -10);
        assert_eq!(balloon.balloon_clip(), Some(Rect::new(5, -10, 205, 190)));
    }

    #[test]
    fn a_canvas_cropped_to_no_picture_grows_like_any_other() {
        let mut d = one();
        d.marks = vec![sticker(500, 50, Label::Number)];
        d.settle(&one(), &[Item::Mark(0)]);
        d.crop(Rect::new(480, 30, 520, 70));
        let cropped = d.clone();
        assert_eq!((d.canvas, d.pictures.len()), (Rect::new(480, 30, 520, 70), 0));
        d.marks.push(sticker(515, 60, Label::Number));
        d.settle(&cropped, &[Item::Mark(1)]);
        assert_eq!(d.canvas, Rect::new(480, 30, 539, 70));
        let mut d = cropped;
        d.add_picture(ImageId(1), 100, 50);
        assert_eq!(d.canvas, Rect::new(480, 30, 580, 136), "what the crop left, and the picture below it");
    }

    #[test]
    fn cutting_out_rows_joins_the_rest_with_a_seam() {
        let mut d = one();
        d.marks = vec![
            sticker(20, 50, Label::Number),
            sticker(20, 150, Label::Number),
            sticker(20, 250, Label::Number),
            redact(Rect::new(0, 90, 400, 220)),
            arrow((10, 20), (10, 280), Bend::Straight),
        ];
        d.cut_out(Axis::Rows, Rect::new(0, 100, 400, 200), true);
        assert_eq!(d.canvas, Rect::new(0, 0, 400, 214));
        let clips: Vec<_> = d.pictures.iter().map(|p| p.clip).collect();
        assert_eq!(clips, [Rect::new(0, 0, 400, 100), Rect::new(0, 114, 400, 214)]);
        assert!(d.pictures.iter().all(|p| p.place == p.clip), "nothing is left to pull out");
        assert_eq!(d.pictures[1].source, Rect::new(0, 200, 400, 300), "row 200 of the image is now at 114");
        assert_eq!(
            d.marks,
            [
                Mark::new(Shape::Tear { area: Rect::new(0, 100, 400, 114), axis: Axis::Rows }, Color(0x009E_9E9E), 0),
                sticker(20, 50, Label::Number),
                sticker(20, 164, Label::Number),
                redact(Rect::new(0, 90, 400, 134)),
                arrow((10, 20), (10, 194), Bend::Straight),
            ]
        );
    }

    #[test]
    fn each_picture_that_is_cut_in_two_gets_a_seam_of_its_own() {
        let mut d = one();
        d.add_picture(ImageId(1), 200, 100); // 0, 316 to 200, 416
        d.cut_out(Axis::Columns, Rect::new(100, 0, 150, 416), true);
        let seams = |d: &Document| d.marks.iter().filter_map(Mark::area).collect::<Vec<_>>();
        assert_eq!(seams(&d), [Rect::new(100, 316, 114, 416), Rect::new(100, 0, 114, 300)]);
        // Where two pictures meet there is one across the image.
        let mut d = one();
        d.add_picture(ImageId(1), 200, 100);
        d.cut_out(Axis::Rows, Rect::new(0, 280, 400, 330), true);
        assert_eq!(seams(&d), [Rect::new(0, 280, 400, 294)]);
    }

    #[test]
    fn a_seam_ends_where_the_image_does_when_another_is_pasted() {
        let mut d = one();
        d.cut_out(Axis::Columns, Rect::new(100, 0, 150, 300), true);
        let before = d.clone();
        // Both parts trimmed to their upper half.
        for p in &mut d.pictures {
            p.clip.bottom = 150;
        }
        d.settle(&before, &[Item::Picture(0)]);
        d.add_picture(ImageId(1), 200, 100);
        assert_eq!(d.marks[0].area(), Some(Rect::new(100, 0, 114, 150)));
    }

    #[test]
    fn cutting_out_at_the_edge_or_everything() {
        let mut d = one();
        d.cut_out(Axis::Columns, Rect::new(300, 0, 900, 300), true);
        assert_eq!(d.canvas, Rect::new(0, 0, 300, 300));
        assert!(d.marks.is_empty(), "nothing to join at the edge, so no seam");
        let same = d.clone();
        d.cut_out(Axis::Columns, Rect::new(-5, 0, 900, 300), true);
        d.cut_out(Axis::Rows, Rect::new(0, 50, 300, 50), true);
        assert_eq!(d, same, "removing everything or nothing does nothing");
    }

    #[test]
    fn balloons_follow_their_text_and_grow_away_from_the_tip() {
        let balloon = |area, tip, line| {
            let shape = Shape::Balloon { area, tip, text: "text".into(), line };
            Mark::new(shape, RED, 16)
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
    fn a_scaled_picture_is_cropped_to_whole_pixels_of_its_image() {
        // At another scale, a pixel that shows in part is kept whole.
        let mut d = one();
        d.fit_picture(0, Rect::new(0, 0, 1000, 750));
        d.canvas = d.pictures[0].clip;
        d.crop(Rect::new(101, 0, 1000, 750));
        assert_eq!(d.pictures[0].source, Rect::new(40, 0, 400, 300));
        assert_eq!((d.pictures[0].place.left, d.pictures[0].clip.left), (100, 101));
    }

    #[test]
    fn words_under_a_black_out_stay_hidden_when_their_picture_changes() {
        let note = |area, tip| {
            let shape = Shape::Balloon { area, tip, text: "1,234".into(), line: None };
            Mark::new(shape, RED, 16)
        };
        let area = Rect::new(200, 100, 300, 140);
        let mut d = one();
        d.add_picture(ImageId(1), 400, 300);
        d.marks = vec![note(area, None), redact(area), note(Rect::new(210, 105, 260, 135), None)];
        let covered = |d: &Document, first: usize| {
            let words = d.marks[first].area().expect("the first note");
            let mut open = vec![words];
            for (c, _) in d.marks[first + 1..].iter().filter_map(Mark::hiding) {
                open = open.iter().flat_map(|o| o.subtract(&c)).collect();
            }
            open.is_empty()
        };
        let mut smaller = d.clone();
        smaller.fit_picture(0, Rect::new(0, 0, 200, 150));
        assert!(covered(&smaller, 0), "text keeps its size where the picture shrinks: {:?}", smaller.marks);
        let last = smaller.marks.last().expect("the second note");
        assert!(matches!(last.shape, Shape::Balloon { .. }), "what was written on the black stays above it");
        let mut cropped = d.clone();
        cropped.crop(Rect::new(0, 0, 250, 300));
        cropped.add_picture(ImageId(2), 100, 100);
        assert!(covered(&cropped, 0), "{:?}", cropped.marks);
        // Black that was there before the note hides nothing of it.
        let mut older = d.clone();
        older.marks.insert(0, redact(Rect::new(0, 0, 400, 300)));
        older.marks[1] = note(area, Some(Point::new(20, 320)));
        older.cut_out(Axis::Rows, Rect::new(0, 90, 400, 150), false);
        assert!(covered(&older, 1), "{:?}", older.marks);
        // A note beside the picture that is taken out while its tip stays.
        d.marks = vec![note(area, Some(Point::new(20, 20))), redact(area)];
        d.cut_out(Axis::Rows, Rect::new(0, 90, 400, 150), false);
        assert!(covered(&d, 0), "{:?}", d.marks);
    }

    #[test]
    fn blacked_out_words_stay_put_while_the_rest_is_typed() {
        let mut d = one();
        let area = Rect::new(300, 100, 380, 140);
        let shape = Shape::Balloon { area, tip: Some(Point::new(395, 290)), text: "1".into(), line: None };
        d.marks = vec![Mark::new(shape, RED, 16), redact(Rect::new(300, 100, 380, 120))];
        let canvas = d.canvas;
        d.fit_balloons(|_, _, _| (200, 60));
        d.keep_inside(0, canvas);
        let now = d.marks[0].area().expect("the note");
        assert_eq!((now.top_left(), now.width()), (area.top_left(), 200 + 2 * PADDING));
        // Without the black-out it grows away from its tip and into the image.
        d.marks.pop();
        d.keep_inside(0, canvas);
        assert!(d.marks[0].area().expect("the note").right < canvas.right);
    }

    #[test]
    fn cropping_a_scaled_picture_again_and_again_keeps_its_black_out_wide_enough() {
        for width in 401..460 {
            let mut d = one();
            d.fit_picture(0, Rect::new(0, 0, width, 300));
            d.canvas = d.pictures[0].clip;
            let black = Rect::new(150, 100, 211, 160);
            d.marks = vec![redact(black)];
            // The columns of the image that the black-out covers in full.
            let covers = |d: &Document, v: i32| {
                let (s, p) = (d.pictures[0].source, d.pictures[0].place);
                let scale = f64::from(p.width()) / f64::from(s.width());
                let at = |x: i32| f64::from(p.left) + f64::from(x - s.left) * scale;
                let mut black = d.marks.iter().filter_map(Mark::hiding);
                black.any(|(a, _)| f64::from(a.left) <= at(v) + 0.01 && f64::from(a.right) >= at(v + 1) - 0.01)
            };
            let hidden: Vec<i32> = (0..400).filter(|v| covers(&d, *v)).collect();
            for step in 1..6 {
                let c = d.canvas;
                d.crop(Rect::new(c.left + 7, 0, c.right - 11, 300));
                assert!(hidden.iter().all(|v| covers(&d, *v)), "{width} wide, crop {step}: {:?}", d.marks);
            }
        }
    }

    /// Hides random spots, then moves, scales, trims, crops, cuts and pastes
    /// at random, and checks that no spot ever shows again.
    #[test]
    fn nothing_hidden_ever_comes_back() {
        let mut state = 7_u64;
        let mut random = move |below: i32| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            i32::try_from((state >> 33) % u64::try_from(below.max(1)).expect("positive")).expect("small")
        };
        // Where the middle of an image's pixel is, on every picture it is on.
        let shown = |d: &Document, image: ImageId, at: Point| -> Vec<(f64, f64)> {
            let axis = |v: i32, s: (i32, i32), p: (i32, i32)| {
                f64::from(p.0) + (f64::from(v - s.0) + 0.5) * f64::from(p.1 - p.0) / f64::from(s.1 - s.0)
            };
            let on = d.pictures.iter().filter(|p| p.image == image && p.source.contains(at));
            on.map(|p| {
                let (s, r) = (p.source, p.place);
                (axis(at.x, (s.left, s.right), (r.left, r.right)), axis(at.y, (s.top, s.bottom), (r.top, r.bottom)))
            })
            .collect()
        };
        let within = |r: Rect, (x, y): (f64, f64)| {
            x >= f64::from(r.left) && x <= f64::from(r.right) && y >= f64::from(r.top) && y <= f64::from(r.bottom)
        };
        for run in 0..3000 {
            let mut d = one();
            d.add_picture(ImageId(1), 300, 200);
            let mut hidden: Vec<(ImageId, Point)> = Vec::new();
            for step in 0..8 {
                let c = d.canvas;
                let (wide, high) = (12 + random(c.width() / 2), 12 + random(c.height() / 2));
                let area = Rect::at(Point::new(c.left + random(c.width()), c.top + random(c.height())), wide, high);
                let what = random(9);
                let sizes = [(400, 300), (300, 200)];
                match what {
                    0..=2 => {
                        d.marks.push(redact(area));
                        for (id, (w, h)) in (0..).map(ImageId).zip(sizes) {
                            let spots = (0..60).map(|_| (id, Point::new(random(w), random(h))));
                            hidden.extend(spots.filter(|(id, at)| {
                                let places = shown(&d, *id, *at);
                                !places.is_empty() && places.iter().all(|p| within(area.inflate(-1), *p))
                            }));
                        }
                    }
                    3 | 4 if !d.pictures.is_empty() => {
                        let i = usize::try_from(random(100)).expect("small") % d.pictures.len();
                        let clip = d.pictures[i].clip;
                        let percent = [100, 100, 37, 63, 140, 290][usize::try_from(random(6)).expect("small")];
                        let size = |v: i32| (v * percent / 100).clamp(8, 3000);
                        let to = Point::new(area.left - 40, area.top - 40);
                        d.fit_picture(i, Rect::at(to, size(clip.width()), size(clip.height())));
                        let before = d.clone();
                        d.settle(&before, &[Item::Picture(i)]);
                    }
                    5 if !d.pictures.is_empty() => {
                        // Trim it, or pull it out as far as it goes.
                        let i = usize::try_from(random(100)).expect("small") % d.pictures.len();
                        let place = d.pictures[i].place;
                        d.pictures[i].clip = place.intersect(&area).filter(|_| random(2) == 0).unwrap_or(place);
                    }
                    6 => d.crop(area),
                    7 => {
                        let axis = if random(2) == 0 { Axis::Rows } else { Axis::Columns };
                        d.cut_out(axis, area, random(2) == 0);
                    }
                    _ => d.add_picture(ImageId(9 + step), 50, 50),
                }
                for (id, at) in &hidden {
                    for spot in shown(&d, *id, *at) {
                        let covered = d.marks.iter().filter_map(Mark::hiding).any(|(a, _)| within(a, spot));
                        assert!(covered, "run {run}, step {step}, action {what}: {id:?} {at:?} shows at {spot:?}");
                    }
                }
                assert!(d.marks.len() < 60, "run {run}: {} marks", d.marks.len());
            }
        }
    }

    #[test]
    fn a_document_survives_being_stored() {
        let mut d = one();
        d.style = Style::Solid;
        d.marks = vec![
            sticker(-3, 5, Label::Letter),
            mark(Shape::Balloon {
                area: Rect::new(1, 2, 3, 4),
                tip: Some(Point::new(-5, 6)),
                text: "확인 \"필요\"\n둘째 줄".into(),
                line: Some(80),
            }),
            arrow((1, 2), (30, 40), Bend::Left),
        ];
        let stored = serde_json::to_string(&d).expect("serialises");
        assert_eq!(serde_json::from_str::<Document>(&stored).expect("reads back"), d);
    }
}
