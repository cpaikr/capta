//! The editor's window: input goes to the rules in `capta_core::edit`, and what
//! they make of it is drawn.

use std::path::PathBuf;
use std::sync::Arc;

use capta_core::edit::{Document, Editor, ImageId, Item, MAX_LINE, PADDING, Pointer, Shape, Tool};
use capta_core::geom::{Point, Rect};
use capta_core::image::Image;
use eframe::egui::{
    self, Context, Event, EventFilter, Frame, Id, Key, Margin, Modifiers, MouseWheelUnit, Panel, PointerButton, Popup,
    Pos2, Sense, Ui, Vec2, ViewportCommand, pos2, vec2,
};

use crate::bars::{self, Act, Bars, Samples};
use crate::draw::Painter;
use crate::files;
use crate::host::{Ask, Host, Open, Pasted};
use crate::icons::Icons;
use crate::library::{CaptureId, Layout, Library, Memory, THUMBNAIL, shrink};
use crate::overlay;
use crate::storage::{Done, Job, Storage, Write};
use crate::strip::{self, Strip};
use crate::text::to_f32;
use crate::theme;
use crate::view::{MARGIN, Placed, Tiles, View};
use crate::writing::{Reply, Writing};

/// How near to a line or grip a press counts, in points.
pub const REACH: f32 = 7.0;
/// Seconds without a change before the edits are saved.
const SETTLE: f64 = 0.8;
/// Seconds news stays in the status line.
const NEWS: f64 = 4.0;
/// Seconds the Copy button says that it did.
const COPIED: f64 = 1.5;
/// How long it takes at least to read a warning, in seconds.
const READ: f64 = 0.7;
/// Clicks closer together than this belong together, in seconds and points.
const DOUBLE: (f64, f32) = (0.5, 5.0);

pub struct Start {
    /// The folder of the capture library.
    pub library: PathBuf,
    pub open: Open,
    pub host: Box<dyn Host>,
}

/// Open the window, and return when it is closed.
pub fn run(start: Start) -> Result<(), String> {
    let library = Library::open(&start.library);
    let memory = library.as_ref().map(Library::memory).unwrap_or_default();
    let size = memory.window.unwrap_or((1240.0, 820.0)).into();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("capta")
        .with_inner_size(size)
        .with_min_inner_size([820.0, 420.0])
        .with_maximized(memory.maximized)
        .with_icon(window_icon());
    if let Some((screen, scale)) = start.host.screen() {
        let (at, size) = fit(size, screen, scale);
        viewport = viewport.with_position(at).with_inner_size(size);
    }
    let options = eframe::NativeOptions {
        viewport,
        persist_window: false,
        // The window does copy, cut and paste itself: see `Host`.
        clipboard_shortcuts: false,
        ..Default::default()
    };
    let make = |cc: &eframe::CreationContext<'_>| {
        Ok(Box::new(Window::new(&cc.egui_ctx, start, library, memory)) as Box<dyn eframe::App>)
    };
    eframe::run_native("capta", options, Box::new(make)).map_err(|e| format!("The editor could not be opened: {e}"))
}

/// Where to open a window so that all of it is on `screen`: in the middle, and
/// no larger than there is room for. The answer is in points.
fn fit(size: Vec2, screen: Rect, scale: f32) -> (Pos2, Vec2) {
    // Windows' title bar and borders. Most of a border cannot be seen.
    const FRAME: Vec2 = vec2(16.0, 39.0);
    let corner = pos2(to_f32(screen.left), to_f32(screen.top)) / scale;
    let room = vec2(to_f32(screen.width()), to_f32(screen.height())) / scale;
    let size = size.min(room - FRAME);
    (corner + (room - size - FRAME) / 2.0, size)
}

fn window_icon() -> egui::IconData {
    let icon = capta_core::marks::icon(64);
    let rgba = icon.pixels().iter().flat_map(|p| {
        let [b, g, r, a] = p.to_le_bytes();
        [r, g, b, a]
    });
    egui::IconData { rgba: rgba.collect(), width: 64, height: 64 }
}

/// Where the image on screen is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// Nowhere yet; its first picture makes a new capture.
    New,
    Library(CaptureId),
}

struct News {
    text: String,
    bad: bool,
    /// When it goes away, in the window's time.
    until: f64,
}

/// Presses in quick succession.
#[derive(Clone, Copy, Default)]
struct Clicks {
    count: u32,
    time: f64,
    at: Pos2,
}

pub struct Window {
    host: Box<dyn Host>,
    storage: Storage,
    painter: Painter,
    icons: Icons,
    samples: Samples,
    strip: Strip,
    editor: Editor,
    view: View,
    tiles: Tiles,
    placed: Placed,
    /// The text being typed. The editor knows which balloon it is in.
    writing: Option<Writing>,
    /// The pointer is selecting text.
    selecting: bool,
    panning: bool,
    clicks: Clicks,
    /// When the caret last moved, from which it blinks.
    typed: f64,
    place: Place,
    /// The number for the next picture.
    next: u32,
    /// The document as last seen, and since when it is that.
    seen: (Document, f64),
    /// The document as last given to the storage thread, which sees to it that
    /// it is written.
    kept: Document,
    /// Counts the documents shown, so that a late answer is not put on another
    /// one.
    session: u32,
    loading: Option<CaptureId>,
    /// What to write once the user has chosen a file.
    saving: Option<Image>,
    news: Option<News>,
    /// What the library could not write yet, as told to the user.
    unsaved: Option<String>,
    /// Until when the Copy button says that it did.
    copied: f64,
    /// When the warning about edits that could not be saved was on screen
    /// first, after which another try to close is taken as meant.
    warned: Option<f64>,
    /// The warning is on its way to the screen.
    warning: bool,
    /// The image that files are being chosen for, as a `session`.
    adding: u32,
    memory: Memory,
}

impl Window {
    pub fn new(ctx: &Context, start: Start, library: Result<Library, String>, memory: Memory) -> Window {
        let mut painter = Painter::default();
        theme::apply(ctx, &mut painter.fonts);
        let wake = {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        let broken = library.as_ref().err().cloned();
        let mut host = start.host;
        host.connect(Arc::new(wake.clone()));
        let view = View::default();
        let editor = Editor::new(Document::new(), memory.looks);
        let mut window = Window {
            host,
            storage: Storage::start(&start.library, library, wake),
            painter,
            icons: Icons::default(),
            samples: Samples::default(),
            strip: Strip::default(),
            seen: (editor.doc().clone(), 0.0),
            kept: editor.doc().clone(),
            editor,
            placed: view.placed(),
            view,
            tiles: Tiles::default(),
            writing: None,
            selecting: false,
            panning: false,
            clicks: Clicks::default(),
            typed: 0.0,
            place: Place::New,
            next: 0,
            session: 0,
            loading: None,
            saving: None,
            news: None,
            unsaved: None,
            copied: 0.0,
            warned: None,
            warning: false,
            adding: 0,
            memory,
        };
        if let Some(text) = broken {
            window.tell(ctx, text, true);
        }
        window.storage.send(Job::Recent);
        window.open(ctx, start.open);
        window
    }

    pub fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        match ctx.cumulative_frame_nr() {
            0 => ctx.request_repaint(),
            // The window appears after the first frame, sometimes behind the
            // one that was in front.
            1 => ctx.send_viewport_cmd(ViewportCommand::Focus),
            _ => {}
        }
        self.drops(&ctx);
        self.keys(&ctx);
        self.settle_sizes();
        self.tick(&ctx);
        let mut act = None;
        if self.memory.layout == Layout::Rows {
            self.rows(ui, &mut act);
        }
        self.recent(ui, &mut act);
        let stage = ui.available_rect_before_wrap();
        self.stage(ui, stage, &mut act);
        if self.memory.layout == Layout::Floating {
            self.bars(&ctx, &mut act).floating(&ctx, stage);
        }
        if let Some(act) = act {
            self.act(&ctx, act);
            // Everything was drawn before it.
            ctx.request_repaint();
        }
    }

    /// What goes on whether the window can be seen or not. Call it before
    /// [`Window::frame`].
    pub fn behind(&mut self, ctx: &Context) {
        // The warning is not on screen before the last pass of a frame, and a
        // second pass still has the time from before the wait for the library.
        if ctx.current_pass_index() > 0 {
            return;
        }
        if std::mem::take(&mut self.warning) {
            self.warned = Some(ctx.input(|i| i.time));
        }
        self.listen(ctx);
        self.catch_up(ctx);
        self.autosave(ctx);
        if ctx.input(|i| i.viewport().close_requested()) {
            self.may_close(ctx);
        }
    }

    // ---- Opening and saving --------------------------------------------

    fn tell(&mut self, ctx: &Context, text: impl Into<String>, bad: bool) {
        let time = if bad { 3.0 * NEWS } else { NEWS };
        self.news = Some(News { text: text.into(), bad, until: ctx.input(|i| i.time) + time });
        ctx.request_repaint();
    }

    fn told(&mut self, ctx: &Context, result: Result<(), String>) {
        if let Err(text) = result {
            self.tell(ctx, text, true);
        }
    }

    /// What came from outside.
    fn listen(&mut self, ctx: &Context) {
        while let Some(ask) = self.host.asked() {
            match ask {
                Ask::Open(open) => {
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                    self.open(ctx, open);
                    self.storage.send(Job::Recent);
                }
                Ask::Images(Ok(paths)) if paths.is_empty() || self.adding == self.session => {
                    self.add_files(ctx, &paths);
                }
                Ask::Images(Ok(_)) => {
                    let text = "Another image was opened meanwhile. Choose the file again to add it to this one.";
                    self.tell(ctx, text, true);
                }
                Ask::Images(Err(text)) => self.tell(ctx, text, true),
                Ask::Target(target) => self.save_to(ctx, target),
                Ask::End => {
                    self.close();
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
    }

    /// What the library has for the window.
    fn catch_up(&mut self, ctx: &Context) {
        while let Some(done) = self.storage.next() {
            match done {
                Done::Loaded(id, saved) if self.loading == Some(id) => {
                    self.loading = None;
                    match saved {
                        Ok(saved) => {
                            self.keep();
                            self.painter.clear();
                            let mut stored = saved.images.iter().map(|(i, image)| self.painter.store(*i, image));
                            if stored.any(|s| s.is_err()) {
                                self.show(Document::new(), Place::New, 0);
                                self.tell(ctx, "This capture is too large to show.", true);
                            } else {
                                self.show(saved.doc, Place::Library(id), saved.next.0);
                            }
                        }
                        Err(text) => self.tell(ctx, text, true),
                    }
                }
                Done::Flattened(session, image) if session == self.session => {
                    let added = image.and_then(|image| self.add(image));
                    self.told(ctx, added);
                }
                Done::Recent(Ok(captures)) => self.strip.fill(ctx, captures),
                Done::Recent(Err(text)) if self.unsaved.is_none() => self.tell(ctx, text, true),
                // The user went on to something else meanwhile, or knows.
                Done::Loaded(..) | Done::Flattened(..) | Done::Recent(Err(_)) => {}
                // Shown for as long as it lasts, after any other message.
                Done::Failed(text) => self.unsaved = Some(text),
                Done::Recovered => {
                    self.unsaved = None;
                    self.tell(ctx, "Everything is saved again.", false);
                }
            }
        }
    }

    fn open(&mut self, ctx: &Context, open: Open) {
        match open {
            Open::Nothing => {}
            Open::Capture(id) if self.place == Place::Library(id) => self.loading = None,
            Open::Capture(id) => {
                self.loading = Some(id);
                self.storage.send(Job::Load(id));
            }
            Open::Clipboard => match self.host.paste() {
                Ok(Pasted::Nothing) => {}
                // Files copied for something else are not what was asked for.
                Ok(Pasted::Files(paths)) if paths.len() != 1 || !files::is_image(&paths[0]) => {}
                Ok(pasted) => {
                    self.clear();
                    self.put(ctx, pasted);
                }
                Err(text) => self.tell(ctx, text, true),
            },
        }
    }

    /// Show another document. The one before must have been kept.
    fn show(&mut self, doc: Document, place: Place, next: u32) {
        self.writing = None;
        self.session += 1;
        self.editor = Editor::new(doc, *self.editor.looks());
        // As the editor has it: an image without marks takes on the style that
        // is set, which is no edit.
        self.kept.clone_from(self.editor.doc());
        self.seen.0.clone_from(self.editor.doc());
        self.tiles.clear();
        self.view.fit();
        (self.place, self.next) = (place, next);
    }

    /// Start over with an empty image.
    fn clear(&mut self) {
        self.keep();
        self.loading = None;
        self.painter.clear();
        self.show(Document::new(), Place::New, 0);
    }

    /// Put another picture on the image.
    fn add(&mut self, image: Image) -> Result<(), String> {
        self.end_writing();
        let number = ImageId(self.next);
        self.painter.store(number, &image).map_err(|_| "This image is too large to edit.")?;
        self.next += 1;
        self.editor.paste(number, image.width(), image.height());
        self.view.fit();
        match self.place {
            Place::New => self.place = Place::Library(self.storage.add(image)),
            Place::Library(id) => self.storage.send(Job::Write(id, Write::AddPicture(number, image))),
        }
        Ok(())
    }

    fn put(&mut self, ctx: &Context, pasted: Pasted) {
        match pasted {
            Pasted::Image(image) => {
                let added = self.add(image);
                self.told(ctx, added);
            }
            Pasted::Files(paths) => self.add_files(ctx, &paths),
            Pasted::Nothing => self.tell(ctx, "There is no image on the clipboard.", false),
        }
    }

    fn add_files(&mut self, ctx: &Context, paths: &[PathBuf]) {
        for path in paths {
            let added = files::read(path).and_then(|image| self.add(image));
            self.told(ctx, added);
        }
    }

    fn drops(&mut self, ctx: &Context) {
        let paths: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect());
        self.add_files(ctx, &paths);
    }

    /// Leave the text, and give the edits to the library.
    fn keep(&mut self) {
        self.end_writing();
        self.store();
    }

    /// Give the edits to the library, if there are new ones, also in the
    /// middle of a text.
    fn store(&mut self) {
        let Place::Library(id) = self.place else { return };
        let mut doc = self.editor.doc().clone();
        if let Some(i) = self.editor.writing()
            && matches!(&doc.marks[i].shape, Shape::Balloon { text, .. } if text.trim().is_empty())
        {
            // It goes away if it is left like this.
            doc.marks.remove(i);
        }
        if doc == self.kept || doc.canvas.is_empty() {
            return;
        }
        if let Some(image) = self.painter.flatten(&doc, doc.canvas) {
            self.storage.send(Job::Write(id, Write::Keep(doc.clone(), shrink(&image, THUMBNAIL))));
            self.storage.send(Job::Recent);
        }
        self.kept = doc;
    }

    /// Save once nothing has changed for a moment.
    fn autosave(&mut self, ctx: &Context) {
        let now = ctx.input(|i| i.time);
        if *self.editor.doc() != self.seen.0 {
            self.seen = (self.editor.doc().clone(), now);
        }
        if self.kept == self.seen.0 || self.editor.is_dragging() {
            return;
        }
        let left = self.seen.1 + SETTLE - now;
        // While the window is minimised its time stands still.
        if left > 0.0 && ctx.input(|i| i.viewport().visible()) != Some(false) {
            ctx.request_repaint_after_secs(left_f32(left));
        } else {
            self.store();
        }
    }

    /// The user wants to close the window. Edits that cannot be saved keep it
    /// open once, with the reason.
    fn may_close(&mut self, ctx: &Context) {
        self.keep();
        let flushed = self.storage.flush();
        // What it tells must not take the place of the warning below.
        self.catch_up(ctx);
        let Err(lost) = flushed else { return };
        let now = ctx.input(|i| i.time);
        // A click from before the warning could be read does not answer it.
        if self.warned.is_some_and(|since| (READ..3.0 * NEWS).contains(&(now - since))) {
            return;
        }
        self.warning = true;
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        self.tell(ctx, format!("{lost} Close again to leave without saving."), true);
    }

    /// Save everything, before the window goes away.
    pub fn close(&mut self) {
        self.host.closing();
        self.keep();
        self.memory.looks = *self.editor.looks();
        self.storage.send(Job::Remember(self.memory));
        self.storage.finish();
        self.host.closed();
    }

    fn copy(&mut self, ctx: &Context) {
        self.end_writing();
        let doc = self.editor.doc();
        let part = self.editor.area().filter(|_| self.editor.tool() == Tool::Area);
        let Some(image) = self.painter.flatten(doc, part.unwrap_or(doc.canvas)) else { return };
        let capture = match self.place {
            Place::Library(id) if part.is_none() => Some(id),
            _ => None,
        };
        match self.host.copy(&image, capture) {
            Ok(()) => {
                self.copied = ctx.input(|i| i.time) + COPIED;
                let what = if part.is_some() { "Copied this part" } else { "Copied" };
                self.tell(ctx, format!("{what}, {} × {} px.", image.width(), image.height()), false);
            }
            Err(text) => self.tell(ctx, text, true),
        }
    }

    fn save(&mut self, ctx: &Context) {
        self.end_writing();
        let doc = self.editor.doc();
        if let Some(image) = self.painter.flatten(doc, doc.canvas) {
            // As it is now, whatever is on screen when the answer comes.
            self.saving = Some(image);
            self.host.choose_target();
        }
        ctx.request_repaint();
    }

    fn save_to(&mut self, ctx: &Context, target: Result<Option<PathBuf>, String>) {
        let Some(image) = self.saving.take() else { return };
        let saved = target.and_then(|path| {
            let Some(path) = path else { return Ok(None) };
            files::write(&path, &image).map(|()| Some(path))
        });
        match saved {
            Ok(Some(path)) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                self.tell(ctx, format!("Saved as {name}."), false);
            }
            Ok(None) => {}
            Err(text) => self.tell(ctx, text, true),
        }
    }

    // ---- Commands and keys ---------------------------------------------

    fn act(&mut self, ctx: &Context, act: Act) {
        // A syllable being composed belongs to the text before anything else
        // happens. Changing how the text looks does not end the typing.
        self.settle_writing(ctx);
        let empty = self.editor.doc().canvas.is_empty();
        match act {
            Act::New => self.clear(),
            Act::AddFile => {
                self.adding = self.session;
                self.host.choose_images();
            }
            Act::Paste => match self.host.paste() {
                Ok(pasted) => self.put(ctx, pasted),
                Err(text) => self.tell(ctx, text, true),
            },
            Act::Recent => {
                self.memory.recent = !self.memory.recent;
                self.storage.send(Job::Recent);
            }
            Act::OpenCapture(id) => self.open(ctx, Open::Capture(id)),
            Act::AddCapture(id) => self.storage.send(Job::Flatten(id, self.session)),
            Act::Layout(layout) => self.memory.layout = layout,
            Act::Style(style) => {
                self.editor.set_style(style);
                // Without marks it changes nothing that would be worth saving.
                if self.kept.marks.is_empty() {
                    self.kept.style = style;
                }
            }
            Act::Undo => self.editor.undo(),
            // Also after undoing the paste that brought the first image.
            Act::Redo => self.editor.redo(),
            // The rest needs an image.
            _ if empty => {}
            Act::Tool(tool) => self.editor.set_tool(tool),
            Act::Save => self.save(ctx),
            Act::Copy => self.copy(ctx),
            Act::Delete => self.editor.delete(),
            Act::Duplicate => self.editor.duplicate(),
            Act::Raise(to_top) => self.editor.raise(to_top),
            Act::Apply => {
                self.editor.apply_area();
                self.view.fit();
            }
            Act::Color(color) => self.editor.set_color(color),
            Act::Size(size) => self.editor.set_size(size),
            Act::Label(label) => self.editor.set_label(label),
            Act::FirstNumber(first) => self.editor.set_first_number(first),
            Act::Cover(cover) => self.editor.set_cover(cover),
            Act::Pointer(on) => self.editor.set_pointer(on),
            Act::Axis(axis) => self.editor.set_axis(axis),
            Act::Tear(tear) => self.editor.set_tear(tear),
            Act::Border(border) => self.editor.set_border(border),
            Act::Zoom(closer) => self.view.step(closer, None),
            Act::ZoomFit => self.view.fit(),
            Act::ZoomFull => self.view.zoom_to(1.0, None),
        }
        self.settle_sizes();
    }

    fn keys(&mut self, ctx: &Context) {
        let menu = Popup::is_any_open(ctx);
        for event in ctx.input(|i| i.events.clone()) {
            if menu && matches!(event, Event::Key { key: Key::Escape, .. }) {
                // It closes the menu, and nothing else.
                continue;
            }
            if self.writing.is_some() && self.type_text(ctx, &event) {
                continue;
            }
            if let Event::Key { key, pressed: true, modifiers, repeat, .. } = event {
                self.shortcut(ctx, key, modifiers, repeat);
            }
        }
    }

    /// Returns whether the event was for the text.
    fn type_text(&mut self, ctx: &Context, event: &Event) -> bool {
        let Some(writing) = &mut self.writing else { return false };
        let fonts = &mut self.painter.fonts;
        match writing.event(fonts, event) {
            // Letters without Ctrl must not choose tools now.
            Reply::Ignored => return matches!(event, Event::Key { modifiers, .. } if !modifiers.command),
            Reply::Done => {}
            Reply::Copy(text) => {
                let copied = self.host.copy_text(&text);
                self.told(ctx, copied);
            }
            Reply::Paste => {
                if let Some(text) = self.host.paste_text() {
                    writing.insert(fonts, &text);
                }
            }
            Reply::Leave => {
                self.end_writing();
                return true;
            }
        }
        if let Some(writing) = &self.writing {
            self.editor.write(writing.text());
        }
        self.typed = ctx.input(|i| i.time);
        true
    }

    fn shortcut(&mut self, ctx: &Context, key: Key, held: Modifiers, repeat: bool) {
        // Keys that work the button with the focus.
        let focused = ctx.memory(egui::Memory::focused).is_some();
        let far = if held.shift { 10 } else { 1 };
        let act = match (key, held.command) {
            (Key::C, true) => Act::Copy,
            (Key::V, true) => Act::Paste,
            (Key::Z, true) if held.shift => Act::Redo,
            (Key::Z, true) => Act::Undo,
            (Key::Y, true) => Act::Redo,
            (Key::S, true) => Act::Save,
            (Key::O, true) => Act::AddFile,
            (Key::N, true) => Act::New,
            (Key::D, true) => Act::Duplicate,
            (Key::Plus | Key::Equals, true) => Act::Zoom(true),
            (Key::Minus, true) => Act::Zoom(false),
            (Key::Num0, true) => Act::ZoomFit,
            (Key::Num1, true) => Act::ZoomFull,
            _ if held.command || held.alt => return,
            (Key::Delete | Key::Backspace, _) => Act::Delete,
            _ if focused => return,
            (Key::Escape, _) => return self.editor.cancel(),
            (Key::ArrowLeft, _) => return self.editor.nudge(-far, 0),
            (Key::ArrowRight, _) => return self.editor.nudge(far, 0),
            (Key::ArrowUp, _) => return self.editor.nudge(0, -far),
            (Key::ArrowDown, _) => return self.editor.nudge(0, far),
            (Key::Enter, _) => match self.editor.selected() {
                _ if self.editor.tool().takes_area() => Act::Apply,
                Some(Item::Mark(mark)) => return self.editor.start_writing(mark),
                _ => return,
            },
            (Key::R, _) => Act::Recent,
            _ => match tool_for(key) {
                Some(tool) => Act::Tool(tool),
                None => return,
            },
        };
        // Holding a key down repeats only what is done in steps.
        if !repeat || matches!(act, Act::Undo | Act::Redo | Act::Zoom(_)) {
            self.act(ctx, act);
        }
    }

    // ---- Text ----------------------------------------------------------

    /// Finish the syllable being composed.
    fn settle_writing(&mut self, ctx: &Context) {
        if let Some(writing) = &mut self.writing {
            writing.settle(&mut self.painter.fonts);
            self.editor.write(writing.text());
            ctx.memory_mut(egui::Memory::interrupt_ime);
        }
    }

    /// Leave the balloon, keeping its text.
    fn end_writing(&mut self) {
        if let Some(mut writing) = self.writing.take() {
            writing.settle(&mut self.painter.fonts);
            self.editor.write(writing.text());
            self.editor.stop_writing();
        }
        self.settle_sizes();
    }

    /// Keep the typing in step with the editor, and balloons as large as
    /// their text. Do this after every change.
    fn settle_sizes(&mut self) {
        let fonts = &mut self.painter.fonts;
        let mark = self.editor.writing().and_then(|i| Some((i, self.editor.doc().marks.get(i)?)));
        if let Some((i, mark)) = mark
            && let Shape::Balloon { text, line, .. } = &mark.shape
        {
            let line = line.unwrap_or(MAX_LINE);
            match &mut self.writing {
                Some(writing) if writing.mark == i => writing.follow(fonts, mark.size, line),
                _ => self.writing = Some(Writing::new(fonts, i, text, mark.size, line)),
            }
        } else {
            self.writing = None;
        }
        self.editor.fit_balloons(|text, size, line| fonts.measure(text, size, line));
    }

    /// The point of the balloon's text at `at` on screen.
    fn in_text(&self, at: Pos2) -> Option<(f32, f32)> {
        let area = self.editor.doc().marks.get(self.writing.as_ref()?.mark)?.area()?;
        let p = self.placed.exact(at);
        Some((p.x - to_f32(area.left + PADDING), p.y - to_f32(area.top + PADDING)))
    }

    // ---- The image -----------------------------------------------------

    fn stage(&mut self, ui: &mut Ui, rect: egui::Rect, act: &mut Option<Act>) {
        ui.painter().rect_filled(rect, 0.0, theme::STAGE);
        if self.editor.doc().canvas.is_empty() {
            if self.loading.is_none() {
                let earlier = !self.strip.is_empty();
                self.bars(ui.ctx(), act).start(ui, earlier);
            }
            return;
        }
        let room = match self.memory.layout {
            Layout::Rows => rect,
            Layout::Floating => self.between_bars(rect, ui.pixels_per_point()),
        };
        // Only the text being typed takes the keyboard's focus.
        let mut sense = Sense::CLICK | Sense::DRAG;
        if self.editor.writing().is_some() {
            sense |= Sense::FOCUSABLE;
        }
        let response = ui.interact(rect, Id::unique("stage"), sense);
        self.find(ui, room);
        self.zoom(ui, &response);
        self.find(ui, room);
        self.pointer(ui, &response);
        self.settle_sizes();
        self.find(ui, room);

        let painter = ui.painter_at(rect);
        let shown = self.placed.rect(self.editor.doc().canvas);
        painter.rect_stroke(shown, 0.0, egui::Stroke::new(1.0, theme::EDGE), egui::StrokeKind::Outside);
        self.tiles.update(self.editor.doc());
        self.tiles.paint(&painter, &mut self.painter, self.placed);
        let over = pointer_on(ui, &response);
        let hover = over.filter(|_| !self.panning).map(|at| self.pointer_at(at, false));
        overlay::paint(&painter, &self.editor, self.placed, hover);
        self.typing(ui, &response, &painter);
        if over.is_some() || self.editor.is_dragging() {
            let inside = hover.filter(|_| self.writing.is_some()).is_some_and(|p| self.over_text(p.at));
            let icon = match () {
                () if self.panning => egui::CursorIcon::Grabbing,
                () if inside => egui::CursorIcon::Text,
                () => overlay::cursor(&self.editor, hover),
            };
            ui.ctx().set_cursor_icon(icon);
        }
    }

    /// The part of the stage that no bar floats over.
    fn between_bars(&self, stage: egui::Rect, pixels_per_point: f32) -> egui::Rect {
        let (most, less) = (bars::clear(stage, false), bars::clear(stage, true));
        if self.editor.tool() == Tool::Select {
            return most;
        }
        // The settings of the tool are over the lower edge now. The image
        // makes way for them only if it would reach under them.
        let shown = self.view.preview(self.editor.doc().canvas, most, pixels_per_point);
        if shown.bottom() > less.bottom() - MARGIN { less } else { most }
    }

    /// Work out where the image is, in or around `room`. It stays put during a
    /// drag.
    fn find(&mut self, ui: &Ui, room: egui::Rect) {
        let canvas = self.editor.doc().canvas;
        self.placed = self.view.place(canvas, room, ui.ctx().pixels_per_point(), self.editor.is_dragging());
    }

    fn pointer_at(&self, at: Pos2, shift: bool) -> Pointer {
        Pointer { at: self.placed.in_image(at), reach: self.placed.reach(REACH), shift }
    }

    fn over_text(&self, at: Point) -> bool {
        self.editor.balloon_at(at).is_some_and(|i| self.editor.writing() == Some(i))
    }

    fn zoom(&mut self, ui: &Ui, response: &egui::Response) {
        let over = pointer_on(ui, response);
        let (events, scroll, moved) = ui.input(|i| (i.events.clone(), i.smooth_scroll_delta(), i.pointer.delta()));
        if over.is_some() {
            for event in events {
                match event {
                    Event::MouseWheel { unit: MouseWheelUnit::Point, delta, modifiers, .. } if modifiers.command => {
                        self.view.zoom_to(self.view.zoom() * (delta.y / 200.0).exp(), over);
                    }
                    Event::MouseWheel { delta, modifiers, .. } if modifiers.command && delta.y != 0.0 => {
                        self.view.step(delta.y > 0.0, over);
                    }
                    Event::Zoom(factor) => self.view.zoom_to(self.view.zoom() * factor, over),
                    _ => {}
                }
            }
            if scroll != egui::Vec2::ZERO && !self.view.is_fit() {
                self.view.scroll(scroll);
            }
        }
        if self.panning && !self.view.is_fit() {
            self.view.scroll(moved);
        }
    }

    fn pointer(&mut self, ui: &Ui, response: &egui::Response) {
        let ctx = ui.ctx();
        let (pressed, released, down, middle, at, held, now) = ui.input(|i| {
            let p = &i.pointer;
            let at = p.interact_pos();
            let middle = (p.button_pressed(PointerButton::Middle), p.button_down(PointerButton::Middle));
            (p.primary_pressed(), p.primary_released(), p.primary_down(), middle, at, i.modifiers, i.time)
        });
        let space = self.writing.is_none() && ui.input(|i| i.key_down(Key::Space));
        let over = ui.rect_contains_pointer(response.rect);
        if over && (middle.0 || (pressed && space)) {
            self.panning = true;
        } else if self.panning {
            self.panning = middle.1 || (down && space);
        }
        let Some(at) = at else {
            if self.editor.is_dragging() {
                self.editor.cancel();
            }
            return;
        };
        let press = ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
        if pressed && over && Popup::is_any_open(ctx) {
            // It only closes the menu.
            Popup::close_all(ctx);
        } else if pressed && over && !self.panning {
            // Leave the button that was used last, so keys work the image.
            if self.writing.is_none()
                && let Some(id) = ctx.memory(egui::Memory::focused)
            {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
            let again = now - self.clicks.time < DOUBLE.0 && self.clicks.at.distance(press) < DOUBLE.1;
            self.clicks = Clicks { count: if again { self.clicks.count + 1 } else { 1 }, time: now, at: press };
            let point = self.pointer_at(press, held.shift);
            self.settle_writing(ctx);
            if self.writing.is_some() && self.over_text(point.at) && self.editor.grip_under(point).is_none() {
                self.selecting = true;
                self.typed = now;
                if let (Some(p), Some(writing)) = (self.in_text(press), &mut self.writing) {
                    writing.press(&mut self.painter.fonts, p, self.clicks.count, held.shift);
                }
            } else {
                self.writing = None;
                self.editor.press(point);
            }
        }
        if self.selecting {
            if let (true, Some(p), Some(writing)) = (at != press, self.in_text(at), &mut self.writing) {
                writing.drag(&mut self.painter.fonts, p);
            }
            self.selecting = down;
        }
        if self.editor.is_dragging() {
            let point = self.pointer_at(at, held.shift);
            if released {
                self.editor.release(point);
                self.double_click(point);
                ctx.request_repaint();
            } else if down {
                self.editor.moved(point);
            } else {
                // The release went to another window.
                self.editor.cancel();
            }
        }
    }

    /// A second click on a balloon types into it.
    fn double_click(&mut self, p: Pointer) {
        if self.clicks.count >= 2
            && self.editor.tool() == Tool::Select
            && let Some(mark) = self.editor.balloon_at(p.at)
            && self.editor.selected() == Some(Item::Mark(mark))
        {
            self.editor.start_writing(mark);
        }
    }

    /// Show the caret and tell the system where the text is, for the window
    /// of the input method.
    fn typing(&mut self, ui: &Ui, response: &egui::Response, painter: &egui::Painter) {
        let ctx = ui.ctx();
        let Some(writing) = &self.writing else { return };
        let Some(area) = self.editor.doc().marks.get(writing.mark).and_then(capta_core::edit::Mark::area) else {
            return;
        };
        ctx.memory_mut(|m| {
            if !m.has_focus(response.id) {
                m.request_focus(response.id);
            }
            let keys = EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
            m.set_focus_lock_filter(response.id, keys);
        });
        let start = Point::new(area.left + PADDING, area.top + PADDING);
        let still = ctx.input(|i| i.focused.then_some(i.time - self.typed));
        let caret = overlay::typing(painter, writing, self.placed, start, still);
        ctx.request_repaint_after_secs(0.25);
        let ime = egui::output::IMEOutput {
            purpose: egui::IMEPurpose::Normal,
            rect: self.placed.rect(area),
            cursor_rect: caret,
            should_interrupt_composition: false,
        };
        ui.output_mut(|o| o.ime = Some(ime));
    }

    // ---- Around it -----------------------------------------------------

    /// What changes by itself, and what to remember of the window.
    fn tick(&mut self, ctx: &Context) {
        let now = ctx.input(|i| i.time);
        self.news.take_if(|n| n.until <= now);
        if let Some(news) = &self.news {
            ctx.request_repaint_after_secs(left_f32(news.until - now));
        }
        if self.copied > now {
            ctx.request_repaint_after_secs(left_f32(self.copied - now));
        }
        if let Some(size) = ctx.input(|i| i.viewport().inner_rect).map(|r| r.size()) {
            self.memory.maximized = ctx.input(|i| i.viewport().maximized).unwrap_or(false);
            if !self.memory.maximized {
                self.memory.window = Some((size.x, size.y));
            }
        }
    }

    fn bars<'a>(&'a mut self, ctx: &Context, act: &'a mut Option<Act>) -> Bars<'a> {
        let lasting = self.unsaved.as_ref().map(|text| (text.as_str(), true));
        Bars {
            icons: &mut self.icons,
            editor: &self.editor,
            view: &self.view,
            layout: self.memory.layout,
            recent: self.memory.recent,
            copied: self.copied > ctx.input(|i| i.time),
            news: self.news.as_ref().map(|n| (n.text.as_str(), n.bad)).or(lasting),
            painter: &mut self.painter,
            samples: &mut self.samples,
            act,
        }
    }

    /// The bars along the edges of the window.
    fn rows(&mut self, ui: &mut Ui, act: &mut Option<Act>) {
        let ctx = ui.ctx().clone();
        let empty = self.editor.doc().canvas.is_empty();
        let mut bars = self.bars(&ctx, act);
        docked(Panel::top("tools"), bars::TOOLS_HEIGHT, (8, 0)).show(ui, |ui| bars.tools(ui));
        if !empty {
            docked(Panel::top("settings"), bars::SETTINGS_HEIGHT, (12, 0)).show(ui, |ui| bars.settings(ui));
        }
        docked(Panel::bottom("status"), bars::STATUS_HEIGHT, (12, 0)).show(ui, |ui| bars.status(ui));
    }

    /// The strip of earlier captures, if it is open or there is nothing else
    /// to show.
    fn recent(&mut self, ui: &mut Ui, act: &mut Option<Act>) {
        let empty = self.editor.doc().canvas.is_empty();
        if !self.memory.recent && (!empty || self.strip.is_empty()) {
            return;
        }
        let current = match self.place {
            Place::Library(id) => Some(id),
            Place::New => None,
        };
        docked(Panel::bottom("recent"), strip::HEIGHT, (12, 8))
            .show(ui, |ui| self.strip.show(ui, &mut self.icons, current, !empty, act));
    }
}

impl eframe::App for Window {
    /// Runs also while the window is minimised.
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.behind(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
    }

    fn on_exit(&mut self) {
        self.close();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::STAGE.to_normalized_gamma_f32()
    }
}

/// Where the pointer is on the image. egui also says that it is there on the
/// rim of a bar that floats over it.
fn pointer_on(ui: &Ui, response: &egui::Response) -> Option<Pos2> {
    response.hover_pos().filter(|_| ui.rect_contains_pointer(response.rect))
}

/// A bar along an edge of the window.
fn docked(panel: Panel, height: f32, (x, y): (i8, i8)) -> Panel {
    let frame = Frame::new().fill(theme::BAR).inner_margin(Margin::symmetric(x, y));
    panel.exact_size(height).resizable(false).show_separator_line(false).frame(frame)
}

fn tool_for(key: Key) -> Option<Tool> {
    Some(match key {
        Key::V => Tool::Select,
        Key::B => Tool::Box,
        Key::A => Tool::Arrow,
        Key::T => Tool::Balloon,
        Key::N => Tool::Sticker,
        Key::H => Tool::Highlight,
        Key::K => Tool::Redact,
        Key::C => Tool::Crop,
        Key::X => Tool::CutOut,
        Key::P => Tool::Area,
        _ => return None,
    })
}

/// Seconds left, for egui's timer.
#[expect(clippy::cast_possible_truncation, reason = "a few seconds")]
const fn left_f32(seconds: f64) -> f32 {
    seconds as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_opens_inside_the_screen() {
        // 1920 x 1080 at 150 %, with a taskbar of 48 points.
        let (at, size) = fit(vec2(1240.0, 820.0), Rect::new(0, 0, 1920, 1008), 1.5);
        assert_eq!((at, size), (pos2(12.0, 0.0), vec2(1240.0, 633.0)));
        // Where there is room it keeps its size, also beside a taskbar on the left.
        let (at, size) = fit(vec2(1240.0, 820.0), Rect::new(60, 0, 1920, 1200), 1.0);
        assert_eq!((at, size), (pos2(362.0, 170.5), vec2(1240.0, 820.0)));
    }
}
