//! The bars around the image: tools on top, the settings of the current one
//! below them, and the status line. They only report what was asked for.
//!
//! `floating` arranges the same controls in small bars over the image, and
//! `display` is the menu to choose between the two.

mod display;
mod floating;

use capta_core::edit::{Axis, Color, Cover, Document, Editor, Item, Label, Shape, Style, Tool};
use eframe::egui::{
    self, Align2, Color32, Context, FontId, Frame, Id, Popup, PopupCloseBehavior, RectAlign, Response, Role, Sense,
    Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
};

pub use self::floating::clear;
use crate::draw::Painter;
use crate::icons::{self, Icon, Icons};
use crate::language::tr;
use crate::library::{CaptureId, Layout};
use crate::text::to_f32;
use crate::theme::{
    self, ACCENT, ACCENT_HOVER, CHOSEN, DISABLED, ERROR, HOVER, INK, INK_NAMES, LINE, MARKER, MARKER_NAMES, ON_ACCENT,
    ON_CHOSEN, PRESSED, QUIET, RADIUS, TEXT,
};
use crate::tr_format;
use crate::view::View;

pub const TOOLS_HEIGHT: f32 = 58.0;
pub const SETTINGS_HEIGHT: f32 = 40.0;
pub const STATUS_HEIGHT: f32 = 28.0;

/// From this width on, every button in the top row has its name under it.
const ALL_NAMED: f32 = 1050.0;
/// From this width on, at least the tools have. It fits half of a 1920-pixel
/// screen, for working beside the document.
const TOOLS_NAMED: f32 = 928.0;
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
    Language,
    Preferences,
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
    Background(crate::library::Background),
    Zoom(bool),
    ZoomFit,
    ZoomFull,
    Listing(crate::library::Listing),
    Trash(CaptureId, bool),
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

/// The tools with their icon, name, key as egui names it, and what the
/// tooltip adds.
pub fn tools() -> [(Tool, Icon, &'static str, &'static str, &'static str); 10] {
    [
        (
            Tool::Select,
            Icon::Select,
            tr("Select", "선택"),
            "V",
            tr("Move, resize or change what is there", "이미지나 표시를 선택해 옮기거나 크기와 모양을 바꿉니다"),
        ),
        (
            Tool::Box,
            Icon::Box,
            tr("Box", "사각형"),
            "B",
            tr("Drag a box. Shift makes it square", "드래그해 사각형을 그립니다. Shift를 누르면 정사각형이 됩니다"),
        ),
        (
            Tool::Arrow,
            Icon::Arrow,
            tr("Arrow", "화살표"),
            "A",
            tr(
                "Drag to what it points at. Shift keeps it straight",
                "가리킬 곳까지 드래그합니다. Shift를 누르면 직선이 됩니다",
            ),
        ),
        (
            Tool::Balloon,
            Icon::Balloon,
            tr("Text", "텍스트"),
            "T",
            tr(
                "Drag from what it is about to where the text goes, or click for text only",
                "가리킬 곳에서 글을 쓸 곳까지 드래그합니다. 클릭하면 글만 넣습니다",
            ),
        ),
        (
            Tool::Sticker,
            Icon::Sticker,
            tr("Sticker", "스티커"),
            "N",
            tr(
                "Click to place the next number, letter or check mark",
                "클릭해 다음 번호나 알파벳, 체크 표시를 넣습니다",
            ),
        ),
        (
            Tool::Highlight,
            Icon::Highlight,
            tr("Highlight", "형광펜"),
            "H",
            tr("Drag over what should stand out", "강조할 곳을 드래그합니다"),
        ),
        (
            Tool::Redact,
            Icon::Redact,
            tr("Black out", "가리기"),
            "K",
            tr("Drag over what nobody should see", "가릴 곳을 드래그합니다"),
        ),
        (Tool::Crop, Icon::Crop, tr("Crop", "자르기"), "C", tr("Keep part of the image", "선택한 부분만 남깁니다")),
        (
            Tool::CutOut,
            Icon::CutOut,
            tr("Cut out", "오려내기"),
            "X",
            tr("Take out rows or columns from the middle", "이미지 중간의 행이나 열을 없애고 양쪽을 붙입니다"),
        ),
        (
            Tool::Area,
            Icon::Area,
            tr("Copy part", "부분 복사"),
            "P",
            tr("Drag over the part to copy", "복사할 곳을 드래그합니다"),
        ),
    ]
}

pub fn hint(editor: &Editor) -> &'static str {
    if editor.writing().is_some() {
        return tr(
            "Type the text. Esc or a click elsewhere finishes.",
            "글을 입력하세요. Esc를 누르거나 다른 곳을 클릭하면 입력을 마칩니다.",
        );
    }
    let chosen = editor.area().is_some_and(|a| a != editor.doc().canvas);
    match editor.tool() {
        Tool::Select if editor.selected().is_some() => match editor.selected_mark().map(|m| &m.shape) {
            Some(Shape::Balloon { .. }) => tr(
                "Double-click to change the text. Delete removes it.",
                "글을 고치려면 두 번 클릭하고, 지우려면 Delete를 누르세요.",
            ),
            Some(_) => tr(
                "Drag to move, or use the arrow keys. Delete removes it.",
                "드래그하거나 방향키로 옮기세요. Delete를 누르면 지웁니다.",
            ),
            None if editor.doc().has_others() => tr(
                "Drag to move. Corners resize, sides trim.",
                "드래그해 옮기세요. 모서리를 끌면 크기가 바뀌고 가장자리를 끌면 잘립니다.",
            ),
            None => tr(
                "Paste another image to put it below this one.",
                "다른 이미지를 붙여넣으면 이 이미지 아래에 놓입니다.",
            ),
        },
        Tool::Select => tr("Click something to select it.", "이미지나 표시를 클릭해 선택하세요."),
        Tool::Box => tr("Drag to draw a box.", "드래그해 사각형을 그리세요."),
        Tool::Arrow => tr("Drag to what the arrow points at.", "화살표로 가리킬 곳까지 드래그하세요."),
        Tool::Balloon => tr(
            "Drag from what the text is about to where it goes, or click for text only.",
            "가리킬 곳에서 글을 쓸 곳까지 드래그하세요. 클릭하면 글만 넣습니다.",
        ),
        Tool::Sticker => tr("Click to place the next one.", "다음 스티커를 넣을 곳을 클릭하세요."),
        Tool::Highlight => tr("Drag over what should stand out.", "강조할 곳을 드래그하세요."),
        Tool::Redact => tr("Drag over what nobody should see.", "가릴 곳을 드래그하세요."),
        Tool::Crop if chosen => tr(
            "Enter crops to this part. Esc starts over.",
            "Enter를 누르면 선택 영역만 남깁니다. Esc로 다시 선택하세요.",
        ),
        Tool::Crop => tr(
            "Drag the edges in, or drag over the part to keep.",
            "가장자리를 안쪽으로 끌거나 남길 곳을 드래그하세요.",
        ),
        Tool::CutOut if chosen => {
            tr("Enter takes this out and closes the gap.", "Enter를 누르면 선택 영역을 오려내고 양쪽을 붙입니다.")
        }
        Tool::CutOut => tr("Drag over the rows or columns to take out.", "오려낼 행이나 열을 드래그하세요."),
        Tool::Area if chosen => tr(
            "Copy takes this part. Paste puts it back as an image of its own.",
            "선택 영역을 복사한 뒤 붙여넣으면 별도 이미지로 추가됩니다.",
        ),
        Tool::Area => tr("Drag over the part to copy.", "복사할 곳을 드래그하세요."),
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
    /// Draws the marks in the display menu.
    pub painter: &'a mut Painter,
    pub act: &'a mut Option<Act>,
}

impl<'a> Bars<'a> {
    fn is_empty(&self) -> bool {
        self.editor.doc().canvas.is_empty()
    }

    /// Ask for `act` if its control was clicked.
    fn ask(&mut self, clicked: bool, act: Act) {
        if clicked {
            *self.act = Some(act);
        }
    }

    pub fn tools(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let size = |from: f32| if width >= from { NAMED } else { BARE };
        let (around, tools) = (size(ALL_NAMED), size(TOOLS_NAMED));
        // The window frame can take another 16 points at half-screen width.
        let gap = if (TOOLS_NAMED..938.0).contains(&width) { 1.0 } else { 2.0 };
        ui.spacing_mut().item_spacing = vec2(gap, 0.0);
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

    fn preferences(&mut self, ui: &mut Ui) {
        self.small(ui, Icon::Settings, tr("Settings", "설정"), true, Act::Preferences);
    }

    fn language(&mut self, ui: &mut Ui) {
        let name = tr("한국어", "English");
        let (color, response) = button(ui, vec2(54.0, 28.0), name, Kind::Plain, true);
        ui.painter().text(response.rect.center(), Align2::CENTER_CENTER, name, FontId::proportional(12.0), color);
        let tip = tr("Switch to Korean", "영어로 전환");
        self.ask(response.on_hover_text(tip).clicked(), Act::Language);
    }

    fn sources(&mut self, ui: &mut Ui, size: Vec2) {
        let (empty, recent) = (self.is_empty(), Kind::Toggle(self.recent));
        for (icon, name, tip, kind, enabled, act) in [
            (
                Icon::New,
                tr("New", "새로"),
                tr("Start with an empty image (Ctrl+N)", "빈 화면에서 시작 (Ctrl+N)"),
                Kind::Plain,
                !empty,
                Act::New,
            ),
            (
                Icon::Open,
                tr("Add file", "파일 추가"),
                tr("Add an image from a file (Ctrl+O)", "이미지 파일 추가 (Ctrl+O)"),
                Kind::Plain,
                true,
                Act::AddFile,
            ),
            (
                Icon::Paste,
                tr("Paste", "붙여넣기"),
                tr("Add the image on the clipboard (Ctrl+V)", "클립보드 이미지 붙여넣기 (Ctrl+V)"),
                Kind::Plain,
                true,
                Act::Paste,
            ),
            (
                Icon::Recent,
                tr("Recent", "최근"),
                tr("Show earlier captures (R)", "최근 캡처 보기 (R)"),
                recent,
                true,
                Act::Recent,
            ),
        ] {
            self.tool(ui, size, (icon, name, tip), kind, enabled, act);
        }
    }

    fn marking(&mut self, ui: &mut Ui, size: Vec2) {
        let empty = self.is_empty();
        for (tool, icon, name, key, tip) in tools() {
            if tool == Tool::Crop {
                divider(ui);
            }
            let tip = format!("{tip} ({key})");
            let kind = Kind::Choice(self.editor.tool() == tool && !empty);
            self.tool(ui, size, (icon, name, &tip), kind, !empty, Act::Tool(tool));
        }
    }

    fn undo(&mut self, ui: &mut Ui, size: Vec2) {
        self.tool(
            ui,
            size,
            (Icon::Undo, tr("Undo", "실행 취소"), tr("Undo (Ctrl+Z)", "실행 취소 (Ctrl+Z)")),
            Kind::Plain,
            self.editor.can_undo(),
            Act::Undo,
        );
    }

    fn redo(&mut self, ui: &mut Ui, size: Vec2) {
        self.tool(
            ui,
            size,
            (Icon::Redo, tr("Redo", "다시 실행"), tr("Redo (Ctrl+Y)", "다시 실행 (Ctrl+Y)")),
            Kind::Plain,
            self.editor.can_redo(),
            Act::Redo,
        );
    }

    fn save(&mut self, ui: &mut Ui, size: Vec2) {
        let named =
            (Icon::Save, tr("Save", "저장"), tr("Save the image as a file (Ctrl+S)", "이미지를 파일로 저장 (Ctrl+S)"));
        self.tool(ui, size, named, Kind::Plain, !self.is_empty(), Act::Save);
    }

    fn copy(&mut self, ui: &mut Ui) {
        let (label, tip) = if self.editor.tool() == Tool::Area && self.editor.area().is_some() {
            (tr("Copy part", "부분 복사"), tr("Copy the chosen part (Ctrl+C)", "선택 영역 복사 (Ctrl+C)"))
        } else {
            (tr("Copy", "복사"), tr("Copy the finished image (Ctrl+C)", "완성한 이미지 복사 (Ctrl+C)"))
        };
        let (icon, name) = if self.copied { (Icon::Check, tr("Copied", "복사됨")) } else { (Icon::Copy, label) };
        // As wide with every name, so nothing beside it jumps.
        let room = wide(ui, "Copy part", 14.0).max(wide(ui, "부분 복사", 14.0));
        let clicked = self.main(ui, icon, name, room, !self.is_empty()).on_hover_text(tip).clicked();
        self.ask(clicked, Act::Copy);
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
            self.icons.paint(ui.painter(), icon, at - vec2(0.0, 7.0), icons::GRID, color);
            ui.painter().text(at + vec2(0.0, 14.0), Align2::CENTER_CENTER, name, FontId::proportional(11.0), color);
        } else {
            self.icons.paint(ui.painter(), icon, at, icons::GRID, color);
        }
        let tip = if named || tip.starts_with(name) { tip.to_owned() } else { format!("{name}: {tip}") };
        self.ask(response.on_hover_text(tip).clicked(), act);
    }

    /// The orange button, with room for a name of width `room`.
    fn main(&mut self, ui: &mut Ui, icon: Icon, name: &str, room: f32, enabled: bool) -> Response {
        let (color, response) = button(ui, vec2(room + 46.0, 34.0), name, Kind::Main, enabled);
        // The icon, 17 wide, and a gap of 6 before the word.
        let left = response.rect.center() - vec2(wide(ui, name, 14.0) / 2.0 + 11.5, 0.0);
        self.icons.paint(ui.painter(), icon, left + vec2(8.5, 0.0), 17.0, color);
        ui.painter().text(left + vec2(23.0, 0.0), Align2::LEFT_CENTER, name, FontId::proportional(14.0), color);
        response
    }

    /// A button with a word on it.
    fn word(&mut self, ui: &mut Ui, name: &str, tip: &str, kind: Kind, enabled: bool, act: Act) {
        let galley = ui.painter().layout_no_wrap(name.to_owned(), FontId::proportional(13.0), Color32::PLACEHOLDER);
        let (color, response) = button(ui, vec2(galley.size().x + 20.0, 28.0), name, kind, enabled);
        ui.painter().galley(response.rect.center() - galley.size() / 2.0, galley, color);
        let response = if tip.is_empty() { response } else { response.on_hover_text(tip) };
        self.ask(response.clicked(), act);
    }

    fn switch(&mut self, ui: &mut Ui, name: &str, tip: &str, on: bool, act: Act) {
        let size = vec2(wide(ui, name, 13.0) + 34.0, 28.0);
        let (color, response) = button(ui, size, name, Kind::Plain, true);
        let rect = response.rect;
        let mark = egui::Rect::from_center_size(pos2(rect.left() + 15.0, rect.center().y), vec2(14.0, 14.0));
        if on {
            ui.painter().rect_filled(mark, 3.0, ACCENT);
            self.icons.paint(ui.painter(), Icon::Check, mark.center(), 12.0, ON_ACCENT);
        } else {
            ui.painter().rect_stroke(mark, 3.0, Stroke::new(1.0, QUIET), StrokeKind::Inside);
        }
        let left = rect.left_center() + vec2(27.0, 0.0);
        ui.painter().text(left, Align2::LEFT_CENTER, name, FontId::proportional(13.0), color);
        response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, name));
        self.ask(response.on_hover_text(tip).clicked(), act);
    }

    fn small(&mut self, ui: &mut Ui, icon: Icon, name: &str, enabled: bool, act: Act) {
        let (color, response) = button(ui, vec2(28.0, 26.0), name, Kind::Plain, enabled);
        self.icons.paint(ui.painter(), icon, response.rect.center(), 16.0, color);
        self.ask(response.on_hover_text(name).clicked(), act);
    }

    /// The settings of the selected mark, or of what the tool will draw.
    pub fn settings(&mut self, ui: &mut Ui) {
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
            ui.label(
                egui::RichText::new(tr("Seam of a cut-out", "오려낸 자리"))
                    .font(FontId::proportional(13.0))
                    .color(QUIET),
            );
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
        let shape = selected.map(|m| &m.shape);
        match subject {
            Tool::Select => self.for_pictures(ui, doc),
            Tool::Balloon => {
                if let Some(Shape::Balloon { tip, .. }) = shape {
                    divider(ui);
                    let on = tip.is_some();
                    self.switch(
                        ui,
                        tr("Pointer", "지시선"),
                        tr("Point at something, or be text only", "글에 지시선을 붙이거나 뗍니다"),
                        on,
                        Act::Pointer(!on),
                    );
                }
            }
            Tool::Sticker => {
                divider(ui);
                let shown = if let Some(Shape::Sticker { label, .. }) = shape { *label } else { looks.label };
                self.stickers(ui, shown, doc.first_number);
            }
            Tool::Redact => {
                let shown = if let Some(Shape::Redact { cover, .. }) = shape { *cover } else { looks.cover };
                self.covers(ui, shown);
            }
            Tool::Crop | Tool::CutOut | Tool::Area => self.for_area(ui, subject),
            Tool::Box | Tool::Arrow | Tool::Highlight => {}
        }
    }

    fn delete(&mut self, ui: &mut Ui) {
        self.small(ui, Icon::Delete, tr("Delete (Del)", "삭제 (Del)"), true, Act::Delete);
    }

    fn colors(&mut self, ui: &mut Ui, tool: Tool, chosen: Color) {
        let (colors, names) =
            if tool == Tool::Highlight { (&MARKER[..], &MARKER_NAMES[..]) } else { (&INK[..], &INK_NAMES[..]) };
        for (color, &(english, korean)) in colors.iter().zip(names) {
            let name = tr(english, korean);
            let on = *color == chosen;
            let response = swatch(ui, *color, on);
            response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, name));
            self.ask(response.on_hover_text(name).clicked(), Act::Color(*color));
        }
    }

    fn sizes(&mut self, ui: &mut Ui, tool: Tool, sizes: [i32; 5], chosen: i32) {
        for (size, step) in sizes.into_iter().zip(0_u8..) {
            let name = match tool {
                Tool::Balloon => {
                    tr_format!("Text size {size}", "글자 크기 {size}")
                }
                Tool::Sticker => {
                    tr_format!("Size {size}", "크기 {size}")
                }
                _ => {
                    tr_format!("Line width {size}", "선 두께 {size}")
                }
            };
            let (color, response) = button(ui, vec2(30.0, 28.0), &name, Kind::Choice(size == chosen), true);
            let (at, painter) = (response.rect.center(), ui.painter());
            let step = f32::from(step);
            match tool {
                Tool::Balloon => {
                    painter.text(at, Align2::CENTER_CENTER, "A", FontId::proportional(step.mul_add(2.6, 10.0)), color);
                }
                Tool::Sticker => {
                    painter.circle_filled(at, step.mul_add(1.5, 4.0), color);
                }
                _ => {
                    let thick = if tool == Tool::Arrow { to_f32(size) / 2.0 } else { to_f32(size) };
                    painter.hline(at.x - 9.0..=at.x + 9.0, at.y, Stroke::new(thick, color));
                }
            }
            self.ask(response.on_hover_text(name).clicked(), Act::Size(size));
        }
    }

    fn stickers(&mut self, ui: &mut Ui, chosen: Label, first: i32) {
        let kinds = [(Label::Number, "1 2 3"), (Label::Letter, "A B C"), (Label::Check, tr("Check", "체크"))];
        for (label, name) in kinds {
            self.word(ui, name, "", Kind::Choice(label == chosen), true, Act::Label(label));
        }
        // Grey without numbers, but in its place.
        let numbers = chosen == Label::Number;
        divider(ui);
        self.small(
            ui,
            Icon::Minus,
            tr("Start one lower", "시작 번호 줄이기"),
            numbers && first > 0,
            Act::FirstNumber(first - 1),
        );
        let (rect, _) = ui.allocate_exact_size(vec2(58.0, 28.0), Sense::hover());
        let (from, color) = (tr_format!("From {first}", "{first}부터"), if numbers { TEXT } else { DISABLED });
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, from, FontId::proportional(13.0), color);
        self.small(
            ui,
            Icon::Plus,
            tr("Start one higher", "시작 번호 늘리기"),
            numbers && first < 999,
            Act::FirstNumber(first + 1),
        );
    }

    fn covers(&mut self, ui: &mut Ui, chosen: Cover) {
        for (cover, name) in [
            (Cover::Black, tr("Black", "검은색")),
            (Cover::Pixelate, tr("Pixelate", "모자이크")),
            (Cover::Blur, tr("Blur", "흐리게")),
        ] {
            self.word(ui, name, "", Kind::Choice(cover == chosen), true, Act::Cover(cover));
        }
        ui.add_space(8.0);
        let black =
            tr("Nothing underneath can be recovered from the copy.", "복사본에서는 가린 내용을 복원할 수 없습니다.");
        let other = tr(
            "Large or known text can still be guessed. Use black for client data.",
            "가린 글자를 알아볼 수 있습니다. 고객 정보는 검은색으로 가리세요.",
        );
        // As wide with either, so that nothing moves.
        let room = wide(ui, black, 12.0).max(wide(ui, other, 12.0));
        quiet(ui, if chosen == Cover::Black { black } else { other }, 12.0, room, QUIET);
    }

    fn for_pictures(&mut self, ui: &mut Ui, doc: &Document) {
        if matches!(self.editor.selected(), Some(Item::Picture(_))) && doc.has_others() {
            self.word(
                ui,
                tr("To front", "맨 앞으로"),
                tr("Put this picture over the others", "다른 이미지 위로 옮깁니다"),
                Kind::Plain,
                true,
                Act::Raise(true),
            );
            self.word(
                ui,
                tr("To back", "맨 뒤로"),
                tr("Put this picture under the others", "다른 이미지 아래로 옮깁니다"),
                Kind::Plain,
                true,
                Act::Raise(false),
            );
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
        self.switch(
            ui,
            tr("Image border", "테두리"),
            tr("Draw a thin line around the finished image", "완성한 이미지에 얇은 테두리를 두릅니다"),
            on,
            Act::Border(!on),
        );
    }

    fn for_area(&mut self, ui: &mut Ui, tool: Tool) {
        let canvas = self.editor.doc().canvas;
        let area = self.editor.area().filter(|a| *a != canvas);
        if tool == Tool::CutOut {
            let looks = self.editor.looks();
            for (axis, name) in [(Axis::Rows, tr("Rows", "행")), (Axis::Columns, tr("Columns", "열"))] {
                self.word(ui, name, "", Kind::Choice(axis == looks.axis), true, Act::Axis(axis));
            }
            divider(ui);
            let tip = tr(
                "Leave a visible seam, so it is clear that something is missing",
                "일부를 오려냈다는 표시를 남깁니다",
            );
            self.switch(ui, tr("Show the seam", "오려낸 자리 표시"), tip, looks.tear, Act::Tear(!looks.tear));
            divider(ui);
        }
        if tool != Tool::Area {
            let name = if tool == Tool::Crop { tr("Crop", "자르기") } else { tr("Cut out", "오려내기") };
            let kind = if area.is_some() { Kind::Main } else { Kind::Plain };
            self.word(ui, name, "Enter", kind, area.is_some(), Act::Apply);
        }
        ui.add_space(8.0);
        if tool == Tool::CutOut {
            let size = match self.editor.looks().axis {
                Axis::Rows => format!("{} px{}", area.map_or(0, |a| a.height()), tr(" high", " 높이")),
                Axis::Columns => format!("{} px{}", area.map_or(0, |a| a.width()), tr(" wide", " 너비")),
            };
            let room = wide(ui, "00000 px wide", 13.0);
            quiet(ui, &size, 13.0, room, if area.is_some() { QUIET } else { DISABLED });
        } else if let Some(area) = area {
            quiet(ui, &format!("{} × {}", area.width(), area.height()), 13.0, 0.0, QUIET);
            ui.add_space(8.0);
        }
    }

    pub fn status(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            self.preferences(ui);
            self.display(ui);
            self.background(ui);
            self.language(ui);
            ui.add_space(10.0);
            if !self.is_empty() {
                self.zoom(ui);
                ui.add_space(10.0);
                ui.label(egui::RichText::new(self.size()).font(FontId::proportional(12.0)).color(QUIET));
                ui.add_space(6.0);
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let (text, color) = self.note().unwrap_or(("", QUIET));
                let text = egui::RichText::new(text).font(FontId::proportional(12.0)).color(color);
                ui.add(egui::Label::new(text).truncate());
            });
        });
    }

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
            (tr("Show everything (Ctrl+0)", "화면에 맞추기 (Ctrl+0)"), Act::ZoomFit)
        } else {
            (tr("Show at full size (Ctrl+1)", "원본 크기 (Ctrl+1)"), Act::ZoomFull)
        };
        let percent = format!("{:.0} %", zoom * 100.0);
        let (color, response) = button(ui, vec2(48.0, 24.0), name, Kind::Plain, true);
        ui.painter().text(response.rect.center(), Align2::CENTER_CENTER, percent, FontId::proportional(12.0), color);
        let tip = match self.layout {
            Layout::Rows => name.to_owned(),
            // Nothing else says how large the image is.
            Layout::Floating => format!("{}\n{name}", self.size()),
        };
        self.ask(response.on_hover_text(tip).clicked(), act);
        self.closer(ui, !from_right);
    }

    fn closer(&mut self, ui: &mut Ui, closer: bool) {
        let zoom = self.view.zoom();
        if closer {
            self.small(ui, Icon::Plus, tr("Zoom in (Ctrl+Plus)", "확대 (Ctrl+Plus)"), zoom < 7.99, Act::Zoom(true));
        } else {
            self.small(
                ui,
                Icon::Minus,
                tr("Zoom out (Ctrl+Minus)", "축소 (Ctrl+Minus)"),
                zoom > 0.101,
                Act::Zoom(false),
            );
        }
    }

    /// What there is to do without an image.
    pub fn start(&mut self, ui: &mut Ui, earlier: bool) {
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.add_space((ui.available_height() / 2.0 - 70.0).max(12.0));
            ui.label(
                egui::RichText::new(tr("Start with an image", "이미지로 시작하세요"))
                    .font(FontId::proportional(20.0))
                    .color(TEXT),
            );
            let how = if earlier {
                tr(
                    "Paste a capture, drop a file here, or open an earlier one below.",
                    "캡처를 붙여넣거나 파일을 여기로 끌어오세요. 아래에서 이전 캡처를 열 수도 있습니다.",
                )
            } else {
                tr("Paste a capture, or drop a file here.", "캡처를 붙여넣거나 파일을 여기로 끌어오세요.")
            };
            ui.label(egui::RichText::new(how).font(FontId::proportional(13.0)).color(QUIET));
            ui.add_space(10.0);
            // Both buttons and the space between them.
            let (paste, add) = (wide(ui, tr("Paste", "붙여넣기"), 14.0), wide(ui, tr("Add a file", "파일 추가"), 13.0));
            let width = paste + 46.0 + 8.0 + add + 20.0;
            ui.allocate_ui_with_layout(vec2(width, 36.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let clicked =
                    self.main(ui, Icon::Paste, tr("Paste", "붙여넣기"), paste, true).on_hover_text("Ctrl+V").clicked();
                self.ask(clicked, Act::Paste);
                self.word(ui, tr("Add a file", "파일 추가"), "Ctrl+O", Kind::Plain, true, Act::AddFile);
            });
        });
    }
}

/// Words between the buttons of a row, at least `room` wide.
fn quiet(ui: &mut Ui, text: &str, size: f32, room: f32, color: Color32) {
    let row = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(vec2(room, 28.0), row, |ui| {
        ui.set_min_width(room);
        ui.label(egui::RichText::new(text).font(FontId::proportional(size)).color(color));
    });
}

fn wide(ui: &Ui, text: &str, size: f32) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(size), Color32::PLACEHOLDER).size().x
}

/// The part all buttons share: size, background, focus ring and what screen
/// readers hear. Returns the colour for what goes on it.
fn button(ui: &mut Ui, size: egui::Vec2, name: &str, kind: Kind, enabled: bool) -> (Color32, Response) {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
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
    focus(ui, rect, &response);
    (color, response)
}

/// A frame inside a control that was reached with the keyboard.
fn focus(ui: &Ui, rect: egui::Rect, response: &Response) {
    if response.has_focus() {
        ui.painter().rect_stroke(rect.shrink(1.0), RADIUS, Stroke::new(2.0, TEXT), StrokeKind::Inside);
    }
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
    if chosen {
        ui.painter().circle_stroke(at, 11.0, Stroke::new(2.0, ACCENT));
    } else if response.hovered() {
        ui.painter().circle_stroke(at, 11.0, Stroke::new(1.0, QUIET));
    }
    focus(ui, rect, &response);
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

/// Show the area with this `id`. It is placed for the size it had before, so
/// with another one the frame is drawn once more.
fn in_place(ctx: &Context, id: Id, show: impl FnOnce()) {
    let size = || ctx.memory(|m| m.area_rect(id)).map(|r| r.size()).unwrap_or_default();
    let before = size();
    show();
    if (before - size()).length() > 0.5 {
        ctx.request_discard("an area over the image has another size");
    }
}

fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(13.0, 24.0), Sense::hover());
    ui.painter().vline(rect.center().x, rect.y_range(), Stroke::new(1.0, LINE));
}
