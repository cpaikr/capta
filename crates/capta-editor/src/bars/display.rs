//! The display menu: how the window is laid out, and how marks look. Both
//! choices are pictures, because their names say little.

use std::collections::HashMap;

use capta_core::edit::{Bend, Document, Label, MAX_LINE, Mark, PADDING, RED, Shape, Style, round};
use capta_core::geom::{Point, Rect};
use eframe::egui::emath::GuiRounding as _;
use eframe::egui::{
    self, Align2, Color32, ColorImage, Id, Popup, PopupCloseBehavior, Pos2, RectAlign, TextureHandle, TextureOptions,
    Ui, Vec2, pos2, vec2,
};

use super::{Act, Bars, Kind, button, menu, wide};
use crate::draw::Painter;
use crate::icons::Icon;
use crate::library::Layout;
use crate::strip::{caption, tile};
use crate::theme::{self, ACCENT, BAR, QUIET, STAGE, TEXT};

const TILE: Vec2 = vec2(156.0, 92.0);
/// From the edge of a tile to its picture, which leaves room for the ring.
const INSET: f32 = 4.0;

/// Marks in each style, already drawn, by width in pixels of the screen.
#[derive(Default)]
pub struct Samples {
    drawn: HashMap<(Style, i32), TextureHandle>,
}

impl Samples {
    fn paint(&mut self, ui: &Ui, painter: &mut Painter, style: Style, rect: egui::Rect) {
        let scale = ui.pixels_per_point();
        // On whole pixels, or it blurs.
        let rect = rect.round_to_pixels(scale);
        let width = round(f64::from(rect.width() * scale));
        let picture = self.drawn.entry((style, width)).or_insert_with(|| {
            let doc = sample(painter, style, f64::from(scale), rect.size());
            let pixels = painter.paint(&doc, doc.canvas);
            let size = [usize::from(pixels.width()), usize::from(pixels.height())];
            let image = ColorImage::from_rgba_premultiplied(size, pixels.data_as_u8_slice());
            ui.ctx().load_texture("sample", image, TextureOptions::LINEAR)
        });
        let all = egui::Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        ui.painter().image(picture.id(), rect, all, Color32::WHITE);
    }
}

/// A page with one mark of each kind, for `scale` pixels per point.
fn sample(painter: &mut Painter, style: Style, scale: f64, size: Vec2) -> Document {
    let px = |v: f64| round(v * scale);
    let at = |x: f64, y: f64| Point::new(px(x), px(y));
    let mark = |shape, size: f64| Mark { shape, color: RED, size: px(size) };
    let text = "Note";
    let (width, height) = painter.fonts.measure(text, px(13.0), MAX_LINE);
    let note = Rect::at(at(84.0, 38.0), width + 2 * PADDING, height + 2 * PADDING);
    Document {
        canvas: Rect::new(0, 0, px(f64::from(size.x)), px(f64::from(size.y))),
        marks: vec![
            mark(Shape::Sticker { at: at(20.0, 20.0), label: Label::Number }, 22.0),
            mark(Shape::Box { area: Rect::new(px(42.0), px(11.0), px(136.0), px(29.0)) }, 2.5),
            mark(Shape::Arrow { from: at(12.0, 74.0), to: at(48.0, 42.0), bend: Bend::Left }, 5.0),
            mark(Shape::Balloon { area: note, tip: Some(at(58.0, 74.0)), text: text.into(), line: None }, 13.0),
        ],
        style,
        ..Document::new()
    }
}

impl Bars<'_> {
    /// The button for the menu, and the menu while it is open.
    pub(super) fn display(&mut self, ui: &mut Ui) {
        let id = Id::unique("display");
        let kind = Kind::Toggle(Popup::is_id_open(ui.ctx(), id));
        let name = "Display";
        let word = wide(ui, name, 12.0);
        let response = match self.layout {
            Layout::Rows => {
                let (color, response) = button(ui, vec2(word + 38.0, 24.0), name, kind, true);
                let left = response.rect.left_center();
                self.icons.paint(ui.painter(), Icon::Display, left + vec2(16.0, 0.0), 16.0, color);
                let text = left + vec2(28.0, 0.0);
                ui.painter().text(text, Align2::LEFT_CENTER, name, theme::font(12.0), color);
                response
            }
            Layout::Floating => {
                let (color, response) = button(ui, vec2(28.0, 26.0), name, kind, true);
                self.icons.paint(ui.painter(), Icon::Display, response.rect.center(), 16.0, color);
                response
            }
        };
        let response = response.on_hover_text("Choose the layout and how marks look");
        menu(&response, id, RectAlign::TOP_END, PopupCloseBehavior::CloseOnClickOutside, |ui| self.choices(ui));
    }

    fn choices(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        heading(ui, "Layout", "");
        ui.horizontal(|ui| {
            for (layout, name) in [(Layout::Rows, "Two rows"), (Layout::Floating, "Floating tools")] {
                let (rect, clicked) = choice(ui, name, layout == self.layout);
                window(ui.painter(), rect, layout);
                if clicked {
                    *self.act = Some(Act::Layout(layout));
                }
            }
        });
        ui.add_space(6.0);
        let scope = if self.is_empty() { "on new images" } else { "on this image and new ones" };
        heading(ui, "Marks", scope);
        ui.horizontal(|ui| {
            for (style, name) in [(Style::Pen, "Red pen"), (Style::Solid, "Solid")] {
                let (rect, clicked) = choice(ui, name, style == self.editor.doc().style);
                self.samples.paint(ui, self.painter, style, rect);
                if clicked {
                    *self.act = Some(Act::Style(style));
                }
            }
        });
        if self.layout == Layout::Floating && !self.is_empty() {
            ui.horizontal(|ui| {
                // Its box is level with the edge of the tiles.
                ui.add_space(-8.0);
                self.border(ui);
            });
        }
    }
}

fn heading(ui: &mut Ui, name: &str, scope: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(egui::RichText::new(name).font(theme::font(13.0)).color(TEXT));
        ui.label(egui::RichText::new(scope).font(theme::font(12.0)).color(QUIET));
    });
}

/// A tile with room for a picture. Returns where that goes, and whether the
/// tile was clicked.
fn choice(ui: &mut Ui, name: &str, chosen: bool) -> (egui::Rect, bool) {
    let (rect, response) = tile(ui, TILE, name, chosen);
    caption(ui, rect, name, if chosen { TEXT } else { QUIET });
    (rect.shrink(INSET), response.clicked())
}

/// The window in small, with the bars where this layout has them.
fn window(painter: &egui::Painter, rect: egui::Rect, layout: Layout) {
    let part =
        |x: f32, y: f32, width: f32, height: f32| egui::Rect::from_min_size(rect.min + vec2(x, y), vec2(width, height));
    let (width, height) = (rect.width(), rect.height());
    let fill = |part: egui::Rect, corner: f32, color| {
        painter.rect_filled(part, corner, color);
    };
    // As many buttons as fit, the first one chosen.
    let buttons = |bar: egui::Rect, side: f32, chosen: bool| {
        let mut x = bar.left() + side;
        while x + side <= bar.right() - side / 2.0 {
            let first = x < bar.left() + side * 1.5;
            let place = egui::Rect::from_center_size(pos2(x + side / 2.0, bar.center().y), Vec2::splat(side));
            fill(place, 1.0, if chosen && first { ACCENT } else { QUIET });
            x += side * 2.0;
        }
    };
    fill(rect, 2.0, STAGE);
    match layout {
        Layout::Rows => {
            fill(part(0.0, 0.0, width, 21.0), 0.0, BAR);
            fill(part(0.0, height - 7.0, width, 7.0), 0.0, BAR);
            buttons(part(0.0, 0.0, 30.0, 12.0), 4.0, false);
            buttons(part(34.0, 0.0, 68.0, 12.0), 4.0, true);
            fill(part(width - 20.0, 3.0, 16.0, 7.0), 1.5, ACCENT);
            buttons(part(1.0, 12.0, 44.0, 7.0), 3.0, false);
            fill(part(width / 2.0 - 34.0, 28.0, 68.0, height - 42.0), 0.0, TEXT);
        }
        Layout::Floating => {
            fill(part(width / 2.0 - 46.0, 8.0, 92.0, height - 22.0), 0.0, TEXT);
            for bar in [part(4.0, 4.0, 32.0, 11.0), part(width - 36.0, 4.0, 32.0, 11.0)] {
                fill(bar, 3.0, BAR);
            }
            buttons(part(4.0, 4.0, 32.0, 11.0), 4.0, false);
            fill(part(width - 20.0, 6.0, 14.0, 7.0), 1.5, ACCENT);
            let tools = part(width / 2.0 - 36.0, height - 16.0, 72.0, 12.0);
            fill(tools, 3.0, BAR);
            buttons(tools, 4.0, true);
        }
    }
}
