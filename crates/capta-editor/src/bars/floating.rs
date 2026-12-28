//! The controls in small bars over the image, which then gets the whole
//! window. The settings of a selected mark are beside it.

use capta_core::edit::{Color, Item, Shape, Tool};
use eframe::egui::{
    Align2, Area, Context, FontId, Frame, Id, Label, LayerId, Margin, Order, Popup, PopupCloseBehavior, Pos2, Rect,
    RectAlign, Stroke, Ui, Vec2, WidgetInfo, pos2, vec2,
};

use super::{Bars, Role, divider, in_place, menu, swatch};
use crate::language::tr;
use crate::theme::{BAR, BAR_RADIUS, LINE, SHADOW};
use crate::view::MARGIN;
use crate::window::REACH;

/// From the edge of the stage to the bars.
const EDGE: f32 = 14.0;
/// From one bar to the next, or to what it belongs to.
const GAP: f32 = 10.0;
/// How high the bars are: those on top, the tools and the settings.
const TOP: f32 = 44.0;
const TOOLS: f32 = 50.0;
const SETTINGS: f32 = 40.0;
/// From the outside of a bar to what is in it, on every side.
const RIM: f32 = 5.0;
/// The name of the menu with the colours.
const PALETTE: &str = "palette";
/// Buttons on top, and those for the tools.
const SMALL: Vec2 = vec2(34.0, 34.0);
const LARGE: Vec2 = vec2(40.0, 40.0);

/// The selected thing on screen.
#[derive(Clone, Copy)]
struct Subject {
    rect: Rect,
    /// What it points at.
    tip: Option<Pos2>,
    /// How far down it has grips.
    foot: f32,
}

/// The part of the stage to fit the image into, so that it can always be
/// moved out from under the bars above and below it, or those and the
/// `settings` of a tool.
pub fn clear(stage: Rect, settings: bool) -> Rect {
    let below = if settings { TOOLS + GAP + SETTINGS } else { TOOLS };
    let beside = EDGE + GAP - MARGIN;
    Rect::from_min_max(stage.min + vec2(0.0, beside + TOP), stage.max - vec2(0.0, beside + below))
}

impl Bars<'_> {
    /// Every bar, over a `stage` with the image on it.
    pub fn floating(&mut self, ctx: &Context, stage: Rect) {
        let inner = stage.shrink(EDGE);
        let sources = bar(ctx, "sources", (Align2::LEFT_TOP, inner.left_top()), TOP, |ui| self.sources(ui, SMALL));
        // Leave room for the view controls at the minimum window width.
        let tools = inner.center_bottom() - vec2((450.0 - stage.width() / 2.0).max(0.0), 0.0);
        bar(ctx, "tools", (Align2::CENTER_BOTTOM, tools), TOOLS, |ui| self.marking(ui, LARGE));
        let finish = bar(ctx, "finish", (Align2::RIGHT_TOP, inner.right_top()), TOP, |ui| {
            self.preferences(ui);
            self.language(ui);
            self.undo(ui, SMALL);
            self.redo(ui, SMALL);
            self.save(ui, SMALL);
            ui.add_space(4.0);
            self.copy(ui);
        });
        // Level with the tools.
        let corner = inner.right_bottom() - vec2(0.0, TOOLS / 2.0);
        bar(ctx, "view", (Align2::RIGHT_CENTER, corner), 36.0, |ui| {
            if !self.is_empty() {
                self.zoom(ui);
                ui.add_space(4.0);
            }
            self.background(ui);
            self.display(ui);
        });

        let top = inner.top() + TOP;
        let middle = pos2(stage.center().x, inner.top() + TOP / 2.0);
        let half = (middle.x - sources.right()).min(finish.left() - middle.x) - GAP;
        let message = self.message(ctx, middle, 2.0 * half);
        if self.has_settings() && !self.editor.is_dragging() {
            let top = message.map_or(top, |m| m.bottom().max(top)) + GAP;
            let room = Rect::from_min_max(pos2(inner.left(), top), pos2(inner.right(), inner.bottom() - TOOLS - GAP));
            let (at, width) = self.settings_at(ctx, room);
            bar(ctx, "settings", (Align2::LEFT_TOP, at), SETTINGS, |ui| {
                ui.set_min_width((width - 2.0 * RIM).max(0.0));
                self.settings_of_subject(ui);
                if self.editor.can_delete() {
                    divider(ui);
                    self.delete(ui);
                }
            });
        }
    }

    /// News, or how to use the tool that was chosen, no wider than `width`.
    fn message(&self, ctx: &Context, middle: Pos2, width: f32) -> Option<Rect> {
        let busy = self.editor.tool() != Tool::Select || self.editor.writing().is_some();
        let (text, color) = self.note().filter(|_| self.news.is_some() || busy)?;
        let id = Id::unique("message");
        let margin = Margin::symmetric(12, 6);
        in_place(ctx, id, || {
            // A press on it goes to the image.
            let area = Area::new(id).pivot(Align2::CENTER_CENTER).fixed_pos(middle).interactable(false);
            area.fade_in(false).show(ctx, |ui| {
                let width = (width - margin.sum().x).max(100.0);
                let text = ui.painter().layout(text.to_owned(), FontId::proportional(12.0), color, width);
                look().inner_margin(margin).show(ui, |ui| ui.add(Label::new(text)));
            });
        });
        ctx.memory(|m| m.area_rect(id))
    }

    fn has_settings(&self) -> bool {
        let whole = self.editor.doc().canvas;
        match self.editor.tool() {
            _ if whole.is_empty() => false,
            _ if self.editor.can_delete() => true,
            Tool::Select => false,
            // Only the size of what was chosen.
            Tool::Area => self.editor.area().is_some_and(|area| area != whole),
            _ => true,
        }
    }

    /// Where the settings go in `room`, and how wide they are at least.
    fn settings_at(&self, ctx: &Context, room: Rect) -> (Pos2, f32) {
        let id = Id::unique("settings");
        let last = ctx.memory(|m| m.area_rect(id)).unwrap_or(Rect::ZERO);
        // While they are used they keep their place and width. A button that
        // changes the mark must not move away from the pointer or take the open
        // palette along, and where Delete was a second click must not go to the
        // image.
        let under = ctx.pointer_hover_pos().and_then(|at| ctx.layer_id_at(at));
        let used = under == Some(LayerId::new(Order::Middle, id)) || Popup::is_id_open(ctx, Id::unique(PALETTE));
        // Bars are put on whole pixels, which can be a little out of the room.
        if used && room.expand(1.0).contains_rect(last) {
            return (last.min, last.width());
        }
        // With a drawing tool they stay at the bottom. The next mark often goes
        // next to the last one, where they would be in the way.
        let subject = self.subject().filter(|_| self.editor.tool() == Tool::Select);
        (beside(subject, last.size(), room), 0.0)
    }

    fn subject(&self) -> Option<Subject> {
        let (doc, placed) = (self.editor.doc(), self.view.placed);
        let (area, tip) = match self.editor.selected()? {
            Item::Picture(i) => (doc.whole(i).clip, None),
            Item::Mark(i) => {
                let mark = doc.marks.get(i)?;
                let tip = match mark.shape {
                    Shape::Arrow { to, .. } => Some(to),
                    Shape::Balloon { tip, .. } => tip,
                    _ => None,
                };
                (mark.extent(doc.style).or(mark.area())?, tip)
            }
        };
        let rect = placed.rect(area);
        let grips = self.editor.grips(placed.reach(REACH)).into_iter().map(|(_, at)| placed.on_screen(at).y);
        let foot = grips.reduce(f32::max).unwrap_or(rect.bottom());
        Some(Subject { rect, tip: tip.map(|p| placed.on_screen(p)), foot })
    }

    /// The colour in use, which opens the others.
    pub(super) fn palette(&mut self, ui: &mut Ui, tool: Tool, color: Color) {
        let id = Id::unique(PALETTE);
        let response = swatch(ui, color, false);
        let open = Popup::is_id_open(ui.ctx(), id);
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, open, tr("Colour", "색상")));
        let response = response.on_hover_text(tr("Colour", "색상"));
        menu(&response, id, RectAlign::BOTTOM_START, PopupCloseBehavior::CloseOnClick, |ui| {
            ui.spacing_mut().item_spacing = vec2(3.0, 0.0);
            ui.horizontal(|ui| self.colors(ui, tool, color));
        });
    }
}

/// Where to put settings of this `size`: under the selected thing, or over it
/// if there is no room, or on it if there is none on either side, but clear of
/// its lower grips. If it points down, over it comes first, so that what it
/// points at can be seen. Without any of these, at the bottom of `room`.
fn beside(subject: Option<Subject>, size: Vec2, room: Rect) -> Pos2 {
    let lowest = room.bottom() - size.y;
    let Some(Subject { rect, tip, foot }) = subject else {
        return pos2(room.center().x - size.x / 2.0, lowest);
    };
    let (under, over) = (rect.bottom() + GAP, rect.top() - GAP - size.y);
    let points_down = tip.is_some_and(|tip| tip.y > rect.center().y);
    let (first, second) = if points_down { (over, under) } else { (under, over) };
    let choices = [first, second, foot - GAP - size.y];
    let y = choices.into_iter().find(|y| (room.top()..=lowest).contains(y)).unwrap_or(lowest);
    let x = (rect.center().x - size.x / 2.0).min(room.right() - size.x).max(room.left());
    pos2(x, y)
}

/// A bar of this `height`, with its corner or side `pivot` at `at`. Returns
/// where it is.
fn bar(ctx: &Context, name: &str, (pivot, at): (Align2, Pos2), height: f32, add: impl FnOnce(&mut Ui)) -> Rect {
    let id = Id::unique(name);
    let mut rect = Rect::NOTHING;
    in_place(ctx, id, || {
        let area = Area::new(id).pivot(pivot).fixed_pos(at).fade_in(false).show(ctx, |ui| {
            // The line takes the rest.
            look().inner_margin(RIM - 1.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
                ui.set_height(height - 2.0 * RIM);
                ui.horizontal_centered(add);
            });
        });
        rect = area.response.rect;
    });
    rect
}

/// The line keeps it apart from a dark image, where no shadow shows.
fn look() -> Frame {
    Frame::new().fill(BAR).stroke(Stroke::new(1.0, LINE)).corner_radius(BAR_RADIUS).shadow(SHADOW)
}

#[cfg(test)]
mod tests {
    use eframe::egui::Rangef;

    use super::*;

    const ROOM: Rect = Rect { min: pos2(14.0, 68.0), max: pos2(1226.0, 746.0) };
    const SIZE: Vec2 = vec2(300.0, SETTINGS);

    fn put(subject: Rect, tip: Option<Pos2>) -> Rect {
        let subject = Subject { rect: subject, tip, foot: subject.bottom() - 5.0 };
        let rect = Rect::from_min_size(beside(Some(subject), SIZE, ROOM), SIZE);
        assert!(ROOM.contains_rect(rect), "{rect:?}");
        rect
    }

    #[test]
    fn settings_are_under_the_mark_unless_there_is_no_room_or_it_points_there() {
        let mark = Rect::from_center_size(pos2(600.0, 400.0), vec2(200.0, 60.0));
        let under = put(mark, None);
        assert_eq!(under.center_top(), pos2(600.0, 430.0 + GAP));
        assert_eq!(put(mark, Some(mark.center_top())), under);
        let over = put(mark, Some(mark.center_bottom()));
        assert_eq!(over.center_bottom(), pos2(600.0, 370.0 - GAP));
        assert_eq!(put(mark.translate(vec2(0.0, 300.0)), None).center_bottom(), pos2(600.0, 670.0 - GAP));
        // Nothing fits over this one, whatever it points at.
        let high = mark.translate(vec2(0.0, -290.0));
        assert_eq!(put(high, Some(high.center_bottom())).center_top(), pos2(600.0, 140.0 + GAP));
    }

    #[test]
    fn settings_stay_between_the_bars() {
        // On a mark that takes all the height, its lower grips stay free.
        let tall = Rect::from_x_y_ranges(500.0..=700.0, ROOM.y_range());
        assert_eq!(put(tall, None).center_bottom(), pos2(600.0, ROOM.bottom() - 5.0 - GAP));
        // Those of this one are below, and the others are not in view at all.
        for mark in [ROOM.expand(20.0), ROOM.translate(vec2(0.0, 2000.0)), ROOM.translate(vec2(0.0, -2000.0))] {
            assert_eq!(put(mark, None).center_bottom(), ROOM.center_bottom());
        }
        for (x, side) in [(-500.0, ROOM.left()), (3000.0, ROOM.right() - SIZE.x)] {
            let mark = Rect::from_center_size(pos2(x, 400.0), vec2(50.0, 50.0));
            assert_eq!(put(mark, None).left_top(), pos2(side, 425.0 + GAP));
        }
        let waiting = beside(None, SIZE, ROOM);
        assert_eq!(Rect::from_min_size(waiting, SIZE).center_bottom(), ROOM.center_bottom());
    }

    #[test]
    fn an_image_that_fits_is_clear_of_the_bars() {
        let stage = Rect::from_min_size(Pos2::ZERO, vec2(820.0, 420.0));
        let image = |settings| clear(stage, settings).shrink(MARGIN).y_range();
        let (top, bottom) = (EDGE + TOP + GAP, stage.bottom() - EDGE - TOOLS - GAP);
        assert_eq!(image(false), Rangef::new(top, bottom));
        assert_eq!(image(true), Rangef::new(top, bottom - SETTINGS - GAP));
    }
}
