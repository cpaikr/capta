//! Works the whole window as a person would, with a stand-in for Windows.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use capta_core::edit::{Label, Shape, Style};
use capta_core::image::Image;
use capta_editor::library::{CaptureId, Layout, Library, Saved, Source};
use capta_editor::{Ask, Host, Open, Pasted, Start, Window};
use eframe::egui::accesskit::Role;
use eframe::egui::{
    self, Color32, Event, ImeEvent, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, Rect,
    TouchPhase, Ui, ViewportCommand, ViewportEvent, ViewportId, pos2, vec2,
};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use scratch::Scratch;

#[path = "../src/scratch.rs"]
mod scratch;

const RED: u32 = 0xFFE5_3935;
const PAPER: u32 = 0xFFFA_FAFA;
const SIZE: (f32, f32) = (1240.0, 820.0);
/// The middle of the space for the image: below the two bars and above the
/// status line.
const MIDDLE: Pos2 = pos2(SIZE.0 / 2.0, (98.0 + SIZE.1 - 28.0) / 2.0);
/// The same between the floating bars, which reserve a little more below.
const FLOATING_MIDDLE: Pos2 = pos2(SIZE.0 / 2.0, (40.0 + SIZE.1 - 46.0) / 2.0);

#[derive(Default)]
struct Desk {
    preferences: capta_core::settings::Settings,
    keyboard_opened: bool,
    clipboard: Option<Pasted>,
    text: Option<String>,
    copied: Option<Image>,
    asked: Vec<Ask>,
    /// The capture that the copied image is the whole of.
    whole: Option<CaptureId>,
    target: Option<PathBuf>,
}

struct Fake(Rc<RefCell<Desk>>);

impl Host for Fake {
    fn connect(&mut self, _wake: Arc<dyn Fn() + Send + Sync>) {}

    fn asked(&mut self) -> Option<Ask> {
        self.0.borrow_mut().asked.pop()
    }

    fn preferences(&self) -> Result<capta_core::settings::Settings, String> {
        Ok(self.0.borrow().preferences)
    }

    fn apply_preferences(
        &mut self,
        original: capta_core::settings::Settings,
        settings: capta_core::settings::Settings,
    ) -> Result<(), String> {
        let mut desk = self.0.borrow_mut();
        assert_eq!(desk.preferences, original);
        desk.preferences = settings;
        Ok(())
    }

    fn keyboard_settings(&mut self) -> Result<(), String> {
        self.0.borrow_mut().keyboard_opened = true;
        Ok(())
    }

    fn paste(&mut self) -> Result<Pasted, String> {
        Ok(self.0.borrow().clipboard.clone().unwrap_or(Pasted::Nothing))
    }

    fn paste_text(&mut self) -> Option<String> {
        self.0.borrow().text.clone()
    }

    fn copy(&mut self, image: &Image, capture: Option<CaptureId>) -> Result<(), String> {
        let mut desk = self.0.borrow_mut();
        desk.whole = capture;
        desk.copied = Some(image.clone());
        desk.clipboard = Some(Pasted::Image(image.clone()));
        Ok(())
    }

    fn copy_text(&mut self, text: &str) -> Result<(), String> {
        self.0.borrow_mut().text = Some(text.into());
        Ok(())
    }

    fn choose_images(&mut self) {}

    fn choose_target(&mut self) {
        let mut desk = self.0.borrow_mut();
        let target = desk.target.clone();
        desk.asked.push(Ask::Target(Ok(target)));
    }
}

struct Test {
    harness: Harness<'static, Option<Window>>,
    desk: Rc<RefCell<Desk>>,
    library: Rc<Scratch>,
    /// Where the middle of the image is on screen.
    middle: Pos2,
}

impl Test {
    fn start(name: &str, open: Open) -> Test {
        Test::again(Rc::new(Scratch::new(name)), open)
    }

    /// Open the window on a library that is there.
    fn again(library: Rc<Scratch>, open: Open) -> Test {
        let desk = Rc::new(RefCell::new(Desk::default()));
        let dir = library.to_path_buf();
        let mut start = Some(Start { library: dir.clone(), open, host: Box::new(Fake(desk.clone())) });
        let app = move |ui: &mut Ui, window: &mut Option<Window>| {
            let window = window.get_or_insert_with(|| {
                let library = Library::open(&dir);
                let memory = library.as_ref().map(Library::memory).unwrap_or_default();
                Window::prepare(start.take().expect("made once"), library, memory)(ui.ctx())
            });
            window.behind(ui.ctx());
            window.frame(ui);
        };
        let size = vec2(SIZE.0, SIZE.1);
        // As fast as a screen, so two clicks in a row can be a double one.
        let harness = Harness::builder()
            .with_size(size)
            .with_step_dt(1.0 / 60.0)
            .allow_missing_glyphs()
            .build_ui_state(app, None);
        let mut test = Test { harness, desk, library, middle: MIDDLE };
        test.steps();
        test
    }

    /// As `pasted`, with the tools floating over the picture.
    fn floating(name: &str) -> Test {
        let mut test = Test::pasted(name);
        test.display("Floating tools");
        test.middle = FLOATING_MIDDLE;
        test
    }

    /// Choose something in the display menu.
    fn display(&mut self, choice: &str) {
        self.button("Display");
        self.button(choice);
        self.key(Key::Escape);
        assert!(self.harness.query_by_label(choice).is_none(), "the menu is closed");
    }

    /// A window with one plain picture of 400 x 300, pasted.
    fn pasted(name: &str) -> Test {
        let mut test = Test::start(name, Open::Nothing);
        test.paste(400, 300, PAPER);
        test
    }

    fn steps(&mut self) {
        self.harness.run_steps(3);
    }

    fn send(&mut self, event: Event) {
        self.harness.event(event);
        self.steps();
    }

    /// Run until `done`, for what the library's thread has to do first.
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Test) -> bool) {
        for _ in 0..400 {
            self.steps();
            if done(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("waited in vain for {what}");
    }

    fn paste(&mut self, width: i32, height: i32, color: u32) {
        self.desk.borrow_mut().clipboard = Some(Pasted::Image(plain(width, height, color)));
        self.ctrl(Key::V);
    }

    fn key(&mut self, key: Key) {
        self.harness.key_press(key);
        self.steps();
    }

    fn ctrl(&mut self, key: Key) {
        self.harness.key_press_modifiers(Modifiers::COMMAND, key);
        self.steps();
    }

    fn button(&mut self, name: &str) {
        self.harness.get_by_label(name).click();
        self.steps();
    }

    fn place(&self, name: &str) -> Rect {
        self.harness.get_by_label(name).rect()
    }

    /// The zoom as the status line shows it. The button there has another name.
    fn zoom(&self) -> String {
        let shapes = &self.harness.output().shapes;
        let words = |s: &egui::epaint::ClippedShape| match &s.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        };
        shapes.iter().filter_map(words).find(|t| t.ends_with(" %")).expect("a zoom")
    }

    /// Drag between two places counted from the middle of the image.
    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.drag_on_screen(self.middle + vec2(from.0, from.1), self.middle + vec2(to.0, to.1));
    }

    fn drag_on_screen(&mut self, from: Pos2, to: Pos2) {
        self.harness.hover_at(from);
        self.harness.run_steps(1);
        self.harness.drag_at(from);
        self.harness.run_steps(1);
        self.harness.hover_at(from + (to - from) / 2.0);
        self.harness.run_steps(1);
        self.harness.hover_at(to);
        self.harness.run_steps(1);
        self.harness.drop_at(to);
        self.steps();
    }

    fn click(&mut self, x: f32, y: f32) {
        self.drag((x, y), (x, y));
    }

    /// Click there and leave the pointer, which `drop_at` takes away.
    fn press(&mut self, pos: Pos2) {
        self.harness.hover_at(pos);
        self.harness.run_steps(1);
        for pressed in [true, false] {
            let (button, modifiers) = (PointerButton::Primary, Modifiers::NONE);
            self.send(Event::PointerButton { pos, button, pressed, modifiers });
        }
    }

    /// Every control is inside a window of this size, and none covers another.
    fn fits(&mut self, what: &str, size: (f32, f32)) {
        self.harness.set_size(vec2(size.0, size.1));
        self.steps();
        let window = Rect::from_min_size(Pos2::ZERO, vec2(size.0, size.1));
        let name = |n: &Node<'_>| n.accesskit_node().label().unwrap_or_default();
        let controls: Vec<_> = self
            .harness
            .query_all_by(|n| matches!(n.role(), Role::Button | Role::RadioButton | Role::CheckBox))
            .map(|n| (name(&n), n.rect().shrink(0.5)))
            .collect();
        assert!(controls.len() > 10, "{what}: {controls:?}");
        for (i, (name, rect)) in controls.iter().enumerate() {
            assert!(window.contains_rect(*rect), "{what} at {size:?}: {name} is outside at {rect}");
            let covered = controls[..i].iter().find(|(_, other)| other.intersects(*rect));
            assert!(covered.is_none(), "{what} at {size:?}: {name} is on {covered:?}");
        }
    }

    fn compose(&mut self, steps: &[&str]) {
        for text in steps {
            self.send(Event::Ime(ImeEvent::Preedit { text: (*text).into(), active_range_chars: None }));
        }
    }

    /// What Copy puts on the clipboard.
    fn copied(&mut self) -> Image {
        // It says so for a moment, in case this is the second time.
        self.harness.run_steps(100);
        self.button("Copy");
        self.desk.borrow_mut().copied.take().expect("an image was copied")
    }

    /// Put another capture in the library and the pointer on it in the strip.
    fn point_at_another(&mut self) {
        let library = Library::open(&self.library).expect("open");
        let id = Library::reserve(&self.library).expect("a place");
        library.add(id, &plain(100, 60, 0xFF00_80FF), &Source::default()).expect("add");
        self.key(Key::R);
        self.until("the strip", |t| t.harness.query_all_by_label("Capture, Just now").count() == 2);
        // The newest comes first, after the tile for a new image.
        let place = self.harness.get_all_by_label("Capture, Just now").next().expect("a tile").rect();
        let trash = self.place("Trash");
        assert!((trash.top() - place.top()).abs() < 1.0, "the caption must fit above the status line");
        self.harness.hover_at(place.center());
        self.steps();
    }

    /// Whether the window goes away when the user closes it.
    fn closes(&mut self) -> bool {
        let window = self.harness.input_mut().viewports.entry(ViewportId::ROOT).or_default();
        window.events.push(ViewportEvent::Close);
        self.harness.step();
        let told = &self.harness.output().viewport_output[&ViewportId::ROOT].commands;
        !told.contains(&ViewportCommand::CancelClose)
    }

    /// Close the window, and read what the library then holds.
    fn close(mut self) -> Vec<Saved> {
        self.harness.state_mut().as_mut().expect("a window").close();
        read(&self.library)
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        // Nothing may be written to the folder any more when it goes.
        if !std::thread::panicking()
            && let Some(window) = self.harness.state_mut()
        {
            window.close();
        }
    }
}

fn read(library: &Path) -> Vec<Saved> {
    let library = Library::open(library).expect("the library opens");
    let ids = library.recent(9).expect("a list");
    ids.into_iter().map(|id| library.load(id).expect("a capture")).collect()
}

fn plain(width: i32, height: i32, color: u32) -> Image {
    let count = usize::try_from(width * height).expect("a size");
    Image::from_pixels(width, height, vec![color; count]).expect("the sizes agree")
}

/// The pixel at a place counted from the middle.
fn at(image: &Image, x: i32, y: i32) -> u32 {
    let index = (image.height() / 2 + y) * image.width() + image.width() / 2 + x;
    image.pixels()[usize::try_from(index).expect("inside")]
}

/// Whether a line of this colour passes close to a place counted from the
/// middle. A pen is not exact.
fn passes(image: &Image, (x, y): (i32, i32), color: u32) -> bool {
    (-5..=5).any(|dx| (-5..=5).any(|dy| at(image, x + dx, y + dy) == color))
}

fn count(image: &Image, color: u32) -> usize {
    image.pixels().iter().filter(|p| **p == color).count()
}

fn texts(saved: &Saved) -> Vec<&str> {
    saved
        .doc
        .marks
        .iter()
        .filter_map(|m| if let Shape::Balloon { text, .. } = &m.shape { Some(text.as_str()) } else { None })
        .collect()
}

#[test]
fn a_box_is_drawn_copied_and_saved() {
    let mut t = Test::pasted("box");
    t.button("Box");
    t.drag((-100.0, -50.0), (100.0, 50.0));
    let image = t.copied();
    assert_eq!((image.width(), image.height()), (400, 300));
    assert!([(-100, 0), (100, 0), (0, -50), (0, 50)].into_iter().all(|side| passes(&image, side, RED)));
    assert_eq!(at(&image, 0, 0), PAPER);
    let path = t.library.join("result.png");
    t.desk.borrow_mut().target = Some(path.clone());
    t.ctrl(Key::S);
    assert_eq!(capta_editor::files::read(&path).expect("a file"), image);
    // Undo takes it away again, and closing keeps that.
    t.ctrl(Key::Z);
    assert_eq!(count(&t.copied(), RED), 0);
    assert!(t.close()[0].doc.marks.is_empty());
}

#[test]
fn undoing_the_paste_of_the_first_image_can_be_redone() {
    let mut t = Test::pasted("redo");
    t.key(Key::B);
    t.drag((-100.0, -50.0), (100.0, 50.0));
    let image = t.copied();
    t.ctrl(Key::Z);
    t.ctrl(Key::Z);
    assert!(t.harness.query_by_label("400 × 300 px").is_none(), "the window is empty");
    t.ctrl(Key::Y);
    t.ctrl(Key::Y);
    assert_eq!(t.copied(), image);
}

#[test]
fn korean_typed_into_a_balloon_is_kept_even_when_closed_midway() {
    let mut t = Test::pasted("korean");
    t.key(Key::T);
    t.drag((-150.0, -100.0), (20.0, 40.0));
    t.compose(&["ㄱ", "그", "금", ""]);
    t.send(Event::Ime(ImeEvent::Commit("금".into())));
    assert!(t.harness.output().platform_output.ime.is_some(), "the input method is on");
    // These letters are text and not the keys of tools.
    for (key, text) in [(Key::B, "b"), (Key::C, "c")] {
        t.harness.key_down(key);
        t.harness.event(Event::Text(text.into()));
        t.harness.key_up(key);
    }
    t.compose(&["ㅇ", "이"]);
    // Shift, for the double consonant, is a key of its own and ends nothing.
    t.harness.key_press_modifiers(Modifiers::SHIFT, Key::ShiftLeft);
    t.compose(&["있"]);
    let saved = t.close();
    assert_eq!(texts(&saved[0]), ["금bc있"]);
    let Shape::Balloon { tip, area, .. } = &saved[0].doc.marks[0].shape else { panic!("a balloon") };
    assert!(tip.is_some_and(|p| (p.x, p.y) == (50, 50)), "{tip:?}");
    assert!(area.contains(capta_core::geom::Point::new(220, 190)), "{area:?}");
}

#[test]
fn a_click_elsewhere_keeps_the_syllable_and_a_double_click_types_again() {
    let mut t = Test::pasted("again");
    t.key(Key::T);
    t.click(-100.0, 0.0);
    t.compose(&["ㅎ", "하", "한"]);
    t.click(100.0, 100.0);
    assert!(t.harness.output().platform_output.ime.is_none(), "the input method is off");
    t.compose(&[""]);
    t.key(Key::V);
    t.click(-80.0, 18.0);
    t.click(-80.0, 18.0);
    t.key(Key::End);
    t.send(Event::Text("!".into()));
    t.key(Key::Escape);
    assert_eq!(texts(&t.close()[0]), ["한!"]);
}

#[test]
fn a_text_that_is_clicked_and_at_once_dragged_is_not_opened() {
    let mut t = Test::pasted("quick-drag");
    t.key(Key::T);
    t.click(-100.0, 0.0);
    t.send(Event::Text("a text".into()));
    t.key(Key::Escape);
    t.key(Key::V);
    t.click(-80.0, 18.0);
    t.drag((-80.0, 18.0), (20.0, 60.0));
    // It goes to the text box, and not to its text.
    t.key(Key::Delete);
    assert!(t.close()[0].doc.marks.is_empty());
}

#[test]
fn copy_while_typing_takes_the_text_and_not_the_image() {
    let mut t = Test::pasted("text");
    t.key(Key::T);
    t.click(0.0, 0.0);
    t.send(Event::Text("sum".into()));
    t.ctrl(Key::A);
    t.ctrl(Key::C);
    assert_eq!(t.desk.borrow().text.as_deref(), Some("sum"));
    assert!(t.desk.borrow().copied.is_none());
    t.key(Key::End);
    t.ctrl(Key::V);
    assert_eq!(texts(&t.close()[0]), ["sumsum"]);
}

#[test]
fn blacked_out_pixels_are_not_in_the_copy_but_the_library_keeps_them() {
    let mut t = Test::start("black", Open::Nothing);
    let mut secret = plain(400, 300, PAPER);
    let middle = 150 * 400 + 200;
    secret.pixels_mut()[middle] = 0xFF12_3456;
    t.desk.borrow_mut().clipboard = Some(Pasted::Image(secret.clone()));
    t.ctrl(Key::V);
    assert_eq!(count(&t.copied(), 0xFF12_3456), 1);
    t.button("Black out");
    t.drag((-30.0, -30.0), (30.0, 30.0));
    let image = t.copied();
    assert_eq!((count(&image, 0xFF12_3456), at(&image, 0, 0)), (0, 0xFF00_0000));
    assert_eq!(t.close()[0].images[0].1, secret);
}

#[test]
fn the_background_changes_only_empty_space_and_survives_reopening() {
    let mut t = Test::pasted("background");
    t.paste(200, 100, 0xFF00_80FF);
    let gap = 305 * 400;
    assert_eq!(t.copied().pixels()[gap], 0);
    t.button("Background");
    let anchor = t.place("Background");
    assert!(t.place("White").center().x > anchor.left() - 100.0);
    assert!(t.place("Black").bottom() < anchor.top());
    t.button("White");
    assert_eq!(t.copied().pixels()[gap], 0xFFFF_FFFF);
    t.display("Floating tools");
    t.button("한국어");
    t.button("배경");
    t.button("검은색");
    let library = t.library.clone();
    t.close();
    let id = Library::open(&library).expect("open").recent(1).expect("a list")[0];
    let mut t = Test::again(library, Open::Capture(id));
    t.until("loaded", |t| t.harness.query_by_label("확대 (Ctrl+Plus)").is_some());
    t.button("English");
    let out = t.copied();
    assert_eq!(out.pixels()[gap], 0xFF00_0000);
    assert_eq!(out.pixels()[0], PAPER);
    t.button("Background");
    t.button("Transparent");
    assert_eq!(t.copied().pixels()[gap], 0);
}

#[test]
fn pasted_pictures_are_arranged_and_come_back_with_everything_editable() {
    let mut t = Test::pasted("merge");
    t.button("Sticker");
    t.click(-100.0, 0.0);
    t.click(100.0, 0.0);
    t.paste(200, 100, 0xFF00_80FF);
    let image = t.copied();
    assert_eq!((image.width(), image.height()), (400, 300 + 16 + 100));
    let library = t.library.clone();
    let saved = t.close();
    assert_eq!((saved.len(), saved[0].doc.pictures.len(), saved[0].images.len()), (1, 2, 2));
    // Opened again, the stickers still move and count.
    let id = Library::open(&library).expect("open").recent(1).expect("a list")[0];
    let mut t = Test::again(library, Open::Capture(id));
    t.until("the capture", |t| t.harness.query_by_label("400 × 416 px").is_some());
    assert_eq!(t.copied(), image);
    t.key(Key::N);
    t.click(0.0, 0.0);
    let saved = t.close();
    let labels = saved[0].doc.labels();
    assert_eq!(labels.iter().flatten().collect::<Vec<_>>(), ["1", "2", "3"]);
    assert!(matches!(saved[0].doc.marks[2].shape, Shape::Sticker { label: Label::Number, .. }));
}

#[test]
fn another_capture_takes_over_and_the_first_is_saved() {
    let mut t = Test::pasted("switch");
    t.key(Key::B);
    t.drag((-50.0, -50.0), (50.0, 50.0));
    let library = Library::open(&t.library).expect("open");
    let id = Library::reserve(&t.library).expect("a place");
    library.add(id, &plain(320, 200, PAPER), &Source::default()).expect("add");
    t.desk.borrow_mut().asked.push(Ask::Open(Open::Capture(id)));
    t.until("the other capture", |t| t.harness.query_by_label("320 × 200 px").is_some());
    let saved = t.close();
    assert_eq!(saved.iter().map(|s| s.doc.marks.len()).collect::<Vec<_>>(), [0, 1]);
}

#[test]
fn an_earlier_capture_can_be_added_from_the_strip() {
    let mut t = Test::pasted("strip");
    t.point_at_another();
    t.button("Add to this image");
    t.until("the picture", |t| t.harness.query_by_label("400 × 376 px").is_some());
    let saved = t.close();
    assert_eq!(saved.iter().map(|s| s.doc.pictures.len()).collect::<Vec<_>>(), [1, 2]);
}

#[test]
fn the_mouse_wheel_moves_the_strip() {
    let mut t = Test::pasted("wheel");
    let library = Library::open(&t.library).expect("open");
    for _ in 0..12 {
        let id = Library::reserve(&t.library).expect("a place");
        library.add(id, &plain(100, 60, PAPER), &Source::default()).expect("add");
    }
    t.key(Key::R);
    t.until("the strip", |t| t.harness.query_all_by_label("Capture, Just now").count() > 8);
    let first = t.place("New image");
    t.harness.hover_at(first.center());
    let (unit, source, delta) = (MouseWheelUnit::Line, MouseWheelSource::Wheel, vec2(0.0, -3.0));
    let (phase, modifiers) = (TouchPhase::Move, Modifiers::NONE);
    t.harness.event(Event::MouseWheel { unit, source, delta, phase, modifiers });
    t.harness.run_steps(30);
    assert!(t.place("New image").left() < first.left() - 50.0);
}

#[test]
fn the_wheel_zooms_by_whole_lines_however_they_arrive() {
    let mut t = Test::pasted("zoom");
    t.harness.hover_at(t.middle);
    let turn = |t: &mut Test, lines: &[f32]| {
        for line in lines {
            let (unit, source, delta) = (MouseWheelUnit::Line, MouseWheelSource::Wheel, vec2(0.0, *line));
            let (phase, modifiers) = (TouchPhase::Move, Modifiers::COMMAND);
            t.harness.event(Event::MouseWheel { unit, source, delta, phase, modifiers });
        }
        t.steps();
    };
    // A touchpad sends parts of a line.
    for _ in 0..3 {
        turn(&mut t, &[0.25]);
        assert_eq!(t.zoom(), "100 %");
    }
    turn(&mut t, &[0.25]);
    assert_eq!(t.zoom(), "150 %");
    // A fast wheel sends several at once.
    turn(&mut t, &[1.0, 1.0]);
    assert_eq!(t.zoom(), "300 %");
    turn(&mut t, &[-2.0]);
    assert_eq!(t.zoom(), "150 %");
}

#[test]
fn part_of_the_image_is_copied_and_pasted_back() {
    let mut t = Test::pasted("part-paste-back");
    t.button("Copy part");
    t.drag((-60.0, -40.0), (20.0, 10.0));
    t.ctrl(Key::C);
    let part = t.desk.borrow_mut().copied.take().expect("a part");
    assert_eq!((part.width(), part.height()), (80, 50));
    t.ctrl(Key::V);
    assert_eq!(t.copied().height(), 300 + 16 + 50);
}

#[test]
fn crop_and_cut_out_finish_with_enter() {
    let mut t = Test::pasted("crop");
    t.button("Crop");
    t.drag((-100.0, -100.0), (100.0, 100.0));
    t.key(Key::Enter);
    assert_eq!(t.copied().width(), 200);
    t.button("Cut out");
    t.drag((0.0, -50.0), (0.0, 50.0));
    t.key(Key::Enter);
    let image = t.copied();
    // A hundred rows are gone, and the seam takes a few.
    assert_eq!((image.width(), image.height()), (200, 100 + capta_core::edit::TEAR));
}

#[test]
fn enter_copies_the_chosen_part_and_leaves_the_view() {
    let mut t = Test::pasted("enter");
    t.ctrl(Key::Plus);
    for tool in ["Cut out", "Copy part"] {
        t.button(tool);
        t.key(Key::Enter);
        assert_eq!(t.zoom(), "150 %");
        assert!(t.desk.borrow().copied.is_none(), "nothing is chosen");
    }
    t.drag((-60.0, -45.0), (30.0, 15.0));
    t.key(Key::Enter);
    let part = t.desk.borrow_mut().copied.take().expect("a part");
    assert_eq!((part.width(), part.height()), (60, 40));
    assert_eq!(t.zoom(), "150 %");
}

#[test]
fn what_a_tool_was_set_to_is_remembered_the_next_time() {
    let mut t = Test::pasted("looks");
    t.key(Key::B);
    t.button("Blue");
    t.button("Line width 6");
    let library = t.library.clone();
    t.close();
    let mut t = Test::again(library, Open::Nothing);
    t.paste(400, 300, PAPER);
    t.key(Key::B);
    t.drag((-50.0, -50.0), (50.0, 50.0));
    let saved = t.close();
    let mark = &saved[0].doc.marks[0];
    assert_eq!((mark.color.0, mark.size), (0x1E_88E5, 6));
}

#[test]
fn every_control_can_be_reached_in_small_windows_too() {
    for mut t in [Test::pasted("fits"), Test::floating("fits-floating")] {
        for tool in ["Box", "Arrow", "Text", "Sticker", "Highlight", "Black out", "Crop", "Cut out", "Copy part"] {
            t.button(tool);
            // The large size comes last, because the next step needs it.
            for size in [(820.0, 420.0), SIZE] {
                t.fits(tool, size);
            }
            // What was drawn stays selected, which adds more settings.
            t.drag((-100.0, -50.0), (100.0, 50.0));
            for size in [(820.0, 420.0), SIZE] {
                t.fits(tool, size);
            }
            t.key(Key::Escape);
        }
    }
}

#[test]
fn switching_the_style_changes_the_open_image_and_is_remembered() {
    let mut t = Test::pasted("style");
    t.key(Key::B);
    t.drag((-100.0, -50.0), (100.0, 50.0));
    let pen = t.copied();
    t.display("Solid");
    let solid = t.copied();
    assert_ne!(pen, solid);
    // Exact, unlike the pen.
    assert_eq!([at(&solid, -100, 0), at(&solid, 0, 50)], [RED, RED]);
    // Back to where it was, and not with undo, which takes away the box.
    t.display("Red pen");
    assert_eq!(t.copied(), pen);
    t.display("Solid");
    t.ctrl(Key::Z);
    assert_eq!(count(&t.copied(), RED), 0);
    let library = t.library.clone();
    t.close();
    let mut t = Test::again(library, Open::Nothing);
    t.paste(400, 300, PAPER);
    t.key(Key::B);
    t.drag((-100.0, -50.0), (100.0, 50.0));
    assert_eq!(t.copied(), solid);
}

#[test]
fn an_earlier_capture_keeps_the_style_it_was_made_with() {
    let mut t = Test::pasted("kept-style");
    t.key(Key::B);
    t.drag((-100.0, -50.0), (100.0, 50.0));
    let pen = t.copied();
    t.ctrl(Key::N);
    let library = Library::open(&t.library).expect("open");
    t.until("the box in the library", |t| read(&t.library).first().is_some_and(|s| !s.doc.marks.is_empty()));
    let id = library.recent(1).expect("a list")[0];
    t.display("Solid");
    t.paste(400, 300, PAPER);
    t.key(Key::B);
    t.drag((-100.0, -50.0), (100.0, 50.0));
    t.desk.borrow_mut().asked.push(Ask::Open(Open::Capture(id)));
    // It opens with nothing selected, and so with nothing to delete.
    t.until("the first one", |t| t.harness.query_by_label("Delete (Del)").is_none());
    assert_eq!(t.copied(), pen);
    let styles: Vec<Style> = t.close().iter().map(|s| s.doc.style).collect();
    assert_eq!(styles, [Style::Solid, Style::Pen]);
}

#[test]
fn looking_at_a_capture_is_no_edit() {
    let mut t = Test::start("looking", Open::Nothing);
    t.display("Solid");
    let library = Library::open(&t.library).expect("open");
    let id = Library::reserve(&t.library).expect("a place");
    library.add(id, &plain(320, 200, PAPER), &Source::default()).expect("add");
    t.desk.borrow_mut().asked.push(Ask::Open(Open::Capture(id)));
    t.until("the capture", |t| t.harness.query_by_label("320 × 200 px").is_some());
    // Longer than it takes to save by itself.
    t.harness.run_steps(120);
    // Nor is choosing how marks will look, while there are none.
    t.display("Red pen");
    t.harness.run_steps(120);
    let folder = t.library.clone();
    t.close();
    let db = rusqlite::Connection::open(folder.join("library.db")).expect("the database");
    let edits: Option<String> = db.query_row("SELECT edits FROM capture", [], |r| r.get(0)).expect("a capture");
    assert_eq!(edits, None);
}

#[test]
fn a_menu_closes_without_doing_anything_to_the_image() {
    for mut t in [Test::pasted("menu"), Test::floating("menu-floating")] {
        t.key(Key::B);
        t.drag((-100.0, -50.0), (100.0, 50.0));
        t.button("Display");
        t.key(Key::Escape);
        assert!(t.harness.query_by_label("Solid").is_none());
        assert!(t.harness.query_by_label("Delete (Del)").is_some(), "the box is still selected");
        t.button("Display");
        // The box tool would draw another one here.
        t.drag((-150.0, -100.0), (-120.0, -80.0));
        assert!(t.harness.query_by_label("Solid").is_none());
        t.key(Key::T);
        t.click(0.0, 100.0);
        t.button("Display");
        t.key(Key::Escape);
        assert!(t.harness.query_by_label("Solid").is_none());
        t.send(Event::Text("still typing".into()));
        let saved = t.close();
        assert_eq!((saved[0].doc.marks.len(), texts(&saved[0])), (2, vec!["still typing"]));
    }
}

#[test]
fn floating_bars_are_remembered_and_take_no_part_in_drawing() {
    let mut t = Test::pasted("floating");
    t.display("Floating tools");
    let library = t.library.clone();
    t.close();
    assert_eq!(Library::open(&library).expect("open").memory().layout, Layout::Floating);
    let mut t = Test::again(library, Open::Nothing);
    t.middle = FLOATING_MIDDLE;
    // Large enough to lie under every bar.
    t.paste(2400, 1600, PAPER);
    t.ctrl(Key::Num1);
    t.key(Key::B);
    let (undo, line) = (t.place("Undo"), t.place("Line width 6"));
    for bar in [undo, line, t.place("Display"), t.place("Crop").translate(vec2(-24.0, 0.0))] {
        t.drag_on_screen(bar.center(), t.middle);
    }
    // From the image on it goes on under them.
    t.drag_on_screen(t.middle, undo.center());
    let saved = t.close();
    let [mark] = saved[0].doc.marks.as_slice() else { panic!("one box: {:?}", saved[0].doc.marks) };
    let area = mark.area().expect("a box");
    assert!(area.width() > 300 && area.height() > 300, "{area:?}");
}

#[test]
fn floating_buttons_stay_where_they_are_when_one_is_pressed() {
    let mut t = Test::floating("steady");
    for (tool, choices) in [
        ("Sticker", ["1 2 3", "A B C", "Check"].as_slice()),
        ("Black out", &["Black", "Pixelate", "Blur"]),
        ("Cut out", &["Rows", "Columns"]),
    ] {
        t.button(tool);
        // Before anything is drawn, and then with it selected.
        for _ in 0..2 {
            let before: Vec<Rect> = choices.iter().map(|name| t.place(name)).collect();
            for choice in choices {
                t.button(choice);
                let after: Vec<Rect> = choices.iter().map(|name| t.place(name)).collect();
                assert_eq!(before, after, "{tool}: {choice}");
            }
            t.drag((-60.0, -30.0), (60.0, 30.0));
        }
    }
}

#[test]
fn choosing_a_part_to_copy_moves_no_button() {
    for mut t in [Test::pasted("part"), Test::floating("part-floating")] {
        t.button("Copy part");
        let before = ["Undo", "Redo", "Save"].map(|name| t.place(name));
        t.drag((-60.0, -40.0), (20.0, 10.0));
        assert_eq!(t.harness.query_all_by_label("Copy part").count(), 2, "the tool and the button");
        assert_eq!(before, ["Undo", "Redo", "Save"].map(|name| t.place(name)));
    }
}

#[test]
fn the_colour_in_use_shows_that_it_has_the_focus() {
    let mut t = Test::pasted("focus");
    t.key(Key::B);
    // White frames, as round everything else that has the focus.
    let frames = |t: &Test| {
        let shapes = &t.harness.output().shapes;
        let white = |s: &egui::Shape| matches!(s, egui::Shape::Rect(r) if r.stroke.color == Color32::from_rgb(0xF2, 0xF2, 0xF2));
        shapes.iter().filter(|s| white(&s.shape)).count()
    };
    let before = frames(&t);
    t.harness.get_by_label("Red").focus();
    t.steps();
    assert_eq!(frames(&t), before + 1);
}

#[test]
fn a_tall_image_makes_way_for_the_settings_of_a_tool() {
    let mut t = Test::floating("tall");
    t.ctrl(Key::N);
    t.paste(400, 2000, PAPER);
    t.key(Key::B);
    let settings = t.place("Colour").union(t.place("Line width 10"));
    // The image ends just above them, so its last rows can be marked.
    t.drag_on_screen(t.middle, pos2(t.middle.x + 40.0, settings.top() - 16.0));
    let saved = t.close();
    let bottom = saved[0].doc.marks[0].area().expect("a box").bottom;
    assert!((1960..=2000).contains(&bottom), "{bottom}");
}

#[test]
fn floating_settings_are_by_the_selected_mark_and_the_news_on_top() {
    let mut t = Test::floating("beside");
    t.key(Key::B);
    let waiting = t.place("Line width 3").center().y;
    t.drag((-100.0, -100.0), (100.0, -50.0));
    let settings = |t: &Test| t.place("Line width 3").union(t.place("Delete (Del)"));
    assert!(settings(&t).y_range().contains(waiting), "the next box may go under this one");
    t.key(Key::V);
    let by = settings(&t);
    assert!(by.top() > t.middle.y - 50.0 && by.bottom() < waiting - 100.0, "{by:?}");
    // One swatch opens the others, and the menu closes with the choice.
    assert!(t.harness.query_by_label("Blue").is_none());
    t.button("Colour");
    t.button("Blue");
    assert!(t.harness.query_by_label("Blue").is_none());
    let image = t.copied();
    assert!(t.harness.query_by_label("Copied, 400 × 300 px.").is_some());
    assert!(count(&image, 0xFF1E_88E5) > 0 && count(&image, RED) == 0);
}

#[test]
fn numbers_go_down_a_list_whatever_floats_there() {
    for step in [24.0, 44.0, 80.0] {
        let mut t = Test::floating("list");
        t.ctrl(Key::N);
        t.paste(900, 600, PAPER);
        t.key(Key::N);
        for i in [0.0, 1.0, 2.0, 3.0] {
            t.click(-50.0, -200.0 + step * i);
        }
        assert_eq!(t.close()[0].doc.marks.len(), 4, "{step} apart");
    }
}

#[test]
fn a_press_on_the_rim_of_a_bar_is_not_for_the_image() {
    let above = |t: &Test, name: &str| t.place(name).center_top() - vec2(0.0, 3.0);
    let mut t = Test::floating("rim");
    t.key(Key::B);
    t.drag((-100.0, -50.0), (100.0, 50.0));
    t.key(Key::V);
    let rim = above(&t, "Line width 3");
    t.drag_on_screen(rim, rim);
    assert!(t.harness.query_by_label("Delete (Del)").is_some(), "the box is still selected");
    t.key(Key::T);
    t.click(-60.0, -60.0);
    t.send(Event::Text("ab".into()));
    let rim = above(&t, "Text size 26");
    t.drag_on_screen(rim, rim);
    t.send(Event::Text("c".into()));
    t.key(Key::Escape);
    // Larger than the window, so that it lies under all of them.
    t.paste(2400, 1600, PAPER);
    t.ctrl(Key::Num1);
    t.key(Key::N);
    let rim = above(&t, "Undo");
    t.drag_on_screen(rim, rim);
    let saved = t.close();
    assert_eq!((saved[0].doc.marks.len(), texts(&saved[0])), (2, vec!["abc"]));
}

#[test]
fn floating_settings_stay_under_the_pointer_that_uses_them() {
    let mut t = Test::floating("held");
    t.key(Key::T);
    t.drag((-100.0, 100.0), (0.0, -50.0));
    t.send(Event::Text("a note of some length".into()));
    t.key(Key::Escape);
    t.key(Key::V);
    let place = |t: &Test| t.place("Pointer");
    // It points down, so they are over it. Without that they go under it, but
    // only once the pointer has left them.
    let over = place(&t);
    for _ in 0..3 {
        t.press(over.center());
        assert_eq!(place(&t), over);
    }
    // Nor do the colours run away, on the way to them.
    t.button("Colour");
    t.harness.hover_at(t.place("Blue").center());
    t.steps();
    assert_eq!(place(&t), over);
    t.button("Blue");
    t.harness.hover_at(t.middle + vec2(300.0, 200.0));
    t.steps();
    assert!(place(&t).top() > over.bottom(), "{:?}", place(&t));
}

#[test]
fn floating_settings_stay_at_the_right_edge_too() {
    // They are put on whole pixels, and where those are depends on the scale.
    for scale in [1.0, 1.25, 1.5, 1.75] {
        let mut t = Test::floating("edge");
        t.harness.set_pixels_per_point(scale);
        t.steps();
        t.harness.set_size(vec2(SIZE.0, SIZE.1));
        t.ctrl(Key::N);
        t.paste(2200, 100, PAPER);
        t.ctrl(Key::Num1);
        for (tool, name) in [(Key::T, "Text size 36"), (Key::N, "Size 60"), (Key::B, "Line width 10")] {
            t.key(tool);
            let to = if tool == Key::B { vec2(60.0, 20.0) } else { vec2(0.0, 0.0) };
            let from = pos2(1120.0, FLOATING_MIDDLE.y - 10.0);
            t.drag_on_screen(from, from + to);
            t.harness.event(Event::Text("ok".into()));
            t.key(Key::Escape);
            t.key(Key::V);
            let at = t.place(name);
            for _ in 0..2 {
                t.press(at.center());
                assert_eq!(t.place(name), at, "at {scale}");
            }
            t.key(Key::Delete);
        }
    }
}

#[test]
fn a_second_click_on_delete_does_not_go_to_the_image() {
    let mut t = Test::floating("twice");
    t.key(Key::N);
    t.click(0.0, 0.0);
    let (delete, sizes) = (t.place("Delete (Del)").center(), t.place("Size 28"));
    for _ in 0..2 {
        t.press(delete);
        assert!(t.harness.query_by_label("Delete (Del)").is_none());
        assert_eq!(t.place("Size 28"), sizes);
    }
    // Without the pointer on it the bar is as wide as it needs to be again.
    t.harness.hover_at(t.middle);
    t.steps();
    assert!(t.place("Size 28").left() > sizes.left());
    assert_eq!(t.close()[0].doc.marks, []);
}

#[test]
fn floating_settings_leave_the_lower_grips_of_a_tall_box_free() {
    let mut t = Test::floating("grips");
    t.ctrl(Key::N);
    t.paste(1600, 1200, PAPER);
    // Shown at half its size, it leaves no room over or under this box.
    t.ctrl(Key::Minus);
    t.key(Key::B);
    // It is a little higher while the settings of the tool are below it.
    let middle = t.middle - vec2(0.0, 25.0);
    t.drag_on_screen(middle - vec2(200.0, 290.0), middle + vec2(200.0, 290.0));
    t.key(Key::V);
    let settings = t.place("Line width 3").union(t.place("Delete (Del)"));
    let grip = t.middle + vec2(0.0, 290.0);
    assert!(settings.x_range().contains(grip.x) && settings.bottom() < grip.y - 10.0, "{settings:?}");
    t.drag_on_screen(grip, grip - vec2(0.0, 100.0));
    let area = t.close()[0].doc.marks[0].area().expect("a box");
    assert_eq!((area.top, area.bottom), (20, 980));
}

#[test]
fn deleting_what_is_not_finished_leaves_nothing_behind() {
    for mut t in [Test::pasted("unfinished"), Test::floating("unfinished-floating")] {
        // A text box without text yet.
        t.key(Key::T);
        t.click(0.0, 0.0);
        t.button("Delete (Del)");
        // A box, with the button still held.
        t.key(Key::B);
        for key in [Key::Delete, Key::ArrowLeft] {
            t.harness.hover_at(t.middle);
            t.harness.run_steps(1);
            t.harness.drag_at(t.middle);
            t.harness.run_steps(1);
            t.harness.hover_at(t.middle + vec2(60.0, 40.0));
            t.harness.run_steps(1);
            t.key(key);
            t.harness.drop_at(t.middle + vec2(60.0, 40.0));
            t.steps();
        }
        assert_eq!(t.close()[0].doc.marks, []);
    }
}

#[test]
fn a_drag_that_is_not_finished_is_not_saved() {
    let mut t = Test::pasted("unfinished-drag");
    t.key(Key::B);
    t.harness.hover_at(t.middle);
    t.harness.run_steps(1);
    t.harness.drag_at(t.middle);
    t.harness.run_steps(1);
    t.harness.hover_at(t.middle + vec2(80.0, 50.0));
    t.steps();
    t.ctrl(Key::N);
    assert!(t.close()[0].doc.marks.is_empty());
}

#[test]
fn edits_that_cannot_be_saved_hold_the_window_open_once() {
    let mut t = Test::pasted("stuck");
    assert!(t.closes(), "everything is saved");
    let folder = t.library.read_dir().expect("a library").flatten().find(|e| e.path().is_dir()).expect("a capture");
    let blocked = folder.path().join("1.png");
    fs::create_dir_all(blocked.join("in the way")).expect("a folder");
    t.paste(100, 100, RED);
    assert!(!t.closes());
    assert!(!t.closes(), "a double click on the button is no answer to a warning it has not seen");
    t.harness.run_steps(60);
    assert!(t.harness.query_by_label_contains("Close again to leave without saving").is_some());
    assert!(t.closes(), "the user insists");
    // It is tried again by itself, and the warning goes away.
    fs::remove_dir_all(&blocked).expect("out of the way");
    t.until("the news", |t| t.harness.query_by_label_contains("Everything is saved again").is_some());
    let saved = read(&t.library);
    assert_eq!((saved[0].doc.pictures.len(), saved[0].images.len()), (2, 2));
}

#[test]
fn a_minimised_window_still_hears_and_saves() {
    let mut t = Test::pasted("minimised");
    t.key(Key::B);
    t.drag((-50.0, -50.0), (50.0, 50.0));
    let ctx = t.harness.ctx.clone();
    let mut input = eframe::egui::RawInput::default();
    input.viewports.entry(ViewportId::ROOT).or_default().minimized = Some(true);
    for _ in 0..2 {
        t.desk.borrow_mut().asked.push(Ask::Open(Open::Nothing));
        let window = t.harness.state_mut().as_mut().expect("a window");
        let told = ctx.run_logic(&input, |ctx| window.behind(ctx)).viewport_commands;
        assert!(told[&ViewportId::ROOT].contains(&ViewportCommand::Minimized(false)));
    }
    // The box is saved, although no time passes for the window.
    let saved = |_| {
        std::thread::sleep(Duration::from_millis(5));
        read(&t.library).first().is_some_and(|s| s.doc.marks.len() == 1)
    };
    assert!((0..400).any(saved));
}

#[test]
fn a_shutdown_closes_the_window_without_a_warning() {
    let mut t = Test::pasted("shutdown");
    t.desk.borrow_mut().asked.push(Ask::End);
    t.harness.step();
    assert!(t.closes(), "everything is saved already");
}

#[test]
fn a_library_that_works_again_gets_everything_from_before() {
    let file = Scratch::new("works-again");
    fs::write(&*file, "in the way").expect("write");
    let mut t = Test::again(Rc::new(file), Open::Nothing);
    assert!(t.closes(), "there is nothing to lose");
    t.paste(400, 300, PAPER);
    // Meanwhile the user is told, and can go on.
    assert!(t.harness.query_by_label_contains("capture library could not be").is_some());
    assert_eq!(t.copied().height(), 300);
    t.key(Key::B);
    t.drag((-50.0, -50.0), (50.0, 50.0));
    // Also what is no longer on screen.
    t.ctrl(Key::N);
    assert!(!t.closes());
    fs::remove_file(&**t.library).expect("out of the way");
    t.until("the news", |t| t.harness.query_by_label_contains("Everything is saved again").is_some());
    assert!(t.closes());
    assert_eq!(read(&t.library)[0].doc.marks.len(), 1);
}

#[test]
fn a_library_that_could_not_be_read_at_the_start_keeps_what_it_remembers() {
    let t = Test::floating("remembers");
    let library = t.library.clone();
    t.close();
    let aside = library.with_extension("aside");
    fs::rename(&**library, &aside).expect("move it away");
    fs::write(&**library, "in the way").expect("write");
    let mut t = Test::again(library.clone(), Open::Nothing);
    fs::remove_file(&**library).expect("out of the way");
    fs::rename(&aside, &**library).expect("move it back");
    t.steps();
    t.close();
    assert_eq!(Library::open(&library).expect("open").memory().layout, Layout::Floating);
}

#[test]
fn files_chosen_for_one_image_are_not_added_to_another() {
    let mut t = Test::pasted("chosen");
    let path = t.library.join("chosen.png");
    capta_editor::files::write(&path, &plain(120, 80, PAPER)).expect("write");
    let mut choose = |meanwhile: Option<Key>| {
        t.ctrl(Key::O);
        if let Some(key) = meanwhile {
            t.ctrl(key);
        }
        t.desk.borrow_mut().asked.push(Ask::Images(Ok(vec![path.clone()])));
        t.steps();
        t.harness.query_by_label_contains("Another image was opened meanwhile").is_some()
    };
    assert_eq!([choose(None), choose(Some(Key::N))], [false, true]);
    assert_eq!(t.close()[0].doc.pictures.len(), 2, "only the first time");
}

#[test]
fn what_is_typed_is_saved_while_typing() {
    let mut t = Test::pasted("typing");
    t.key(Key::T);
    t.click(0.0, 0.0);
    t.compose(&["ㄱ", "그", "금"]);
    let library = t.library.clone();
    t.until("the text", |_| read(&library).first().is_some_and(|saved| texts(saved) == ["금"]));
    // Which leaves the typing as it was.
    t.compose(&["그", ""]);
    t.send(Event::Ime(ImeEvent::Commit("그".into())));
    assert_eq!(texts(&t.close()[0]), ["그"]);
}

#[test]
fn only_one_image_file_is_taken_from_the_clipboard_unasked() {
    let mut t = Test::start("files", Open::Nothing);
    let (image, text) = (t.library.join("shown.png"), t.library.join("list.txt"));
    capta_editor::files::write(&image, &plain(120, 80, PAPER)).expect("write");
    fs::write(&text, "a").expect("write");
    let mut open = |paths: &[&PathBuf]| {
        t.desk.borrow_mut().clipboard = Some(Pasted::Files(paths.iter().map(|p| (*p).clone()).collect()));
        t.desk.borrow_mut().asked.push(Ask::Open(Open::Clipboard));
        t.steps();
        t.harness.query_by_label("120 × 80 px").is_some()
    };
    assert_eq!([open(&[&text]), open(&[&image, &image]), open(&[&image])], [false, false, true]);
}

#[test]
fn a_picture_that_loads_too_late_is_not_added_to_the_next_image() {
    let mut t = Test::pasted("late");
    t.point_at_another();
    t.harness.get_by_label("Add to this image").click();
    t.harness.key_press_modifiers(Modifiers::COMMAND, Key::N);
    t.steps();
    t.paste(90, 60, PAPER);
    assert!(t.closes(), "which waits for the library's answer");
    t.steps();
    assert!(t.harness.query_by_label("90 × 60 px").is_some());
    assert_eq!(t.close()[0].doc.pictures.len(), 1);
}

#[test]
fn a_copy_says_so_on_its_button_and_which_capture_it_is() {
    let mut t = Test::pasted("told");
    t.button("Copy");
    assert!(t.desk.borrow().whole.is_some(), "the editor can open it again with everything editable");
    assert!(t.harness.query_by_label("Copied").is_some());
    t.harness.run_steps(100);
    assert!(t.harness.query_by_label("Copied").is_none());
    t.button("Copy part");
    t.drag((-60.0, -40.0), (20.0, 10.0));
    t.ctrl(Key::C);
    assert!(t.desk.borrow().whole.is_none(), "a part is not the whole");
}

#[test]
fn a_capture_that_is_gone_says_so() {
    let mut t = Test::start("gone", Open::Capture(CaptureId(5)));
    t.until("the message", |t| t.harness.query_by_label_contains("no longer in the library").is_some());
}

#[test]
fn language_changes_in_place_in_both_layouts_and_survives_reopening() {
    for mut t in [Test::pasted("language"), Test::floating("language-floating")] {
        t.key(Key::B);
        t.drag((-70.0, -40.0), (70.0, 40.0));
        let english = t.copied();
        t.button("한국어");
        assert!(t.harness.query_by_label("English").is_some());
        assert!(t.harness.query_by_label("Select").is_none());
        t.ctrl(Key::C);
        assert_eq!(t.desk.borrow_mut().copied.take(), Some(english));
        for tool in
            ["선택", "사각형", "화살표", "텍스트", "스티커", "형광펜", "가리기", "자르기", "오려내기", "부분 복사"]
        {
            t.button(tool);
            for size in [(820.0, 420.0), (960.0, 600.0), SIZE] {
                t.fits(tool, size);
            }
        }
        t.button("보기");
        assert!(t.harness.query_by_label("빨간 펜").is_some());
        t.key(Key::Escape);
        let folder = t.library.clone();
        t.close();
        assert_eq!(Library::saved_language(&folder), capta_editor::language::Language::Korean);
        let mut t = Test::again(folder, Open::Nothing);
        assert!(t.harness.query_by_label("이미지로 시작하세요").is_some());
        t.button("English");
        assert!(t.harness.query_by_label("Start with an image").is_some());
    }
}

#[test]
fn moving_an_open_capture_to_trash_keeps_the_latest_edit_and_the_original() {
    let mut t = Test::pasted("trash-open");
    t.key(Key::R);
    t.until("the capture", |t| t.harness.query_by_label("Capture, Just now").is_some());
    t.key(Key::B);
    t.drag((-60.0, -40.0), (60.0, 40.0));
    t.harness.get_by_label("Capture, Just now").click_secondary();
    t.steps();
    t.button("Move to Trash");
    t.until("the empty editor", |t| t.harness.query_by_label("Start with an image").is_some());
    let folder = t.library.clone();
    assert!(t.close().is_empty());
    // Losing the thumbnail must not strand the original or its edits in Trash.
    let capture = fs::read_dir(&**folder)
        .expect("library")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.is_dir())
        .expect("capture folder");
    fs::remove_file(capture.join("small.png")).expect("remove thumbnail");
    let mut t = Test::again(folder, Open::Nothing);
    t.button("Trash");
    t.until("a deleted capture", |t| t.harness.query_by_label("Restore, Just now").is_some());
    t.button("Restore, Just now");
    t.until("the empty trash", |t| t.harness.query_by_label("Trash is empty").is_some());
    t.button("Back to Recent");
    t.until("restored", |t| t.harness.query_by_label("Capture, Just now").is_some());
    t.button("Capture, Just now");
    t.until("open again", |t| t.harness.query_by_label("400 × 300 px").is_some());
    assert!(count(&t.copied(), RED) > 0);
    let restored = t.close();
    assert_eq!(restored[0].doc.marks.len(), 1);
    assert_eq!(restored[0].images[0].1, plain(400, 300, PAPER));
}

#[test]
fn right_click_targets_the_thumbnail_and_never_replaces_the_current_image() {
    let mut t = Test::floating("trash-other");
    t.point_at_another();
    t.button("한국어");
    let menu = |t: &mut Test| {
        t.harness.get_all_by_label("캡처, 방금").next().expect("another capture").click_secondary();
        t.steps();
    };
    menu(&mut t);
    assert!(t.harness.query_by_label("현재 이미지에 추가").is_some());
    t.key(Key::Escape);
    assert!(t.harness.query_by_label("휴지통으로 이동").is_none());
    menu(&mut t);
    t.button("휴지통으로 이동");
    t.until("one left", |t| t.harness.query_all_by_label("캡처, 방금").count() == 1);
    t.ctrl(Key::C);
    assert_eq!(t.desk.borrow_mut().copied.take(), Some(plain(400, 300, PAPER)));
    t.button("휴지통");
    t.until("trash", |t| t.harness.query_by_label("복원, 방금").is_some());
    t.harness.get_by_label("복원, 방금").click_secondary();
    t.steps();
    t.button("복원");
    t.until("restored", |t| t.harness.query_by_label("휴지통이 비어 있습니다").is_some());
    assert_eq!(t.close().len(), 2);
}

#[test]
fn settings_change_only_on_apply_and_keep_editing_keys_out() {
    let mut t = Test::pasted("preferences");
    t.button("Settings");
    t.key(Key::Delete);
    t.button("Open Windows keyboard settings");
    assert!(t.desk.borrow().keyboard_opened);
    t.button("Capture");
    t.button("Include mouse pointer");
    t.button("Cancel");
    assert!(!t.desk.borrow().preferences.include_cursor);
    t.button("Settings");
    t.button("Capture");
    t.button("Include mouse pointer");
    t.button("Keep live");
    t.button("Apply");
    assert!(t.desk.borrow().preferences.include_cursor);
    assert_eq!(t.desk.borrow().preferences.capture, capta_core::settings::CaptureMode::Live);
    assert_eq!(t.copied().pixels()[0], PAPER);
}

#[test]
fn automatic_update_checks_follow_the_capture_draft() {
    let mut t = Test::start("update-settings", Open::Settings);
    t.button("Capture");
    t.button("Automatically check for updates");
    t.button("Cancel");
    assert!(t.desk.borrow().preferences.automatic_updates);

    for (button, enabled) in [("Automatically check for updates", false), ("Restore defaults", true)] {
        t.desk.borrow_mut().asked.push(Ask::Open(Open::Settings));
        t.steps();
        t.button("Capture");
        t.button(button);
        t.button("Apply");
        assert_eq!(t.desk.borrow().preferences.automatic_updates, enabled);
    }
}

#[test]
fn tray_settings_can_disable_a_shortcut_without_an_open_image() {
    let mut t = Test::start("preferences-from-tray", Open::Settings);
    t.harness.query_all_by(|n| n.role() == Role::ComboBox).nth(1).unwrap().click();
    t.steps();
    t.button("Off");
    t.button("Apply");
    assert_eq!(t.desk.borrow().preferences.shortcuts[0], None);
    t.desk.borrow_mut().asked.push(Ask::Open(Open::Settings));
    t.steps();
    t.button("Restore defaults");
    t.button("Apply");
    assert_eq!(t.desk.borrow().preferences, capta_core::settings::Settings::default());
}

#[test]
fn modified_clicks_select_without_opening_and_restore_as_a_group() {
    let mut t = Test::pasted("multi-trash");
    t.point_at_another();
    let select = |t: &mut Test, label: &str, index: usize, modifiers: Modifiers| {
        let pos = t.harness.get_all_by_label(label).nth(index).expect("thumbnail").rect().center();
        t.harness.hover_at(pos);
        t.steps();
        t.send(Event::ModifiersChanged(modifiers));
        for pressed in [true, false] {
            t.send(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
        }
        t.send(Event::ModifiersChanged(Modifiers::NONE));
        t.steps();
    };
    let recent = "Capture, Just now";
    select(&mut t, recent, 0, Modifiers::CTRL);
    assert!(t.harness.query_by_label("400 × 300 px").is_some());
    t.harness.get_all_by_label(recent).next().unwrap().click_secondary();
    t.steps();
    t.button("Move 2 captures to Trash");
    t.until("both moved", |t| t.harness.query_all_by_label(recent).count() == 0);
    t.button("Trash");
    let trash = "Restore, Just now";
    t.until("both in trash", |t| t.harness.query_all_by_label(trash).count() == 2);
    select(&mut t, trash, 1, Modifiers::CTRL);
    select(&mut t, trash, 0, Modifiers::SHIFT);
    t.harness.get_all_by_label(trash).next().unwrap().click_secondary();
    t.steps();
    t.button("Restore 2 captures");
    t.until("restored together", |t| t.harness.query_by_label("Trash is empty").is_some());
    assert_eq!(t.close().len(), 2);
}
