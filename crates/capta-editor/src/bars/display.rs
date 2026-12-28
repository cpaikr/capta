//! The display menu: how the window is laid out, and how marks look. Both
//! choices are pictures, because their names say little.

use capta_core::edit::{Bend, Document, Label, MAX_LINE, Mark, PADDING, RED, Shape, Style, round};
use capta_core::geom::{Point, Rect};
use eframe::egui::emath::GuiRounding as _;
use eframe::egui::{
    self, Align2, Color32, ColorImage, FontId, Id, Popup, PopupCloseBehavior, Pos2, RectAlign, TextureOptions, Ui,
    Vec2, pos2, vec2,
};

use super::{Act, Bars, Kind, button, menu, wide};
use crate::draw::Painter;
use crate::icons::Icon;
use crate::language::tr;
use crate::library::{Background, Layout};
use crate::strip::{caption, tile};
use crate::theme::{ACCENT, BAR, QUIET, STAGE, TEXT};

const TILE: Vec2 = vec2(156.0, 92.0);
/// From the edge of a tile to its picture, which leaves room for the ring.
const INSET: f32 = 4.0;

/// Marks in one style, drawn by the code that draws the image.
fn paint_sample(ui: &Ui, painter: &mut Painter, style: Style, rect: egui::Rect) {
    let scale = ui.pixels_per_point();
    // On whole pixels, or it blurs.
    let rect = rect.round_to_pixels(scale);
    let doc = sample(painter, style, f64::from(scale), rect.size());
    let pixels = painter.paint_on(&doc, doc.canvas, Background::White);
    let size = [usize::from(pixels.width()), usize::from(pixels.height())];
    let image = ColorImage::from_rgba_premultiplied(size, pixels.data_as_u8_slice());
    let picture = ui.ctx().load_texture_cached(
        "sample",
        Id::unique(("sample", style, crate::language::current())),
        image,
        TextureOptions::LINEAR,
    );
    let all = egui::Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    ui.painter().image(picture.id(), rect, all, Color32::WHITE);
}

/// A page with the marks that differ by style, for `scale` pixels per point.
fn sample(painter: &mut Painter, style: Style, scale: f64, size: Vec2) -> Document {
    let px = |v: f64| round(v * scale);
    let at = |x: f64, y: f64| Point::new(px(x), px(y));
    let mark = |shape, size: f64| Mark::new(shape, RED, px(size));
    let text = tr("Note", "메모");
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
    pub(super) fn background(&mut self, ui: &mut Ui) {
        let id = Id::unique("canvas-background-menu");
        let name = tr("Background", "배경");
        let selected = self.painter.background();
        let choices = [
            (Background::Transparent, tr("Transparent", "투명")),
            (Background::White, tr("White", "흰색")),
            (Background::Black, tr("Black", "검은색")),
        ];
        let rows = self.layout == Layout::Rows;
        let width = if rows { wide(ui, name, 12.0) + 36.0 } else { 28.0 };
        let kind = Kind::Toggle(Popup::is_id_open(ui.ctx(), id));
        let (color, response) = button(ui, vec2(width, 24.0), name, kind, true);
        let left = response.rect.left_center();
        let at = left + vec2(14.0, 0.0);
        let rect = egui::Rect::from_center_size(at, vec2(14.0, 14.0));
        match selected {
            Background::Transparent => crate::view::checker(ui.painter(), rect, 7.0),
            Background::White | Background::Black => {
                let fill = if selected == Background::White { Color32::WHITE } else { Color32::BLACK };
                ui.painter().rect_filled(rect, 1.0, fill);
            }
        }
        ui.painter().rect_stroke(rect, 1.0, (1.0, QUIET), egui::StrokeKind::Outside);
        if rows {
            ui.painter().text(left + vec2(27.0, 0.0), Align2::LEFT_CENTER, name, FontId::proportional(12.0), color);
        }
        let current = choices.iter().find(|(bg, _)| *bg == selected).map_or("", |(_, text)| *text);
        let response = response.on_hover_text(format!("{name} · {current}"));
        menu(&response, id, RectAlign::TOP_END, PopupCloseBehavior::CloseOnClick, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for (bg, label) in choices {
                let (color, response) = button(ui, vec2(124.0, 28.0), label, Kind::Toggle(selected == bg), true);
                let left = response.rect.left_center();
                if selected == bg {
                    self.icons.paint(ui.painter(), Icon::Check, left + vec2(14.0, 0.0), 14.0, color);
                }
                ui.painter().text(
                    left + vec2(28.0, 0.0),
                    Align2::LEFT_CENTER,
                    label,
                    FontId::proportional(13.0),
                    color,
                );
                self.ask(response.clicked(), Act::Background(bg));
            }
        });
    }

    /// The button for the menu, and the menu while it is open.
    pub(super) fn display(&mut self, ui: &mut Ui) {
        let id = Id::unique("display");
        let kind = Kind::Toggle(Popup::is_id_open(ui.ctx(), id));
        let name = tr("Display", "보기");
        let word = wide(ui, "Display", 12.0).max(wide(ui, "보기", 12.0));
        let response = match self.layout {
            Layout::Rows => {
                let (color, response) = button(ui, vec2(word + 38.0, 24.0), name, kind, true);
                let left = response.rect.left_center();
                self.icons.paint(ui.painter(), Icon::Display, left + vec2(16.0, 0.0), 16.0, color);
                let text = left + vec2(28.0, 0.0);
                ui.painter().text(text, Align2::LEFT_CENTER, name, FontId::proportional(12.0), color);
                response
            }
            Layout::Floating => {
                let (color, response) = button(ui, vec2(28.0, 26.0), name, kind, true);
                self.icons.paint(ui.painter(), Icon::Display, response.rect.center(), 16.0, color);
                response
            }
        };
        let response =
            response.on_hover_text(tr("Choose the layout and how marks look", "도구 배치와 표시 스타일을 선택합니다"));
        menu(&response, id, RectAlign::TOP_END, PopupCloseBehavior::CloseOnClickOutside, |ui| self.choices(ui));
    }

    fn choices(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        heading(ui, tr("Layout", "도구 배치"), "");
        ui.horizontal(|ui| {
            for (layout, name) in
                [(Layout::Rows, tr("Two rows", "두 줄")), (Layout::Floating, tr("Floating tools", "떠 있는 도구"))]
            {
                let (rect, clicked) = choice(ui, name, layout == self.layout);
                window(ui.painter(), rect, layout);
                self.ask(clicked, Act::Layout(layout));
            }
        });
        ui.add_space(6.0);
        let scope = if self.is_empty() {
            tr("on new images", "새 이미지에 적용")
        } else {
            tr("on this image and new ones", "현재 이미지와 새 이미지에 적용")
        };
        heading(ui, tr("Marks", "표시 스타일"), scope);
        ui.horizontal(|ui| {
            for (style, name) in [(Style::Pen, tr("Red pen", "빨간 펜")), (Style::Solid, tr("Solid", "단색"))] {
                let (rect, clicked) = choice(ui, name, style == self.editor.doc().style);
                paint_sample(ui, self.painter, style, rect);
                self.ask(clicked, Act::Style(style));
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
        ui.label(egui::RichText::new(name).font(FontId::proportional(13.0)).color(TEXT));
        ui.label(egui::RichText::new(scope).font(FontId::proportional(12.0)).color(QUIET));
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
    // As many buttons as fit, the first one chosen.
    let buttons = |bar: egui::Rect, side: f32, chosen: bool| {
        let mut x = bar.left() + side;
        while x + side <= bar.right() - side / 2.0 {
            let first = x < bar.left() + side * 1.5;
            let place = egui::Rect::from_center_size(pos2(x + side / 2.0, bar.center().y), Vec2::splat(side));
            painter.rect_filled(place, 1.0, if chosen && first { ACCENT } else { QUIET });
            x += side * 2.0;
        }
    };
    painter.rect_filled(rect, 2.0, STAGE);
    match layout {
        Layout::Rows => {
            painter.rect_filled(part(0.0, 0.0, width, 21.0), 0.0, BAR);
            painter.rect_filled(part(0.0, height - 7.0, width, 7.0), 0.0, BAR);
            buttons(part(0.0, 0.0, 30.0, 12.0), 4.0, false);
            buttons(part(34.0, 0.0, 68.0, 12.0), 4.0, true);
            painter.rect_filled(part(width - 20.0, 3.0, 16.0, 7.0), 1.5, ACCENT);
            buttons(part(1.0, 12.0, 44.0, 7.0), 3.0, false);
            painter.rect_filled(part(width / 2.0 - 34.0, 28.0, 68.0, height - 42.0), 0.0, TEXT);
        }
        Layout::Floating => {
            painter.rect_filled(part(width / 2.0 - 46.0, 8.0, 92.0, height - 22.0), 0.0, TEXT);
            for bar in [part(4.0, 4.0, 32.0, 11.0), part(width - 36.0, 4.0, 32.0, 11.0)] {
                painter.rect_filled(bar, 3.0, BAR);
            }
            buttons(part(4.0, 4.0, 32.0, 11.0), 4.0, false);
            painter.rect_filled(part(width - 20.0, 6.0, 14.0, 7.0), 1.5, ACCENT);
            let tools = part(width / 2.0 - 36.0, height - 16.0, 72.0, 12.0);
            painter.rect_filled(tools, 3.0, BAR);
            buttons(tools, 4.0, true);
        }
    }
}
