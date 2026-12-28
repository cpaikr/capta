//! The editor's window: input goes to the rules in `capta_core::edit`, and what
//! they make of it is drawn.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use capta_core::edit::{Document, Editor, ImageId, Item, MAX_LINE, PADDING, Pointer, Shape, Tool};
use capta_core::geom::{Point, Rect};
use capta_core::image::Image;
use eframe::egui::{
    self, Context, Event, EventFilter, Frame, Id, Key, Margin, Modifiers, MouseWheelUnit, Panel, PointerButton, Popup,
    Pos2, Sense, Ui, Vec2, ViewportCommand, pos2, vec2,
};

use crate::bars::{self, Act, Bars};
use crate::draw::Painter;
use crate::files;
use crate::host::{Ask, Host, Open, Pasted};
use crate::icons::Icons;
use crate::language::{self, Language, tr};
use crate::library::{CaptureId, Layout, Library, Memory, THUMBNAIL, shrink};
use crate::overlay;
use crate::storage::{Done, Job, Storage, Write};
use crate::strip::{self, Strip};
use crate::text::to_f32;
use crate::theme;
use crate::tr_format;
use crate::view::{MARGIN, Tiles, View};
use crate::writing::{Reply, Writing};

/// How near to a line or grip a press counts, in points.
pub const REACH: f32 = 7.0;
/// Seconds without a change before the edits are saved.
const SETTLE: f64 = 0.8;
/// Seconds a message stays. A bad one stays three times as long.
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
        // The window does copy, cut and paste itself: see `Host`.
        clipboard_shortcuts: false,
        ..Default::default()
    };
    let ready = Window::prepare(start, library, memory);
    let make = |cc: &eframe::CreationContext<'_>| Ok(Box::new(ready(&cc.egui_ctx)) as Box<dyn eframe::App>);
    eframe::run_native("capta", options, Box::new(make))
        .map_err(|e| tr_format!("The editor could not be opened: {e}", "편집기를 열지 못했습니다. {e}"))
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
    let icon =
        image::load_from_memory_with_format(include_bytes!("../../../assets/capta.ico"), image::ImageFormat::Ico)
            .expect("valid bundled capta icon")
            .into_rgba8();
    egui::IconData { width: icon.width(), height: icon.height(), rgba: icon.into_raw() }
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
    strip: Strip,
    editor: Editor,
    view: View,
    tiles: Tiles,
    /// The text being typed. The editor knows which balloon it is in.
    writing: Option<Writing>,
    /// The pointer is selecting text.
    selecting: bool,
    panning: bool,
    /// What the wheel was turned with Ctrl since the last step of the zoom.
    wheel: f32,
    clicks: Clicks,
    /// When the caret last moved, from which it blinks.
    typed: f64,
    /// The capture on screen. None until its first picture makes a new one.
    place: Option<CaptureId>,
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
    preferences: Option<crate::preferences::Preferences>,
    memory: Memory,
}

impl Window {
    /// Start reading a capture while the graphics device and window are being
    /// created. The first frame collects answers that came before a wake was possible.
    pub fn prepare(start: Start, library: Result<Library, String>, memory: Memory) -> impl FnOnce(&Context) -> Window {
        language::set(memory.language());
        let broken = library.as_ref().err().cloned();
        let context = Arc::new(OnceLock::<Context>::new());
        let wake = {
            let context = context.clone();
            move || {
                if let Some(ctx) = context.get() {
                    ctx.request_repaint();
                }
            }
        };
        let storage = Storage::start(&start.library, library, wake.clone());
        let editor = Editor::new(Document::new(), memory.looks);
        let mut painter = Painter::default();
        painter.set_background(memory.background);
        let mut window = Window {
            host: start.host,
            storage,
            painter,
            icons: Icons::default(),
            strip: Strip::default(),
            seen: (editor.doc().clone(), 0.0),
            kept: editor.doc().clone(),
            editor,
            view: View::default(),
            tiles: Tiles::default(),
            writing: None,
            selecting: false,
            panning: false,
            wheel: 0.0,
            clicks: Clicks::default(),
            typed: 0.0,
            place: None,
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
            preferences: None,
            memory,
        };
        if let Open::Capture(id) = start.open {
            window.load(id);
        }
        move |ctx| {
            let _ = context.set(ctx.clone());
            window.host.connect(Arc::new(wake));
            theme::apply(ctx, &mut window.painter.fonts);
            if let Some(text) = broken {
                window.tell(ctx, text, true);
            }
            if matches!(start.open, Open::Clipboard | Open::Settings) {
                window.open(ctx, start.open);
            }
            window.refresh_strip();
            window
        }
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
        if self.preferences.is_none() {
            self.drops(&ctx);
            self.keys(&ctx);
        }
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
        if let Some(panel) = &mut self.preferences {
            if panel.show(&ctx, self.host.as_mut()) {
                self.preferences = None;
                ctx.request_repaint();
            }
        } else if let Some(act) = act {
            self.act(&ctx, act);
            // Everything was drawn before it.
            ctx.request_repaint();
        }
    }

    /// What goes on whether the window can be seen or not. Call it before
    /// [`Window::frame`].
    pub fn behind(&mut self, ctx: &Context) {
        language::set(self.memory.language());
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
                    self.refresh_strip();
                }
                Ask::Images(Ok(paths)) if paths.is_empty() || self.adding == self.session => {
                    self.add_files(ctx, &paths);
                }
                Ask::Images(Ok(_)) => {
                    let text = tr(
                        "Another image was opened meanwhile. Choose the file again to add it to this one.",
                        "다른 이미지가 열렸습니다. 여기에 추가하려면 파일을 다시 선택하세요.",
                    );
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
                            if saved.images.iter().any(|(i, image)| self.painter.store(*i, image).is_none()) {
                                self.show(Document::new(), None, 0);
                                self.tell(
                                    ctx,
                                    tr("This capture is too large to show.", "이 캡처는 너무 커서 표시할 수 없습니다."),
                                    true,
                                );
                            } else {
                                self.show(saved.doc, Some(id), saved.next.0);
                            }
                        }
                        Err(text) => {
                            self.tell(ctx, text, true);
                            self.refresh_strip();
                        }
                    }
                }
                Done::Flattened(session, image) if session == self.session => {
                    let added = image.and_then(|image| self.add(image));
                    self.told(ctx, added);
                }
                Done::Listed(listing, result) if listing == self.strip.listing => match result {
                    Ok(page) if page.captures.is_empty() && !page.more && listing.page > 0 => {
                        self.strip.listing.page -= 1;
                        self.refresh_strip();
                    }
                    Ok(page) => self.strip.fill(ctx, page),
                    Err(text) if self.unsaved.is_none() => self.tell(ctx, text, true),
                    Err(_) => {}
                },
                Done::Trashed(ids, trash, result) => match result {
                    Ok(()) => {
                        if trash && self.place.is_some_and(|id| ids.contains(&id)) {
                            // Keep any edits made while storage was busy. Only close
                            // this capture and leave any newer open request alone.
                            self.keep();
                            self.painter.clear();
                            self.show(Document::new(), None, 0);
                        }
                        self.refresh_strip();
                        let message = if trash {
                            tr(
                                "Moved to Trash. Open Trash to restore.",
                                "휴지통으로 옮겼습니다. 휴지통에서 복원할 수 있습니다.",
                            )
                        } else {
                            tr("Restored to Recent.", "최근 캡처로 복원했습니다.")
                        };
                        self.tell(ctx, message, false);
                    }
                    Err(text) => self.tell(ctx, text, true),
                },
                // The user went on to something else meanwhile.
                Done::Loaded(..) | Done::Flattened(..) | Done::Listed(..) => {}
                // Shown for as long as it lasts, after any other message.
                Done::Failed(text) => self.unsaved = Some(text),
                Done::PreferenceFailed => {
                    self.tell(ctx, tr("Could not save preferences.", "설정을 저장하지 못했습니다."), true);
                }
                Done::Recovered => {
                    self.unsaved = None;
                    self.tell(ctx, tr("Everything is saved again.", "모든 변경 사항을 저장했습니다."), false);
                }
            }
        }
    }

    fn refresh_strip(&self) {
        if self.memory.recent || (self.loading.is_none() && self.editor.doc().canvas.is_empty()) {
            self.storage.send(Job::List(self.strip.listing));
        }
    }

    fn load(&mut self, id: CaptureId) {
        self.loading = Some(id);
        self.storage.send(Job::Load(id));
    }

    fn open(&mut self, ctx: &Context, open: Open) {
        match open {
            Open::Settings => self.act(ctx, Act::Preferences),
            Open::Nothing => {}
            Open::Capture(id) if self.place == Some(id) => self.loading = None,
            Open::Capture(id) => self.load(id),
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
    fn show(&mut self, doc: Document, place: Option<CaptureId>, next: u32) {
        self.strip.clear_selection();
        self.session += 1;
        self.editor = Editor::new(doc, *self.editor.looks());
        // As the editor has it: an image without marks takes on the style that
        // is set, which is no edit.
        self.kept.clone_from(self.editor.doc());
        self.tiles.clear();
        self.view.fit();
        (self.place, self.next) = (place, next);
    }

    /// Start over with an empty image.
    fn clear(&mut self) {
        self.keep();
        self.loading = None;
        self.painter.clear();
        self.show(Document::new(), None, 0);
    }

    /// Put another picture on the image.
    fn add(&mut self, image: Image) -> Result<(), String> {
        self.end_writing();
        let number = ImageId(self.next);
        self.painter
            .store(number, &image)
            .ok_or(tr("This image is too large to edit.", "이미지가 너무 커서 편집할 수 없습니다."))?;
        self.next += 1;
        self.editor.paste(number, image.width(), image.height());
        self.view.fit();
        match self.place {
            None => self.place = Some(self.storage.add(image)),
            Some(id) => self.storage.send(Job::Write(id, Write::AddPicture(number, image))),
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
            Pasted::Nothing => {
                self.tell(ctx, tr("There is no image on the clipboard.", "클립보드에 이미지가 없습니다."), false);
            }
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

    /// Leave the text, take back a drag that is not finished, and give the
    /// edits to the library.
    fn keep(&mut self) {
        self.end_writing();
        self.editor.finish();
        self.store();
    }

    /// Give the edits to the library, if there are new ones, also in the
    /// middle of a text.
    fn store(&mut self) {
        let Some(id) = self.place else { return };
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
            self.refresh_strip();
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
            ctx.request_repaint_after(Duration::from_secs_f64(left));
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
        self.tell(
            ctx,
            tr_format!("{lost} Close again to leave without saving.", "{lost} 저장하지 않고 종료하려면 다시 닫으세요."),
            true,
        );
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
        let capture = self.place.filter(|_| part.is_none());
        match self.host.copy(&image, capture) {
            Ok(()) => {
                self.copied = ctx.input(|i| i.time) + COPIED;
                let what = if part.is_some() {
                    tr("Copied this part", "선택 영역 복사됨")
                } else {
                    tr("Copied", "복사됨")
                };
                self.tell(ctx, format!("{what}, {} × {} px.", image.width(), image.height()), false);
            }
            Err(text) => self.tell(ctx, text, true),
        }
    }

    fn save(&mut self) {
        self.end_writing();
        let doc = self.editor.doc();
        if let Some(image) = self.painter.flatten(doc, doc.canvas) {
            // As it is now, whatever is on screen when the answer comes.
            self.saving = Some(image);
            self.host.choose_target();
        }
    }

    fn save_to(&mut self, ctx: &Context, target: Result<Option<PathBuf>, String>) {
        let (Some(image), Some(target)) = (self.saving.take(), target.transpose()) else { return };
        match target.and_then(|path| files::write(&path, &image).map(|()| path)) {
            Ok(path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                self.tell(ctx, tr_format!("Saved as {name}.", "{name} 파일로 저장했습니다."), false);
            }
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
            Act::New => {
                self.clear();
                self.refresh_strip();
            }
            Act::Preferences => {
                self.end_writing();
                self.preferences.get_or_insert_with(|| crate::preferences::Preferences::new(self.host.preferences()));
            }
            Act::Background(background) => {
                self.memory.background = background;
                self.painter.set_background(background);
                self.tiles.clear();
                self.memory.looks = *self.editor.looks();
                self.storage.send(Job::Remember(self.memory));
            }
            Act::Language => {
                self.memory.language = Some(tr(Language::Korean, Language::English));
                language::set(self.memory.language());
                self.host.language_changed(self.memory.language());
                self.memory.looks = *self.editor.looks();
                self.storage.send(Job::Remember(self.memory));
                self.news = None;
            }
            Act::Listing(listing) => {
                self.strip = Strip::new(listing);
                self.memory.recent = true;
                self.refresh_strip();
            }
            Act::Trash(id, trash) => {
                let ids = self.strip.targets(id);
                if self.place.is_some_and(|place| ids.contains(&place)) {
                    self.keep();
                }
                self.storage.send(Job::Trash(ids, trash));
            }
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
                self.strip = Strip::default();
                self.refresh_strip();
            }
            Act::OpenCapture(id) => self.open(ctx, Open::Capture(id)),
            Act::AddCapture(id) => self.storage.send(Job::Flatten(id, self.session, self.memory.background)),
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
            Act::Save => self.save(),
            Act::Copy => self.copy(ctx),
            Act::Delete => self.editor.delete(),
            Act::Duplicate => self.editor.duplicate(),
            Act::Raise(to_top) => self.editor.raise(to_top),
            Act::Apply => {
                self.editor.apply_area();
                // It goes back to selecting if there was something to do.
                if self.editor.tool() == Tool::Select {
                    self.view.fit();
                }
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
            if menu && matches!(event, Event::Key { key: Key::Escape | Key::Enter | Key::Delete | Key::Backspace, .. })
            {
                // A key meant for a menu must not change the image underneath.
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
        let reply = writing.event(fonts, event);
        if reply == Reply::Paste
            && let Some(text) = self.host.paste_text()
        {
            writing.insert(fonts, &text);
        }
        self.editor.write(writing.text());
        match reply {
            // Letters without Ctrl must not choose tools now.
            Reply::Ignored => return matches!(event, Event::Key { modifiers, .. } if !modifiers.command),
            Reply::Copy(text) => {
                let copied = self.host.copy_text(&text);
                self.told(ctx, copied);
            }
            Reply::Leave => self.end_writing(),
            Reply::Done | Reply::Paste => {}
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
            (Key::Escape, _) if self.strip.clear_selection() => return,
            (Key::Escape, _) => return self.editor.cancel(),
            (Key::ArrowLeft, _) => return self.editor.nudge(-far, 0),
            (Key::ArrowRight, _) => return self.editor.nudge(far, 0),
            (Key::ArrowUp, _) => return self.editor.nudge(0, -far),
            (Key::ArrowDown, _) => return self.editor.nudge(0, far),
            (Key::Enter, _) => match self.editor.selected() {
                _ if self.editor.tool() == Tool::Area && self.editor.area().is_some() => Act::Copy,
                _ if self.editor.tool().takes_area() => Act::Apply,
                Some(Item::Mark(mark)) => return self.editor.start_writing(mark),
                _ => return,
            },
            (Key::R, _) => Act::Recent,
            _ => match bars::tools().iter().find(|tool| tool.3 == key.name()) {
                Some(tool) => Act::Tool(tool.0),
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
            ctx.memory_mut(egui::Memory::interrupt_ime);
        }
    }

    /// Leave the balloon, keeping its text.
    fn end_writing(&mut self) {
        self.editor.stop_writing();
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
        let p = self.view.placed.exact(at);
        Some((p.x - to_f32(area.left + PADDING), p.y - to_f32(area.top + PADDING)))
    }

    // ---- The image -----------------------------------------------------

    fn stage(&mut self, ui: &mut Ui, rect: egui::Rect, act: &mut Option<Act>) {
        ui.painter().rect_filled(rect, 0.0, theme::STAGE);
        if self.editor.doc().canvas.is_empty() {
            if self.loading.is_none() {
                let earlier = !self.strip.listing.trash && !self.strip.is_empty();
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
        if self.preferences.is_none() {
            self.zoom(ui, &response);
            self.find(ui, room);
            self.pointer(ui, &response);
        }
        self.settle_sizes();
        self.find(ui, room);

        let painter = ui.painter_at(rect);
        let shown = self.view.placed.rect(self.editor.doc().canvas);
        painter.rect_stroke(shown, 0.0, egui::Stroke::new(1.0, theme::EDGE), egui::StrokeKind::Outside);
        self.tiles.update(self.editor.doc());
        self.tiles.paint(&painter, &mut self.painter, self.view.placed);
        let over = pointer_on(ui, &response);
        let hover = over.filter(|_| !self.panning).map(|at| self.pointer_at(at, false));
        overlay::paint(&painter, &self.editor, self.view.placed, hover);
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
        self.view.place(canvas, room, ui.ctx().pixels_per_point(), self.editor.is_dragging());
    }

    fn pointer_at(&self, at: Pos2, shift: bool) -> Pointer {
        Pointer { at: self.view.placed.in_image(at), reach: self.view.placed.reach(REACH), shift }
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
                    Event::MouseWheel { delta, modifiers, .. } if modifiers.command => {
                        // A step for each line. A touchpad sends parts of one.
                        self.wheel += delta.y;
                        while self.wheel.abs() >= 1.0 {
                            self.view.step(self.wheel > 0.0, over);
                            self.wheel -= self.wheel.signum();
                        }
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
                if self.clicks.at.distance(at) < DOUBLE.1 {
                    self.double_click(point);
                }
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
        let area = self.editor.doc().marks[writing.mark].area().expect("a balloon has an area");
        ctx.memory_mut(|m| {
            if !m.has_focus(response.id) {
                m.request_focus(response.id);
            }
            let keys = EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
            m.set_focus_lock_filter(response.id, keys);
        });
        let start = Point::new(area.left + PADDING, area.top + PADDING);
        let still = ctx.input(|i| i.focused.then_some(i.time - self.typed));
        let caret = overlay::typing(painter, writing, self.view.placed, start, still);
        ctx.request_repaint_after_secs(0.25);
        let ime = egui::output::IMEOutput {
            purpose: egui::IMEPurpose::Normal,
            rect: self.view.placed.rect(area),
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
            ctx.request_repaint_after(Duration::from_secs_f64(news.until - now));
        }
        if self.copied > now {
            ctx.request_repaint_after(Duration::from_secs_f64(self.copied - now));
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
        if !self.memory.recent && (!empty || self.strip.is_empty() || self.loading.is_some()) {
            return;
        }
        docked(Panel::bottom("recent"), strip::HEIGHT, (12, 8))
            .show(ui, |ui| self.strip.show(ui, &mut self.icons, self.place, !empty, act));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_uses_the_full_size_app_icon() {
        let icon = window_icon();
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba[3], 0, "transparent corner");
        let dot = (128 * 256 + 148) * 4;
        assert_eq!(&icon.rgba[dot..dot + 4], &[45, 224, 190, 255]);
    }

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
