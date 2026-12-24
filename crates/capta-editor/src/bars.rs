//! The bars around the image: tools on top, the settings of the current one
//! below them, and the status line. They only report what was asked for.
//!
//! `floating` arranges the same controls in small bars over the image, and
//! `display` is the menu to choose between the two.

mod display;
mod floating;

use capta_core::edit::{Axis, Color, Cover, Document, Editor, Item, Label, Shape, Style, Tool};
use eframe::egui::{
    self, Align2, Color32, Context, CursorIcon, Frame, Id, Popup, PopupCloseBehavior, RectAlign, Response, Role, Sense,
    Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
};

pub use self::display::Samples;
pub use self::floating::clear;
use crate::draw::Painter;
use crate::icons::{self, Icon, Icons};
use crate::library::{CaptureId, Layout};
use crate::text::to_f32;
use crate::theme::{
    self, ACCENT, ACCENT_HOVER, CHOSEN, DISABLED, ERROR, HOVER, INK, INK_NAMES, LINE, MARKER, MARKER_NAMES, ON_ACCENT,
    ON_CHOSEN, PRESSED, QUIET, RADIUS, TEXT,
};
use crate::view::View;

pub const TOOLS_HEIGHT: f32 = 58.0;
pub const SETTINGS_HEIGHT: f32 = 40.0;
pub const STATUS_HEIGHT: f32 = 28.0;

/// From this width on, every button in the top row has its name under it.
const ALL_NAMED: f32 = 1050.0;
/// From this width on, at least the tools have. It fits half of a 1920-pixel
/// screen, for working beside the document.
const TOOLS_NAMED: f32 = 938.0;
/// A button of the top row with its name under it, and without.
const NAMED: Vec2 = vec2(50.0, 46.0);
const BARE: Vec2 = vec2(34.0, 46.0);

/// Something to do, from a button or a key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    New,
    AddFile,
    Paste,
    Recent,
    Tool(Tool),
    Undo,
    Redo,
    Save,
    Copy,
    Delete,
    Duplicate,
    Raise(bool),
    Apply,
    Color(Color),
    Size(i32),
    Label(Label),
    FirstNumber(i32),
    Cover(Cover),
    Pointer(bool),
    Axis(Axis),
    Tear(bool),
    Border(bool),
    Style(Style),
    Layout(Layout),
    Zoom(bool),
    ZoomFit,
    ZoomFull,
    OpenCapture(CaptureId),
    /// Put an earlier capture on this image.
    AddCapture(CaptureId),
}

/// How a button looks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    /// One of several, and whether it is the chosen one.
    Choice(bool),
    /// Opens something, and whether it is open.
    Toggle(bool),
    /// The one thing to press when done.
    Main,
}

/// The tools with their icon, name, key and what the tooltip adds.
const TOOLS: [(Tool, Icon, &str, &str, &str); 10] = [
    (Tool::Select, Icon::Select, "Select", "V", "Move, resize or change what is there"),
    (Tool::Box, Icon::Box, "Box", "B", "Drag a box. Shift makes it square"),
    (Tool::Arrow, Icon::Arrow, "Arrow", "A", "Drag to what it points at. Shift keeps it straight"),
    (
        Tool::Balloon,
        Icon::Balloon,
        "Text",
        "T",
        "Drag from what it is about to where the text goes, or click for text only",
    ),
    (Tool::Sticker, Icon::Sticker, "Sticker", "N", "Click to place the next number, letter or check mark"),
    (Tool::Highlight, Icon::Highlight, "Highlight", "H", "Drag over what should stand out"),
    (Tool::Redact, Icon::Redact, "Black out", "K", "Drag over what nobody should see"),
    (Tool::Crop, Icon::Crop, "Crop", "C", "Keep part of the image"),
    (Tool::CutOut, Icon::CutOut, "Cut out", "X", "Take out rows or columns from the middle"),
    (Tool::Area, Icon::Area, "Copy part", "P", "Drag over the part to copy"),
];

pub fn hint(editor: &Editor) -> &'static str {
    if editor.writing().is_some() {
        return "Type the text. Esc or a click elsewhere finishes.";
    }
    let chosen = editor.area().is_some_and(|a| a != editor.doc().canvas);
    match editor.tool() {
        Tool::Select if editor.selected().is_some() => match editor.selected_mark().map(|m| &m.shape) {
            Some(Shape::Balloon { .. }) => "Double-click to change the text. Delete removes it.",
            Some(_) => "Drag to move, or use the arrow keys. Delete removes it.",
            None if editor.doc().pictures.len() > 1 => "Drag to move. Corners resize, sides trim.",
            None => "Paste another image to put it below this one.",
        },
        Tool::Select => "Click something to select it.",
        Tool::Box => "Drag to draw a box.",
        Tool::Arrow => "Drag to what the arrow points at.",
        Tool::Balloon => "Drag from what the text is about to where it goes, or click for text only.",
        Tool::Sticker => "Click to place the next one.",
        Tool::Highlight => "Drag over what should stand out.",
        Tool::Redact => "Drag over what nobody should see.",
        Tool::Crop if chosen => "Enter crops to this part. Esc starts over.",
        Tool::Crop => "Drag the edges in, or drag over the part to keep.",
        Tool::CutOut if chosen => "Enter takes this out and closes the gap.",
        Tool::CutOut => "Drag over the rows or columns to take out.",
        Tool::Area if chosen => "Copy takes this part. Paste puts it back as an image of its own.",
        Tool::Area => "Drag over the part to copy.",
    }
}

/// What the bars show, and what the user asked for there.
pub struct Bars<'a> {
    pub icons: &'a mut Icons,
    pub editor: &'a Editor,
    pub view: &'a View,
    pub layout: Layout,
    /// The strip of earlier captures is open.
    pub recent: bool,
    /// The image was copied a moment ago.
    pub copied: bool,
    /// Something to tell the user, and whether it is bad.
    pub news: Option<(&'a str, bool)>,
    /// These draw the choices in the display menu.
    pub painter: &'a mut Painter,
    pub samples: &'a mut Samples,
    pub act: &'a mut Option<Act>,
}

impl<'a> Bars<'a> {
    fn is_empty(&self) -> bool {
        self.editor.doc().canvas.is_empty()
    }

    pub fn tools(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let size = |from: f32| if width >= from { NAMED } else { BARE };
        let (around, tools) = (size(ALL_NAMED), size(TOOLS_NAMED));
        ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
        ui.horizontal_centered(|ui| {
            self.sources(ui, around);
            divider(ui);
            self.marking(ui, tools);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.copy(ui);
                ui.add_space(6.0);
                self.save(ui, around);
                divider(ui);
                self.redo(ui, around);
                self.undo(ui, around);
            });
        });
    }

    /// Where images come from.
    fn sources(&mut self, ui: &mut Ui, size: Vec2) {
        let (empty, recent) = (self.is_empty(), Kind::Toggle(self.recent));
        for (icon, name, tip, kind, enabled, act) in [
            (Icon::New, "New", "Start with an empty image (Ctrl+N)", Kind::Plain, !empty, Act::New),
            (Icon::Open, "Add file", "Add an image from a file (Ctrl+O)", Kind::Plain, true, Act::AddFile),
            (Icon::Paste, "Paste", "Add the image on the clipboard (Ctrl+V)", Kind::Plain, true, Act::Paste),
            (Icon::Recent, "Recent", "Show earlier captures (R)", recent, true, Act::Recent),
        ] {
            self.tool(ui, size, (icon, name, tip), kind, enabled, act);
        }
    }

    fn marking(&mut self, ui: &mut Ui, size: Vec2) {
        let empty = self.is_empty();
        for (tool, icon, name, key, tip) in TOOLS {
            if tool == Tool::Crop {
                divider(ui);
            }
            let tip = format!("{tip} ({key})");
            let kind = Kind::Choice(self.editor.tool() == tool && !empty);
            self.tool(ui, size, (icon, name, &tip), kind, !empty, Act::Tool(tool));
        }
    }

    fn undo(&mut self, ui: &mut Ui, size: Vec2) {
        self.tool(ui, size, (Icon::Undo, "Undo", "Undo (Ctrl+Z)"), Kind::Plain, self.editor.can_undo(), Act::Undo);
    }

    fn redo(&mut self, ui: &mut Ui, size: Vec2) {
        self.tool(ui, size, (Icon::Redo, "Redo", "Redo (Ctrl+Y)"), Kind::Plain, self.editor.can_redo(), Act::Redo);
    }

    fn save(&mut self, ui: &mut Ui, size: Vec2) {
        let named = (Icon::Save, "Save", "Save the image as a file (Ctrl+S)");
        self.tool(ui, size, named, Kind::Plain, !self.is_empty(), Act::Save);
    }

    fn copy(&mut self, ui: &mut Ui) {
        let (label, tip) = if self.editor.tool() == Tool::Area && self.editor.area().is_some() {
            ("Copy part", "Copy the chosen part (Ctrl+C)")
        } else {
            ("Copy", "Copy the finished image (Ctrl+C)")
        };
        let (icon, name) = if self.copied { (Icon::Check, "Copied") } else { (Icon::Copy, label) };
        // As wide with either name, so nothing beside it jumps.
        let room = wide(ui, label, 14.0).max(wide(ui, "Copied", 14.0));
        if self.main(ui, icon, name, room, !self.is_empty()).on_hover_text(tip).clicked() {
            *self.act = Some(Act::Copy);
        }
    }

    /// A button with an icon, and with its name if it is as large as `NAMED`.
    fn tool(
        &mut self,
        ui: &mut Ui,
        size: Vec2,
        (icon, name, tip): (Icon, &str, &str),
        kind: Kind,
        enabled: bool,
        act: Act,
    ) {
        let named = size == NAMED;
        let (color, response) = button(ui, size, name, kind, enabled);
        let at = response.rect.center();
        if named {
            self.icons.paint(ui.painter(), icon, at - vec2(0.0, 7.0), icons::size(), color);
            ui.painter().text(at + vec2(0.0, 14.0), Align2::CENTER_CENTER, name, theme::font(11.0), color);
        } else {
            self.icons.paint(ui.painter(), icon, at, icons::size(), color);
        }
        let tip = if named || tip.starts_with(name) { tip.to_owned() } else { format!("{name}: {tip}") };
        if response.on_hover_text(tip.clone()).on_disabled_hover_text(tip).clicked() {
            *self.act = Some(act);
        }
    }

    /// The orange button, with room for a name of width `room`.
    fn main(&mut self, ui: &mut Ui, icon: Icon, name: &str, room: f32, enabled: bool) -> Response {
        let galley = ui.painter().layout_no_wrap(name.to_owned(), theme::font(14.0), Color32::PLACEHOLDER);
        let (color, response) = button(ui, vec2(room + 46.0, 34.0), name, Kind::Main, enabled);
        let rect = response.rect;
        // The icon, 17 wide, and a gap of 6 before the word.
        let content = egui::Rect::from_center_size(rect.center(), galley.size() + vec2(23.0, 0.0));
        self.icons.paint(ui.painter(), icon, content.left_center() + vec2(8.5, 0.0), 17.0, color);
        ui.painter().galley(content.left_top() + vec2(23.0, 0.0), galley, color);
        response
    }

    /// A button with a word on it.
    fn word(&mut self, ui: &mut Ui, name: &str, tip: &str, kind: Kind, enabled: bool, act: Act) {
        let galley = ui.painter().layout_no_wrap(name.to_owned(), theme::font(13.0), Color32::PLACEHOLDER);
        let (color, response) = button(ui, vec2(galley.size().x + 20.0, 28.0), name, kind, enabled);
        ui.painter().galley(response.rect.center() - galley.size() / 2.0, galley, color);
        let response = if tip.is_empty() { response } else { response.on_hover_text(tip) };
        if response.clicked() {
            *self.act = Some(act);
        }
    }

    /// Something that is on or off.
    fn switch(&mut self, ui: &mut Ui, name: &str, tip: &str, on: bool, act: Act) {
        let galley = ui.painter().layout_no_wrap(name.to_owned(), theme::font(13.0), Color32::PLACEHOLDER);
        let size = vec2(galley.size().x + 34.0, 28.0);
        let (color, response) = button(ui, size, name, Kind::Plain, true);
        let rect = response.rect;
        let mark = egui::Rect::from_center_size(pos2(rect.left() + 15.0, rect.center().y), vec2(14.0, 14.0));
        if on {
            ui.painter().rect_filled(mark, 3.0, ACCENT);
            self.icons.paint(ui.painter(), Icon::Check, mark.center(), 12.0, ON_ACCENT);
        } else {
            ui.painter().rect_stroke(mark, 3.0, Stroke::new(1.0, QUIET), StrokeKind::Inside);
        }
        ui.painter().galley(pos2(rect.left() + 27.0, rect.center().y - galley.size().y / 2.0), galley, color);
        response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, name));
        if response.on_hover_text(tip).clicked() {
            *self.act = Some(act);
        }
    }

    fn small(&mut self, ui: &mut Ui, icon: Icon, name: &str, enabled: bool, act: Act) {
        let (color, response) = button(ui, vec2(28.0, 26.0), name, Kind::Plain, enabled);
        self.icons.paint(ui.painter(), icon, response.rect.center(), 16.0, color);
        if response.on_hover_text(name).clicked() {
            *self.act = Some(act);
        }
    }

    /// The settings of the selected mark, or of what the tool will draw.
    pub fn settings(&mut self, ui: &mut Ui) {
        if self.is_empty() {
            return;
        }
        ui.spacing_mut().item_spacing = vec2(3.0, 0.0);
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        let mut row = ui.max_rect();
        if self.editor.can_delete() {
            // At the right end, where it stays when the rest changes.
            let end = row.with_min_x(row.max.x - 28.0);
            row.max.x = end.min.x - 6.0;
            self.delete(&mut ui.new_child(egui::UiBuilder::new().max_rect(end).layout(layout)));
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(row).layout(layout), |ui| self.settings_of_subject(ui));
    }

    fn settings_of_subject(&mut self, ui: &mut Ui) {
        let (editor, looks) = (self.editor, *self.editor.looks());
        let doc = editor.doc();
        let selected = editor.selected_mark();
        if selected.is_some_and(|m| matches!(m.shape, Shape::Tear { .. })) {
            ui.label(egui::RichText::new("Seam of a cut-out").font(theme::font(13.0)).color(QUIET));
            return;
        }
        let subject = editor.subject();
        if let Some(look) = looks.of(subject) {
            let (color, size) = selected.map_or((look.color, look.size), |m| (m.color, m.size));
            match self.layout {
                Layout::Rows => self.colors(ui, subject, color),
                Layout::Floating => self.palette(ui, subject, color),
            }
            if let Some(sizes) = subject.sizes() {
                divider(ui);
                self.sizes(ui, subject, sizes, size);
            }
        }
        match subject {
            Tool::Select => self.for_pictures(ui, doc),
            Tool::Balloon => {
                if let Some(Shape::Balloon { tip, .. }) = selected.map(|m| &m.shape) {
                    divider(ui);
                    let on = tip.is_some();
                    self.switch(ui, "Pointer", "Point at something, or be text only", on, Act::Pointer(!on));
                }
            }
            Tool::Sticker => {
                divider(ui);
                let shown = selected.and_then(|m| match m.shape {
                    Shape::Sticker { label, .. } => Some(label),
                    _ => None,
                });
                self.stickers(ui, shown.unwrap_or(looks.label), doc.first_number);
            }
            Tool::Redact => {
                let shown = selected.and_then(|m| match m.shape {
                    Shape::Redact { cover, .. } => Some(cover),
                    _ => None,
                });
                self.covers(ui, shown.unwrap_or(looks.cover));
            }
            Tool::Crop | Tool::CutOut | Tool::Area => self.for_area(ui, subject),
            Tool::Box | Tool::Arrow | Tool::Highlight => {}
        }
    }

    fn delete(&mut self, ui: &mut Ui) {
        self.small(ui, Icon::Delete, "Delete (Del)", true, Act::Delete);
    }

    fn colors(&mut self, ui: &mut Ui, tool: Tool, chosen: Color) {
        let (colors, names) =
            if tool == Tool::Highlight { (&MARKER[..], &MARKER_NAMES[..]) } else { (&INK[..], &INK_NAMES[..]) };
        for (color, name) in colors.iter().zip(names) {
            let on = *color == chosen;
            let response = swatch(ui, *color, on);
            response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, *name));
            if response.on_hover_text(*name).clicked() {
                *self.act = Some(Act::Color(*color));
            }
        }
    }

    fn sizes(&mut self, ui: &mut Ui, tool: Tool, sizes: [i32; 5], chosen: i32) {
        for (size, step) in sizes.into_iter().zip(0_u8..) {
            let name = match tool {
                Tool::Balloon => format!("Text size {size}"),
                Tool::Sticker => format!("Size {size}"),
                _ => format!("Line width {size}"),
            };
            let (color, response) = button(ui, vec2(30.0, 28.0), &name, Kind::Choice(size == chosen), true);
            let (at, painter) = (response.rect.center(), ui.painter());
            let step = f32::from(step);
            match tool {
                Tool::Balloon => {
                    painter.text(at, Align2::CENTER_CENTER, "A", theme::font(step.mul_add(2.6, 10.0)), color);
                }
                Tool::Sticker => {
                    painter.circle_filled(at, step.mul_add(1.5, 4.0), color);
                }
                _ => {
                    let thick = if tool == Tool::Arrow { to_f32(size) / 2.0 } else { to_f32(size) };
                    painter.hline(at.x - 9.0..=at.x + 9.0, at.y, Stroke::new(thick, color));
                }
            }
            if response.on_hover_text(name).clicked() {
                *self.act = Some(Act::Size(size));
            }
        }
    }

    fn stickers(&mut self, ui: &mut Ui, chosen: Label, first: i32) {
        let kinds = [(Label::Number, "1 2 3"), (Label::Letter, "A B C"), (Label::Check, "Check")];
        for (label, name) in kinds {
            self.word(ui, name, "", Kind::Choice(label == chosen), true, Act::Label(label));
        }
        // Grey without numbers, but in its place.
        let numbers = chosen == Label::Number;
        divider(ui);
        self.small(ui, Icon::Minus, "Start one lower", numbers && first > 0, Act::FirstNumber(first - 1));
        let (rect, _) = ui.allocate_exact_size(vec2(58.0, 28.0), Sense::hover());
        let (from, color) = (format!("From {first}"), if numbers { TEXT } else { DISABLED });
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, from, theme::font(13.0), color);
        self.small(ui, Icon::Plus, "Start one higher", numbers && first < 999, Act::FirstNumber(first + 1));
    }

    fn covers(&mut self, ui: &mut Ui, chosen: Cover) {
        for (cover, name) in [(Cover::Black, "Black"), (Cover::Pixelate, "Pixelate"), (Cover::Blur, "Blur")] {
            self.word(ui, name, "", Kind::Choice(cover == chosen), true, Act::Cover(cover));
        }
        ui.add_space(8.0);
        let black = "Nothing underneath can be recovered from the copy.";
        let other = "Large or known text can still be guessed. Use black for client data.";
        // As wide with either, so that nothing moves.
        let room = wide(ui, black, 12.0).max(wide(ui, other, 12.0));
        quiet(ui, if chosen == Cover::Black { black } else { other }, 12.0, room, QUIET);
    }

    fn for_pictures(&mut self, ui: &mut Ui, doc: &Document) {
        if matches!(self.editor.selected(), Some(Item::Picture(_))) && doc.pictures.len() > 1 {
            self.word(ui, "To front", "Put this picture over the others", Kind::Plain, true, Act::Raise(true));
            self.word(ui, "To back", "Put this picture under the others", Kind::Plain, true, Act::Raise(false));
            if self.layout == Layout::Rows {
                divider(ui);
            }
        }
        // The other layout has it in the display menu.
        if self.layout == Layout::Rows {
            self.border(ui);
        }
    }

    fn border(&mut self, ui: &mut Ui) {
        let on = self.editor.doc().border;
        self.switch(ui, "Image border", "Draw a thin line around the finished image", on, Act::Border(!on));
    }

    fn for_area(&mut self, ui: &mut Ui, tool: Tool) {
        let canvas = self.editor.doc().canvas;
        let area = self.editor.area().filter(|a| *a != canvas);
        if tool == Tool::CutOut {
            let looks = self.editor.looks();
            for (axis, name) in [(Axis::Rows, "Rows"), (Axis::Columns, "Columns")] {
                self.word(ui, name, "", Kind::Choice(axis == looks.axis), true, Act::Axis(axis));
            }
            divider(ui);
            let tip = "Leave a visible seam, so it is clear that something is missing";
            self.switch(ui, "Show the seam", tip, looks.tear, Act::Tear(!looks.tear));
            divider(ui);
        }
        let apply = match tool {
            Tool::Crop => "Crop",
            Tool::CutOut => "Cut out",
            _ => "",
        };
        if !apply.is_empty() {
            let kind = if area.is_some() { Kind::Main } else { Kind::Plain };
            self.word(ui, apply, "Enter", kind, area.is_some(), Act::Apply);
        }
        ui.add_space(8.0);
        if tool == Tool::CutOut {
            let size = match self.editor.looks().axis {
                Axis::Rows => format!("{} px high", area.map_or(0, |a| a.height())),
                Axis::Columns => format!("{} px wide", area.map_or(0, |a| a.width())),
            };
            let room = wide(ui, "00000 px wide", 13.0);
            quiet(ui, &size, 13.0, room, if area.is_some() { QUIET } else { DISABLED });
        } else if let Some(area) = area {
            quiet(ui, &format!("{} × {}", area.width(), area.height()), 13.0, 0.0, QUIET);
            ui.add_space(8.0);
        }
    }

    /// The line at the bottom.
    pub fn status(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            self.display(ui);
            ui.add_space(10.0);
            if !self.is_empty() {
                self.zoom(ui);
                ui.add_space(10.0);
                ui.label(egui::RichText::new(self.size()).font(theme::font(12.0)).color(QUIET));
                ui.add_space(6.0);
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let (text, color) = self.note().unwrap_or(("", QUIET));
                let text = egui::RichText::new(text).font(theme::font(12.0)).color(color);
                ui.add(egui::Label::new(text).truncate());
            });
        });
    }

    /// How large the finished image is.
    fn size(&self) -> String {
        let canvas = self.editor.doc().canvas;
        format!("{} × {} px", canvas.width(), canvas.height())
    }

    /// News, or else what a drag or a key does next.
    fn note(&self) -> Option<(&'a str, Color32)> {
        match self.news {
            Some((text, bad)) => Some((text, if bad { ERROR } else { TEXT })),
            None if self.is_empty() => None,
            None => Some((hint(self.editor), QUIET)),
        }
    }

    /// The zoom, between the buttons for less and more of it.
    fn zoom(&mut self, ui: &mut Ui) {
        let zoom = self.view.zoom();
        let from_right = ui.layout().prefer_right_to_left();
        self.closer(ui, from_right);
        let (name, act) = if (zoom - 1.0).abs() < 0.001 && !self.view.is_fit() {
            ("Show everything (Ctrl+0)", Act::ZoomFit)
        } else {
            ("Show at full size (Ctrl+1)", Act::ZoomFull)
        };
        let percent = format!("{:.0} %", zoom * 100.0);
        let galley = ui.painter().layout_no_wrap(percent, theme::font(12.0), Color32::PLACEHOLDER);
        let (color, response) = button(ui, vec2(48.0, 24.0), name, Kind::Plain, true);
        ui.painter().galley(response.rect.center() - galley.size() / 2.0, galley, color);
        let tip = match self.layout {
            Layout::Rows => name.to_owned(),
            // Nothing else says how large the image is.
            Layout::Floating => format!("{}\n{name}", self.size()),
        };
        if response.on_hover_text(tip).clicked() {
            *self.act = Some(act);
        }
        self.closer(ui, !from_right);
    }

    fn closer(&mut self, ui: &mut Ui, closer: bool) {
        let zoom = self.view.zoom();
        if closer {
            self.small(ui, Icon::Plus, "Zoom in (Ctrl+Plus)", zoom < 7.99, Act::Zoom(true));
        } else {
            self.small(ui, Icon::Minus, "Zoom out (Ctrl+Minus)", zoom > 0.101, Act::Zoom(false));
        }
    }

    /// What there is to do without an image.
    pub fn start(&mut self, ui: &mut Ui, earlier: bool) {
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.add_space((ui.available_height() / 2.0 - 70.0).max(12.0));
            ui.label(egui::RichText::new("Start with an image").font(theme::font(20.0)).color(TEXT));
            let how = if earlier {
                "Paste a capture, drop a file here, or open an earlier one below."
            } else {
                "Paste a capture, or drop a file here."
            };
            ui.label(egui::RichText::new(how).font(theme::font(13.0)).color(QUIET));
            ui.add_space(10.0);
            // Both buttons and the space between them.
            let (paste, add) = (wide(ui, "Paste", 14.0), wide(ui, "Add a file", 13.0));
            let width = paste + 46.0 + 8.0 + add + 20.0;
            ui.allocate_ui_with_layout(vec2(width, 36.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if self.main(ui, Icon::Paste, "Paste", paste, true).on_hover_text("Ctrl+V").clicked() {
                    *self.act = Some(Act::Paste);
                }
                self.word(ui, "Add a file", "Ctrl+O", Kind::Plain, true, Act::AddFile);
            });
        });
    }
}

/// Words between the buttons of a row, at least `room` wide.
fn quiet(ui: &mut Ui, text: &str, size: f32, room: f32, color: Color32) {
    let row = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(vec2(room, 28.0), row, |ui| {
        ui.set_min_width(room);
        ui.label(egui::RichText::new(text).font(theme::font(size)).color(color));
    });
}

/// How wide a word is.
fn wide(ui: &Ui, text: &str, size: f32) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), theme::font(size), Color32::PLACEHOLDER).size().x
}

/// The part all buttons share: size, background, focus ring and what screen
/// readers hear. Returns the colour for what goes on it.
fn button(ui: &mut Ui, size: egui::Vec2, name: &str, kind: Kind, enabled: bool) -> (Color32, Response) {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let response = response.on_hover_cursor(CursorIcon::Default);
    response.widget_info(|| match kind {
        Kind::Choice(on) | Kind::Toggle(on) => WidgetInfo::selected(Role::Button, enabled, on, name),
        _ => WidgetInfo::labeled(Role::Button, enabled, name),
    });
    let (down, over) = (response.is_pointer_button_down_on(), response.hovered());
    let (fill, color) = match kind {
        _ if !enabled => (if kind == Kind::Main { HOVER } else { Color32::TRANSPARENT }, DISABLED),
        Kind::Main if over && !down => (ACCENT_HOVER, ON_ACCENT),
        Kind::Main => (ACCENT, ON_ACCENT),
        Kind::Choice(true) => (CHOSEN, ON_CHOSEN),
        Kind::Toggle(true) => (PRESSED, TEXT),
        _ if down => (PRESSED, TEXT),
        _ if over => (HOVER, TEXT),
        _ => (Color32::TRANSPARENT, TEXT),
    };
    ui.painter().rect_filled(rect, RADIUS, fill);
    if response.has_focus() {
        ui.painter().rect_stroke(rect.shrink(1.0), RADIUS, Stroke::new(2.0, TEXT), StrokeKind::Inside);
    }
    (color, response)
}

/// A colour to choose, with a ring round it if it is the chosen one.
fn swatch(ui: &mut Ui, color: Color, chosen: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(26.0, 28.0), Sense::click());
    let at = rect.center();
    // Black is the colour of the bar. With a thin edge it would look like an
    // empty circle, so it lies on a light disc.
    let black = theme::screen(color) == theme::BAR;
    let (edge, disc) = if black { (TEXT, 6.0) } else { (theme::SWATCH_EDGE, 8.0) };
    ui.painter().circle_filled(at, 9.0, edge);
    ui.painter().circle_filled(at, disc, theme::screen(color));
    if chosen || response.has_focus() {
        ui.painter().circle_stroke(at, 11.0, Stroke::new(2.0, if chosen { ACCENT } else { TEXT }));
    } else if response.hovered() {
        ui.painter().circle_stroke(at, 11.0, Stroke::new(1.0, QUIET));
    }
    response
}

/// Show a menu while it is open. A click on `button` opens and closes it.
fn menu(button: &Response, id: Id, align: RectAlign, closes: PopupCloseBehavior, add: impl FnOnce(&mut Ui)) {
    let ctx = &button.ctx;
    in_place(ctx, id, || {
        Popup::from_toggle_button_response(button)
            .id(id)
            .align(align)
            // It is also clear of the bar that the button is in.
            .gap(12.0)
            .close_behavior(closes)
            .frame(Frame::popup(&ctx.global_style()).inner_margin(12))
            .show(add);
    });
}

/// How large the area with this `id` was when it was last shown.
fn last_size(ctx: &Context, id: Id) -> Option<Vec2> {
    ctx.memory(|m| m.area_rect(id)).map(|r| r.size())
}

/// Show the area with this `id`. It is placed for the size it had before, so
/// with another one the frame is drawn once more.
fn in_place(ctx: &Context, id: Id, show: impl FnOnce()) {
    let before = last_size(ctx, id);
    show();
    let after = last_size(ctx, id);
    if (before.unwrap_or_default() - after.unwrap_or_default()).length() > 0.5 {
        ctx.request_discard("an area over the image has another size");
    }
}

/// A line between groups.
fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(13.0, 24.0), Sense::hover());
    ui.painter().vline(rect.center().x, rect.y_range(), Stroke::new(1.0, LINE));
}
