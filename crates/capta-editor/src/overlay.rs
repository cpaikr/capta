//! What the window shows over the image and never exports: selection, grips,
//! guides, chosen areas and the caret.

use capta_core::edit::{Editor, Grip, Item, Pointer, Shape, Tool};
use capta_core::geom::{Point, Rect};
use eframe::egui::{self, Color32, CursorIcon, Painter, Pos2, Stroke, StrokeKind, vec2};
use parley::BoundingBox;

use crate::theme::{ACCENT, DIM};
use crate::view::Placed;
use crate::window::REACH;
use crate::writing::Writing;

/// Diameter of a round grip and side of a square one, in points.
const GRIP: f32 = 9.0;
const SELECTED_TEXT: Color32 = Color32::from_rgba_premultiplied(0x5A, 0x31, 0x00, 0x5A);

pub fn paint(painter: &Painter, editor: &Editor, placed: Placed, hover: Option<Pointer>) {
    if editor.tool().takes_area() {
        area(painter, editor, placed);
        return;
    }
    if let Some(item) = hover.filter(|_| !editor.is_dragging()).and_then(|p| would_grab(editor, p))
        && editor.selected() != Some(item)
    {
        outline(painter, editor, placed, item, Stroke::new(1.0, ACCENT));
    }
    if let Some(item) = editor.selected() {
        outline(painter, editor, placed, item, Stroke::new(1.5, ACCENT));
        // A drag shows what it does without the grips in the way.
        if !editor.is_dragging() {
            let picture = matches!(item, Item::Picture(_));
            grips(painter, &editor.grips(placed.reach(REACH)), placed, picture);
        }
    }
    for guide in editor.guides() {
        let line = [placed.on_screen(guide.from), placed.on_screen(guide.to)];
        painter.line_segment(line, Stroke::new(1.0, ACCENT));
    }
}

/// What a press here would take hold of.
fn would_grab(editor: &Editor, p: Pointer) -> Option<Item> {
    let item = editor.hit(p)?;
    match item {
        Item::Picture(_) => (editor.tool() == Tool::Select && editor.doc().pictures.len() > 1).then_some(item),
        Item::Mark(i) => {
            let same = match editor.doc().marks[i].shape {
                Shape::Sticker { .. } => editor.tool() == Tool::Sticker,
                Shape::Balloon { .. } => editor.tool() == Tool::Balloon,
                _ => false,
            };
            (same || editor.tool() == Tool::Select).then_some(item)
        }
    }
}

fn outline(painter: &Painter, editor: &Editor, placed: Placed, item: Item, line: Stroke) {
    let doc = editor.doc();
    let around = |r: Rect, by: f32| {
        painter.rect_stroke(placed.rect(r).expand(by), 0.0, line, StrokeKind::Outside);
    };
    match item {
        Item::Picture(i) => {
            if let Some(picture) = doc.pictures.get(i) {
                around(picture.clip, 0.0);
            }
        }
        Item::Mark(i) => {
            let Some(mark) = doc.marks.get(i) else { return };
            match &mark.shape {
                Shape::Sticker { at, .. } => {
                    let radius = placed.scale() * crate::text::to_f32(mark.size) / 2.0;
                    painter.circle_stroke(placed.on_screen(*at), radius + 3.0, line);
                }
                Shape::Arrow { .. } => {
                    let points = mark.line(doc.style).map(|l| l.points().map(|p| placed.exactly(p)).collect());
                    painter.line(points.unwrap_or_default(), line);
                }
                // Around the line, not on it, or its colour could not be judged.
                Shape::Box { area } => around(mark.extent(doc.style).unwrap_or(*area), 1.0),
                Shape::Balloon { area, .. } => around(*area, 1.0),
                Shape::Highlight { area } | Shape::Redact { area, .. } | Shape::Tear { area, .. } => {
                    around(*area, 0.0);
                }
            }
        }
    }
}

fn grips(painter: &Painter, grips: &[(Grip, Point)], placed: Placed, picture: bool) {
    let line = Stroke::new(1.5, Color32::from_rgb(0x20, 0x20, 0x20));
    for (grip, at) in grips {
        let at = placed.on_screen(*at);
        let square = |size| {
            let rect = egui::Rect::from_center_size(at, size);
            painter.rect(rect, 1.0, Color32::WHITE, line, StrokeKind::Outside);
        };
        match grip {
            Grip::From | Grip::To | Grip::Tip => {
                painter.circle(at, GRIP / 2.0 + 0.5, Color32::WHITE, line);
            }
            // Bars, because a picture's sides trim it instead of scaling.
            Grip::Top | Grip::Bottom if picture => square(vec2(22.0, 5.0)),
            Grip::Left | Grip::Right if picture => square(vec2(5.0, 22.0)),
            _ => square(vec2(GRIP - 1.0, GRIP - 1.0)),
        }
    }
}

/// What the crop, copy and cut-out tools have chosen.
fn area(painter: &Painter, editor: &Editor, placed: Placed) {
    let Some(area) = editor.area() else { return };
    let (canvas, chosen) = (placed.rect(editor.doc().canvas), placed.rect(area));
    if editor.tool() == Tool::CutOut {
        painter.rect_filled(chosen, 0.0, DIM);
    } else {
        let sides = [
            egui::Rect::from_min_max(canvas.min, egui::pos2(canvas.max.x, chosen.min.y)),
            egui::Rect::from_min_max(egui::pos2(canvas.min.x, chosen.max.y), canvas.max),
            egui::Rect::from_min_max(egui::pos2(canvas.min.x, chosen.min.y), egui::pos2(chosen.min.x, chosen.max.y)),
            egui::Rect::from_min_max(egui::pos2(chosen.max.x, chosen.min.y), egui::pos2(canvas.max.x, chosen.max.y)),
        ];
        for side in sides {
            painter.rect_filled(side, 0.0, DIM);
        }
    }
    painter.rect_stroke(chosen, 0.0, Stroke::new(1.5, ACCENT), StrokeKind::Outside);
    grips(painter, &editor.area_grips(), placed, true);
}

/// The selection, the syllable being composed and the caret, for text that
/// starts at `start`. `still` is how long the caret has not moved, in seconds,
/// or `None` without the keyboard. Returns where the caret is.
pub fn typing(painter: &Painter, w: &Writing, placed: Placed, start: Point, still: Option<f64>) -> egui::Rect {
    let start = placed.on_screen(start);
    #[expect(clippy::cast_possible_truncation, reason = "positions in a balloon")]
    let place = |b: BoundingBox| {
        let at = |x: f64, y: f64| -> Pos2 { start + vec2(x as f32, y as f32) * placed.scale() };
        egui::Rect::from_min_max(at(b.x0, b.y0), at(b.x1, b.y1))
    };
    for part in w.selection() {
        painter.rect_filled(place(part), 0.0, SELECTED_TEXT);
    }
    let ink = Color32::from_rgb(0x20, 0x20, 0x20);
    for part in w.composing() {
        let part = place(part);
        painter.hline(part.x_range(), part.bottom() - 1.0, Stroke::new(1.0, ink));
    }
    let caret = w.caret().map_or(egui::Rect::from_min_size(start, vec2(1.0, 16.0)), place);
    if still.is_some_and(|s| s.rem_euclid(1.0) < 0.55) {
        painter.vline(caret.center().x, caret.y_range(), Stroke::new(1.5, ink));
    }
    caret
}

pub fn cursor(editor: &Editor, hover: Option<Pointer>) -> CursorIcon {
    let Some(p) = hover else { return CursorIcon::Default };
    if editor.doc().canvas.is_empty() {
        return CursorIcon::Default;
    }
    if let Some(grip) = editor.grip_under(p) {
        return match grip {
            Grip::TopLeft | Grip::BottomRight => CursorIcon::ResizeNwSe,
            Grip::TopRight | Grip::BottomLeft => CursorIcon::ResizeNeSw,
            Grip::Left | Grip::Right => CursorIcon::ResizeHorizontal,
            Grip::Top | Grip::Bottom => CursorIcon::ResizeVertical,
            Grip::From | Grip::To | Grip::Tip => CursorIcon::Move,
        };
    }
    if editor.tool().takes_area() {
        let inside = editor.area().is_some_and(|a| a != editor.doc().canvas && a.contains(p.at));
        return if inside { CursorIcon::Move } else { CursorIcon::Crosshair };
    }
    let grabs = would_grab(editor, p)
        .or_else(|| editor.selected().filter(|s| matches!(s, Item::Mark(_)) && editor.hit(p) == Some(*s)));
    match (grabs, editor.tool()) {
        (Some(_), _) => CursorIcon::Move,
        (None, Tool::Select) => CursorIcon::Default,
        (None, _) => CursorIcon::Crosshair,
    }
}
