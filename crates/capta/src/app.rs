//! The tray process: a hidden window that receives the hotkey, tray and hook
//! messages, turns them into capture events and carries out the result.
//!
//! Messages are handled in the window procedure, not the message loop, because
//! the tray menu's modal loop dispatches them too.

use std::cell::RefCell;
use std::fmt::Display;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use capta_core::capture::{self, End, Event, LookUp, NoRepeat, Options, Session, Step};
use capta_core::geom::{Point, Rect};
use capta_core::highlight::Stage;
use capta_core::image::{Backdrop, Image};
use capta_core::input::button_event;
use capta_core::marks::magnifier_source;
use capta_core::settings::{CaptureMode, Settings};
use capta_editor::Open;
use capta_editor::library::CaptureId;
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, VK_F10, VK_F11, VK_F12,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer, MSG, PBT_APMSUSPEND,
    PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetTimer, TranslateMessage,
    WM_DISPLAYCHANGE, WM_ENDSESSION, WM_HOTKEY, WM_LBUTTONUP, WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_RBUTTONUP,
    WM_TIMER, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{Error, w};

use crate::countdown::{self, Countdown};
use crate::detection::{self, Detection, Found};
use crate::hook::{self, Hook};
use crate::messages::{
    HOTKEY_CAPTURE, HOTKEY_EDITOR, HOTKEY_REPEAT, TIMER_AFTER_MENU, TIMER_CAPTURE, TIMER_COUNTDOWN, TIMER_PREVIEW,
    WM_APP_BUTTON, WM_APP_COUNTDOWN_CLICKED, WM_APP_FOUND, WM_APP_KEY, WM_APP_MOVE, WM_APP_PREVIEW_CLICKED,
    WM_APP_SAVED, WM_APP_TRAY, WM_APP_WHEEL,
};
use crate::overlay::{Overlay, OverlayWindow};
use crate::preview::{self, Preview};
use crate::saver::{After, Saved, Saver};
use crate::screen::{self, Pointer};
use crate::tray::{self, Command, Tray};
use crate::{clipboard, editor, files, log, watchdog, window};

pub const HOTKEY_TEXT: &str = "Ctrl+Alt+F12";
pub const REPEAT_HOTKEY_TEXT: &str = "Ctrl+Alt+F11";
pub const EDITOR_HOTKEY_TEXT: &str = "Ctrl+Alt+F10";
/// Checks the time limit and keeps the watchdog fed while the mouse is still.
const TICK_MS: u32 = 50;
/// Lets the tray menu fade before a capture chosen from it freezes the screen.
const MENU_DELAY_MS: u32 = 200;
/// How often the countdown of a delayed capture is brought up to date.
const COUNTDOWN_TICK_MS: u32 = 100;
/// How often the preview checks whether it is time to go.
const PREVIEW_TICK_MS: u32 = 200;
/// The longest the UI thread waits for the frozen picture, under the
/// watchdog's 3 s.
const FREEZE_TIMEOUT: Duration = Duration::from_secs(2);

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// The message Explorer broadcasts when the taskbar restarts. Kept outside
/// `App` so it can be recognised while the app is busy.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

/// Run the tray app until Exit. Returns the process exit code.
pub fn run() -> Result<(), Error> {
    let hwnd = create_control_window()?;
    let detection = Detection::start(hwnd).map_err(|e| Error::new(E_FAIL, e.to_string()))?;
    let app = App::new(hwnd, OverlayWindow::create()?, detection)?;
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    log::info(format_args!("capta {} started", env!("CARGO_PKG_VERSION")));
    let mut msg = MSG::default();
    // SAFETY: the standard message loop on the thread that owns the windows.
    unsafe {
        while GetMessageW(&raw mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
    }
    // Dropping the app ends any capture and removes the tray icon.
    APP.with(|cell| cell.borrow_mut().take());
    // SAFETY: our own window, no longer referenced.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    log::info("capta stopped");
    Ok(())
}

fn create_control_window() -> Result<HWND, Error> {
    // SAFETY: plain class registration and window creation. The window is
    // never shown; it is top-level so it receives broadcasts such as the
    // taskbar restarting.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>().try_into().unwrap_or(0),
            lpfnWndProc: Some(control_proc),
            hInstance: instance,
            lpszClassName: w!("capta.tray"),
            ..Default::default()
        };
        if RegisterClassExW(&raw const class) == 0 {
            return Err(Error::from_thread());
        }
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("capta.tray"),
            w!("capta"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
    }
}

unsafe extern "system" fn control_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_APP_TRAY {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the low word holds the mouse message"
        )]
        let event = (lparam.0 as usize & 0xFFFF) as u32;
        if event == WM_LBUTTONUP || event == WM_RBUTTONUP {
            open_menu(hwnd);
        }
        return LRESULT(0);
    }
    // A message sent while the app is already handling one (for example by
    // EmptyClipboard to the previous clipboard owner, or during a tray
    // notification) gets default handling. Display changes and a restarted
    // taskbar matter later too, so those are posted again instead.
    let handled = APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut app) => app.as_mut().and_then(|a| a.handle(msg, wparam, lparam)),
        Err(_) if msg == WM_DISPLAYCHANGE || msg == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            // SAFETY: posting to our own window never waits.
            let _ = unsafe { PostMessageW(Some(hwnd), msg, wparam, lparam) };
            Some(LRESULT(0))
        }
        Err(_) => None,
    });
    // SAFETY: default handling with the arguments we were given.
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
}

/// The menu runs a modal loop that dispatches the app's messages, so the app
/// must not be borrowed while it is open.
fn open_menu(hwnd: HWND) {
    let may_open = APP.with(|cell| {
        let mut app = cell.try_borrow_mut().ok()?;
        let app = app.as_mut()?;
        if app.capture.is_some() {
            return None;
        }
        app.menu_open = true;
        Some(app.delay.is_some())
    });
    let Some(counting_down) = may_open else { return };
    let chosen = tray::show_menu(hwnd, counting_down);
    APP.with(|cell| {
        if let Ok(mut app) = cell.try_borrow_mut()
            && let Some(app) = app.as_mut()
        {
            app.menu_open = false;
            app.menu_closed = Some(Instant::now());
            if let Some(command) = chosen {
                app.on_command(command);
            }
        }
    });
}

struct App {
    hwnd: HWND,
    tray: Tray,
    overlay_window: OverlayWindow,
    taskbar_created: u32,
    detection: Detection,
    /// Captures begun so far; numbers each one, so a late answer from the
    /// detection thread is never applied to the next capture.
    captures: u64,
    capture: Option<Capture>,
    /// A delayed capture counting down.
    delay: Option<Delay>,
    menu_open: bool,
    /// When the tray menu last closed; it takes a moment to fade.
    menu_closed: Option<Instant>,
    /// A command chosen from the tray menu, waiting for the menu to fade.
    after_menu: Option<Command>,
    /// The last area taken, for repeating it. Kept in memory only.
    last_region: Option<Rect>,
    saver: Saver,
    /// The last capture that was copied.
    last: Option<Last>,
    /// What to show in the editor once the capture in progress has ended.
    edit_next: Option<Open>,
    preview: Option<Previewed>,
    /// The last settings problem shown, so it is shown once, not every capture.
    settings_problem: Option<String>,
}

impl App {
    fn new(hwnd: HWND, overlay_window: OverlayWindow, detection: Detection) -> Result<App, Error> {
        let tray = Tray::new(hwnd)?;
        tray.add()?;
        // SAFETY: registering a message name has no preconditions.
        let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        TASKBAR_CREATED.store(taskbar_created, Ordering::Relaxed);
        let library = files::library_dir().map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        let saver = Saver::start(library, hwnd).map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        let app = App {
            hwnd,
            tray,
            overlay_window,
            taskbar_created,
            detection,
            captures: 0,
            capture: None,
            delay: None,
            menu_open: false,
            menu_closed: None,
            after_menu: None,
            last_region: None,
            saver,
            last: None,
            edit_next: None,
            preview: None,
            settings_problem: None,
        };
        // Electron apps expose their elements only once asked, so ask early.
        app.detection.warm_up();
        countdown::register(hwnd)?;
        preview::register(hwnd)?;
        let modifiers = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        let mut taken = Vec::new();
        let hotkeys = [
            (HOTKEY_CAPTURE, VK_F12, HOTKEY_TEXT),
            (HOTKEY_REPEAT, VK_F11, REPEAT_HOTKEY_TEXT),
            (HOTKEY_EDITOR, VK_F10, EDITOR_HOTKEY_TEXT),
        ];
        for (id, key, text) in hotkeys {
            // SAFETY: registers a hotkey for our own window; Windows removes it
            // when the window is destroyed.
            if let Err(e) = unsafe { RegisterHotKey(Some(hwnd), id, modifiers, u32::from(key.0)) } {
                log::error(format_args!("could not register {text}: {e}"));
                taken.push(text);
            }
        }
        if !taken.is_empty() {
            app.tray.notify(
                "capta: hotkey unavailable",
                &format!("{} is used by another program. Use the tray menu instead.", taken.join(" and ")),
                true,
            );
        }
        Ok(app)
    }

    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_HOTKEY => match i32::try_from(wparam.0) {
                Ok(HOTKEY_CAPTURE) => self.start_capture(),
                Ok(HOTKEY_REPEAT) => self.repeat(),
                Ok(HOTKEY_EDITOR) => self.open_editor(),
                _ => {}
            },
            WM_APP_MOVE => self.feed(Event::Moved(hook::latest_point())),
            WM_APP_WHEEL => self.feed(Event::Wheel(hook::decode_wheel(wparam))),
            WM_APP_KEY => {
                if let Some(press) = hook::decode_press(wparam) {
                    self.feed(Event::Key(press));
                }
            }
            WM_APP_COUNTDOWN_CLICKED => self.cancel_delay(),
            WM_APP_SAVED => {
                while let Some(saved) = self.saver.saved() {
                    self.on_saved(saved);
                }
            }
            WM_APP_PREVIEW_CLICKED => self.preview_clicked(wparam.0 == 1),
            WM_APP_FOUND => self.collect_found(),
            WM_APP_BUTTON => {
                if let Some((button, down, at)) = hook::decode_button(wparam, lparam)
                    && let Some(event) = button_event(button, down, at)
                {
                    self.feed(event);
                }
            }
            WM_TIMER if wparam.0 == TIMER_CAPTURE => self.tick(),
            WM_TIMER if wparam.0 == TIMER_AFTER_MENU => {
                // SAFETY: our own one-shot timer.
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_AFTER_MENU);
                }
                match self.after_menu.take() {
                    Some(Command::Capture) => self.start_capture(),
                    Some(Command::Repeat) => self.repeat(),
                    _ => {}
                }
            }
            WM_TIMER if wparam.0 == TIMER_COUNTDOWN => self.count_down(),
            WM_TIMER if wparam.0 == TIMER_PREVIEW => {
                // It stays while the pointer is on it.
                if let Some(p) = &self.preview
                    && p.until <= Instant::now()
                    && !p.window.contains(screen::cursor_pos())
                {
                    self.preview = None;
                }
            }
            WM_DISPLAYCHANGE => self.feed(Event::DisplayChanged),
            WM_POWERBROADCAST => {
                if wparam.0 == PBT_APMSUSPEND as usize {
                    self.feed(Event::Suspending);
                }
                return Some(LRESULT(1));
            }
            WM_QUERYENDSESSION => return Some(LRESULT(1)),
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    self.edit_next = None;
                    self.feed(Event::Cancel);
                    // Windows ends the process once this returns.
                    self.saver.finish();
                }
            }
            m if m == self.taskbar_created => {
                if let Err(e) = self.tray.add() {
                    log::error(format_args!("could not add the tray icon again: {e}"));
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn on_command(&mut self, command: Command) {
        match command {
            // Both copy the screen, so they wait for the menu to fade.
            Command::Capture | Command::Repeat => {
                self.after_menu = Some(command);
                // SAFETY: our own timer, killed when it fires.
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_AFTER_MENU, MENU_DELAY_MS, None);
                }
            }
            Command::Delay => {
                let length = self.load_settings().delay;
                self.start_delay(length);
            }
            Command::CancelDelay => self.cancel_delay(),
            Command::OpenEditor => self.open_editor(),
            Command::OpenSettings => {
                if let Err(e) = files::open_settings(self.hwnd) {
                    self.report("Could not open the settings file", e);
                }
            }
            // SAFETY: ends the message loop; `run` cleans up after it.
            Command::Exit => unsafe { PostQuitMessage(0) },
        }
    }

    fn load_settings(&mut self) -> Settings {
        match files::load_settings() {
            Ok(settings) => {
                self.settings_problem = None;
                settings
            }
            Err(e) => {
                let problem = e.to_string();
                if self.settings_problem.as_ref() != Some(&problem) {
                    log::warn(format_args!("{problem}; using the defaults"));
                    self.tray.notify("capta: settings not applied", &format!("{problem}. Using the defaults."), false);
                    self.settings_problem = Some(problem);
                }
                Settings::default()
            }
        }
    }

    fn start_capture(&mut self) {
        if self.capture.is_some() || self.menu_open {
            return;
        }
        // The hotkey during a countdown starts the capture now.
        if self.delay.take().is_some() {
            log::info("delayed capture started early");
        }
        match self.begin() {
            Ok(capture) => {
                self.capture = Some(capture);
                self.freeze();
            }
            Err(e) => self.report("Capture could not start", e),
        }
    }

    /// Everything needed for capture mode. On an error, whatever was set up
    /// is dropped again in reverse order, which removes the hook and overlay.
    fn begin(&mut self) -> Result<Capture, String> {
        let started = Instant::now();
        // The preview of the last capture must not be in this one.
        self.preview = None;
        let settings = self.load_settings();
        let cursor = screen::cursor_pos();
        let desktop = screen::virtual_desktop();
        let pointer = if settings.include_cursor { Pointer::take() } else { None };
        // Copying every monitor took 90-270 ms on a busy PC, so frozen mode
        // copies on a helper thread, from now, while the overlay appears, and
        // shows the picture once it is there (see `freeze`). That needs the
        // overlay kept out of screen copies; without that, copy first.
        let excluded = self.overlay_window.excluded_from_capture;
        let mut frozen = None;
        let mut freezing = None;
        if settings.capture == CaptureMode::Frozen {
            freezing = excluded.then(|| copy_in_background(desktop, started)).flatten();
            if freezing.is_none() {
                frozen = Some(screen::copy(desktop).map_err(|e| format!("copying the screen: {e}"))?);
            }
        }
        // The first lookup goes out now, so the detection thread works while
        // the overlay appears and the screen is frozen.
        let (double_click, double_click_reach) = screen::double_click();
        let options = Options {
            drag_threshold: screen::drag_threshold(),
            adjust: settings.adjust_region,
            double_click,
            double_click_reach,
        };
        let (session, first_look_up) = Session::start(desktop, &screen::screens(), cursor, options, started.elapsed());
        // Numbered now, so a capture that fails to start never shares its
        // number with the next one.
        self.captures += 1;
        let number = self.captures;
        if let LookUp::Element(p) = first_look_up {
            self.detection.look_up(number, p);
        }
        let view = session.view();
        let armed = watchdog::Armed::arm();
        let mut grab_ms = Vec::new();
        // Before the overlay is shown, a live copy cannot include it.
        let magnified = magnify(frozen.as_ref(), desktop, view.cursor, true, &mut grab_ms);
        let backdrop = frozen.as_ref().map_or(Backdrop::Live, Backdrop::Frozen);
        // The hooks go in first: once the overlay is visible, a key pressed at
        // once must already be the capture's, not the app's underneath. If
        // the overlay then fails, dropping the hook removes it.
        let hook = Hook::install(self.hwnd, cursor)?;
        let hooked_ms = ms_since(started);
        watchdog::beat();
        let overlay = Overlay::show(&self.overlay_window, desktop, backdrop, &view, magnified.as_ref())
            .map_err(|e| format!("showing the overlay: {e}"))?;
        watchdog::beat();
        let timer = Timer::start(self.hwnd, TIMER_CAPTURE, TICK_MS);
        if !excluded {
            log::warn("the overlay cannot be kept out of screen copies; the live magnifier shows black");
        }
        log::info(format_args!(
            "capture started: {:?}, desktop {} x {} at {}, {}; hook ready at {hooked_ms:.1} ms, overlay shown at {:.1} ms",
            settings.capture,
            desktop.width(),
            desktop.height(),
            desktop.left,
            desktop.top,
            ms_since(started)
        ));
        self.detection.warm_up();
        Ok(Capture {
            hook,
            timer,
            overlay,
            armed,
            session,
            desktop,
            frozen,
            freezing,
            pointer,
            delay: settings.delay,
            preview: settings.preview,
            started,
            grab_ms,
            number,
            stats: Stats::default(),
        })
    }

    /// Frozen mode, once the overlay is up: wait for the copy of every
    /// monitor and show that picture from now on. The overlay is kept out of
    /// the copy. Waiting here, before any input is handled, means a capture
    /// never ends without its picture.
    fn freeze(&mut self) {
        let Some(capture) = &mut self.capture else { return };
        let Some(freezing) = capture.freezing.take() else { return };
        let received = freezing.recv_timeout(FREEZE_TIMEOUT);
        watchdog::beat();
        match received {
            Ok(Ok(copy)) => {
                capture.frozen = Some(copy.picture);
                capture.overlay.repaint_all();
                log::info(format_args!(
                    "screen copied from {:.1} to {:.1} ms, frozen at {:.1} ms",
                    copy.began_ms,
                    copy.done_ms,
                    ms_since(capture.started)
                ));
                if let Err(e) = capture.redraw() {
                    self.finish(End::Cancelled);
                    self.report("Capture stopped", format!("drawing the overlay failed: {e}"));
                }
            }
            Ok(Err(e)) => {
                self.finish(End::Cancelled);
                self.report("Capture could not start", format!("copying the screen: {e}"));
            }
            Err(_) => {
                self.finish(End::Cancelled);
                self.report(
                    "Capture could not start",
                    format!("copying the screen took more than {} s", FREEZE_TIMEOUT.as_secs()),
                );
            }
        }
    }

    fn tick(&mut self) {
        self.feed(Event::Tick);
    }

    fn feed(&mut self, event: Event) {
        let Some(capture) = &mut self.capture else { return };
        watchdog::beat();
        let step = capture.session.handle(capture.started.elapsed(), event);
        self.act(step);
        // Tab, digits and Backspace are taken only while the toolbar needs
        // them; the hook reads this without waiting.
        if let Some(capture) = &self.capture {
            hook::want_keys(capture.session.wanted_keys());
        }
    }

    /// Carry out a step. A windows lookup is answered at once, and a pointer
    /// that Windows kept elsewhere is reported at once, each of which can lead
    /// to one more step.
    fn act(&mut self, mut step: Step) {
        // The session asks for windows at most once per answer, and a pointer
        // put back by Windows stays where it is, so a few rounds suffice; the
        // bound only guards against a bug looping here.
        for _ in 0..4 {
            let Some(capture) = &mut self.capture else { return };
            let (redraw, look_up, pointer) = match step {
                Step::End(end) => {
                    self.finish(end);
                    return;
                }
                Step::Carry { redraw, look_up, pointer } => (redraw, look_up, pointer),
            };
            let pointer_moved =
                pointer.map(|want| (want, screen::move_pointer(want))).filter(|(want, got)| want != got);
            if redraw && let Err(e) = capture.redraw() {
                self.finish(End::Cancelled);
                self.report("Capture stopped", format!("drawing the overlay failed: {e}"));
                return;
            }
            let now = capture.started.elapsed();
            step = match (look_up, pointer_moved) {
                (Some(LookUp::Windows(p)), _) => {
                    let started = Instant::now();
                    let windows = detection::windows_at(p);
                    capture.stats.windows_ms.push(ms_since(started));
                    capture.session.handle(now, Event::Found(windows))
                }
                (Some(LookUp::Element(p)), moved) => {
                    self.detection.look_up(capture.number, p);
                    match moved {
                        Some((_, got)) => capture.session.handle(now, Event::Moved(got)),
                        None => return,
                    }
                }
                (None, Some((_, got))) => capture.session.handle(now, Event::Moved(got)),
                (None, None) => return,
            };
        }
    }

    /// Hand the detection thread's answers to the capture they belong to.
    fn collect_found(&mut self) {
        // Always drain, so answers for an ended capture do not pile up.
        let found: Vec<Found> = self.detection.results().collect();
        for f in found {
            let Some(capture) = &mut self.capture else { return };
            if f.capture != capture.number {
                continue;
            }
            capture.stats.record(&f);
            self.feed(Event::Found(f.lookup));
        }
    }

    /// Leave capture mode, then act on how it ended.
    fn finish(&mut self, end: End) {
        let Some(mut capture) = self.capture.take() else { return };
        self.detection.forget();
        let level = capture.session.view().level;
        let stats = std::mem::take(&mut capture.stats);
        let (leftovers, frame_ms) = capture.close();
        log::info(format_args!(
            "capture ended: {end:?} ({}); frames {}; magnifier copies {}",
            level.map_or_else(|| "no highlight".to_owned(), |l| format!("{l:?}")),
            summary(&frame_ms),
            summary(&leftovers.grab_ms)
        ));
        log::info(format_args!(
            "lookups: first answer {}; full levels {}; windows {}",
            summary(&stats.first_ms),
            summary(&stats.full_ms),
            summary(&stats.windows_ms)
        ));
        match end {
            End::Take(area) | End::Edit(area) => {
                self.last_region = Some(area);
                if let Err(e) = self.take(area, &leftovers, matches!(end, End::Edit(_))) {
                    self.report("Capture failed", e);
                }
            }
            End::Cancelled | End::Suspending => {}
            End::Delay => self.start_delay(leftovers.delay),
            End::TimedOut => self.tray.notify(
                "capta: capture ended",
                &format!(
                    "Nothing happened for {} seconds, or the capture lasted {} minutes.",
                    capture::IDLE_LIMIT.as_secs(),
                    capture::CAPTURE_LIMIT.as_secs() / 60
                ),
                false,
            ),
            End::DisplayChanged => {
                self.tray.notify("capta: capture cancelled", "The monitor layout changed during the capture.", false);
            }
        }
        if let Some(open) = self.edit_next.take() {
            self.edit(open);
        }
    }

    /// Copy the last region again at once, without capture mode.
    fn repeat(&mut self) {
        if self.capture.is_some() || self.menu_open {
            return;
        }
        match capture::repeat(self.last_region, &screen::monitors()) {
            Ok(area) => {
                self.preview = None;
                let settings = self.load_settings();
                let pointer = if settings.include_cursor { Pointer::take() } else { None };
                let leftovers = Leftovers {
                    desktop: area,
                    frozen: None,
                    pointer,
                    delay: settings.delay,
                    preview: settings.preview,
                    grab_ms: Vec::new(),
                };
                log::info("repeating the last region");
                if let Err(e) = self.take(area, &leftovers, false) {
                    self.report("Repeat failed", e);
                }
            }
            Err(NoRepeat::NothingYet) => {
                log::info("nothing to repeat yet");
                self.tray.notify("capta: nothing to repeat", "No region has been captured since capta started.", false);
            }
            Err(NoRepeat::OffScreen) => {
                log::info("the last region is no longer on the monitors");
                self.tray.notify(
                    "capta: region not repeated",
                    "The last region is no longer wholly on the screens, which have changed since.",
                    false,
                );
            }
        }
    }

    /// Count down `length`, then start a capture. Any countdown already
    /// running starts again.
    fn start_delay(&mut self, length: Duration) {
        self.delay = None;
        let Some(seconds) = capture::seconds_left(length, Duration::ZERO) else { return self.start_capture() };
        match Countdown::show(screen::cursor_pos(), seconds) {
            Ok(window) => {
                let timer = Timer::start(self.hwnd, TIMER_COUNTDOWN, COUNTDOWN_TICK_MS);
                self.delay = Some(Delay { window, _timer: timer, started: Instant::now(), length });
                log::info(format_args!("delayed capture in {} s", length.as_secs()));
            }
            Err(e) => self.report("Delayed capture could not start", format!("showing the countdown: {e}")),
        }
    }

    fn cancel_delay(&mut self) {
        if self.delay.take().is_some() {
            log::info("delayed capture cancelled");
        }
    }

    fn count_down(&mut self) {
        let Some(delay) = &mut self.delay else { return };
        if let Some(seconds) = capture::seconds_left(delay.length, delay.started.elapsed()) {
            if let Err(e) = delay.window.set(seconds) {
                self.delay = None;
                self.report("Delayed capture stopped", format!("drawing the countdown failed: {e}"));
            }
            return;
        }
        // The tray menu's own loop would hold the capture's input; wait for
        // the menu to close and fade.
        let fading = self.menu_closed.is_some_and(|t| t.elapsed() < Duration::from_millis(MENU_DELAY_MS.into()));
        if self.menu_open || fading {
            return;
        }
        self.delay = None;
        self.start_capture();
    }

    /// Open what the user most likely wants to edit: the capture that is on
    /// the clipboard, taken just now or copied from the editor, else what a
    /// running editor shows, else whatever image is on the clipboard.
    fn open_editor(&mut self) {
        if self.capture.is_some() {
            return;
        }
        let copied = self.last.as_mut().filter(|last| last.sequence == clipboard::sequence());
        let open = match copied {
            Some(Last { id: Some(id), .. }) => Open::Capture(*id),
            Some(last) => {
                // Still being saved.
                last.edit = true;
                return;
            }
            None => match clipboard::capture() {
                Some(id) => Open::Capture(id),
                None if editor::is_running() => Open::Nothing,
                None => Open::Clipboard,
            },
        };
        self.edit(open);
    }

    fn edit(&mut self, open: Open) {
        if self.capture.is_some() {
            // The editor's window would be in the shot.
            self.edit_next = Some(open);
            return;
        }
        self.preview = None;
        if let Err(e) = editor::show(open) {
            self.report("The editor could not be opened", e);
        }
    }

    fn on_saved(&mut self, saved: Saved) {
        let Saved { id, small, after, took } = saved;
        let last = self.last.take_if(|last| last.sequence == after.sequence);
        let edit = after.edit || last.is_some_and(|last| last.edit);
        match &id {
            Ok(id) => {
                log::info(format_args!("saved to the library in {} ms", took.as_millis()));
                if last.is_some() {
                    self.last = Some(Last { sequence: after.sequence, id: Some(*id), edit: false });
                }
            }
            Err(e) => {
                log::error(format_args!("a capture was not saved: {e}"));
                if after.sequence == 0 {
                    self.tray.notify("capta: capture lost", &format!("It was neither copied nor saved. {e}"), true);
                    return;
                }
                self.tray.notify("capta: capture copied but not saved", &format!("It is on the clipboard. {e}"), true);
            }
        }
        if edit {
            self.edit(id.map_or(Open::Clipboard, Open::Capture));
        } else if let Ok(id) = id
            && !after.preview.is_zero()
            && self.capture.is_none()
        {
            self.preview = None;
            match Preview::show(after.near, &small) {
                Ok(window) => {
                    let timer = Timer::start(self.hwnd, TIMER_PREVIEW, PREVIEW_TICK_MS);
                    self.preview = Some(Previewed { window, _timer: timer, id, until: Instant::now() + after.preview });
                }
                Err(e) => log::warn(format_args!("could not show the preview: {e}")),
            }
        }
    }

    fn preview_clicked(&mut self, right: bool) {
        let Some(preview) = self.preview.take() else { return };
        if !right && !preview.window.closes_at(screen::cursor_pos()) {
            self.edit(Open::Capture(preview.id));
        }
    }

    /// Copy `area`, then hand it to the storage thread, also if another
    /// program kept the clipboard to itself. With `edit`, it opens in the
    /// editor once it is saved.
    fn take(&mut self, area: Rect, leftovers: &Leftovers, edit: bool) -> Result<(), String> {
        let started = Instant::now();
        let mut image = if let Some(frozen) = &leftovers.frozen {
            frozen.crop(leftovers.desktop.top_left(), area).ok_or("the region is empty")?
        } else {
            // The overlay, if there was one, was hidden just before.
            screen::wait_for_frames();
            screen::copy(area).map_err(|e| format!("copying the screen: {e}"))?
        };
        if let Some(pointer) = &leftovers.pointer
            && let Err(e) = pointer.draw_into(&mut image, area.top_left())
        {
            log::warn(format_args!("could not draw the mouse pointer: {e}"));
        }
        let near = area.center();
        let mut after = After { edit, near, preview: Duration::ZERO, sequence: 0 };
        let copied = clipboard::copy_image(self.hwnd, &image, None);
        if copied.is_ok() {
            log::info(format_args!(
                "copied {} x {} at {}, {} to the clipboard in {:.1} ms",
                area.width(),
                area.height(),
                area.left,
                area.top,
                ms_since(started)
            ));
            let sequence = clipboard::sequence();
            self.last = Some(Last { sequence, id: None, edit });
            after = After { preview: leftovers.preview, sequence, ..after };
        }
        self.saver.save(image, window::source_at(near), after);
        copied.map_err(|e| format!("copying to the clipboard: {e}. The capture is only in the library"))
    }

    /// Log a failure and show it, since a tray app has nowhere else to say it.
    fn report(&self, what: &str, why: impl Display) {
        log::error(format_args!("{what}: {why}"));
        self.tray.notify(&format!("capta: {what}"), &format!("{why}. Details are in capta.log."), true);
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if self.capture.is_some() {
            self.finish(End::Cancelled);
        }
    }
}

/// Capture mode. Dropping it leaves capture mode: the field order is the
/// order things are undone, so clicks and keys work again first.
struct Capture {
    hook: Hook,
    timer: Timer,
    overlay: Overlay,
    armed: watchdog::Armed,
    session: Session,
    desktop: Rect,
    /// The picture of every monitor in frozen mode, once taken.
    frozen: Option<Image>,
    /// Frozen mode, with the picture still being copied.
    freezing: Option<Receiver<Result<ScreenCopy, String>>>,
    pointer: Option<Pointer>,
    /// The countdown length for a delay asked for during this capture.
    delay: Duration,
    /// How long to show the preview afterwards.
    preview: Duration,
    started: Instant,
    grab_ms: Vec<f64>,
    number: u64,
    stats: Stats,
}

/// A delayed capture counting down. Dropping it cancels it.
struct Delay {
    window: Countdown,
    /// Kept for its `Drop`, which stops it.
    _timer: Timer,
    started: Instant,
    length: Duration,
}

/// The last capture that was copied.
#[derive(Clone, Copy)]
struct Last {
    /// The clipboard's number once it was on it. While that is unchanged, so
    /// is the clipboard.
    sequence: u32,
    /// Its place in the library, once it is saved.
    id: Option<CaptureId>,
    /// Open it in the editor as soon as it is saved.
    edit: bool,
}

/// The preview of the last capture. Dropping it takes it off the screen.
struct Previewed {
    window: Preview,
    /// Kept for its `Drop`, which stops it.
    _timer: Timer,
    id: CaptureId,
    until: Instant,
}

/// Lookup times for the log, in milliseconds.
#[derive(Default)]
struct Stats {
    /// From taking a point to its first answer, leaf or full.
    first_ms: Vec<f64>,
    /// From taking a point to its full levels.
    full_ms: Vec<f64>,
    /// Windows looked up on the UI thread, as a fallback or for a click.
    windows_ms: Vec<f64>,
    /// The point of the last leaf answer, whose full answer is not a first.
    leaf_at: Option<Point>,
}

impl Stats {
    fn record(&mut self, f: &Found) {
        let ms = f.took.as_secs_f64() * 1000.0;
        match f.lookup.stage {
            Stage::Leaf => {
                self.first_ms.push(ms);
                self.leaf_at = Some(f.lookup.at);
            }
            Stage::Final => {
                if self.leaf_at.take() != Some(f.lookup.at) {
                    self.first_ms.push(ms);
                }
                self.full_ms.push(ms);
            }
            Stage::Windows => {}
        }
    }
}

/// What a finished capture still needs after capture mode is gone.
struct Leftovers {
    desktop: Rect,
    frozen: Option<Image>,
    pointer: Option<Pointer>,
    delay: Duration,
    preview: Duration,
    grab_ms: Vec<f64>,
}

impl Capture {
    fn redraw(&mut self) -> windows::core::Result<()> {
        let view = self.session.view();
        let live_ok = self.overlay.excluded_from_capture;
        let magnified = magnify(self.frozen.as_ref(), self.desktop, view.cursor, live_ok, &mut self.grab_ms);
        let backdrop = self.frozen.as_ref().map_or(Backdrop::Live, Backdrop::Frozen);
        self.overlay.draw(backdrop, &view, magnified.as_ref())
    }

    /// Remove the hooks, the timer and the overlay, in that order.
    fn close(self) -> (Leftovers, Vec<f64>) {
        let Capture { hook, timer, mut overlay, armed, desktop, frozen, pointer, delay, preview, grab_ms, .. } = self;
        drop(hook);
        drop(timer);
        let frame_ms = std::mem::take(&mut overlay.frame_ms);
        drop(overlay);
        drop(armed);
        (Leftovers { desktop, frozen, pointer, delay, preview, grab_ms }, frame_ms)
    }
}

/// A copy of every monitor, with when it began and ended, in milliseconds
/// since the capture started.
struct ScreenCopy {
    picture: Image,
    began_ms: f64,
    done_ms: f64,
}

/// Copy `desktop` on a thread of its own. `None` when the thread cannot
/// start.
fn copy_in_background(desktop: Rect, started: Instant) -> Option<Receiver<Result<ScreenCopy, String>>> {
    let (tx, rx) = mpsc::channel();
    let spawned = thread::Builder::new().name("freeze".into()).spawn(move || {
        let began_ms = ms_since(started);
        let copied = screen::copy(desktop)
            .map(|picture| ScreenCopy { picture, began_ms, done_ms: ms_since(started) })
            .map_err(|e| e.to_string());
        // The capture may be over already; then the picture is dropped.
        let _ = tx.send(copied);
    });
    match spawned {
        Ok(_) => Some(rx),
        Err(e) => {
            log::warn(format_args!("could not start the copying thread, so the overlay waits for the copy: {e}"));
            None
        }
    }
}

/// The pixels around the cursor for the magnifier. In live mode they are
/// copied from the screen, which is only safe while the overlay is kept out
/// of screen copies; otherwise the magnifier would show itself.
fn magnify(
    frozen: Option<&Image>,
    desktop: Rect,
    cursor: capta_core::geom::Point,
    live_ok: bool,
    grab_ms: &mut Vec<f64>,
) -> Option<Image> {
    let source = magnifier_source(cursor);
    match frozen {
        Some(f) => f.crop(desktop.top_left(), source),
        None if live_ok => {
            let started = Instant::now();
            let image = screen::copy(source).ok();
            grab_ms.push(ms_since(started));
            image
        }
        None => None,
    }
}

/// A repeating timer for the life of this value.
struct Timer {
    hwnd: HWND,
    id: usize,
}

impl Timer {
    fn start(hwnd: HWND, id: usize, every_ms: u32) -> Timer {
        // SAFETY: a timer on our own window; killed in Drop.
        unsafe {
            SetTimer(Some(hwnd), id, every_ms, None);
        }
        Timer { hwnd, id }
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        // SAFETY: our own timer.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), self.id);
        }
    }
}

fn ms_since(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// "n=42 median 1.2 ms, p95 3.4 ms, max 5.6 ms", for the log.
fn summary(ms: &[f64]) -> String {
    if ms.is_empty() {
        return "n=0".into();
    }
    let mut sorted = ms.to_vec();
    sorted.sort_by(f64::total_cmp);
    let at = |q: usize| sorted[(sorted.len() - 1) * q / 100];
    format!("n={} median {:.1} ms, p95 {:.1} ms, max {:.1} ms", sorted.len(), at(50), at(95), at(100))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_reports_order_statistics() {
        assert_eq!(summary(&[]), "n=0");
        let ms: Vec<f64> = (1..=100).rev().map(f64::from).collect();
        assert_eq!(summary(&ms), "n=100 median 50.0 ms, p95 95.0 ms, max 100.0 ms");
    }
}
