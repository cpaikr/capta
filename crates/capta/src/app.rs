//! The tray process: a hidden window that receives the hotkey, tray and hook
//! messages, turns them into capture events and carries out the result.
//!
//! Messages are handled in the window procedure, not the message loop, because
//! the tray menu's modal loop dispatches them too.

use std::cell::RefCell;
use std::fmt::Display;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use capta_core::capture::{End, Event, LookUp, Session, Step};
use capta_core::geom::{Point, Rect};
use capta_core::highlight::Stage;
use capta_core::image::{Backdrop, Image};
use capta_core::input::button_event;
use capta_core::marks::magnifier_source;
use capta_core::settings::{CaptureMode, Settings};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_ESCAPE, VK_F12,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer, MSG, PBT_APMSUSPEND,
    PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetTimer, TranslateMessage,
    WM_DISPLAYCHANGE, WM_ENDSESSION, WM_HOTKEY, WM_LBUTTONUP, WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_RBUTTONUP,
    WM_TIMER, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{Error, w};

use crate::detection::{self, Detection, Found};
use crate::hook::{self, Hook};
use crate::messages::{
    HOTKEY_CAPTURE, HOTKEY_ESC, TIMER_CAPTURE, TIMER_MENU_CAPTURE, WM_APP_BUTTON, WM_APP_FOUND, WM_APP_MOVE,
    WM_APP_TRAY, WM_APP_WHEEL,
};
use crate::overlay::{Overlay, OverlayWindow};
use crate::screen::{self, Pointer};
use crate::tray::{self, Command, Tray};
use crate::{clipboard, files, log, watchdog};

pub const HOTKEY_TEXT: &str = "Ctrl+Alt+F12";
/// Checks the time limit and keeps the watchdog fed while the mouse is still.
const TICK_MS: u32 = 50;
/// Lets the tray menu fade before a capture chosen from it freezes the screen.
const MENU_DELAY_MS: u32 = 200;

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
        let Ok(mut app) = cell.try_borrow_mut() else { return false };
        let Some(app) = app.as_mut() else { return false };
        if app.capture.is_some() {
            return false;
        }
        app.menu_open = true;
        true
    });
    if !may_open {
        return;
    }
    let chosen = tray::show_menu(hwnd);
    APP.with(|cell| {
        if let Ok(mut app) = cell.try_borrow_mut()
            && let Some(app) = app.as_mut()
        {
            app.menu_open = false;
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
    menu_open: bool,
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
        let app = App {
            hwnd,
            tray,
            overlay_window,
            taskbar_created,
            detection,
            captures: 0,
            capture: None,
            menu_open: false,
            settings_problem: None,
        };
        // Electron apps expose their elements only once asked, so ask early.
        app.detection.warm_up();
        let modifiers = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        // SAFETY: registers a hotkey for our own window; Windows removes it when
        // the window is destroyed.
        if let Err(e) = unsafe { RegisterHotKey(Some(hwnd), HOTKEY_CAPTURE, modifiers, u32::from(VK_F12.0)) } {
            log::error(format_args!("could not register {HOTKEY_TEXT}: {e}"));
            app.tray.notify(
                "capta: hotkey unavailable",
                &format!("{HOTKEY_TEXT} is used by another program. Capture from the tray menu instead."),
                true,
            );
        }
        Ok(app)
    }

    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_HOTKEY => match i32::try_from(wparam.0) {
                Ok(HOTKEY_CAPTURE) => self.start_capture(),
                Ok(HOTKEY_ESC) => self.feed(Event::Cancel),
                _ => {}
            },
            WM_APP_MOVE => self.feed(Event::Moved(hook::latest_point())),
            WM_APP_WHEEL => self.feed(Event::Wheel(hook::decode_wheel(wparam))),
            WM_APP_FOUND => self.collect_found(),
            WM_APP_BUTTON => {
                if let Some((button, down, at)) = hook::decode_button(wparam, lparam)
                    && let Some(event) = button_event(button, down, at)
                {
                    self.feed(event);
                }
            }
            WM_TIMER if wparam.0 == TIMER_CAPTURE => self.tick(),
            WM_TIMER if wparam.0 == TIMER_MENU_CAPTURE => {
                // SAFETY: our own one-shot timer.
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_MENU_CAPTURE);
                }
                self.start_capture();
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
                    self.feed(Event::Cancel);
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
            Command::Capture => {
                // SAFETY: our own timer, killed when it fires.
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_MENU_CAPTURE, MENU_DELAY_MS, None);
                }
            }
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
        match self.begin() {
            Ok(capture) => {
                let freeze = capture.freeze_pending;
                self.capture = Some(capture);
                if freeze {
                    self.freeze();
                }
            }
            Err(e) => self.report("Capture could not start", e),
        }
    }

    /// Everything needed for capture mode. On an error, whatever was set up
    /// is dropped again in reverse order, which removes the hook and overlay.
    fn begin(&mut self) -> Result<Capture, String> {
        let started = Instant::now();
        let settings = self.load_settings();
        let cursor = screen::cursor_pos();
        let desktop = screen::virtual_desktop();
        let pointer = if settings.include_cursor { Pointer::take() } else { None };
        // Copying every monitor took 90-270 ms on a busy PC, so frozen mode
        // shows the overlay first and freezes right after (see `freeze`). That
        // needs the overlay kept out of screen copies; without that, copy
        // first.
        let excluded = self.overlay_window.excluded_from_capture;
        let frozen = if settings.capture == CaptureMode::Frozen && !excluded {
            Some(screen::copy(desktop).map_err(|e| format!("copying the screen: {e}"))?)
        } else {
            None
        };
        // The first lookup goes out now, so the detection thread works while
        // the overlay appears and the screen is frozen.
        let (session, first_look_up) = Session::start(desktop, cursor, screen::drag_threshold(), started.elapsed());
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
        let overlay = Overlay::show(&self.overlay_window, desktop, backdrop, &view, magnified.as_ref())
            .map_err(|e| format!("showing the overlay: {e}"))?;
        let shown_ms = ms_since(started);
        watchdog::beat();
        let hook = Hook::install(self.hwnd, cursor)?;
        watchdog::beat();
        let esc = HotKey::register(self.hwnd, HOTKEY_ESC, HOT_KEY_MODIFIERS(MOD_NOREPEAT.0), u32::from(VK_ESCAPE.0));
        if esc.is_none() {
            log::warn("Esc is taken by another program; right-click cancels the capture");
        }
        let timer = Timer::start(self.hwnd, TIMER_CAPTURE, TICK_MS);
        if !excluded {
            log::warn("the overlay cannot be kept out of screen copies; the live magnifier shows black");
        }
        log::info(format_args!(
            "capture started: {:?}, desktop {} x {} at {}, {}; overlay shown at {shown_ms:.1} ms, hook ready at {:.1} ms",
            settings.capture,
            desktop.width(),
            desktop.height(),
            desktop.left,
            desktop.top,
            ms_since(started)
        ));
        let freeze_pending = settings.capture == CaptureMode::Frozen && frozen.is_none();
        self.detection.warm_up();
        Ok(Capture {
            hook,
            esc,
            timer,
            overlay,
            armed,
            session,
            desktop,
            frozen,
            freeze_pending,
            pointer,
            started,
            grab_ms,
            number,
            stats: Stats::default(),
        })
    }

    /// Frozen mode, once the overlay is up: copy every monitor and show that
    /// picture from now on. The overlay is kept out of the copy.
    fn freeze(&mut self) {
        let Some(capture) = &mut self.capture else { return };
        capture.freeze_pending = false;
        let copied = screen::copy(capture.desktop);
        watchdog::beat();
        match copied {
            Ok(picture) => {
                capture.frozen = Some(picture);
                capture.overlay.repaint_all();
                log::info(format_args!("screen frozen at {:.1} ms", ms_since(capture.started)));
                if let Err(e) = capture.redraw() {
                    self.finish(End::Cancelled);
                    self.report("Capture stopped", format!("drawing the overlay failed: {e}"));
                }
            }
            Err(e) => {
                self.finish(End::Cancelled);
                self.report("Capture could not start", format!("copying the screen: {e}"));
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
    }

    /// Carry out a step. A windows lookup is answered at once, which can
    /// lead to one more step.
    fn act(&mut self, mut step: Step) {
        // The session asks for windows at most once per answer, so two rounds
        // suffice; the bound only guards against a bug looping here.
        for _ in 0..4 {
            let Some(capture) = &mut self.capture else { return };
            let (redraw, look_up) = match step {
                Step::End(end) => {
                    self.finish(end);
                    return;
                }
                Step::Carry { redraw, look_up } => (redraw, look_up),
            };
            if redraw && let Err(e) = capture.redraw() {
                self.finish(End::Cancelled);
                self.report("Capture stopped", format!("drawing the overlay failed: {e}"));
                return;
            }
            match look_up {
                None => return,
                Some(LookUp::Element(p)) => {
                    self.detection.look_up(capture.number, p);
                    return;
                }
                Some(LookUp::Windows(p)) => {
                    let started = Instant::now();
                    let windows = detection::windows_at(p);
                    capture.stats.windows_ms.push(ms_since(started));
                    step = capture.session.handle(capture.started.elapsed(), Event::Found(windows));
                }
            }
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
            End::Take(area) => {
                if let Err(e) = self.take(area, &leftovers) {
                    self.report("Capture failed", e);
                }
            }
            End::Cancelled | End::Suspending => {}
            End::TimedOut => self.tray.notify(
                "capta: capture ended",
                &format!("No region was chosen within {} seconds.", capta_core::capture::CAPTURE_LIMIT.as_secs()),
                false,
            ),
            End::DisplayChanged => {
                self.tray.notify("capta: capture cancelled", "The monitor layout changed during the capture.", false);
            }
        }
    }

    fn take(&self, area: Rect, leftovers: &Leftovers) -> Result<(), String> {
        let started = Instant::now();
        let mut image = if let Some(frozen) = &leftovers.frozen {
            frozen.crop(leftovers.desktop.top_left(), area).ok_or("the region is empty")?
        } else {
            // SAFETY: waits for the compositor to show a frame without the
            // overlay, which was destroyed just before.
            unsafe {
                let _ = DwmFlush();
            }
            screen::copy(area).map_err(|e| format!("copying the screen: {e}"))?
        };
        if let Some(pointer) = &leftovers.pointer
            && let Err(e) = pointer.draw_into(&mut image, area.top_left())
        {
            log::warn(format_args!("could not draw the mouse pointer: {e}"));
        }
        clipboard::copy_image(self.hwnd, &image).map_err(|e| format!("copying to the clipboard: {e}"))?;
        log::info(format_args!(
            "copied {} x {} at {}, {} to the clipboard in {:.1} ms",
            area.width(),
            area.height(),
            area.left,
            area.top,
            ms_since(started)
        ));
        Ok(())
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
/// order things are undone, so clicks work again first.
struct Capture {
    hook: Hook,
    esc: Option<HotKey>,
    timer: Timer,
    overlay: Overlay,
    armed: watchdog::Armed,
    session: Session,
    desktop: Rect,
    /// The picture of every monitor in frozen mode, once taken.
    frozen: Option<Image>,
    /// Frozen mode, but the picture is still to be taken.
    freeze_pending: bool,
    pointer: Option<Pointer>,
    started: Instant,
    grab_ms: Vec<f64>,
    number: u64,
    stats: Stats,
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

    /// Remove the hook, Esc, the timer and the overlay, in that order.
    fn close(self) -> (Leftovers, Vec<f64>) {
        let Capture { hook, esc, timer, mut overlay, armed, desktop, frozen, pointer, grab_ms, .. } = self;
        drop(hook);
        drop(esc);
        drop(timer);
        let frame_ms = std::mem::take(&mut overlay.frame_ms);
        drop(overlay);
        drop(armed);
        (Leftovers { desktop, frozen, pointer, grab_ms }, frame_ms)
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

/// A hotkey registered for the life of this value.
struct HotKey {
    hwnd: HWND,
    id: i32,
}

impl HotKey {
    fn register(hwnd: HWND, id: i32, modifiers: HOT_KEY_MODIFIERS, key: u32) -> Option<HotKey> {
        // SAFETY: registers a hotkey for our own window; undone in Drop.
        unsafe { RegisterHotKey(Some(hwnd), id, modifiers, key) }.ok()?;
        Some(HotKey { hwnd, id })
    }
}

impl Drop for HotKey {
    fn drop(&mut self) {
        // SAFETY: our own registration.
        unsafe {
            let _ = UnregisterHotKey(Some(self.hwnd), self.id);
        }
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
