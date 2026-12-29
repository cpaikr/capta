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

use crate::hotkeys;
use crate::messages::TIMER_UPDATES;
use crate::updates::Updates;
use capta_core::capture::{self, End, Event, LookUp, NoRepeat, Options, Session, Step};
use capta_core::geom::{Point, Rect};
use capta_core::highlight::Stage;
use capta_core::image::{Backdrop, Image};
use capta_core::input::button_event;
use capta_core::marks::magnifier_source;
use capta_core::settings::{CaptureMode, Settings};
use capta_editor::Open;
use capta_editor::language::{self, Language, tr};
use capta_editor::library::CaptureId;
use capta_editor::tr_format;
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DispatchMessageW, GetMessageW, KillTimer, MSG, PBT_APMSUSPEND, PostQuitMessage,
    RegisterWindowMessageW, SetTimer, TranslateMessage, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_HOTKEY, WM_LBUTTONUP,
    WM_POWERBROADCAST, WM_RBUTTONUP, WM_TIMER, WS_EX_TOOLWINDOW,
};
use windows::core::{Error, w};

use crate::countdown::Countdown;
use crate::detection::{self, Detection, Found};
use crate::hook::{self, Hook};
use crate::messages::{
    TIMER_AFTER_MENU, TIMER_CAPTURE, TIMER_COUNTDOWN, TIMER_PREVIEW, WM_APP_BUTTON, WM_APP_COUNTDOWN_CLICKED,
    WM_APP_FOUND, WM_APP_KEY, WM_APP_MOVE, WM_APP_PREVIEW_CLICKED, WM_APP_SAVED, WM_APP_TRAY, WM_APP_WHEEL, post,
    send_to,
};
use crate::messages::{TIMER_SCROLL, WM_APP_SCROLL};
use crate::overlay::{Overlay, OverlayWindow, create_window};
use crate::preview::Preview;
use crate::saver::{After, Saved, Saver};
use crate::screen::{self, Pointer};
use crate::scrolling::Scroll;
use crate::tray::{self, Command, Tray};
use crate::{clipboard, editor, files, log, watchdog, window};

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

/// Run the tray app until Exit.
pub fn run() -> Result<(), Error> {
    // Never shown. A top-level window, because only those receive broadcasts
    // such as the taskbar restarting.
    let hwnd = create_window(w!("capta.tray"), Some(control_proc), w!("capta"), WS_EX_TOOLWINDOW, Rect::default())?;
    send_to(hwnd);
    let detection = Detection::start().map_err(|e| Error::new(E_FAIL, e.to_string()))?;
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
    log::info("capta stopped");
    Ok(())
}

unsafe extern "system" fn control_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_APP_TRAY {
        // The low word holds the mouse message.
        let event = lparam.0.cast_unsigned() & 0xFFFF;
        if event == WM_LBUTTONUP as usize || event == WM_RBUTTONUP as usize {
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
            post(msg, wparam, lparam);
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
        if app.capture.is_some() || app.scroll.is_some() {
            return None;
        }
        app.menu_open = true;
        Some((app.delay.is_some(), app.tray.active, app.updates.available()))
    });
    let Some((counting_down, active, version)) = may_open else { return };
    let chosen = tray::show_menu(hwnd, counting_down, active, version.as_deref());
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
    updates: Updates,
    update_timer: Timer,
    overlay_window: OverlayWindow,
    detection: Detection,
    /// Captures begun so far; numbers each one, so a late answer from the
    /// detection thread is never applied to the next capture.
    captures: u64,
    capture: Option<Capture>,
    scroll: Option<Scroll>,
    delay: Option<Delay>,
    menu_open: bool,
    /// When the tray menu last closed; it takes a moment to fade.
    menu_closed: Option<Instant>,
    /// A command chosen from the tray menu, waiting for the menu to fade.
    after_menu: Option<(Command, Timer)>,
    /// The last area taken, for repeating it. Kept in memory only.
    last_region: Option<Rect>,
    saver: Saver,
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
        // SAFETY: registering a message name has no preconditions.
        TASKBAR_CREATED.store(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }, Ordering::Relaxed);
        // There may be no taskbar yet, for example while signing in. It says
        // when it is there, and the icon is added then.
        if let Err(e) = tray.add() {
            log::warn(format_args!("could not add the tray icon: {e}"));
        }
        let library = files::library_dir().map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        let saver = Saver::start(library).map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        let mut app = App {
            hwnd,
            tray,
            updates: Updates::new(),
            update_timer: Timer::start(hwnd, TIMER_UPDATES, 1000),
            overlay_window,
            detection,
            captures: 0,
            capture: None,
            scroll: None,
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
        let keys = app.load_settings().shortcuts;
        let mut taken = Vec::new();
        for (slot, key) in app.tray.active.iter_mut().zip(keys) {
            if let Some(key) = key {
                if hotkeys::bind(hwnd, key) {
                    *slot = Some(key);
                } else {
                    taken.push(key.to_string());
                }
            }
        }
        app.tray.update_tip();
        if !taken.is_empty() {
            app.tray.notify(
                tr("capta: hotkey unavailable", "capta: 단축키 사용 불가"),
                &format!(
                    "{} — {}",
                    taken.join(", "),
                    tr(
                        "Open Settings from the tray to change shortcuts or check Print Screen.",
                        "트레이의 설정에서 단축키를 바꾸거나 Print Screen 설정을 확인하세요."
                    )
                ),
                true,
            );
        }
        Ok(app)
    }

    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_HOTKEY => match hotkeys::action(self.tray.active, wparam.0) {
                Some(0) => self.start_capture(),
                Some(1) => self.repeat(),
                Some(2) => self.open_editor(),
                _ => {}
            },
            crate::messages::WM_APP_SETTINGS => {
                let result = hotkeys::commit(self.hwnd, &mut self.tray.active);
                self.tray.update_tip();
                return Some(result);
            }
            crate::messages::WM_APP_LANGUAGE => {
                language::set(if wparam.0 == 1 { Language::Korean } else { Language::English });
                self.tray.update_tip();
            }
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
            WM_APP_SCROLL => {
                if let Some(done) = self.scroll.as_ref().and_then(|s| s.action(wparam, lparam)) {
                    self.end_scroll(done);
                }
            }
            WM_TIMER if wparam.0 == TIMER_UPDATES => {
                if self.capture.is_none()
                    && self.scroll.is_none()
                    && self.delay.is_none()
                    && !self.menu_open
                    && self.after_menu.is_none()
                {
                    self.updates.tick(&self.tray);
                    self.update_timer.reset(self.updates.interval_ms());
                }
            }
            WM_TIMER if wparam.0 == TIMER_SCROLL => self.scroll_tick(),
            WM_TIMER if wparam.0 == TIMER_CAPTURE => self.feed(Event::Tick),
            // One-shot: dropping the timer stops it.
            WM_TIMER if wparam.0 == TIMER_AFTER_MENU => match self.after_menu.take().map(|(command, _)| command) {
                Some(Command::Capture) => self.start_capture(),
                Some(Command::Repeat) => self.repeat(),
                _ => {}
            },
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
            WM_POWERBROADCAST if wparam.0 == PBT_APMSUSPEND as usize => self.feed(Event::Cancel),
            WM_ENDSESSION if wparam.0 != 0 => {
                self.edit_next = None;
                self.feed(Event::Cancel);
                // Windows ends the process once this returns.
                self.saver.finish();
            }
            m if m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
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
                // First, or dropping an old timer would stop the new one.
                self.after_menu = None;
                self.after_menu = Some((command, Timer::start(self.hwnd, TIMER_AFTER_MENU, MENU_DELAY_MS)));
            }
            Command::Delay => {
                let length = self.load_settings().delay;
                self.start_delay(length);
            }
            Command::CancelDelay => self.cancel_delay(),
            Command::OpenEditor => self.open_editor(),
            Command::CheckUpdates => {
                self.updates.check(true);
                self.update_timer.reset(self.updates.interval_ms());
            }
            Command::Releases => self.updates.guide(),
            Command::Settings => self.edit(Open::Settings),
            Command::OpenSettings => {
                if let Err(e) = files::open_settings(self.hwnd) {
                    self.report(tr("Could not open the settings file", "설정 파일을 열지 못했습니다"), e);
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
            Err(problem) => {
                if self.settings_problem.as_ref() != Some(&problem) {
                    log::warn(format_args!("{problem}; using the defaults"));
                    self.tray.notify(
                        tr("capta: settings not applied", "capta: 설정 적용 실패"),
                        &tr_format!("{problem}. Using the defaults.", "{problem}. 기본 설정을 사용합니다."),
                        false,
                    );
                    self.settings_problem = Some(problem);
                }
                Settings::default()
            }
        }
    }

    fn start_capture(&mut self) {
        if self.scroll.is_some() || self.capture.is_some() || self.menu_open {
            return;
        }
        // The hotkey during a countdown starts the capture now.
        if self.delay.take().is_some() {
            log::info("delayed capture started early");
        }
        match self.begin() {
            Ok(capture) => self.capture = Some(capture),
            Err(e) => self.report(tr("Capture could not start", "캡처를 시작하지 못했습니다"), e),
        }
    }

    /// Everything needed for capture mode. On an error, whatever was set up
    /// is dropped again, which removes the hook and overlay.
    fn begin(&mut self) -> Result<Capture, String> {
        let started = Instant::now();
        // The preview of the last capture must not be in this one.
        self.preview = None;
        let settings = self.load_settings();
        let cursor = screen::cursor_pos();
        let desktop = screen::virtual_desktop();
        let pointer = if settings.include_cursor { Pointer::take() } else { None };
        // Copying every monitor is slow (see ARCHITECTURE.md), so frozen mode does
        // it on a helper thread while the overlay appears. That needs the overlay
        // kept out of screen copies; without that, copy first.
        let excluded = self.overlay_window.excluded_from_capture;
        let mut frozen = None;
        let mut freezing = None;
        if settings.capture == CaptureMode::Frozen {
            freezing = excluded.then(|| copy_in_background(desktop, started)).flatten();
            if freezing.is_none() {
                frozen = Some(
                    screen::copy(desktop)
                        .map_err(|e| tr_format!("copying the screen: {e}", "화면을 복사하지 못했습니다. {e}"))?,
                );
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
        let session = Session::start(desktop, &screen::screens(), cursor, options, started.elapsed());
        // Numbered now, so a capture that fails to start never shares its
        // number with the next one.
        self.captures += 1;
        let view = session.view();
        self.detection.look_up(self.captures, view.cursor);
        let armed = watchdog::Armed::arm();
        let mut grab_ms = Vec::new();
        // Before the overlay is shown, a live copy cannot include it.
        let magnified = magnify(frozen.as_ref(), desktop, view.cursor, true, &mut grab_ms);
        let backdrop = frozen.as_ref().map_or(Backdrop::Live, Backdrop::Frozen);
        // The hooks go in first: once the overlay is visible, a key pressed at
        // once must already be the capture's, not the app's underneath. If
        // the overlay then fails, dropping the hook removes it.
        let hook = Hook::install(cursor)?;
        let hooked_ms = ms_since(started);
        watchdog::beat();
        let overlay = Overlay::show(&self.overlay_window, desktop, backdrop, &view, magnified.as_ref())
            .map_err(|e| tr_format!("showing the overlay: {e}", "캡처 화면을 표시하지 못했습니다. {e}"))?;
        watchdog::beat();
        let timer = Timer::start(self.hwnd, TIMER_CAPTURE, TICK_MS);
        if !excluded {
            log::warn("the overlay cannot be kept out of screen copies; the live magnifier shows black");
        }
        log::info(format_args!(
            "capture started: {:?}, desktop {desktop:?}; hook ready at {hooked_ms:.1} ms, overlay shown at {:.1} ms",
            settings.capture,
            ms_since(started)
        ));
        self.detection.warm_up();
        let mut capture = Capture {
            hook,
            timer,
            overlay,
            armed,
            session,
            rest: Leftovers { desktop, frozen, pointer, settings, grab_ms },
            started,
            stats: Stats::default(),
        };
        if let Some(freezing) = freezing {
            capture.freeze(&freezing)?;
        }
        Ok(capture)
    }

    fn feed(&mut self, event: Event) {
        if matches!(event, Event::Cancel | Event::DisplayChanged) {
            self.end_scroll(false);
        }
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
                self.report(
                    tr("Capture stopped", "캡처 중단"),
                    tr_format!("drawing the overlay failed: {e}", "캡처 화면을 그리지 못했습니다. {e}"),
                );
                return;
            }
            let now = capture.started.elapsed();
            if let Some(LookUp::Element(p)) = look_up {
                self.detection.look_up(self.captures, p);
            }
            step = match (look_up, pointer_moved) {
                (Some(LookUp::Windows(p)), _) => {
                    let started = Instant::now();
                    let (windows, _) = detection::windows_at(p);
                    capture.stats.windows_ms.push(ms_since(started));
                    capture.session.handle(now, Event::Found(windows))
                }
                (_, Some((_, got))) => capture.session.handle(now, Event::Moved(got)),
                (_, None) => return,
            };
        }
    }

    /// Hand the detection thread's answers to the capture they belong to.
    fn collect_found(&mut self) {
        // Always drain, so answers for an ended capture do not pile up.
        while let Some(f) = self.detection.result() {
            if let Some(capture) = &mut self.capture
                && f.capture == self.captures
            {
                capture.stats.record(&f);
                self.feed(Event::Found(f.lookup));
            }
        }
    }

    /// Leave capture mode, then act on how it ended.
    fn finish(&mut self, end: End) {
        let Some(mut capture) = self.capture.take() else { return };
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
                    self.report(tr("Capture failed", "캡처 실패"), e);
                }
            }
            End::Scroll(area, mode) => {
                let preview = leftovers.settings.preview;
                drop(leftovers);
                match Scroll::start(self.hwnd, area, mode, preview) {
                    Ok(scroll) => self.scroll = Some(scroll),
                    Err(e) => self.report(tr("Could not start scrolling capture", "스크롤 캡처 시작 실패"), e),
                }
            }
            End::Cancelled => {}
            End::Delay => self.start_delay(leftovers.settings.delay),
            End::TimedOut => self.tray.notify(
                tr("capta: capture ended", "capta: 캡처 종료"),
                &{
                    let seconds = capture::IDLE_LIMIT.as_secs();
                    let minutes = capture::CAPTURE_LIMIT.as_secs() / 60;
                    tr_format!(
                        "Nothing happened for {seconds} seconds, or the capture lasted {minutes} minutes.",
                        "{seconds}초 동안 입력이 없었거나 캡처 시간이 {minutes}분을 넘었습니다."
                    )
                },
                false,
            ),
            End::DisplayChanged => {
                self.tray.notify(
                    tr("capta: capture cancelled", "capta: 캡처 취소"),
                    tr("The monitor layout changed during the capture.", "캡처 도중 모니터 배치가 변경되었습니다."),
                    false,
                );
            }
        }
        if let Some(open) = self.edit_next.take() {
            self.edit(open);
        }
    }

    /// Copy the last region again at once, without capture mode.
    fn repeat(&mut self) {
        if self.scroll.is_some() || self.capture.is_some() || self.menu_open {
            return;
        }
        let monitors: Vec<Rect> = screen::screens().into_iter().map(|s| s.rect).collect();
        match capture::repeat(self.last_region, &monitors) {
            Ok(area) => {
                self.preview = None;
                let settings = self.load_settings();
                let pointer = if settings.include_cursor { Pointer::take() } else { None };
                let leftovers = Leftovers { desktop: area, frozen: None, pointer, settings, grab_ms: Vec::new() };
                log::info("repeating the last region");
                if let Err(e) = self.take(area, &leftovers, false) {
                    self.report(tr("Repeat failed", "같은 영역 캡처 실패"), e);
                }
            }
            Err(NoRepeat::NothingYet) => {
                log::info("nothing to repeat yet");
                self.tray.notify(
                    tr("capta: nothing to repeat", "capta: 다시 캡처할 영역 없음"),
                    tr(
                        "No region has been captured since capta started.",
                        "capta를 실행한 뒤 아직 캡처한 영역이 없습니다.",
                    ),
                    false,
                );
            }
            Err(NoRepeat::OffScreen) => {
                log::info("the last region is no longer on the monitors");
                self.tray.notify(
                    tr("capta: region not repeated", "capta: 같은 영역 캡처 불가"),
                    tr(
                        "Part of the last region is not on any screen.",
                        "마지막 캡처 영역의 일부가 화면을 벗어났습니다.",
                    ),
                    false,
                );
            }
        }
    }

    /// Count down `length`, then start a capture.
    fn start_delay(&mut self, length: Duration) {
        match Countdown::show(screen::cursor_pos(), length.as_secs()) {
            Ok(window) => {
                let timer = Timer::start(self.hwnd, TIMER_COUNTDOWN, COUNTDOWN_TICK_MS);
                self.delay = Some(Delay { window, _timer: timer, started: Instant::now(), length });
                log::info(format_args!("delayed capture in {} s", length.as_secs()));
            }
            Err(e) => self.report(
                tr("Delayed capture could not start", "예약 캡처를 시작하지 못했습니다"),
                tr_format!("showing the countdown: {e}", "남은 시간을 표시하지 못했습니다. {e}"),
            ),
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
                self.report(
                    tr("Delayed capture stopped", "예약 캡처 중단"),
                    tr_format!("drawing the countdown failed: {e}", "남은 시간을 표시하지 못했습니다. {e}"),
                );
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
        if self.scroll.is_some() || self.capture.is_some() {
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
        if self.scroll.is_some() || self.capture.is_some() {
            // The editor's window would be in the shot.
            self.edit_next = Some(open);
            return;
        }
        self.preview = None;
        if let Err(e) = editor::show(open) {
            self.report(tr("The editor could not be opened", "편집기를 열지 못했습니다"), e);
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
                    self.tray.notify(
                        tr("capta: capture lost", "capta: 캡처 실패"),
                        &tr_format!(
                            "It was neither copied nor saved. {e}",
                            "캡처를 복사하거나 저장하지 못했습니다. {e}"
                        ),
                        true,
                    );
                    return;
                }
                self.tray.notify(
                    tr("capta: capture copied but not saved", "capta: 복사 성공, 저장 실패"),
                    &tr_format!("It is on the clipboard. {e}", "캡처는 클립보드에 있습니다. {e}"),
                    true,
                );
            }
        }
        if edit {
            self.edit(id.map_or(Open::Clipboard, Open::Capture));
        } else if let Ok(id) = id
            && !after.preview.is_zero()
            && self.capture.is_none()
            && self.scroll.is_none()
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

    fn scroll_tick(&mut self) {
        let Some(scroll) = &mut self.scroll else { return };
        if scroll.expired() {
            self.end_scroll(false);
            self.tray.notify("capta", tr("Scrolling capture timed out.", "스크롤 캡처 시간이 초과되었습니다."), false);
            return;
        }
        match scroll.tick() {
            Ok(true) => self.end_scroll(true),
            Ok(false) => {}
            Err(e) => {
                self.end_scroll(false);
                self.report(tr("Scrolling capture failed", "스크롤 캡처 실패"), e);
            }
        }
    }

    fn end_scroll(&mut self, done: bool) {
        let Some(scroll) = self.scroll.take() else { return };
        if done {
            let (area, preview) = (scroll.area, scroll.preview);
            let result = scroll.finish().map_err(|e| e.to_string()).and_then(|image| {
                self.last_region = Some(area);
                self.publish(image, area, preview, false, Instant::now())
            });
            if let Err(e) = result {
                self.report(tr("Capture failed", "캡처 실패"), e);
            }
        } else {
            drop(scroll);
        }
        if let Some(open) = self.edit_next.take() {
            self.edit(open);
        }
    }

    /// Copy the selected area and hand it to the storage thread.
    fn take(&mut self, area: Rect, leftovers: &Leftovers, edit: bool) -> Result<(), String> {
        let started = Instant::now();
        let mut image = if let Some(frozen) = &leftovers.frozen {
            frozen
                .crop(leftovers.desktop.top_left(), area)
                .ok_or(tr("the region is empty", "캡처 영역이 비어 있습니다"))?
        } else {
            // The overlay, if there was one, was hidden just before.
            screen::wait_for_frames();
            screen::copy(area).map_err(|e| tr_format!("copying the screen: {e}", "화면을 복사하지 못했습니다. {e}"))?
        };
        if let Some(pointer) = &leftovers.pointer
            && let Err(e) = pointer.draw_into(&mut image, area.top_left())
        {
            log::warn(format_args!("could not draw the mouse pointer: {e}"));
        }
        self.publish(image, area, leftovers.settings.preview, edit, started)
    }

    fn publish(
        &mut self,
        image: Image,
        area: Rect,
        preview: Duration,
        edit: bool,
        started: Instant,
    ) -> Result<(), String> {
        let near = area.center();
        let mut after = After { language: language::current(), edit, near, preview: Duration::ZERO, sequence: 0 };
        let copied = clipboard::copy_image(self.hwnd, &image, None);
        if copied.is_ok() {
            log::info(format_args!("copied {area:?} to the clipboard in {:.1} ms", ms_since(started)));
            let sequence = clipboard::sequence();
            self.last = Some(Last { sequence, id: None, edit });
            after = After { preview, sequence, ..after };
        }
        self.saver.save(image, window::source_at(near), after);
        copied.map_err(|e| {
            tr_format!(
                "copying to the clipboard: {e}. The capture is only in the library",
                "클립보드에 복사하지 못했습니다. 캡처는 보관함에만 있습니다. {e}"
            )
        })
    }

    /// Log a failure and show it, since a tray app has nowhere else to say it.
    fn report(&self, what: &str, why: impl Display) {
        log::error(format_args!("{what}: {why}"));
        self.tray.notify(
            &format!("capta: {what}"),
            &tr_format!("{why}. Details are in capta.log.", "{why}. 자세한 내용은 capta.log를 확인하세요."),
            true,
        );
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.finish(End::Cancelled);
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
    rest: Leftovers,
    started: Instant,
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
    /// The picture of every monitor in frozen mode, once taken.
    frozen: Option<Image>,
    pointer: Option<Pointer>,
    settings: Settings,
    grab_ms: Vec<f64>,
}

impl Capture {
    fn redraw(&mut self) -> windows::core::Result<()> {
        let view = self.session.view();
        let live_ok = self.overlay.excluded_from_capture;
        let rest = &mut self.rest;
        let magnified = magnify(rest.frozen.as_ref(), rest.desktop, view.cursor, live_ok, &mut rest.grab_ms);
        let backdrop = rest.frozen.as_ref().map_or(Backdrop::Live, Backdrop::Frozen);
        self.overlay.draw(backdrop, &view, magnified.as_ref())
    }

    /// Frozen mode, once the overlay is up: wait for the copy of every
    /// monitor and show that picture from now on. The overlay is kept out of
    /// the copy. Waiting here, before any input is handled, means a capture
    /// never ends without its picture.
    fn freeze(&mut self, freezing: &Receiver<Result<ScreenCopy, String>>) -> Result<(), String> {
        let received = freezing.recv_timeout(FREEZE_TIMEOUT);
        watchdog::beat();
        let copy = received
            .map_err(|_| {
                format!(
                    "{} {} s",
                    tr("copying the screen took more than", "화면 복사 시간 초과"),
                    FREEZE_TIMEOUT.as_secs()
                )
            })?
            .map_err(|e| tr_format!("copying the screen: {e}", "화면을 복사하지 못했습니다. {e}"))?;
        self.rest.frozen = Some(copy.picture);
        self.overlay.repaint_all();
        log::info(format_args!(
            "screen copied from {:.1} to {:.1} ms, frozen at {:.1} ms",
            copy.began_ms,
            copy.done_ms,
            ms_since(self.started)
        ));
        self.redraw().map_err(|e| tr_format!("drawing the overlay failed: {e}", "캡처 화면을 그리지 못했습니다. {e}"))
    }

    /// Remove the hooks, the timer and the overlay, in that order.
    fn close(self) -> (Leftovers, Vec<f64>) {
        let Capture { hook, timer, mut overlay, armed, rest, .. } = self;
        drop(hook);
        drop(timer);
        let frame_ms = std::mem::take(&mut overlay.frame_ms);
        drop(overlay);
        drop(armed);
        (rest, frame_ms)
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
        let timer = Timer { hwnd, id };
        timer.reset(every_ms);
        timer
    }

    fn reset(&self, every_ms: u32) {
        // SAFETY: a timer on our own window, replaced by ID and killed in Drop.
        unsafe {
            SetTimer(Some(self.hwnd), self.id, every_ms, None);
        }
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
