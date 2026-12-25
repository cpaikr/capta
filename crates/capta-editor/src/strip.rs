//! The strip of recent captures.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use capta_core::image::Image;
use eframe::egui::{
    self, Align2, Color32, ColorImage, Context, FontId, Pos2, Rect, Role, Sense, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Ui, Vec2, WidgetInfo, pos2, vec2,
};

use crate::bars::Act;
use crate::icons::{Icon, Icons};
use crate::library::CaptureId;
use crate::theme::{self, ACCENT, BAR, EDGE, HOVER, QUIET, RADIUS, TEXT};

pub const HEIGHT: f32 = 118.0;
const TILE: Vec2 = vec2(128.0, 80.0);

#[derive(Default)]
pub struct Strip {
    captures: Vec<(CaptureId, TextureHandle)>,
}

impl Strip {
    pub fn fill(&mut self, ctx: &Context, captures: Vec<(CaptureId, Image)>) {
        let load = |(id, image): (CaptureId, Image)| {
            let count = |v: i32| usize::try_from(v).unwrap_or(0);
            let size = [count(image.width()), count(image.height())];
            let color = |p: &u32| {
                let [b, g, r, a] = p.to_le_bytes();
                Color32::from_rgba_premultiplied(r, g, b, a)
            };
            let picture = ColorImage::new(size, image.pixels().iter().map(color).collect());
            (id, ctx.load_texture("recent", picture, TextureOptions::LINEAR))
        };
        self.captures = captures.into_iter().map(load).collect();
    }

    pub const fn is_empty(&self) -> bool {
        self.captures.is_empty()
    }

    /// `current` is the capture that is open, and `add` whether another can be
    /// added to it.
    pub fn show(&self, ui: &mut Ui, icons: &mut Icons, current: Option<CaptureId>, add: bool, act: &mut Option<Act>) {
        egui::ScrollArea::horizontal().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                if new(ui, icons) {
                    *act = Some(Act::New);
                }
                for (id, picture) in &self.captures {
                    capture(ui, icons, (*id, picture), current == Some(*id), add, act);
                }
            });
        });
    }
}

fn new(ui: &mut Ui, icons: &mut Icons) -> bool {
    let (rect, response) = tile(ui, TILE, "New image", false);
    icons.paint(ui.painter(), Icon::New, rect.center(), 22.0, TEXT);
    caption(ui, rect, "New image", TEXT);
    response.on_hover_text("Start with an empty image (Ctrl+N)").clicked()
}

fn capture(
    ui: &mut Ui,
    icons: &mut Icons,
    (id, picture): (CaptureId, &TextureHandle),
    current: bool,
    add: bool,
    act: &mut Option<Act>,
) {
    let age = age(id, SystemTime::now());
    let (rect, response) = tile(ui, TILE, &format!("Capture, {age}"), current);
    let room = rect.shrink(4.0);
    let size = picture.resolution_vec2();
    let size = size * (room.width() / size.x).min(room.height() / size.y).min(1.0);
    let all = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    ui.painter().image(picture.id(), Rect::from_center_size(rect.center(), size), all, Color32::WHITE);
    caption(ui, rect, &age, if current { TEXT } else { QUIET });
    // The small button belongs to the tile: it shows while the pointer is
    // anywhere on it.
    let small = Rect::from_min_size(rect.right_top() + vec2(-28.0, 4.0), vec2(24.0, 24.0));
    if add && !current && ui.rect_contains_pointer(rect) {
        let plus = ui.interact(small, response.id.with("add"), Sense::click());
        plus.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Add to this image"));
        ui.painter().rect_filled(small, RADIUS, if plus.hovered() { ACCENT } else { BAR });
        let color = if plus.hovered() { theme::ON_ACCENT } else { TEXT };
        icons.paint(ui.painter(), Icon::Plus, small.center(), 16.0, color);
        if plus.on_hover_text("Add to this image").clicked() {
            *act = Some(Act::AddCapture(id));
        }
    }
    if response.clicked() && !current {
        *act = Some(Act::OpenCapture(id));
    }
}

/// A picture to choose, `size` large, with room for a caption below it. The
/// outer 4 points of the picture are for its rings.
pub fn tile(ui: &mut Ui, size: Vec2, name: &str, current: bool) -> (Rect, egui::Response) {
    let (all, response) = ui.allocate_exact_size(size + vec2(0.0, 18.0), Sense::click());
    let rect = Rect::from_min_size(all.min, size);
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, current, name));
    ui.painter().rect_filled(rect, RADIUS, if response.hovered() { HOVER } else { theme::STAGE });
    let line = if current { Stroke::new(2.0, ACCENT) } else { Stroke::new(1.0, EDGE) };
    ui.painter().rect_stroke(rect, RADIUS, line, StrokeKind::Inside);
    if response.has_focus() {
        let inner = if current { rect.shrink(2.0) } else { rect };
        ui.painter().rect_stroke(inner, RADIUS, Stroke::new(2.0, TEXT), StrokeKind::Inside);
    }
    (rect, response)
}

pub fn caption(ui: &Ui, rect: Rect, text: &str, color: Color32) {
    let at = pos2(rect.center().x, rect.bottom() + 10.0);
    ui.painter().text(at, Align2::CENTER_CENTER, text, FontId::proportional(11.0), color);
}

/// How long ago a capture was taken, in words.
fn age(id: CaptureId, now: SystemTime) -> String {
    let taken = UNIX_EPOCH + Duration::from_millis(u64::try_from(id.0).unwrap_or(0));
    let minutes = now.duration_since(taken).unwrap_or_default().as_secs() / 60;
    match minutes {
        0 => "Just now".into(),
        1..60 => format!("{minutes} min ago"),
        60..1440 => format!("{} h ago", minutes / 60),
        1440..2880 => "1 day ago".into(),
        _ => format!("{} days ago", minutes / 1440),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_read_as_people_say_them() {
        let id = CaptureId(1_000_000_000_000);
        let after = |s: u64| age(id, UNIX_EPOCH + Duration::from_secs(1_000_000_000 + s));
        assert_eq!(after(20), "Just now");
        assert_eq!(after(5 * 60), "5 min ago");
        assert_eq!(after(3 * 3600), "3 h ago");
        assert_eq!(after(47 * 3600), "1 day ago", "which can be the day before yesterday");
        assert_eq!(after(9 * 86400), "9 days ago");
    }
}
