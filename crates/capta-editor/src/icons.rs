//! The editor's icons, drawn from outlines at the size the screen needs.

use std::collections::HashMap;

use eframe::egui::{Color32, ColorImage, Context, Painter, Pos2, Rect, TextureHandle, TextureOptions, Vec2, pos2};
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{Affine, BezPath, Cap, Join, Stroke};
use vello_cpu::{Pixmap, RenderContext, Resources};

/// Side of the square each outline is drawn in, and how large icons are meant
/// to be, in points.
pub const GRID: f32 = 20.0;
const LINE: f64 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    New,
    Open,
    Paste,
    Recent,
    Select,
    Box,
    Arrow,
    Balloon,
    Sticker,
    Highlight,
    Redact,
    Crop,
    CutOut,
    Area,
    Undo,
    Redo,
    Save,
    Copy,
    Check,
    Minus,
    Plus,
    Delete,
    Display,
    Settings,
}

impl Icon {
    /// Lines to stroke and shapes to fill, as SVG paths.
    const fn paths(self) -> (&'static str, &'static str) {
        match self {
            Icon::New => ("M4.5 2.75 H11.5 L15.5 6.75 V17.25 H4.5 Z M11.5 2.75 V6.75 H15.5", ""),
            Icon::Open => ("M2.75 15.5 V4.75 H7.75 L9.5 7 H17.25 V15.5 Z", ""),
            Icon::Paste => ("M7 4.5 H4.25 V17.25 H15.75 V4.5 H13 M7 2.75 H13 V6 H7 Z", ""),
            Icon::Recent => ("M4.6 5.2 A7 7 0 1 1 3 10 M4.25 2.5 V5.75 H7.5 M10 6 V10.5 L13 12.25", ""),
            Icon::Select => ("M5 2.75 V15.25 L8.4 12.2 L10.6 17 L12.9 16 L10.7 11.3 L15.25 11 Z", ""),
            Icon::Box => ("M2.75 4.25 H17.25 V15.75 H2.75 Z", ""),
            Icon::Arrow => ("M4 16 L15.75 4.25 M8.5 4 H16 V11.5", ""),
            Icon::Balloon => ("M2.75 3.75 H17.25 V13 H10 L6 17 V13 H2.75 Z M6 7 H14 M6 9.75 H11.5", ""),
            Icon::Sticker => {
                ("M10 2.75 A7.25 7.25 0 1 1 10 17.25 A7.25 7.25 0 1 1 10 2.75 Z M8.4 8 L10.4 6.6 V13.4", "")
            }
            Icon::Highlight => ("M12.5 3.25 L16.75 7.5 L9.25 14.75 L5 14.75 V10.75 Z M3 17.5 H17", ""),
            Icon::Redact => ("M3 4.25 H17 M3 15.75 H12", "M2.5 7.5 H17.5 V12.5 H2.5 Z"),
            Icon::Crop => ("M5.75 2 V14.25 H18 M2 5.75 H14.25 V18", ""),
            Icon::CutOut => {
                ("M3 6.75 V2.75 H17 V6.75 M3 13.25 V17.25 H17 V13.25 M2 10 H4.5 M7.5 10 H12.5 M15.5 10 H18", "")
            }
            Icon::Area => {
                ("M3 6 V3 H6 M14 3 H17 V6 M17 14 V17 H14 M6 17 H3 V14 M9 3 H11 M9 17 H11 M3 9 V11 M17 9 V11", "")
            }
            Icon::Undo => ("M7 3.75 L3.25 7.5 L7 11.25 M3.5 7.5 H12.25 A4.5 4.5 0 0 1 12.25 16.5 H7.5", ""),
            Icon::Redo => ("M13 3.75 L16.75 7.5 L13 11.25 M16.5 7.5 H7.75 A4.5 4.5 0 0 0 7.75 16.5 H12.5", ""),
            Icon::Save => ("M10 3 V12.25 M6.25 8.75 L10 12.5 L13.75 8.75 M3.5 16.5 H16.5", ""),
            Icon::Copy => ("M7 7 H17.25 V17.25 H7 Z M13 7 V2.75 H2.75 V13 H7", ""),
            Icon::Check => ("M4 10.5 L8.25 14.75 L16 5.75", ""),
            Icon::Minus => ("M4.5 10 H15.5", ""),
            Icon::Plus => ("M10 4.5 V15.5 M4.5 10 H15.5", ""),
            Icon::Delete => ("M3.5 5.25 H16.5 M7.5 5 V3 H12.5 V5 M5 5.5 L5.75 17 H14.25 L15 5.5", ""),
            Icon::Settings => (
                "M8 2 H12 L12.5 4.3 L14 5.1 L16.2 4.5 L18.2 8 L16.5 9.5 V10.5 L18.2 12 L16.2 15.5 L14 14.9 L12.5 15.7 L12 18 H8 L7.5 15.7 L6 14.9 L3.8 15.5 L1.8 12 L3.5 10.5 V9.5 L1.8 8 L3.8 4.5 L6 5.1 L7.5 4.3 Z M13 10 A3 3 0 1 1 7 10 A3 3 0 1 1 13 10 Z",
                "",
            ),
            Icon::Display => {
                let knobs = "M12.5 4 A2.25 2.25 0 1 1 12.5 8.5 A2.25 2.25 0 1 1 12.5 4 Z \
                    M7.5 11.5 A2.25 2.25 0 1 1 7.5 16 A2.25 2.25 0 1 1 7.5 11.5 Z \
                    M3 6.25 H10.25 M14.75 6.25 H17 M3 13.75 H5.25 M9.75 13.75 H17";
                (knobs, "")
            }
        }
    }

    fn draw(self, pixels: u16) -> Pixmap {
        let mut ctx = RenderContext::new(pixels, pixels);
        ctx.set_transform(Affine::scale(f64::from(pixels) / f64::from(GRID)));
        ctx.set_paint(AlphaColor::<Srgb>::WHITE);
        ctx.set_stroke(Stroke::new(LINE).with_caps(Cap::Round).with_join(Join::Round));
        let path = |svg| BezPath::from_svg(svg).expect("the outlines above are valid, as a test checks");
        let (lines, fills) = self.paths();
        ctx.stroke_path(&path(lines));
        ctx.fill_path(&path(fills));
        ctx.flush();
        let mut out = Pixmap::new(pixels, pixels);
        ctx.render(&mut out, &mut Resources::new());
        out
    }
}

/// Icons already drawn, by size in pixels of the screen.
#[derive(Default)]
pub struct Icons {
    drawn: HashMap<(Icon, u16), TextureHandle>,
}

impl Icons {
    /// Draw `icon` centred on `at`, `side` points wide.
    pub fn paint(&mut self, painter: &Painter, icon: Icon, at: Pos2, side: f32, color: Color32) {
        let scale = painter.pixels_per_point();
        let pixels = (side * scale).round().clamp(8.0, 256.0);
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped above")]
        let count = pixels as u16;
        let texture = self.drawn.entry((icon, count)).or_insert_with(|| load(painter.ctx(), icon, count));
        // On whole pixels, or the lines blur.
        let extent = Vec2::splat(pixels / scale);
        let corner = at - extent / 2.0;
        let corner = pos2((corner.x * scale).round() / scale, (corner.y * scale).round() / scale);
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        painter.image(texture.id(), Rect::from_min_size(corner, extent), uv, color);
    }
}

fn load(ctx: &Context, icon: Icon, pixels: u16) -> TextureHandle {
    let side = usize::from(pixels);
    let image = ColorImage::from_rgba_premultiplied([side, side], icon.draw(pixels).data_as_u8_slice());
    ctx.load_texture(format!("{icon:?}"), image, TextureOptions::LINEAR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_draws_and_keeps_clear_of_the_edge() {
        let all = [
            Icon::Open,
            Icon::Paste,
            Icon::Recent,
            Icon::Select,
            Icon::Box,
            Icon::Arrow,
            Icon::Balloon,
            Icon::Sticker,
            Icon::Highlight,
            Icon::Redact,
            Icon::Crop,
            Icon::CutOut,
            Icon::Area,
            Icon::Undo,
            Icon::Redo,
            Icon::Save,
            Icon::Copy,
            Icon::Check,
            Icon::Minus,
            Icon::Plus,
            Icon::New,
            Icon::Delete,
            Icon::Display,
            Icon::Settings,
        ];
        for icon in all {
            let drawn = icon.draw(40);
            let alpha = |x: u16, y: u16| drawn.sample(x, y).a;
            assert!((0..40).any(|i| (0..40).any(|j| alpha(i, j) == 255)), "{icon:?} is empty");
            assert!((0..40).all(|i| [alpha(i, 0), alpha(i, 39), alpha(0, i), alpha(39, i)] == [0; 4]), "{icon:?}");
        }
    }
}
