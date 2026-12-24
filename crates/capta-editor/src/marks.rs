//! How boxes, arrows, stickers and balloons look in each style. What is written
//! on them is drawn by `draw::Painter`, which has the fonts, in the colour that
//! comes from here.

use std::f64::consts::{FRAC_PI_2, TAU};

use capta_core::edit::{Line, Style};
use vello_cpu::RenderContext;
use vello_cpu::kurbo::{BezPath, Cap, Circle, Join, Point, Rect, RoundedRect, Shape as _, Stroke, Vec2};

use crate::draw::{INK, Rgba, WHITE, point};

pub fn frame(ctx: &mut RenderContext, style: Style, area: Rect, size: f64, color: Rgba) {
    match style {
        Style::Pen => stroke(ctx, &around(area, size), color, size * 0.85, 1.25),
        Style::Solid => {
            let corner = (area.width().min(area.height()) / 2.0).min(style.corner());
            stroke(ctx, &RoundedRect::from_rect(area, corner).to_path(0.1), color, size, 1.75);
        }
    }
}

pub fn arrow(ctx: &mut RenderContext, style: Style, line: Line, size: f64, color: Rgba) {
    match style {
        Style::Pen => pen_arrow(ctx, line, size / 2.0, color),
        Style::Solid => solid_arrow(ctx, point(line.from), point(line.to), size, color),
    }
}

/// Returns the colour for the digits on it.
pub fn sticker(ctx: &mut RenderContext, style: Style, at: Point, size: f64, color: Rgba, check: bool) -> Rgba {
    let disc = |radius: f64| Circle::new(at, radius).to_path(0.1);
    match style {
        // A tick in the margin needs no ring.
        Style::Pen if check => {
            stroke(ctx, &tick(at, size * 1.7), color, size * 0.12, 1.5);
            color
        }
        Style::Pen => {
            fill(ctx, &disc(size * 3.0 / 7.0), WHITE);
            stroke(ctx, &ring(at, size), color, size / 14.0, 1.0);
            on_white(color)
        }
        Style::Solid => {
            fill(ctx, &disc(size / 2.0 + 1.75), WHITE);
            fill(ctx, &disc(size / 2.0), color);
            let ink = if is_light(color) { INK } else { WHITE };
            if check {
                stroke(ctx, &tick(at, size), ink, size * 0.11, 0.0);
            }
            ink
        }
    }
}

/// What is around and behind the words of a balloon, for text of this `size`.
/// Returns the colour for the words.
pub fn balloon(ctx: &mut RenderContext, style: Style, body: Rect, line: Option<Line>, size: f64, color: Rgba) -> Rgba {
    if style == Style::Pen {
        // Enough white to read the words on anything.
        ctx.set_paint(WHITE.with_alpha(0.88));
        ctx.fill_blurred_rounded_rect(&body.inflate(-4.0, -4.0), 8.0, 3.0);
        if let Some(line) = line {
            pen_arrow(ctx, line, size * 0.1 + 0.6, color);
        }
        return on_white(color);
    }
    let scale = (size / 16.0).max(1.0);
    ctx.set_paint(INK.with_alpha(0.18));
    ctx.fill_blurred_rounded_rect(&(body + Vec2::new(0.0, 2.0)), 6.0, 4.0);
    if let Some(line) = line {
        let mut path = BezPath::new();
        path.move_to(point(line.from));
        path.line_to(point(line.to));
        stroke(ctx, &path, color, 1.75 * scale, 1.4);
    }
    let card = RoundedRect::from_rect(body, 6.0).to_path(0.1);
    fill(ctx, &card, WHITE);
    stroke(ctx, &card, color, 1.5 * scale, 0.0);
    if let Some(line) = line {
        let dot = |radius: f64| Circle::new(point(line.to), radius).to_path(0.1);
        fill(ctx, &dot(4.0 * scale + 1.5), WHITE);
        fill(ctx, &dot(4.0 * scale), color);
    }
    INK
}

/// A line from a pen, with an open head.
fn pen_arrow(ctx: &mut RenderContext, line: Line, width: f64, color: Rgba) {
    let (from, by, to) = (point(line.from), point(line.by), point(line.to));
    let length = (to - from).hypot();
    if length < 1.0 {
        return;
    }
    let width = width.min(length / 9.0);
    // It arrives from there, unless it is too short to say so.
    let along = if line.by == line.to { to - from } else { to - by }.normalize();
    let wing = Vec2::new(-along.y, along.x) * width * 2.7;
    let back = to - along * width * 4.4;
    let mut path = BezPath::new();
    path.move_to(from);
    path.quad_to(by, to);
    path.move_to(back + wing);
    path.line_to(to);
    path.line_to(back - wing);
    stroke(ctx, &path, color, width, 1.5);
}

fn solid_arrow(ctx: &mut RenderContext, from: Point, to: Point, size: f64, color: Rgba) {
    let length = (to - from).hypot();
    if length < 1.0 {
        return;
    }
    let size = size.min(length / 4.5); // a short arrow keeps some shaft
    let along = (to - from) / length;
    let across = Vec2::new(-along.y, along.x);
    let neck = to - along * size * 2.7;
    let (shaft, wing) = (across * size * 0.23, across * size * 1.35);
    let mut path = BezPath::new();
    path.move_to(from + shaft);
    for corner in [neck + shaft, neck + wing, to, neck - wing, neck - shaft, from - shaft] {
        path.line_to(corner);
    }
    path.close_path();
    // The stroke rounds its corners.
    stroke(ctx, &path, color, size * 0.3, 1.75);
    fill(ctx, &path, color);
}

/// One line round a box, from just after its first corner. It drifts outwards,
/// so its end passes its start instead of meeting it. `Mark::extent` knows how
/// far out it gets.
fn around(area: Rect, size: f64) -> BezPath {
    const STEPS: u8 = 8;
    let corner = (area.width().min(area.height()) / 2.0).min(Style::Pen.corner());
    let inner = area.inflate(-corner, -corner);
    let all = 2.0 * (area.width() + area.height());
    let start = (all * 0.015).min(10.0).min(inner.width());
    let end = (all * 0.1).min(70.0).min(inner.width());
    // How far out it is after this part of the way.
    let out = |way: f64| (way * way * 4.0 / 3.0 - 1.0 / 6.0) * size;
    let mut path = BezPath::new();
    path.move_to((inner.x0 + start, area.y0 - out(0.0)));
    let centers = [(inner.x1, inner.y0), (inner.x1, inner.y1), (inner.x0, inner.y1), (inner.x0, inner.y0)];
    for (side, center) in (0_u8..).zip(centers) {
        for step in 0..=STEPS {
            let turned = f64::from(step) / f64::from(STEPS);
            let direction = Vec2::from_angle((f64::from(side) + turned - 1.0) * FRAC_PI_2);
            let way = (f64::from(side) + 1.0 + turned / 5.0) / 5.0;
            path.line_to(Point::from(center) + direction * (corner + out(way)));
        }
    }
    path.line_to((inner.x0 + end, area.y0 - out(1.0)));
    path
}

/// A little more than one turn, drifting outwards like [`around`].
fn ring(at: Point, size: f64) -> BezPath {
    const STEPS: u8 = 60;
    let unit = size / 28.0;
    let mut path = BezPath::new();
    for step in 0..=STEPS {
        let way = f64::from(step) / f64::from(STEPS);
        let direction = Vec2::from_angle((way * 1.13 - 0.3) * TAU);
        let to = at + direction * (11.5 + 2.7 * way * way) * unit;
        if step == 0 {
            path.move_to(to);
        } else {
            path.line_to(to);
        }
    }
    path
}

fn tick(at: Point, size: f64) -> BezPath {
    let mut path = BezPath::new();
    path.move_to(at + Vec2::new(-0.21, 0.02) * size);
    path.line_to(at + Vec2::new(-0.06, 0.17) * size);
    path.line_to(at + Vec2::new(0.22, -0.15) * size);
    path
}

/// A line with white of width `edge` on both sides, which keeps it apart from
/// what it crosses.
fn stroke(ctx: &mut RenderContext, path: &BezPath, color: Rgba, width: f64, edge: f64) {
    let mut line = |color: Rgba, width: f64| {
        ctx.set_paint(color);
        ctx.set_stroke(Stroke::new(width).with_caps(Cap::Round).with_join(Join::Round));
        ctx.stroke_path(path);
    };
    if edge > 0.0 {
        line(WHITE.with_alpha(0.9), width + 2.0 * edge);
    }
    line(color, width);
}

fn fill(ctx: &mut RenderContext, path: &BezPath, color: Rgba) {
    ctx.set_paint(color);
    ctx.fill_path(path);
}

/// Whether dark digits read better on it than white ones.
fn is_light(color: Rgba) -> bool {
    let [r, g, b, _] = color.components;
    0.299 * r + 0.587 * g + 0.114 * b > 0.55
}

/// `color`, made darker until words in it are easy to read on white.
fn on_white(color: Rgba) -> Rgba {
    let mut ink = color;
    while contrast(ink, WHITE) < 4.6 {
        let [r, g, b, a] = ink.components;
        ink = Rgba::new([r * 0.95, g * 0.95, b * 0.95, a]);
    }
    ink
}

/// As WCAG measures it, from 1 to 21.
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let light = |c: Rgba| c.discard_alpha().relative_luminance() + 0.05;
    light(a).max(light(b)) / light(a).min(light(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::rgba;
    use crate::theme;

    #[test]
    fn words_and_digits_can_be_read_in_every_colour() {
        for (color, name) in theme::INK.into_iter().map(rgba).zip(theme::INK_NAMES) {
            let words = contrast(on_white(color), WHITE);
            assert!(words >= 4.5, "{name} words on white: {words}");
            // Bold and large, for which less is enough.
            let digits = contrast(if is_light(color) { INK } else { WHITE }, color);
            assert!(digits >= 3.0, "digits on {name}: {digits}");
        }
        assert_eq!(on_white(INK), INK);
    }
}
