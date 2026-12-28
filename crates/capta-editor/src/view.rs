//! Showing the image: where it is on screen, and the textures it is shown
//! with.
//!
//! The image is drawn at its own size, exactly as it will be exported, and the
//! graphics card scales it for the zoom. It is split into tiles, and only the
//! tiles where something changed are drawn again.

use std::collections::HashMap;

use capta_core::edit::{Document, round};
use capta_core::geom::{Point, Rect};
use eframe::egui::{
    self, Color32, ColorImage, Pos2, TextureFilter, TextureHandle, TextureOptions, TextureWrapMode, Vec2, pos2, vec2,
};

use crate::draw::{Painter, changes};
use crate::text::to_f32;

/// Space kept free around the image, in points.
pub const MARGIN: f32 = 28.0;
const TILE: i32 = 1024;
const ZOOMS: [f32; 13] = [0.1, 0.17, 0.25, 0.33, 0.5, 0.67, 0.8, 1.0, 1.5, 2.0, 3.0, 5.0, 8.0];

/// Pixels as they are when enlarged, averaged when made smaller.
const FILTER: TextureOptions = TextureOptions {
    magnification: TextureFilter::Nearest,
    minification: TextureFilter::Linear,
    wrap_mode: TextureWrapMode::ClampToEdge,
    mipmap_mode: Some(TextureFilter::Linear),
};

/// Where the image is on screen for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// Where the image's (0, 0) is, in points.
    origin: Pos2,
    /// Points for one pixel of the image.
    pub scale: f32,
}

impl Placed {
    pub fn on_screen(&self, p: Point) -> Pos2 {
        self.origin + vec2(to_f32(p.x), to_f32(p.y)) * self.scale
    }

    /// As `on_screen`, for a point between the lines.
    #[expect(clippy::cast_possible_truncation, reason = "positions in an image")]
    pub fn exactly(&self, (x, y): (f64, f64)) -> Pos2 {
        self.origin + vec2(x as f32, y as f32) * self.scale
    }

    pub fn rect(&self, r: Rect) -> egui::Rect {
        egui::Rect::from_min_max(self.on_screen(r.top_left()), self.on_screen(Point::new(r.right, r.bottom)))
    }

    /// The point of the image at `at`, between two pixels.
    pub fn exact(&self, at: Pos2) -> Vec2 {
        (at - self.origin) / self.scale
    }

    pub fn in_image(&self, at: Pos2) -> Point {
        let v = self.exact(at);
        Point::new(round(f64::from(v.x)), round(f64::from(v.y)))
    }

    /// `points` on screen as pixels of the image, at least one.
    pub fn reach(&self, points: f32) -> i32 {
        round(f64::from(points / self.scale)).max(1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Zoom {
    /// Everything in view, but never larger than life.
    Fit,
    /// Screen pixels for one pixel of the image, with this point of the image
    /// in the middle.
    Set { zoom: f32, middle: Vec2 },
}

pub struct View {
    zoom: Zoom,
    pub placed: Placed,
    viewport: egui::Rect,
    pixels_per_point: f32,
}

impl Default for View {
    fn default() -> View {
        View {
            zoom: Zoom::Fit,
            placed: Placed { origin: Pos2::ZERO, scale: 1.0 },
            viewport: egui::Rect::ZERO,
            pixels_per_point: 1.0,
        }
    }
}

impl View {
    /// Work out where `canvas` goes in `viewport`. With `hold`, it stays where
    /// it is: while something is dragged the canvas can grow, and the image
    /// must not slide away under the pointer.
    pub fn place(&mut self, canvas: Rect, viewport: egui::Rect, pixels_per_point: f32, hold: bool) -> Placed {
        self.viewport = viewport;
        self.pixels_per_point = pixels_per_point;
        if hold || canvas.is_empty() {
            return self.placed;
        }
        let (placed, middle) = self.arrange(canvas, viewport, pixels_per_point);
        if let Zoom::Set { middle: kept, .. } = &mut self.zoom {
            *kept = middle;
        }
        self.placed = placed;
        placed
    }

    /// Where `canvas` would be on screen, without moving it there.
    pub fn preview(&self, canvas: Rect, viewport: egui::Rect, pixels_per_point: f32) -> egui::Rect {
        self.arrange(canvas, viewport, pixels_per_point).0.rect(canvas)
    }

    /// Where `canvas` goes in `viewport`, and which point of it is in the
    /// middle.
    fn arrange(&self, canvas: Rect, viewport: egui::Rect, pixels_per_point: f32) -> (Placed, Vec2) {
        let size = vec2(to_f32(canvas.width()), to_f32(canvas.height()));
        let corner = vec2(to_f32(canvas.left), to_f32(canvas.top));
        let center = corner + size / 2.0;
        let (zoom, middle) = match self.zoom {
            Zoom::Fit => {
                let room = (viewport.size() - Vec2::splat(2.0 * MARGIN)).max(Vec2::splat(1.0)) * pixels_per_point;
                ((room.x / size.x).min(room.y / size.y).clamp(0.02, 1.0), center)
            }
            Zoom::Set { zoom, middle } => (zoom, middle),
        };
        let scale = zoom / pixels_per_point;
        // Keep the image in view: centred when it fits, else no further than
        // its edge.
        let slack = (size - (viewport.size() - Vec2::splat(2.0 * MARGIN)) / scale).max(Vec2::ZERO) / 2.0;
        let middle = middle.clamp(center - slack, center + slack);
        // On whole screen pixels, so that at 100 % nothing is blurred.
        let origin = viewport.center() - middle * scale;
        let snap = |v: f32| (v * pixels_per_point).round() / pixels_per_point;
        (Placed { origin: pos2(snap(origin.x), snap(origin.y)), scale }, middle)
    }

    /// Screen pixels for one pixel of the image: 1 is 100 %. It counts as soon
    /// as it is set, before the image is placed.
    pub fn zoom(&self) -> f32 {
        match self.zoom {
            Zoom::Set { zoom, .. } => zoom,
            Zoom::Fit => self.placed.scale * self.pixels_per_point,
        }
    }

    pub fn is_fit(&self) -> bool {
        self.zoom == Zoom::Fit
    }

    pub fn fit(&mut self) {
        self.zoom = Zoom::Fit;
    }

    /// Zoom to `zoom`, keeping what is at `around` in place.
    pub fn zoom_to(&mut self, zoom: f32, around: Option<Pos2>) {
        let zoom = zoom.clamp(ZOOMS[0], ZOOMS[ZOOMS.len() - 1]);
        let around = around.unwrap_or(self.viewport.center());
        let fixed = self.placed.exact(around);
        let middle = fixed + (self.viewport.center() - around) * self.pixels_per_point / zoom;
        self.zoom = Zoom::Set { zoom, middle };
    }

    pub fn step(&mut self, closer: bool, around: Option<Pos2>) {
        let now = self.zoom();
        let next = if closer {
            ZOOMS.into_iter().find(|z| *z > now * 1.01)
        } else {
            ZOOMS.into_iter().rev().find(|z| *z < now * 0.99)
        };
        if let Some(next) = next {
            self.zoom_to(next, around);
        }
    }

    /// Move the image by `by` points on screen.
    pub fn scroll(&mut self, by: Vec2) {
        let middle = self.placed.exact(self.viewport.center()) - by / self.placed.scale;
        self.zoom = Zoom::Set { zoom: self.zoom(), middle };
    }
}

/// The textures of the image on screen.
#[derive(Default)]
pub struct Tiles {
    /// By column and row, and whether each shows the document as it is now.
    tiles: HashMap<(i32, i32), (TextureHandle, bool)>,
    shown: Document,
}

/// One repeating texture, independent of zoom and never part of the image.
pub fn checker(screen: &egui::Painter, rect: egui::Rect, side: f32) {
    let light = Color32::from_gray(114);
    let dark = Color32::from_gray(98);
    let texture = screen.ctx().load_texture_cached(
        "checker",
        egui::Id::unique("checker"),
        ColorImage::new([2, 2], vec![light, dark, dark, light]),
        TextureOptions { wrap_mode: TextureWrapMode::Repeat, ..TextureOptions::NEAREST },
    );
    let uv = egui::Rect::from_min_size(Pos2::ZERO, rect.size() / (2.0 * side));
    screen.image(texture.id(), rect, uv, Color32::WHITE);
}

impl Tiles {
    /// Take the changes since the last frame into account.
    pub fn update(&mut self, doc: &Document) {
        if *doc == self.shown {
            return;
        }
        for changed in changes(&self.shown, doc) {
            for (place, (_, fresh)) in &mut self.tiles {
                *fresh &= tile(*place).intersect(&changed).is_none();
            }
        }
        // Tiles off the canvas are of no more use.
        self.tiles.retain(|place, _| tile(*place).intersect(&doc.canvas).is_some());
        self.shown.clone_from(doc);
    }

    /// Throw everything away, when other pictures take over.
    pub fn clear(&mut self) {
        *self = Tiles::default();
    }

    /// Draw the visible part of the document.
    pub fn paint(&mut self, screen: &egui::Painter, painter: &mut Painter, placed: Placed) {
        let canvas = placed.rect(self.shown.canvas);
        let screen = screen.with_clip_rect(canvas.intersect(screen.clip_rect()));
        let from = placed.in_image(screen.clip_rect().min);
        let to = placed.in_image(screen.clip_rect().max);
        let Some(seen) = Rect::new(from.x - 1, from.y - 1, to.x + 1, to.y + 1).intersect(&self.shown.canvas) else {
            return;
        };
        if painter.background() == crate::library::Background::Transparent {
            checker(&screen, canvas, 10.0);
        }
        for row in seen.top.div_euclid(TILE)..=(seen.bottom - 1).div_euclid(TILE) {
            for column in seen.left.div_euclid(TILE)..=(seen.right - 1).div_euclid(TILE) {
                let area = tile((column, row));
                let kept = self.tiles.get_mut(&(column, row));
                if !kept.as_ref().is_some_and(|(_, fresh)| *fresh) {
                    let pixels = painter.paint(&self.shown, area);
                    let size = [usize::from(pixels.width()), usize::from(pixels.height())];
                    let image = ColorImage::from_rgba_premultiplied(size, pixels.data_as_u8_slice());
                    if let Some((texture, fresh)) = kept {
                        texture.set(image, FILTER);
                        *fresh = true;
                    } else {
                        let texture = screen.ctx().load_texture("image", image, FILTER);
                        self.tiles.insert((column, row), (texture, true));
                    }
                }
                let (texture, _) = &self.tiles[&(column, row)];
                let all = egui::Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
                screen.image(texture.id(), placed.rect(area), all, Color32::WHITE);
            }
        }
    }
}

const fn tile((column, row): (i32, i32)) -> Rect {
    Rect::at(Point::new(column * TILE, row * TILE), TILE, TILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEWPORT: egui::Rect = egui::Rect { min: pos2(0.0, 100.0), max: pos2(800.0, 700.0) };

    fn near(a: Pos2, b: Pos2) -> bool {
        (a - b).length() < 0.51
    }

    #[test]
    fn an_image_that_fits_is_shown_at_its_own_size_in_the_middle() {
        let mut view = View::default();
        let placed = view.place(Rect::new(-100, 0, 300, 200), VIEWPORT, 1.0, false);
        assert_eq!(
            placed.rect(Rect::new(-100, 0, 300, 200)),
            egui::Rect::from_center_size(VIEWPORT.center(), vec2(400.0, 200.0))
        );
        assert!((view.zoom() - 1.0).abs() < 1e-6);
        // At 150 % scaling one pixel is still one pixel.
        let placed = view.place(Rect::new(0, 0, 300, 200), VIEWPORT, 1.5, false);
        assert!((placed.rect(Rect::new(0, 0, 300, 200)).width() - 200.0).abs() < 0.01);
    }

    #[test]
    fn a_large_image_is_made_to_fit() {
        let mut view = View::default();
        let canvas = Rect::new(0, 0, 3840, 1080);
        let preview = view.preview(canvas, VIEWPORT, 1.0);
        let shown = view.place(canvas, VIEWPORT, 1.0, false).rect(canvas);
        assert_eq!(preview, shown);
        assert!((shown.width() - (800.0 - 2.0 * MARGIN)).abs() < 1.0, "{shown:?}");
        assert!(VIEWPORT.contains_rect(shown));
    }

    #[test]
    fn a_point_survives_the_way_to_the_screen_and_back() {
        let mut view = View::default();
        let canvas = Rect::new(-50, -70, 3000, 2000);
        for zoom in [0.25, 1.0, 3.0] {
            view.zoom_to(zoom, None);
            let placed = view.place(canvas, VIEWPORT, 1.25, false);
            for p in [Point::new(-50, -70), Point::new(0, 0), Point::new(1234, 987)] {
                assert_eq!(placed.in_image(placed.on_screen(p)), p);
            }
        }
    }

    #[test]
    fn zooming_keeps_what_is_under_the_pointer() {
        let mut view = View::default();
        let canvas = Rect::new(0, 0, 4000, 3000);
        view.zoom_to(1.0, None);
        view.place(canvas, VIEWPORT, 1.0, false);
        let pointer = pos2(200.0, 500.0);
        let under = view.placed.exact(pointer);
        view.zoom_to(2.0, Some(pointer));
        let placed = view.place(canvas, VIEWPORT, 1.0, false);
        let after = placed.origin + under * placed.scale;
        assert!(near(after, pointer), "{after:?}");
    }

    #[test]
    fn scrolling_stops_at_the_edge_and_a_drag_holds_the_view() {
        let mut view = View::default();
        let canvas = Rect::new(0, 0, 4000, 3000);
        view.zoom_to(1.0, None);
        view.place(canvas, VIEWPORT, 1.0, false);
        view.scroll(vec2(1e6, 1e6));
        let placed = view.place(canvas, VIEWPORT, 1.0, false);
        assert!(near(placed.on_screen(Point::new(0, 0)), VIEWPORT.min + Vec2::splat(MARGIN)));
        let held = view.place(Rect::new(-500, 0, 4000, 3000), VIEWPORT, 1.0, true);
        assert_eq!(held, placed);
    }

    #[test]
    fn steps_go_through_100_percent() {
        let mut view = View::default();
        let canvas = Rect::new(0, 0, 2000, 2000);
        let mut seen = Vec::new();
        for _ in 0..20 {
            view.place(canvas, VIEWPORT, 1.0, false);
            seen.push(view.zoom());
            view.step(true, None);
        }
        assert!(seen.iter().any(|z| (z - 1.0).abs() < 1e-6), "{seen:?}");
        assert!((seen[19] - 8.0).abs() < 1e-6);
    }
}
