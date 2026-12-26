//! What the mouse and keys do to an image: tools, selection, dragging and
//! undo. The window turns its input into these calls and draws the result.

use serde::{Deserialize, Serialize};

use super::document::{
    Axis, Color, Cover, Document, GAP, ImageId, Item, Label, MIN_LINE, Mark, PADDING, Shape, Style, round, span,
};
use super::line::Bend;
use super::snap::{Guide, Snap};
use crate::geom::{Point, Rect};

/// A drag shorter than this, in pixels of the image, draws nothing.
const SMALLEST: i32 = 3;
/// The smallest a picture can be scaled or trimmed to.
const SMALLEST_PICTURE: i32 = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Select,
    Crop,
    /// Choose part of the image to copy.
    Area,
    CutOut,
    Box,
    Arrow,
    Balloon,
    Sticker,
    Highlight,
    Redact,
}

impl Tool {
    /// The sizes offered for what this tool draws: line widths, sticker
    /// diameters or text sizes.
    pub const fn sizes(self) -> Option<[i32; 5]> {
        match self {
            Tool::Box => Some([2, 3, 4, 6, 10]),
            Tool::Arrow => Some([4, 6, 8, 12, 18]),
            Tool::Balloon => Some([13, 16, 20, 26, 36]),
            Tool::Sticker => Some([22, 28, 36, 46, 60]),
            _ => None,
        }
    }

    /// Whether the tool chooses part of the image rather than drawing on it.
    pub const fn takes_area(self) -> bool {
        matches!(self, Tool::Crop | Tool::Area | Tool::CutOut)
    }
}

/// The colour and size a tool draws with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    pub color: Color,
    pub size: i32,
}

/// What each tool was last set to, for the next mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Looks {
    /// For images without marks. The others keep the style they have.
    pub style: Style,
    pub outline: Look,
    pub arrow: Look,
    pub balloon: Look,
    pub sticker: Look,
    pub highlight: Look,
    pub cover: Cover,
    pub label: Label,
    pub axis: Axis,
    /// Show a seam where something was cut out.
    pub tear: bool,
}

pub const RED: Color = Color(0x00E5_3935);
pub const YELLOW: Color = Color(0x00FF_EB3B);

impl Default for Looks {
    fn default() -> Looks {
        let red = |size| Look { color: RED, size };
        Looks {
            style: Style::Pen,
            outline: red(3),
            arrow: red(6),
            balloon: red(16),
            sticker: red(28),
            highlight: Look { color: YELLOW, size: 0 },
            cover: Cover::Black,
            label: Label::Number,
            axis: Axis::Rows,
            tear: true,
        }
    }
}

impl Looks {
    pub fn of(mut self, tool: Tool) -> Option<Look> {
        self.of_mut(tool).copied()
    }

    fn of_mut(&mut self, tool: Tool) -> Option<&mut Look> {
        match tool {
            Tool::Box => Some(&mut self.outline),
            Tool::Arrow => Some(&mut self.arrow),
            Tool::Balloon => Some(&mut self.balloon),
            Tool::Sticker => Some(&mut self.sticker),
            Tool::Highlight => Some(&mut self.highlight),
            _ => None,
        }
    }
}

/// A place on the selected thing that can be dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
    /// The ends of an arrow.
    From,
    To,
    /// What a balloon points at.
    Tip,
}

impl Grip {
    const CORNERS: [Grip; 4] = [Grip::TopLeft, Grip::TopRight, Grip::BottomRight, Grip::BottomLeft];
    const SIDES: [Grip; 4] = [Grip::Top, Grip::Right, Grip::Bottom, Grip::Left];

    /// Which sides of a rectangle it moves: left, top, right, bottom.
    const fn sides(self) -> [bool; 4] {
        let left = matches!(self, Grip::TopLeft | Grip::BottomLeft | Grip::Left);
        let top = matches!(self, Grip::TopLeft | Grip::TopRight | Grip::Top);
        let right = matches!(self, Grip::TopRight | Grip::BottomRight | Grip::Right);
        let bottom = matches!(self, Grip::BottomLeft | Grip::BottomRight | Grip::Bottom);
        [left, top, right, bottom]
    }

    pub const fn is_corner(self) -> bool {
        let [left, top, right, bottom] = self.sides();
        (left || right) && (top || bottom)
    }

    fn on(self, r: Rect) -> Point {
        let [left, top, right, bottom] = self.sides();
        let pick = |low: bool, high: bool, a: i32, b: i32| match (low, high) {
            (true, _) => a,
            (_, true) => b,
            _ => a + (b - a) / 2,
        };
        Point::new(pick(left, right, r.left, r.right), pick(top, bottom, r.top, r.bottom))
    }

    /// `r` with this grip dragged to `p`. Dragging past the other side turns
    /// the rectangle over.
    fn drag(self, r: Rect, mut p: Point, square: bool) -> Rect {
        let [left, top, right, bottom] = self.sides();
        if square && self.is_corner() {
            let fixed = Point::new(if left { r.right } else { r.left }, if top { r.bottom } else { r.top });
            p = squared(fixed, p);
        }
        let x = |moves: bool, v: i32| if moves { p.x } else { v };
        let y = |moves: bool, v: i32| if moves { p.y } else { v };
        span(Point::new(x(left, r.left), y(top, r.top)), Point::new(x(right, r.right), y(bottom, r.bottom)))
    }
}

/// `p` moved so it spans a square with `from`.
fn squared(from: Point, p: Point) -> Point {
    let (dx, dy) = (p.x - from.x, p.y - from.y);
    let side = dx.abs().max(dy.abs());
    let along = |d: i32| if d < 0 { -side } else { side };
    Point::new(from.x + along(dx), from.y + along(dy))
}

/// `p` moved so its direction from `from` is a multiple of 45 degrees.
fn straightened(from: Point, p: Point) -> Point {
    let (dx, dy) = (p.x - from.x, p.y - from.y);
    let (w, h) = (dx.abs(), dy.abs());
    if w > 2 * h {
        Point::new(p.x, from.y)
    } else if h > 2 * w {
        Point::new(from.x, p.y)
    } else {
        squared(from, p)
    }
}

/// The pointer, in pixels of the image.
#[derive(Clone, Copy, Debug)]
pub struct Pointer {
    pub at: Point,
    /// How far from a thin line or a grip a press still counts: a fixed
    /// distance on screen, so it depends on the zoom.
    pub reach: i32,
    /// Shift: squares, straight arrows, and no snapping.
    pub shift: bool,
}

/// What a drag in progress does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    /// Draw the mark at this index from where the press was.
    Draw(usize),
    /// Move a mark, or a picture with its marks.
    Move(Item),
    Grip(Item, Grip),
    /// Choose an area from where the press was.
    Area,
    MoveArea(Rect),
    AreaGrip(Rect, Grip),
    /// Pressed on nothing that moves.
    Nothing,
}

#[derive(Clone, Debug)]
struct Gesture {
    from: Point,
    before: Document,
    drag: Drag,
    /// The pointer has moved far enough for this to be a drag, not a click.
    moved: bool,
    /// The press ended the typing in a balloon.
    left_text: bool,
}

/// An earlier state for undo. The tag tells changes that are one step when they
/// come in a row, such as arrow-key nudges.
#[derive(Clone, Debug)]
struct Step {
    before: Document,
    tag: Option<Tag>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tag {
    /// With how far it has been moved so far.
    Nudge(Item, Point),
    /// Of the mark at this index.
    Size(usize),
    FirstNumber,
}

/// Typing into a balloon, from its first letter until it is left.
#[derive(Clone, Debug)]
struct Writing {
    mark: usize,
    before: Document,
}

#[derive(Clone, Debug, Default)]
pub struct Editor {
    doc: Document,
    undo: Vec<Step>,
    redo: Vec<Document>,
    tool: Tool,
    looks: Looks,
    selected: Option<Item>,
    /// What the crop, copy or cut-out tool has chosen so far.
    area: Option<Rect>,
    gesture: Option<Gesture>,
    writing: Option<Writing>,
    guides: Vec<Guide>,
}

impl Editor {
    pub fn new(mut doc: Document, looks: Looks) -> Editor {
        if doc.marks.is_empty() {
            doc.style = looks.style;
        }
        Editor { doc, looks, ..Editor::default() }
    }

    pub const fn doc(&self) -> &Document {
        &self.doc
    }

    pub const fn tool(&self) -> Tool {
        self.tool
    }

    pub const fn looks(&self) -> &Looks {
        &self.looks
    }

    pub const fn selected(&self) -> Option<Item> {
        self.selected
    }

    pub fn selected_mark(&self) -> Option<&Mark> {
        match self.selected {
            Some(Item::Mark(i)) => self.doc.marks.get(i),
            _ => None,
        }
    }

    pub const fn area(&self) -> Option<Rect> {
        self.area
    }

    /// Lines to show while something snaps into place.
    pub fn guides(&self) -> &[Guide] {
        &self.guides
    }

    /// Whether a mouse button is held on the image.
    pub const fn is_dragging(&self) -> bool {
        self.gesture.is_some()
    }

    /// The balloon being typed into.
    pub fn writing(&self) -> Option<usize> {
        self.writing.as_ref().map(|w| w.mark)
    }

    /// The tool whose settings apply now: that of the selected mark, or the
    /// chosen one.
    pub fn subject(&self) -> Tool {
        self.selected_mark().map_or(self.tool, tool_of)
    }

    pub fn set_tool(&mut self, tool: Tool) {
        self.finish();
        self.tool = tool;
        if tool != Tool::Select {
            self.selected = None;
        }
        self.area = self.whole();
    }

    /// Cropping starts from the whole image, so its edges can be pulled in.
    fn whole(&self) -> Option<Rect> {
        (self.tool == Tool::Crop && !self.doc.canvas.is_empty()).then_some(self.doc.canvas)
    }

    // ---- Pointer -------------------------------------------------------

    pub fn press(&mut self, p: Pointer) {
        let left_text = self.writing.is_some();
        self.finish();
        let before = self.doc.clone();
        let drag = if self.tool.takes_area() { self.press_area(p) } else { self.press_item(p) };
        self.gesture = Some(Gesture { from: p.at, before, drag, moved: false, left_text });
    }

    fn press_area(&self, p: Pointer) -> Drag {
        let Some(area) = self.area else { return Drag::Area };
        if let Some(grip) = grip_at(&self.area_grips(), p) {
            return Drag::AreaGrip(area, grip);
        }
        if area.contains(p.at) && area != self.doc.canvas { Drag::MoveArea(area) } else { Drag::Area }
    }

    fn press_item(&mut self, p: Pointer) -> Drag {
        if let Some(item) = self.selected
            && let Some(grip) = grip_at(&self.grips(p.reach), p)
        {
            return Drag::Grip(item, grip);
        }
        let grabbed = self.would_grab(p);
        if grabbed.is_some() || self.tool == Tool::Select {
            self.selected = self.hit(p);
            return grabbed.map_or(Drag::Nothing, Drag::Move);
        }
        self.draw(p.at)
    }

    /// Start a new mark at `at`.
    fn draw(&mut self, at: Point) -> Drag {
        let area = Rect::at(at, 0, 0);
        let shape = match self.tool {
            Tool::Box => Shape::Box { area },
            Tool::Arrow => Shape::Arrow { from: at, to: at, bend: Bend::Straight },
            Tool::Balloon => Shape::Balloon { area, tip: None, text: String::new(), line: None },
            Tool::Sticker => Shape::Sticker { at, label: self.looks.label },
            Tool::Highlight => Shape::Highlight { area },
            Tool::Redact => Shape::Redact { area, cover: self.looks.cover },
            Tool::Select | Tool::Crop | Tool::Area | Tool::CutOut => return Drag::Nothing,
        };
        let look = self.looks.of(self.tool).unwrap_or(Look { color: Color(0), size: 0 });
        self.doc.marks.push(Mark::new(shape, look.color, look.size));
        let index = self.doc.marks.len() - 1;
        self.selected = Some(Item::Mark(index));
        Drag::Draw(index)
    }

    /// The pointer moved, with the button held.
    pub fn moved(&mut self, p: Pointer) {
        let Some(mut gesture) = self.gesture.take() else { return };
        let travel = (p.at.x - gesture.from.x).abs().max((p.at.y - gesture.from.y).abs());
        gesture.moved |= travel >= (p.reach / 2).max(1);
        if gesture.moved {
            self.guides.clear();
            self.drag_to(&gesture, p);
        }
        self.gesture = Some(gesture);
    }

    /// Always worked out from the document as it was before the press, so
    /// nothing adds up along the way.
    fn drag_to(&mut self, g: &Gesture, p: Pointer) {
        let (dx, dy) = (p.at.x - g.from.x, p.at.y - g.from.y);
        match g.drag {
            Drag::Nothing => {}
            Drag::Draw(index) => {
                let mark = &mut self.doc.marks[index];
                let corner = if p.shift { squared(g.from, p.at) } else { p.at };
                match &mut mark.shape {
                    Shape::Box { area } | Shape::Highlight { area } | Shape::Redact { area, .. } => {
                        *area = span(g.from, corner);
                    }
                    Shape::Arrow { to, .. } => *to = if p.shift { straightened(g.from, p.at) } else { p.at },
                    Shape::Sticker { at, .. } => *at = p.at,
                    // The press is what the balloon points at; its text goes
                    // where the pointer is.
                    Shape::Balloon { area, tip, .. } => {
                        *tip = Some(g.from);
                        let (w, h) = (2 * PADDING + MIN_LINE, 2 * PADDING + mark.size * 4 / 3);
                        *area = Rect::at(Point::new(p.at.x - w / 2, p.at.y - h / 2), w, h);
                    }
                    Shape::Tear { .. } => {}
                }
                self.reshaped(index, &g.before, p);
                self.snap_sticker(index, p);
                self.doc.settle(&g.before, &[Item::Mark(index)]);
            }
            Drag::Move(Item::Mark(index)) => {
                self.doc = g.before.clone();
                self.doc.marks[index].shift(dx, dy);
                self.snap_sticker(index, p);
                self.doc.settle(&g.before, &[Item::Mark(index)]);
            }
            Drag::Move(Item::Picture(index)) => {
                self.doc = g.before.clone();
                let mut to = g.before.whole(index).clip.offset(dx, dy);
                if !p.shift {
                    (to, self.guides) = Snap::new(&other_pictures(&g.before, index), p.reach).rect(to);
                }
                self.doc.fit_picture(index, to);
                self.doc.settle(&g.before, &[Item::Picture(index)]);
            }
            Drag::Grip(item, grip) => {
                self.doc = g.before.clone();
                match item {
                    Item::Mark(index) => {
                        drag_mark_grip(&mut self.doc.marks[index], grip, p);
                        self.reshaped(index, &g.before, p);
                    }
                    Item::Picture(index) => self.drag_picture_grip(&g.before, index, grip, p),
                }
                self.doc.settle(&g.before, &[item]);
            }
            Drag::Area => self.area = self.chosen(span(g.from, p.at)),
            Drag::MoveArea(area) => {
                let canvas = self.doc.canvas;
                let dx = dx.clamp(canvas.left - area.left, canvas.right - area.right);
                let dy = dy.clamp(canvas.top - area.top, canvas.bottom - area.bottom);
                self.area = Some(area.offset(dx, dy));
            }
            Drag::AreaGrip(area, grip) => self.area = self.chosen(grip.drag(area, p.at, false)),
        }
    }

    /// `area` as the tool can use it: on the canvas, and for a cut-out as wide
    /// or tall as the canvas.
    fn chosen(&self, area: Rect) -> Option<Rect> {
        let canvas = self.doc.canvas;
        let area = match (self.tool, self.looks.axis) {
            (Tool::CutOut, Axis::Rows) => Rect { left: canvas.left, right: canvas.right, ..area },
            (Tool::CutOut, Axis::Columns) => Rect { top: canvas.top, bottom: canvas.bottom, ..area },
            _ => area,
        };
        area.intersect(&canvas)
    }

    /// A mark got its shape from the pointer at `p`. With Shift it keeps
    /// exactly that, and an arrow is straight.
    fn reshaped(&mut self, index: usize, before: &Document, p: Pointer) {
        let mark = &mut self.doc.marks[index];
        if !p.shift {
            let canvas = before.canvas_without(index);
            mark.keep_on(canvas, p.reach, before.marks.get(index).and_then(Mark::area));
            mark.bend_on(canvas);
        } else if let Shape::Arrow { bend, .. } = &mut mark.shape {
            *bend = Bend::Straight;
        }
    }

    fn snap_sticker(&mut self, index: usize, p: Pointer) {
        let others = |(i, m): (usize, &Mark)| match m.shape {
            Shape::Sticker { at, .. } if i != index => Some(at),
            _ => None,
        };
        if p.shift {
            return;
        }
        let points: Vec<Point> = self.doc.marks.iter().enumerate().filter_map(others).collect();
        if let Shape::Sticker { at, .. } = &mut self.doc.marks[index].shape {
            (*at, self.guides) = Snap::points(&points, p.reach / 2, *at);
        }
    }

    fn drag_picture_grip(&mut self, before: &Document, index: usize, grip: Grip, p: Pointer) {
        let picture = before.whole(index);
        let mut at = p.at;
        if !p.shift {
            let snap = Snap::new(&other_pictures(before, index), p.reach);
            (at, self.guides) = snap.point(at);
        }
        let upright = |g: &Guide| g.from.x == g.to.x;
        if grip.is_corner() {
            // Scale, keeping the proportions. A snapped side decides the size.
            let clip = picture.clip;
            let [left, top, ..] = grip.sides();
            let fixed = Point::new(if left { clip.right } else { clip.left }, if top { clip.bottom } else { clip.top });
            let part =
                |v: i32, f: i32, size: i32, back: bool| f64::from(if back { f - v } else { v - f }) / f64::from(size);
            let across = part(at.x, fixed.x, clip.width(), left);
            let down = part(at.y, fixed.y, clip.height(), top);
            let scale = match (self.guides.iter().any(upright), self.guides.iter().any(|g| !upright(g))) {
                (true, false) => across,
                (false, true) => down,
                _ => across.max(down),
            };
            let least = f64::from(SMALLEST_PICTURE) / f64::from(clip.width().min(clip.height()));
            let scale = scale.max(least).min(20.0);
            let (w, h) = (round(f64::from(clip.width()) * scale), round(f64::from(clip.height()) * scale));
            let corner = Point::new(if left { fixed.x - w } else { fixed.x }, if top { fixed.y - h } else { fixed.y });
            self.doc.fit_picture(index, Rect::at(corner, w, h));
        } else {
            self.guides.retain(|g| upright(g) == matches!(grip, Grip::Left | Grip::Right));
            // Trim, or bring back what was trimmed, with every part at that
            // side. The marks stay put.
            let all = picture.clip;
            for part in self.doc.pictures.iter_mut().filter(|p| p.image == picture.image) {
                let (place, clip) = (part.place, &mut part.clip);
                let (left, top) = (clip.left + SMALLEST_PICTURE, clip.top + SMALLEST_PICTURE);
                let (right, bottom) = (clip.right - SMALLEST_PICTURE, clip.bottom - SMALLEST_PICTURE);
                match grip {
                    Grip::Left if clip.left == all.left => clip.left = at.x.min(right).max(place.left),
                    Grip::Top if clip.top == all.top => clip.top = at.y.min(bottom).max(place.top),
                    Grip::Right if clip.right == all.right => clip.right = at.x.max(left).min(place.right),
                    Grip::Bottom if clip.bottom == all.bottom => clip.bottom = at.y.max(top).min(place.bottom),
                    _ => {}
                }
            }
        }
    }

    pub fn release(&mut self, p: Pointer) {
        self.moved(p);
        self.guides.clear();
        let Some(g) = self.gesture.take() else { return };
        match g.drag {
            Drag::Draw(index) => self.drawn(index, &g),
            // The text tool on a balloon that is there: type into it.
            Drag::Move(Item::Mark(index)) if !g.moved && self.tool == Tool::Balloon => self.start_writing(index),
            Drag::Move(_) | Drag::Grip(..) => self.remember(g.before, None),
            Drag::Area | Drag::AreaGrip(..) | Drag::MoveArea(_) => {
                // A click beside the choice drops it. One on it changes nothing.
                let stays = g.moved || g.drag != Drag::Area;
                let chosen = self.area.filter(|a| stays && a.width() >= SMALLEST && a.height() >= SMALLEST);
                self.area = chosen.or_else(|| self.whole());
            }
            Drag::Nothing => {}
        }
    }

    /// Finish a mark that was just drawn.
    fn drawn(&mut self, index: usize, g: &Gesture) {
        let mark = &mut self.doc.marks[index];
        let keep = match &mut mark.shape {
            Shape::Sticker { .. } => true,
            // Clicking away only ends the typing.
            Shape::Balloon { .. } if g.left_text && !g.moved => false,
            Shape::Balloon { area, .. } => {
                if !g.moved {
                    // A click makes a text box with its corner there.
                    *area = Rect::at(g.from, 2 * PADDING, 2 * PADDING + mark.size);
                }
                self.writing = Some(Writing { mark: index, before: g.before.clone() });
                return;
            }
            Shape::Arrow { from, to, .. } => span(*from, *to).width().max(span(*from, *to).height()) >= SMALLEST,
            Shape::Box { area } | Shape::Highlight { area } | Shape::Redact { area, .. } | Shape::Tear { area, .. } => {
                area.width() >= SMALLEST && area.height() >= SMALLEST
            }
        };
        if keep {
            self.doc.settle(&g.before, &[Item::Mark(index)]);
            self.remember(g.before.clone(), None);
        } else {
            self.doc = g.before.clone();
            self.selected = None;
        }
    }

    /// Esc: undo the drag in progress, else leave the text, else drop the
    /// chosen area, else go back to selecting, else select nothing.
    pub fn cancel(&mut self) {
        if let Some(drag) = self.gesture.as_ref().map(|g| g.drag) {
            self.finish();
            match drag {
                Drag::MoveArea(area) | Drag::AreaGrip(area, _) => self.area = Some(area),
                Drag::Area => self.area = self.whole(),
                _ => {}
            }
        } else if self.writing.is_some() {
            self.stop_writing();
        } else if self.area.is_some_and(|a| a != self.doc.canvas) {
            self.area = self.whole();
        } else if self.tool != Tool::Select {
            self.set_tool(Tool::Select);
        } else {
            self.selected = None;
        }
    }

    // ---- What is where -------------------------------------------------

    /// The topmost thing under the pointer. A box counts only along its line,
    /// so what it frames can be reached.
    pub fn hit(&self, p: Pointer) -> Option<Item> {
        let near = |far: f64, width: i32| far <= f64::from(width / 2 + p.reach);
        let line = |m: &Mark, width: i32| m.line(self.doc.style).is_some_and(|l| near(l.distance(p.at), width));
        let on = |m: &Mark| match &m.shape {
            Shape::Box { area } => m.is_on_line(*area, self.doc.style, p.at, p.reach),
            Shape::Arrow { .. } => line(m, m.size * 2),
            Shape::Sticker { at, .. } => near(f64::from(p.at.x - at.x).hypot(f64::from(p.at.y - at.y)), m.size),
            Shape::Balloon { area, .. } => {
                m.balloon_clip().is_none_or(|r| r.contains(p.at)) && (area.contains(p.at) || line(m, PADDING))
            }
            Shape::Highlight { area } | Shape::Redact { area, .. } | Shape::Tear { area, .. } => area.contains(p.at),
        };
        let mark = self.doc.marks.iter().rposition(on).map(Item::Mark);
        mark.or_else(|| self.doc.picture_at(p.at).map(Item::Picture))
    }

    /// What a press takes hold of when it is not on a grip. With a drawing tool it
    /// draws, except on the mark just drawn, which moves. Stickers and balloons
    /// never pile up on their own kind.
    pub fn would_grab(&self, p: Pointer) -> Option<Item> {
        self.hit(p).filter(|item| match *item {
            Item::Picture(_) => self.tool == Tool::Select && self.doc.has_others(),
            Item::Mark(i) => {
                let kind = tool_of(&self.doc.marks[i]);
                let same = kind == self.tool && matches!(kind, Tool::Sticker | Tool::Balloon);
                same || self.tool == Tool::Select || self.selected == Some(*item)
            }
        })
    }

    pub fn balloon_at(&self, at: Point) -> Option<usize> {
        self.doc.marks.iter().rposition(|m| {
            matches!(m.shape, Shape::Balloon { area, .. } if area.contains(at))
                && m.balloon_clip().is_none_or(|r| r.contains(at))
        })
    }

    /// The grips of the selected thing. A picture's corners scale it and its
    /// sides trim it. Something small, compared with the `reach` of a press,
    /// has only corners, or there would be no room left to move it by.
    pub fn grips(&self, reach: i32) -> Vec<(Grip, Point)> {
        let around = |r: Rect| {
            let sides = Grip::SIDES.into_iter().filter(|g| {
                let along = if matches!(g, Grip::Top | Grip::Bottom) { r.width() } else { r.height() };
                along >= 4 * reach
            });
            Grip::CORNERS.into_iter().chain(sides).map(|g| (g, g.on(r))).collect::<Vec<_>>()
        };
        match self.selected {
            Some(Item::Picture(i)) => around(self.doc.whole(i).clip),
            Some(Item::Mark(i)) => match self.doc.marks.get(i).map(|m| &m.shape) {
                Some(Shape::Box { area } | Shape::Highlight { area } | Shape::Redact { area, .. }) => around(*area),
                Some(Shape::Arrow { from, to, .. }) => vec![(Grip::To, *to), (Grip::From, *from)],
                Some(Shape::Balloon { area, tip, .. }) => {
                    let sides = [Grip::Left, Grip::Right].map(|g| (g, g.on(*area)));
                    sides.into_iter().chain(tip.map(|t| (Grip::Tip, t))).collect()
                }
                Some(Shape::Sticker { .. } | Shape::Tear { .. }) | None => Vec::new(),
            },
            None => Vec::new(),
        }
    }

    /// The grips of the area chosen for cropping, copying or cutting out.
    pub fn area_grips(&self) -> Vec<(Grip, Point)> {
        let Some(area) = self.area else { return Vec::new() };
        let grips: &[Grip] = match (self.tool, self.looks.axis) {
            (Tool::CutOut, Axis::Rows) => &[Grip::Top, Grip::Bottom],
            (Tool::CutOut, Axis::Columns) => &[Grip::Left, Grip::Right],
            _ => &[Grip::CORNERS, Grip::SIDES].concat(),
        };
        grips.iter().map(|g| (*g, g.on(area))).collect()
    }

    /// The grip under the pointer, of the area or the selected thing.
    pub fn grip_under(&self, p: Pointer) -> Option<Grip> {
        if self.tool.takes_area() { grip_at(&self.area_grips(), p) } else { grip_at(&self.grips(p.reach), p) }
    }

    // ---- Commands ------------------------------------------------------

    /// End typing, keeping the text, or a drag, leaving everything as it was
    /// before the press.
    pub fn finish(&mut self) {
        if let Some(g) = self.gesture.take() {
            self.guides.clear();
            self.doc = g.before;
            if matches!(g.drag, Drag::Draw(_)) {
                self.selected = None;
            }
        }
        self.stop_writing();
    }

    /// Record a change made since `before`, if there was one.
    fn remember(&mut self, before: Document, tag: Option<Tag>) {
        if before == self.doc {
            return;
        }
        self.redo.clear();
        if tag.is_none() || self.undo.last().is_none_or(|s| s.tag != tag) {
            self.undo.push(Step { before, tag });
        }
        // Changes in a row that end where they began are no step.
        self.undo.pop_if(|step| step.before == self.doc);
    }

    /// Change the document as one step. `edit` also gets it as it was before.
    fn change(&mut self, tag: Option<Tag>, edit: impl FnOnce(&mut Document, &Document)) {
        self.finish();
        let before = self.doc.clone();
        edit(&mut self.doc, &before);
        self.remember(before, tag);
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) {
        self.finish();
        if let Some(step) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.doc, step.before));
            self.after_time_travel();
        }
    }

    pub fn redo(&mut self) {
        self.finish();
        if let Some(next) = self.redo.pop() {
            let before = std::mem::replace(&mut self.doc, next);
            self.undo.push(Step { before, tag: None });
            self.after_time_travel();
        }
    }

    fn after_time_travel(&mut self) {
        self.selected = None;
        self.area = self.whole();
    }

    /// What is selected once a drag or typing has ended. A mark that was not
    /// finished is gone then, so look only after that.
    fn settled(&mut self) -> Option<Item> {
        self.finish();
        self.selected
    }

    /// Paste an image below what is there, ready to be moved.
    pub fn paste(&mut self, image: ImageId, width: i32, height: i32) {
        self.change(None, |doc, _| doc.add_picture(image, width, height));
        self.set_tool(Tool::Select);
        self.selected = Some(Item::Picture(self.doc.pictures.len() - 1));
    }

    /// Whether something is selected that can be taken away. The only picture
    /// cannot, or nothing would be left to edit.
    pub fn can_delete(&self) -> bool {
        match self.selected {
            Some(Item::Mark(_)) => true,
            Some(Item::Picture(_)) => self.doc.has_others(),
            None => false,
        }
    }

    pub fn delete(&mut self) {
        let Some(item) = self.settled().filter(|_| self.can_delete()) else { return };
        self.change(None, |doc, before| {
            match item {
                Item::Mark(i) => drop(doc.marks.remove(i)),
                Item::Picture(i) => {
                    let whole = before.whole(i);
                    doc.pictures.retain(|p| p.image != whole.image);
                    doc.marks.retain(|m| !matches!(m.shape, Shape::Tear { area, .. } if before.joins(area, &whole)));
                    doc.forget_gone();
                }
            }
            doc.settle(before, &[]);
        });
        self.selected = None;
    }

    /// Copy the selected mark next to itself.
    pub fn duplicate(&mut self) {
        self.finish();
        let Some(mut copy) = self.selected_mark().cloned() else { return };
        copy.shift(GAP, GAP);
        self.change(None, |doc, before| {
            doc.marks.push(copy);
            doc.settle(before, &[Item::Mark(doc.marks.len() - 1)]);
        });
        self.selected = Some(Item::Mark(self.doc.marks.len() - 1));
    }

    /// Move the selected thing with the arrow keys. Presses in a row are
    /// worked out together, from where it was before the first.
    pub fn nudge(&mut self, dx: i32, dy: i32) {
        let Some(item) = self.settled() else { return };
        let mut by = Point::new(dx, dy);
        let again = |step: &mut Step| matches!(step.tag, Some(Tag::Nudge(i, _)) if i == item);
        if let Some(Step { before, tag: Some(Tag::Nudge(_, far)) }) = self.undo.pop_if(again) {
            by = Point::new(far.x + dx, far.y + dy);
            self.doc = before;
            self.redo.clear();
        }
        self.change(Some(Tag::Nudge(item, by)), |doc, start| {
            match item {
                Item::Mark(i) => doc.marks[i].shift(by.x, by.y),
                Item::Picture(i) if doc.has_others() => {
                    let to = doc.whole(i).clip.offset(by.x, by.y);
                    doc.fit_picture(i, to);
                }
                Item::Picture(_) => {}
            }
            doc.settle(start, &[item]);
        });
    }

    /// Put the selected picture on top of the others, or below them.
    pub fn raise(&mut self, to_top: bool) {
        let Some(Item::Picture(i)) = self.settled() else { return };
        let to = if to_top { self.doc.pictures.len() - 1 } else { 0 };
        self.change(None, |doc, _| {
            let image = doc.pictures[i].image;
            doc.pictures.sort_by_key(|p| (p.image == image) == to_top);
        });
        self.selected = Some(Item::Picture(to));
    }

    /// Carry out the crop or cut-out that has been chosen.
    pub fn apply_area(&mut self) {
        let Some(area) = self.area else { return };
        let Looks { axis, tear, .. } = self.looks;
        match self.tool {
            Tool::Crop => self.change(None, |doc, _| doc.crop(area)),
            Tool::CutOut => self.change(None, |doc, _| doc.cut_out(axis, area, tear)),
            _ => return,
        }
        self.set_tool(Tool::Select);
    }

    // ---- Settings of the tool or the selected mark ---------------------

    /// Change the mark being typed into, or else the selected one as one step.
    fn restyle(&mut self, edit: impl Fn(&mut Mark)) {
        if let Some(w) = &self.writing {
            // Part of the same step as the typing.
            edit(&mut self.doc.marks[w.mark]);
            self.doc.settle(&w.before, &[Item::Mark(w.mark)]);
        } else if let Some(Item::Mark(i)) = self.settled() {
            self.change(None, |doc, before| {
                edit(&mut doc.marks[i]);
                doc.settle(before, &[Item::Mark(i)]);
            });
        }
    }

    pub fn set_color(&mut self, color: Color) {
        let subject = self.subject();
        if let Some(look) = self.looks.of_mut(subject) {
            look.color = color;
            self.restyle(|m| m.color = color);
        }
    }

    /// Sizes tried in a row are one step, and each starts from what was there
    /// before the first. A box at the edge moves in for a wide line, and would
    /// otherwise stay there when a thin one is chosen again.
    pub fn set_size(&mut self, size: i32) {
        let subject = self.subject();
        let Some(look) = self.looks.of_mut(subject) else { return };
        look.size = size;
        if self.writing.is_some() {
            return self.restyle(|m| m.size = size);
        }
        let Some(Item::Mark(i)) = self.settled() else { return };
        let tag = Some(Tag::Size(i));
        if let Some(first) = self.undo.pop_if(|step| step.tag == tag) {
            self.doc = first.before;
            self.redo.clear();
        }
        self.change(tag, |doc, before| {
            let canvas = doc.canvas_without(i);
            let mark = &mut doc.marks[i];
            if mark.size != size {
                mark.size = size;
                mark.keep_on(canvas, 0, None);
                doc.settle(before, &[Item::Mark(i)]);
            }
        });
    }

    pub fn set_label(&mut self, new: Label) {
        self.looks.label = new;
        self.restyle(|m| {
            if let Shape::Sticker { label, .. } = &mut m.shape {
                *label = new;
            }
        });
    }

    pub fn set_cover(&mut self, new: Cover) {
        self.looks.cover = new;
        self.restyle(|m| {
            if let Shape::Redact { cover, .. } = &mut m.shape {
                *cover = new;
            }
        });
    }

    /// Give the selected balloon a pointer, or take it away.
    pub fn set_pointer(&mut self, on: bool) {
        self.restyle(|m| {
            if let Shape::Balloon { area, tip, .. } = &mut m.shape {
                *tip = on.then(|| tip.unwrap_or(Point::new(area.left - 24, area.bottom + 40)));
            }
        });
    }

    pub fn set_axis(&mut self, axis: Axis) {
        if self.looks.axis != axis {
            self.looks.axis = axis;
            self.area = None;
        }
    }

    pub const fn set_tear(&mut self, tear: bool) {
        self.looks.tear = tear;
    }

    pub fn set_first_number(&mut self, first: i32) {
        self.change(Some(Tag::FirstNumber), |doc, _| doc.first_number = first);
    }

    pub fn set_border(&mut self, border: bool) {
        self.change(None, |doc, _| doc.border = border);
    }

    /// Draw the marks in another style, also those of the next images. This is
    /// a setting and not a step: undo leaves it as it is.
    pub fn set_style(&mut self, style: Style) {
        self.finish();
        self.looks.style = style;
        let canvas = self.doc.canvas;
        let steps = self.undo.iter_mut().map(|s| &mut s.before);
        for doc in steps.chain(&mut self.redo).chain([&mut self.doc]) {
            doc.set_style(style);
        }
        // What was chosen stays, as far as it is still on the canvas.
        self.area = match self.area {
            Some(area) if area == canvas => Some(self.doc.canvas),
            Some(area) => self.chosen(area).or_else(|| self.whole()),
            None => None,
        };
    }

    // ---- Text ----------------------------------------------------------

    /// Start typing into the balloon at `mark`. Not while an area is chosen:
    /// nothing is selected then, or a crop could take the selected mark away.
    pub fn start_writing(&mut self, mark: usize) {
        self.finish();
        if matches!(self.doc.marks.get(mark), Some(Mark { shape: Shape::Balloon { .. }, .. })) {
            self.selected = Some(Item::Mark(mark));
            self.writing = Some(Writing { mark, before: self.doc.clone() });
        }
    }

    /// The text of the balloon being typed into, as it now reads.
    pub fn write(&mut self, new: &str) {
        let Some(w) = &self.writing else { return };
        if let Some(Mark { shape: Shape::Balloon { text, .. }, text_clip, .. }) = self.doc.marks.get_mut(w.mark)
            && text != new
        {
            // New lines must be visible while typing. Opening the text alone keeps the crop.
            *text_clip = None;
            new.clone_into(text);
        }
    }

    /// Leave the balloon. One without text goes away.
    pub fn stop_writing(&mut self) {
        let Some(w) = self.writing.take() else { return };
        if let Some(Mark { shape: Shape::Balloon { text, .. }, .. }) = self.doc.marks.get(w.mark)
            && text.trim().is_empty()
        {
            self.doc.marks.remove(w.mark);
            self.selected = None;
            self.doc.settle(&w.before, &[]);
        }
        self.remember(w.before, None);
    }

    /// Size the balloons to their text. Call after every change; `measure`
    /// returns the size of a text at a font size, wrapped at a line length.
    pub fn fit_balloons(&mut self, measure: impl FnMut(&str, i32, i32) -> (i32, i32)) {
        let before = self.doc.clone();
        self.doc.fit_balloons(measure);
        if let Some(w) = &self.writing
            && let Some(area) = before.marks.get(w.mark).and_then(Mark::area)
            // Only one that has grown. One beside the image is meant to be there.
            && self.doc.marks[w.mark].area() != Some(area)
            && w.before.canvas.contains(area.center())
        {
            self.doc.keep_inside(w.mark, w.before.canvas);
        }
        if self.doc == before {
            return;
        }
        let grown = |(i, (a, b)): (usize, (&Mark, &Mark))| (a != b).then_some(Item::Mark(i));
        let items: Vec<Item> = self.doc.marks.iter().zip(&before.marks).enumerate().filter_map(grown).collect();
        // Judge by the canvas before typing began, or a balloon that grows
        // and shrinks again would leave space behind.
        let base = self.writing.as_ref().map_or(before, |w| w.before.clone());
        self.doc.settle(&base, &items);
    }
}

fn tool_of(mark: &Mark) -> Tool {
    match mark.shape {
        Shape::Box { .. } => Tool::Box,
        Shape::Arrow { .. } => Tool::Arrow,
        Shape::Sticker { .. } => Tool::Sticker,
        Shape::Balloon { .. } => Tool::Balloon,
        Shape::Highlight { .. } => Tool::Highlight,
        Shape::Redact { .. } => Tool::Redact,
        Shape::Tear { .. } => Tool::CutOut,
    }
}

fn other_pictures(doc: &Document, index: usize) -> Vec<Rect> {
    let others = doc.pictures.iter().filter(|p| p.image != doc.pictures[index].image);
    others.map(|p| p.clip).collect()
}

fn drag_mark_grip(mark: &mut Mark, grip: Grip, p: Pointer) {
    match &mut mark.shape {
        Shape::Box { area } | Shape::Highlight { area } | Shape::Redact { area, .. } => {
            let new = grip.drag(*area, p.at, p.shift);
            *area = Rect::new(new.left, new.top, new.right.max(new.left + 1), new.bottom.max(new.top + 1));
        }
        Shape::Arrow { from, to, .. } => {
            let (end, other) = if grip == Grip::To { (to, *from) } else { (from, *to) };
            *end = if p.shift { straightened(other, p.at) } else { p.at };
        }
        Shape::Balloon { tip, .. } if grip == Grip::Tip => *tip = Some(p.at),
        // Setting the width by hand; the height follows from the text.
        Shape::Balloon { area, line, .. } => {
            let left = grip == Grip::Left;
            let width = if left { area.right - p.at.x } else { p.at.x - area.left };
            let new = (width - 2 * PADDING).max(MIN_LINE);
            *line = Some(new);
            let full = new + 2 * PADDING;
            if left {
                area.left = area.right - full;
            } else {
                area.right = area.left + full;
            }
        }
        Shape::Sticker { .. } | Shape::Tear { .. } => {}
    }
}

fn grip_at(grips: &[(Grip, Point)], p: Pointer) -> Option<Grip> {
    let far = |at: Point| (at.x - p.at.x).abs().max((at.y - p.at.y).abs());
    let nearest = grips.iter().min_by_key(|(_, at)| far(*at))?;
    (far(nearest.1) <= p.reach).then_some(nearest.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(x: i32, y: i32) -> Pointer {
        Pointer { at: Point::new(x, y), reach: 6, shift: false }
    }

    const fn shift(x: i32, y: i32) -> Pointer {
        Pointer { shift: true, ..at(x, y) }
    }

    fn drag(e: &mut Editor, from: Pointer, to: Pointer) {
        e.press(from);
        // Through a point in between, as a real drag goes.
        e.moved(at(from.at.x.midpoint(to.at.x), from.at.y.midpoint(to.at.y)));
        e.moved(to);
        e.release(to);
    }

    fn click(e: &mut Editor, x: i32, y: i32) {
        e.press(at(x, y));
        e.release(at(x, y));
    }

    /// An editor with one 400 x 300 picture and nothing to undo.
    fn editor() -> Editor {
        let mut doc = Document::new();
        doc.add_picture(ImageId(0), 400, 300);
        Editor::new(doc, Looks::default())
    }

    fn labels(e: &Editor) -> Vec<String> {
        e.doc().labels().into_iter().flatten().collect()
    }

    fn last(e: &Editor) -> &Shape {
        &e.doc().marks.last().expect("a mark").shape
    }

    #[test]
    fn each_tool_draws_its_mark_and_undo_takes_it_back() {
        let mut e = editor();
        let empty = e.doc().clone();
        for tool in [Tool::Box, Tool::Arrow, Tool::Sticker, Tool::Highlight, Tool::Redact] {
            e.set_tool(tool);
            drag(&mut e, at(300, 200), at(100, 80));
            assert_eq!(tool_of(e.selected_mark().expect("selected")), tool);
            match last(&e) {
                Shape::Box { area } | Shape::Highlight { area } | Shape::Redact { area, .. } => {
                    assert_eq!(*area, Rect::new(100, 80, 300, 200), "{tool:?}, dragged up and to the left");
                }
                Shape::Arrow { from, to, .. } => {
                    assert_eq!((*from, *to), (Point::new(300, 200), Point::new(100, 80)));
                }
                Shape::Sticker { at, .. } => assert_eq!(*at, Point::new(100, 80)),
                other => panic!("{other:?}"),
            }
            let drawn = e.doc().clone();
            e.undo();
            assert_eq!(*e.doc(), empty);
            e.redo();
            assert_eq!(*e.doc(), drawn);
            e.undo();
        }
    }

    #[test]
    fn a_click_without_a_drag_draws_only_a_sticker() {
        for tool in [Tool::Box, Tool::Arrow, Tool::Highlight, Tool::Redact] {
            let mut e = editor();
            e.set_tool(tool);
            click(&mut e, 50, 50);
            assert!(e.doc().marks.is_empty() && !e.can_undo() && e.selected().is_none(), "{tool:?}");
        }
        let mut e = editor();
        e.set_tool(Tool::Sticker);
        click(&mut e, 50, 50);
        click(&mut e, 50, 150);
        click(&mut e, 50, 250);
        assert_eq!(labels(&e), ["1", "2", "3"]);
        // Clicking one selects it rather than adding a fourth.
        click(&mut e, 52, 148);
        assert_eq!(e.doc().marks.len(), 3);
        e.delete();
        assert_eq!(labels(&e), ["1", "2"]);
        e.undo();
        assert_eq!(labels(&e), ["1", "2", "3"]);
    }

    #[test]
    fn shift_makes_squares_and_straight_arrows() {
        let mut e = editor();
        e.set_tool(Tool::Box);
        drag(&mut e, at(50, 50), shift(150, 90));
        assert_eq!(*last(&e), Shape::Box { area: Rect::new(50, 50, 150, 150) });
        e.set_tool(Tool::Arrow);
        drag(&mut e, at(50, 50), shift(150, 70));
        let straight = |from, to| Shape::Arrow { from, to, bend: Bend::Straight };
        assert_eq!(*last(&e), straight(Point::new(50, 50), Point::new(150, 50)));
        drag(&mut e, at(200, 200), shift(260, 130));
        assert_eq!(*last(&e), straight(Point::new(200, 200), Point::new(270, 130)));
    }

    #[test]
    fn an_arrow_bends_and_is_taken_hold_of_where_it_is_drawn() {
        let mut e = editor();
        e.set_tool(Tool::Arrow);
        drag(&mut e, at(50, 200), at(350, 200));
        assert!(matches!(last(&e), Shape::Arrow { bend: Bend::Left, .. }));
        e.set_tool(Tool::Select);
        let (bow, middle) = (at(200, 170), at(200, 200));
        assert_eq!([e.hit(bow), e.hit(middle)], [Some(Item::Mark(0)), Some(Item::Picture(0))]);
        e.set_style(Style::Solid);
        assert_eq!([e.hit(bow), e.hit(middle)], [Some(Item::Picture(0)), Some(Item::Mark(0))]);
        // Along the upper edge it bends down, so the canvas stays as it is.
        let canvas = e.doc().canvas;
        e.set_style(Style::Pen);
        e.set_tool(Tool::Arrow);
        drag(&mut e, at(50, 10), at(350, 10));
        assert!(matches!(last(&e), Shape::Arrow { bend: Bend::Right, .. }));
        assert_eq!(e.doc().canvas, canvas);
        // Its end is dragged with Shift, and then without.
        drag(&mut e, at(350, 10), shift(350, 14));
        assert!(matches!(last(&e), Shape::Arrow { bend: Bend::Straight, .. }));
        drag(&mut e, at(350, 10), at(300, 150));
        assert!(matches!(last(&e), Shape::Arrow { bend: Bend::Left, .. }));
    }

    #[test]
    fn a_box_drawn_or_pulled_to_the_edge_does_not_widen_the_image() {
        let mut e = editor();
        let canvas = e.doc().canvas;
        e.set_tool(Tool::Box);
        drag(&mut e, at(-4, 100), at(405, 140));
        assert_eq!(*last(&e), Shape::Box { area: Rect::new(5, 100, 395, 140) });
        drag(&mut e, at(200, 140), at(200, 302));
        assert_eq!((last(&e), e.doc().canvas), (&Shape::Box { area: Rect::new(5, 100, 395, 295) }, canvas));
        drag(&mut e, at(200, 295), shift(200, 299));
        assert_eq!(*last(&e), Shape::Box { area: Rect::new(5, 100, 395, 299) }, "exactly there, with Shift");
        // A wider line, in either style, finds its room inside as well.
        for (size, area) in [(10, Rect::new(16, 100, 384, 284)), (2, Rect::new(5, 100, 395, 296))] {
            e.set_size(size);
            assert_eq!((last(&e), e.doc().canvas), (&Shape::Box { area }, canvas), "{size} wide");
            e.set_style(Style::Solid);
            assert_eq!(e.doc().canvas, canvas);
            e.set_style(Style::Pen);
        }
        // Around something at the very top, there is room for it on the sides.
        e.set_size(10);
        drag(&mut e, at(0, 0), at(400, 25));
        assert_eq!(*last(&e), Shape::Box { area: Rect::new(16, 0, 384, 25) });
        assert_eq!(e.doc().canvas, Rect { top: -24, ..canvas });
    }

    #[test]
    fn sizes_tried_in_a_row_are_one_step_and_leave_a_box_where_it_was() {
        // Along the edge, exactly on it, and beside the image.
        for (from, to) in [(at(0, 0), at(400, 60)), (at(0, 0), shift(200, 200)), (at(-40, 100), at(200, 140))] {
            let mut e = editor();
            e.set_tool(Tool::Box);
            drag(&mut e, from, to);
            let drawn = e.doc().clone();
            for size in [10, 6, 10, 3] {
                e.set_size(size);
            }
            assert_eq!(*e.doc(), drawn);
            e.set_size(10);
            e.set_size(6);
            assert_eq!(e.selected_mark().map(|m| m.size), Some(6));
            e.undo();
            assert_eq!(*e.doc(), drawn);
            e.undo();
            assert!(e.doc().marks.is_empty(), "nothing in between, not even back at the first size");
        }
    }

    #[test]
    fn the_room_a_box_makes_for_itself_is_no_edge_to_keep_it_on() {
        let mut e = editor();
        e.set_tool(Tool::Box);
        drag(&mut e, at(-40, 100), at(200, 140));
        let beside = Rect::new(-40, 100, 200, 140);
        for size in [10, 3] {
            e.set_size(size);
            assert_eq!(*last(&e), Shape::Box { area: beside }, "{size} wide");
        }
        drag(&mut e, at(-40, 120), at(-50, 120));
        assert_eq!(*last(&e), Shape::Box { area: Rect { left: -50, ..beside } });
    }

    #[test]
    fn a_style_is_a_setting_that_undo_leaves_alone() {
        let mut e = editor();
        for (tool, y) in [(Tool::Box, 50), (Tool::Arrow, 150), (Tool::Highlight, 250)] {
            e.set_tool(tool);
            drag(&mut e, at(50, y), at(300, y + 30));
        }
        e.undo();
        e.set_style(Style::Solid);
        assert_eq!((e.doc().style, e.doc().marks.len(), e.can_redo()), (Style::Solid, 2, true));
        for step in [Editor::undo, Editor::undo, Editor::redo, Editor::redo, Editor::redo] {
            step(&mut e);
            assert_eq!(e.doc().style, Style::Solid);
        }
        assert_eq!(e.doc().marks.len(), 3);
        // The next image starts out like it, and a finished one stays as it is.
        let looks = *e.looks();
        assert_eq!(Editor::new(editor().doc().clone(), looks).doc().style, Style::Solid);
        e.set_style(Style::Pen);
        assert_eq!(Editor::new(e.doc().clone(), looks).doc().style, Style::Pen);
    }

    #[test]
    fn what_is_chosen_stays_on_the_canvas_when_the_style_changes_it() {
        // Moved up there, the bow of an arrow makes room above the picture
        // that a straight one does not need.
        for tool in [Tool::Crop, Tool::Area] {
            let mut e = editor();
            e.set_tool(Tool::Arrow);
            drag(&mut e, at(50, 200), at(350, 200));
            drag(&mut e, at(200, 170), at(200, -20));
            let tall = e.doc().canvas;
            assert!(tall.top < -20, "{tall:?}");
            e.set_tool(tool);
            drag(&mut e, at(50, 90), at(90, tall.top));
            e.set_style(Style::Solid);
            assert_eq!(e.doc().canvas, Rect::new(0, 0, 400, 300));
            assert_eq!(e.area(), Some(Rect::new(50, 0, 90, 90)), "{tool:?}");
            // All of it is still all of it.
            e.set_style(Style::Pen);
            drag(&mut e, at(0, 300), at(400, tall.top));
            assert_eq!(e.area(), Some(tall));
            e.set_style(Style::Solid);
            assert_eq!(e.area(), Some(e.doc().canvas));
            // It can still be moved, which needs an area that fits.
            drag(&mut e, at(50, 90), at(90, 50));
            drag(&mut e, at(70, 70), at(70, 900));
            assert_eq!(e.area(), Some(Rect::new(50, 260, 90, 300)));
        }
    }

    #[test]
    fn choosing_a_style_ends_the_typing_and_keeps_the_text() {
        let mut e = editor();
        e.set_tool(Tool::Balloon);
        drag(&mut e, at(50, 50), at(200, 150));
        e.write("text");
        e.set_style(Style::Solid);
        assert_eq!((e.writing(), e.doc().marks.len(), e.doc().style), (None, 1, Style::Solid));
        e.undo();
        assert_eq!((e.doc().marks.len(), e.doc().style), (0, Style::Solid));
    }

    #[test]
    fn a_tool_remembers_its_look_and_changes_the_selected_mark() {
        let mut e = editor();
        let blue = Color(0x001E_88E5);
        e.set_tool(Tool::Box);
        drag(&mut e, at(20, 20), at(120, 80));
        e.set_color(blue);
        e.set_size(6);
        assert_eq!(e.selected_mark().map(|m| (m.color, m.size)), Some((blue, 6)));
        drag(&mut e, at(200, 100), at(300, 180));
        assert_eq!(e.selected_mark().map(|m| (m.color, m.size)), Some((blue, 6)), "the next box too");
        e.set_tool(Tool::Arrow);
        drag(&mut e, at(200, 200), at(300, 280));
        assert_eq!(e.selected_mark().map(|m| (m.color, m.size)), Some((RED, 6)), "but not an arrow");
        // Selecting a box shows the box settings.
        e.set_tool(Tool::Select);
        click(&mut e, 20, 50);
        assert_eq!(e.subject(), Tool::Box);
    }

    #[test]
    fn a_box_is_hit_on_its_line_only() {
        let mut e = editor();
        e.set_tool(Tool::Box);
        drag(&mut e, at(50, 50), at(250, 200));
        e.set_tool(Tool::Select);
        assert_eq!(e.hit(at(50, 120)), Some(Item::Mark(0)));
        assert_eq!(e.hit(at(150, 120)), Some(Item::Picture(0)));
        assert_eq!(e.hit(at(500, 500)), None);
        // A pen goes round further out than the box, more so if it is wide.
        click(&mut e, 50, 120);
        e.set_size(10);
        let out = e.selected_mark().and_then(|m| m.extent(Style::Pen)).expect("a line");
        assert_eq!(e.hit(at(out.left - 5, 120)), Some(Item::Mark(0)));
        assert_eq!(e.hit(at(out.left - 7, 120)), Some(Item::Picture(0)));
        assert_eq!(e.hit(at(50 + 5 + 6, 120)), Some(Item::Mark(0)));
        assert_eq!(e.hit(at(50 + 5 + 9, 120)), Some(Item::Picture(0)));
    }

    #[test]
    fn a_click_does_not_move_what_it_selects() {
        let mut e = editor();
        e.set_tool(Tool::Redact);
        drag(&mut e, at(100, 100), at(200, 150));
        e.set_tool(Tool::Select);
        let before = e.doc().clone();
        e.press(at(150, 120));
        e.moved(at(151, 121));
        e.release(at(151, 121));
        assert_eq!(*e.doc(), before);
        assert_eq!(e.selected(), Some(Item::Mark(0)));
    }

    #[test]
    fn grips_resize_and_can_be_dragged_through() {
        let mut e = editor();
        e.set_tool(Tool::Box);
        drag(&mut e, at(100, 100), at(200, 150));
        drag(&mut e, at(200, 125), at(300, 0));
        assert_eq!(*last(&e), Shape::Box { area: Rect::new(100, 100, 300, 150) }, "a side moves one way");
        drag(&mut e, at(300, 150), at(40, 60));
        assert_eq!(*last(&e), Shape::Box { area: Rect::new(40, 60, 100, 100) }, "a corner past the other");
        e.set_tool(Tool::Arrow);
        drag(&mut e, at(100, 200), at(200, 200));
        drag(&mut e, at(200, 200), at(250, 260));
        let (from, to) = (Point::new(100, 200), Point::new(250, 260));
        assert_eq!(*last(&e), Shape::Arrow { from, to, bend: Bend::Left });
        assert_eq!(e.doc().marks.len(), 2, "with the drawing tool still chosen");
    }

    #[test]
    fn a_pasted_picture_is_selected_moves_snaps_and_scales() {
        let mut e = editor();
        e.paste(ImageId(1), 200, 100);
        assert_eq!((e.tool(), e.selected()), (Tool::Select, Some(Item::Picture(1))));
        assert_eq!(e.doc().canvas, Rect::new(0, 0, 400, 416));
        // To the right of the first, 3 px short of touching it.
        drag(&mut e, at(100, 366), at(503, 48));
        assert_eq!(e.doc().pictures[1].clip, Rect::new(400, 0, 600, 100));
        assert_eq!(e.doc().canvas, Rect::new(0, 0, 600, 300));
        assert!(e.guides().is_empty(), "guides go away on release");
        // Its corner, to twice the size.
        drag(&mut e, at(600, 100), at(800, 190));
        assert_eq!(e.doc().pictures[1].clip, Rect::new(400, 0, 800, 200));
        e.undo();
        e.undo();
        e.undo();
        assert_eq!(e.doc().pictures.len(), 1);
        assert_eq!(e.doc().canvas, Rect::new(0, 0, 400, 300));
    }

    #[test]
    fn a_scaled_side_snaps_to_the_other_pictures_width() {
        // Also from right on the line, and from below the corner.
        for to in [at(397, 500), at(397, 530), at(400, 530)] {
            let mut e = editor();
            e.paste(ImageId(1), 200, 100); // 0, 316
            drag(&mut e, at(200, 416), to);
            assert_eq!(e.doc().pictures[1].clip, Rect::new(0, 316, 400, 516), "{to:?}");
        }
        // A side only goes one way, so there is nothing to line up the other way.
        let mut e = editor();
        e.paste(ImageId(1), 200, 100);
        e.press(at(200, 366));
        e.moved(at(150, 318));
        assert!(e.guides().is_empty(), "{:?}", e.guides());
    }

    #[test]
    fn a_picture_side_trims_and_brings_back() {
        let mut e = editor();
        e.paste(ImageId(1), 200, 100); // 0, 316 to 200, 416
        drag(&mut e, at(200, 366), at(120, 366));
        assert_eq!(e.doc().pictures[1].clip, Rect::new(0, 316, 120, 416));
        assert_eq!(e.doc().pictures[1].place, Rect::new(0, 316, 200, 416));
        drag(&mut e, at(120, 366), at(390, 366));
        assert_eq!(e.doc().pictures[1].clip, Rect::new(0, 316, 200, 416), "no further than the image");
    }

    #[test]
    fn a_picture_on_its_own_does_not_move() {
        let mut e = editor();
        let before = e.doc().clone();
        drag(&mut e, at(100, 100), at(200, 200));
        assert_eq!(*e.doc(), before);
        e.nudge(5, 0);
        assert_eq!(*e.doc(), before);
        assert!(!e.can_undo());
    }

    #[test]
    fn the_parts_of_a_cut_out_stay_one_picture() {
        let mut e = editor();
        e.set_tool(Tool::CutOut);
        drag(&mut e, at(100, 100), at(110, 200));
        e.apply_area();
        let cut = e.doc().clone();
        drag(&mut e, at(100, 50), at(200, 90));
        assert_eq!((e.doc(), e.selected()), (&cut, Some(Item::Picture(0))), "on its own it has nowhere to go");
        assert!(!e.can_delete());
        // Beside another picture its parts and the seam go together.
        let looks = |e: &Editor| {
            let clips = e.doc().pictures.iter().filter(|p| p.image == ImageId(0)).map(|p| p.clip);
            (clips.collect::<Vec<_>>(), e.doc().marks[0].area())
        };
        e.paste(ImageId(1), 200, 100);
        drag(&mut e, at(100, 50), shift(600, 50));
        let two = |left, right| [Rect::new(left, 0, right, 100), Rect::new(left, 114, right, 214)];
        assert_eq!(looks(&e), (two(500, 900).into(), Some(Rect::new(500, 100, 900, 114))));
        drag(&mut e, at(900, 214), shift(1300, 428));
        let twice = [Rect::new(500, 0, 1300, 200), Rect::new(500, 228, 1300, 428)];
        assert_eq!(looks(&e), (twice.into(), Some(Rect::new(500, 200, 1300, 228))));
        e.undo();
        click(&mut e, 600, 50);
        drag(&mut e, at(900, 107), shift(700, 107));
        assert_eq!(looks(&e).0, two(500, 700), "both are trimmed");
        drag(&mut e, at(600, 214), shift(600, 150));
        assert_eq!(
            looks(&e).0,
            [Rect::new(500, 0, 700, 100), Rect::new(500, 114, 700, 150)],
            "only the lower one ends there"
        );
        e.raise(true);
        assert_eq!(e.doc().pictures.iter().map(|p| p.image.0).collect::<Vec<_>>(), [1, 0, 0]);
        e.delete();
        assert_eq!((e.doc().pictures.len(), e.doc().marks.len()), (1, 0));
    }

    #[test]
    fn a_black_out_over_both_parts_of_a_deleted_picture_is_there_for_the_other() {
        let mut doc = Document::new();
        doc.add_picture(ImageId(0), 400, 300);
        doc.cut_out(Axis::Rows, Rect::new(0, 100, 400, 200), true);
        let area = Rect::new(50, 80, 150, 130);
        doc.marks.push(Mark::new(Shape::Redact { area, cover: Cover::Black }, RED, 0));
        let mut e = Editor::new(doc, Looks::default());
        e.paste(ImageId(1), 400, 300); // 0, 230 to 400, 530
        e.nudge(0, -170);
        click(&mut e, 300, 30);
        e.delete();
        assert_eq!(e.doc().pictures.len(), 1);
        // Now it goes along with the picture it still lies on.
        let mut doc = e.doc().clone();
        doc.fit_picture(0, Rect::new(0, 60, 200, 210));
        assert!(doc.marks.iter().filter_map(Mark::area).any(|a| a.encloses(&Rect::new(25, 70, 75, 95))));
    }

    #[test]
    fn a_black_out_drawn_past_the_edge_does_not_cover_what_is_pasted_there() {
        let mut e = editor();
        e.set_tool(Tool::Redact);
        drag(&mut e, at(-40, 250), at(500, 340));
        assert_eq!(e.doc().canvas, Rect::new(0, 0, 400, 300));
        e.paste(ImageId(1), 200, 100);
        assert_eq!(e.doc().marks[0].area(), Some(Rect::new(0, 250, 400, 300)));
    }

    #[test]
    fn a_black_out_moved_past_the_edge_is_still_whole_when_it_comes_back() {
        let mut e = editor();
        e.set_tool(Tool::Redact);
        drag(&mut e, at(300, 100), at(380, 140));
        drag(&mut e, at(340, 120), at(390, 120));
        drag(&mut e, at(390, 120), at(340, 120));
        assert_eq!(e.doc().marks[0].area(), Some(Rect::new(300, 100, 380, 140)));
    }

    #[test]
    fn nudging_a_picture_over_another_leaves_one_more_black_out_not_thousands() {
        let mut e = editor();
        e.paste(ImageId(1), 200, 100);
        drag(&mut e, at(100, 366), at(150, 150));
        e.set_tool(Tool::Redact);
        drag(&mut e, at(110, 120), at(160, 140));
        e.set_tool(Tool::Select);
        click(&mut e, 200, 170);
        assert_eq!(e.selected(), Some(Item::Picture(1)));
        for _ in 0..40 {
            e.nudge(1, 0);
        }
        let areas: Vec<_> = e.doc().marks.iter().filter_map(Mark::area).collect();
        let drawn = Rect::new(110, 120, 160, 140);
        assert_eq!(areas, [drawn, drawn.offset(40, 0)]);
        e.undo();
        assert_eq!(e.doc().marks.len(), 1);
    }

    #[test]
    fn cropping_is_chosen_applied_and_undone() {
        let mut e = editor();
        let whole = e.doc().clone();
        e.set_tool(Tool::Crop);
        assert_eq!(e.area(), Some(whole.canvas), "starts from everything");
        // Pull the right edge in, then move the bottom one.
        drag(&mut e, at(400, 150), at(300, 150));
        drag(&mut e, at(150, 300), at(150, 200));
        assert_eq!(e.area(), Some(Rect::new(0, 0, 300, 200)));
        // Dragging inside moves it, as far as the edge.
        drag(&mut e, at(100, 100), at(900, 110));
        assert_eq!(e.area(), Some(Rect::new(100, 10, 400, 210)));
        e.apply_area();
        assert_eq!((e.doc().canvas, e.tool(), e.area()), (Rect::new(100, 10, 400, 210), Tool::Select, None));
        e.undo();
        assert_eq!(*e.doc(), whole);
        // A new drag starts over; Esc goes back to everything, then leaves.
        e.set_tool(Tool::Crop);
        drag(&mut e, at(50, 50), at(90, 90));
        assert_eq!(e.area(), Some(Rect::new(50, 50, 90, 90)));
        e.cancel();
        assert_eq!((e.tool(), e.area()), (Tool::Crop, Some(whole.canvas)));
        e.cancel();
        assert_eq!((e.tool(), e.area()), (Tool::Select, None));
    }

    #[test]
    fn a_click_on_what_is_chosen_keeps_it_and_one_beside_it_drops_it() {
        let mut e = editor();
        e.set_tool(Tool::Area);
        drag(&mut e, at(50, 50), at(150, 130));
        let chosen = Some(Rect::new(50, 50, 150, 130));
        assert_eq!(e.area(), chosen);
        click(&mut e, 100, 90);
        assert_eq!(e.area(), chosen);
        // Its edge, pulled by less than what counts as a drag.
        e.press(at(150, 90));
        e.release(at(152, 90));
        assert_eq!(e.area(), chosen);
        click(&mut e, 300, 250);
        assert_eq!(e.area(), None);
    }

    #[test]
    fn a_cut_out_spans_the_image_whichever_way_it_cuts() {
        let mut e = editor();
        e.set_tool(Tool::CutOut);
        drag(&mut e, at(100, 100), at(110, 200));
        e.set_axis(Axis::Rows);
        assert_eq!(e.area(), Some(Rect::new(0, 100, 400, 200)), "it cuts that way already");
        e.set_axis(Axis::Columns);
        assert_eq!(e.area(), None);
        drag(&mut e, at(100, 100), at(180, 104));
        assert_eq!(e.area(), Some(Rect::new(100, 0, 180, 300)));
        e.set_tear(false);
        e.apply_area();
        assert_eq!(e.doc().canvas, Rect::new(0, 0, 320, 300));
        assert!(e.doc().marks.is_empty());
    }

    /// Text 8 px a character and 20 px a line, wrapped anywhere.
    fn measure(text: &str, _size: i32, line: i32) -> (i32, i32) {
        let full = i32::try_from(text.chars().count()).expect("short") * 8;
        (full.min(line), (full.max(1) + line - 1) / line * 20)
    }

    #[test]
    fn a_balloon_points_at_the_press_and_is_typed_into() {
        let mut e = editor();
        let empty = e.doc().clone();
        e.set_tool(Tool::Balloon);
        drag(&mut e, at(50, 50), at(200, 150));
        e.fit_balloons(measure);
        assert_eq!(e.writing(), Some(0));
        for text in ["확", "확인", "확인 필요"] {
            e.write(text);
            e.fit_balloons(measure);
        }
        e.stop_writing();
        let Shape::Balloon { area, tip, text, line } = last(&e) else { panic!("a balloon") };
        assert_eq!((text.as_str(), *tip, *line), ("확인 필요", Some(Point::new(50, 50)), None));
        assert_eq!((area.width(), area.height()), (5 * 8 + 24, 20 + 24));
        // Drawing and typing are one step.
        e.undo();
        assert_eq!(*e.doc(), empty);
        assert!(!e.can_undo());
        e.redo();
        assert_eq!(e.doc().marks.len(), 1);
    }

    #[test]
    fn a_text_typed_at_the_edge_moves_in_and_one_put_outside_stays_there() {
        let whole = editor().doc().canvas;
        let mut e = editor();
        e.set_tool(Tool::Balloon);
        drag(&mut e, at(200, 100), at(390, 290));
        for text in ["a", "a longer text", "a longer text that goes on, past the edge"] {
            e.write(text);
            e.fit_balloons(measure);
            assert_eq!(e.doc().canvas, whole, "{text}");
        }
        assert!(whole.encloses(&e.doc().marks[0].area().expect("an area")));
        let mut e = editor();
        e.set_tool(Tool::Balloon);
        drag(&mut e, at(200, 100), at(460, 100));
        e.write("a longer text");
        e.fit_balloons(measure);
        assert!(e.doc().canvas.right > 460, "{:?}", e.doc().canvas);
    }

    #[test]
    fn a_text_near_the_edge_stays_there_when_it_is_opened() {
        let mut e = editor();
        e.set_tool(Tool::Balloon);
        click(&mut e, 200, 100);
        e.write("a text");
        e.fit_balloons(measure);
        e.set_tool(Tool::Select);
        let area = e.doc().marks[0].area().expect("an area");
        drag(&mut e, at(210, 110), at(210 + 397 - area.right, 110));
        let moved = e.doc().clone();
        assert_eq!(moved.marks[0].area().map(|a| a.right), Some(397));
        e.start_writing(0);
        e.fit_balloons(measure);
        assert_eq!(*e.doc(), moved);
        e.write("a text that is longer");
        e.fit_balloons(measure);
        assert_eq!(e.doc().marks[0].area().map(|a| a.right), Some(392), "it moves in when it grows");
    }

    #[test]
    fn a_text_box_left_empty_goes_away_without_a_trace() {
        let mut e = editor();
        let empty = e.doc().clone();
        e.set_tool(Tool::Balloon);
        click(&mut e, 380, 280);
        assert_eq!(e.writing(), Some(0));
        e.write("a long text that widens the canvas");
        e.fit_balloons(measure);
        assert_ne!(e.doc().canvas, empty.canvas);
        e.write(" ");
        e.fit_balloons(measure);
        e.cancel();
        assert_eq!(*e.doc(), empty);
        assert!(!e.can_undo());
        // Nor above an image that was cropped just over an arrow, whose bow the
        // canvas holds again while the text box is there.
        e.set_tool(Tool::Arrow);
        drag(&mut e, at(50, 200), at(350, 200));
        e.set_tool(Tool::Crop);
        drag(&mut e, at(0, 190), at(400, 300));
        e.apply_area();
        let cropped = e.doc().clone();
        e.set_tool(Tool::Balloon);
        click(&mut e, 200, 120);
        e.fit_balloons(measure);
        assert_eq!((cropped.cropped, e.doc().cropped), (true, false));
        e.cancel();
        assert_eq!(*e.doc(), cropped);
        e.undo();
        assert_ne!(*e.doc(), cropped, "the crop itself, at once");
    }

    #[test]
    fn clicking_away_ends_typing_and_clicking_a_balloon_starts_it_again() {
        let mut e = editor();
        e.set_tool(Tool::Balloon);
        click(&mut e, 50, 50);
        e.write("hello");
        e.fit_balloons(measure);
        // Away: no second text box.
        click(&mut e, 300, 200);
        assert_eq!((e.writing(), e.doc().marks.len(), e.selected()), (None, 1, None));
        // Back on it: the same balloon, not one on top.
        click(&mut e, 60, 60);
        assert_eq!((e.writing(), e.doc().marks.len()), (Some(0), 1));
        // Unlike a click, a drag elsewhere draws another one.
        drag(&mut e, at(300, 200), at(200, 250));
        assert_eq!((e.writing(), e.doc().marks.len()), (Some(1), 2));
    }

    #[test]
    fn a_pointer_added_while_typing_shows_at_once() {
        let mut e = editor();
        let canvas = e.doc().canvas;
        e.set_tool(Tool::Balloon);
        click(&mut e, 100, 270);
        e.write("a");
        e.fit_balloons(measure);
        assert_eq!(e.doc().canvas, canvas);
        for (on, holds_it) in [(true, true), (false, false)] {
            e.set_pointer(on);
            e.fit_balloons(measure);
            assert_eq!(e.doc().canvas.bottom > canvas.bottom, holds_it, "{:?}", e.doc());
        }
        e.cancel();
        assert_eq!(e.doc().canvas, canvas);
    }

    #[test]
    fn a_balloons_width_can_be_set_and_its_pointer_removed() {
        let mut e = editor();
        e.set_tool(Tool::Balloon);
        click(&mut e, 40, 40);
        e.write("twelve chars");
        e.stop_writing();
        e.fit_balloons(measure);
        assert_eq!(e.selected_mark().and_then(Mark::area), Some(Rect::new(40, 40, 160, 84)));
        drag(&mut e, at(160, 62), at(120, 62));
        e.fit_balloons(measure);
        assert_eq!(e.selected_mark().and_then(Mark::area), Some(Rect::new(40, 40, 120, 104)), "wraps to two lines");
        e.set_pointer(true);
        assert!(e.grips(6).iter().any(|(g, _)| *g == Grip::Tip));
        e.set_pointer(false);
        assert!(e.grips(6).iter().all(|(g, _)| *g != Grip::Tip));
    }

    #[test]
    fn something_small_can_still_be_moved() {
        let mut e = editor();
        e.set_tool(Tool::Redact);
        drag(&mut e, at(100, 100), at(200, 120));
        assert_eq!(e.grips(6).len(), 6, "no grips on the short sides");
        // Beside the middle of the left side, where a grip would be.
        drag(&mut e, at(105, 110), at(125, 140));
        assert_eq!(e.selected_mark().and_then(Mark::area), Some(Rect::new(120, 130, 220, 150)));
    }

    #[test]
    fn nudges_in_a_row_are_one_step() {
        let mut e = editor();
        e.set_tool(Tool::Sticker);
        click(&mut e, 100, 100);
        let placed = e.doc().clone();
        for _ in 0..5 {
            e.nudge(1, 0);
        }
        assert_eq!(*last(&e), Shape::Sticker { at: Point::new(105, 100), label: Label::Number });
        e.undo();
        assert_eq!(*e.doc(), placed);
        // Back to where they began they are none, and the same goes for the
        // first number.
        click(&mut e, 200, 100);
        e.nudge(1, 0);
        e.nudge(-1, 0);
        e.set_first_number(2);
        e.set_first_number(1);
        e.undo();
        assert_eq!(*e.doc(), placed);
    }

    #[test]
    fn esc_during_a_drag_puts_everything_back() {
        let mut e = editor();
        e.set_tool(Tool::Box);
        let before = e.doc().clone();
        e.press(at(10, 10));
        e.moved(at(100, 100));
        assert_eq!(e.doc().marks.len(), 1);
        e.cancel();
        assert_eq!((e.doc(), e.selected(), e.is_dragging()), (&before, None, false));
        assert!(!e.can_undo());
    }

    #[test]
    fn a_command_in_the_middle_of_drawing_or_typing_does_no_harm() {
        type Command = fn(&mut Editor);
        let commands: [(&str, Command); 9] = [
            ("delete", Editor::delete),
            ("nudge", |e| e.nudge(1, 0)),
            ("duplicate", Editor::duplicate),
            ("raise", |e| e.raise(true)),
            ("colour", |e| e.set_color(YELLOW)),
            ("size", |e| e.set_size(6)),
            ("style", |e| e.set_style(Style::Solid)),
            ("undo", Editor::undo),
            ("crop", |e| e.set_tool(Tool::Crop)),
        ];
        for tool in [Tool::Box, Tool::Arrow, Tool::Balloon, Tool::Sticker, Tool::Highlight, Tool::Redact] {
            for (name, command) in commands {
                // The button is still held.
                let mut e = editor();
                e.set_tool(tool);
                e.press(at(50, 50));
                e.moved(at(150, 120));
                command(&mut e);
                e.moved(at(160, 130));
                e.release(at(160, 130));
                // A black-out has no colour or size, so there the drawing goes on.
                let goes_on = tool == Tool::Redact && matches!(name, "colour" | "size");
                assert_eq!((e.doc().marks.len(), e.can_undo()), (usize::from(goes_on), goes_on), "{tool:?}, {name}");
                assert_eq!(e.selected().is_some(), goes_on, "{tool:?}, {name}");
            }
        }
        for (name, command) in commands {
            // Nothing has been typed yet.
            let mut e = editor();
            e.set_tool(Tool::Balloon);
            click(&mut e, 50, 50);
            command(&mut e);
            e.stop_writing();
            assert!(e.doc().marks.is_empty() && !e.can_undo() && e.selected().is_none(), "{name} of an empty text");
        }
        // One that was there before goes where the command says.
        let mut e = editor();
        e.set_tool(Tool::Sticker);
        click(&mut e, 100, 100);
        e.press(at(100, 100));
        e.moved(at(200, 200));
        e.nudge(1, 0);
        assert_eq!(*last(&e), Shape::Sticker { at: Point::new(101, 100), label: Label::Number });
        e.press(at(101, 100));
        e.moved(at(200, 200));
        e.delete();
        assert!(e.doc().marks.is_empty());
    }

    #[test]
    fn the_only_picture_cannot_be_deleted() {
        let mut e = editor();
        let whole = e.doc().clone();
        click(&mut e, 100, 100);
        assert_eq!((e.selected(), e.can_delete()), (Some(Item::Picture(0)), false));
        e.delete();
        assert_eq!((e.doc(), e.can_undo()), (&whole, false));
        e.paste(ImageId(1), 50, 50);
        assert!(e.can_delete());
        e.delete();
        assert_eq!((e.doc().pictures.len(), e.can_delete()), (1, false));
    }

    #[test]
    fn duplicates_and_reordering() {
        let mut e = editor();
        e.set_tool(Tool::Sticker);
        click(&mut e, 100, 100);
        e.duplicate();
        assert_eq!(labels(&e), ["1", "2"]);
        assert_eq!(*last(&e), Shape::Sticker { at: Point::new(116, 116), label: Label::Number });
        e.paste(ImageId(1), 50, 50);
        e.raise(false);
        assert_eq!(e.doc().pictures[0].image, ImageId(1));
        assert_eq!(e.selected(), Some(Item::Picture(0)));
        e.raise(true);
        assert_eq!(e.doc().pictures[1].image, ImageId(1));
    }
}
