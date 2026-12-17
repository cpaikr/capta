//! snap-prototype: does UI Automation element detection stay responsive while a
//! full-screen capture overlay is up? See README.md.

mod canvas;
mod capture;
mod detect;
mod geom;
mod hook;
mod overlay;
mod selftest;
mod worker;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_ESCAPE, VK_F12,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::detect::{Detection, detect_hwnd_only};
use crate::geom::{Rect, Selection, Stage};
use crate::hook::{HookGuard, MouseCmd};
use crate::overlay::Overlay;
use crate::worker::Worker;

pub const HOTKEY_TEXT: &str = "Ctrl+Alt+F12";
const HOTKEY_START: i32 = 1;
const HOTKEY_ESC: i32 = 2;
const TIMER_TICK: usize = 1;
const TICK_MS: u32 = 50;
/// Capture mode ends by itself after this long.
const CAPTURE_LIMIT: Duration = Duration::from_secs(60);
/// If UIA has not answered for the current point after this long, show the HWND
/// result instead (the UIA answer still replaces it when it arrives).
const UIA_FALLBACK_AFTER: Duration = Duration::from_millis(250);
/// Last-resort watchdog: if the overlay is still up this long, the UI thread is
/// presumed stuck and the process exits, which removes the hook and overlay.
const HARD_LIMIT: Duration = Duration::from_secs(65);

static EPOCH: OnceLock<Instant> = OnceLock::new();
/// `now_ms()` when the overlay was shown, 0 when hidden.
static OVERLAY_SINCE_MS: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// Tell the hard watchdog whether the overlay is up.
pub fn mark_overlay_shown(shown: bool) {
    OVERLAY_SINCE_MS.store(if shown { now_ms() } else { 0 }, Ordering::Release);
}

fn spawn_hard_watchdog() {
    now_ms();
    thread::Builder::new()
        .name("watchdog".into())
        .spawn(|| {
            loop {
                thread::sleep(Duration::from_millis(500));
                let since = OVERLAY_SINCE_MS.load(Ordering::Acquire);
                if since != 0 && now_ms().saturating_sub(since) > HARD_LIMIT.as_millis() as u64 {
                    // No logging first (a console write can block) and no ExitProcess
                    // (DLL detach can deadlock): terminate, which drops hook and overlay.
                    unsafe {
                        let _ = TerminateProcess(GetCurrentProcess(), 3);
                    }
                }
            }
        })
        .expect("spawn watchdog");
}

fn main() {
    unsafe {
        if let Err(e) = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) {
            eprintln!("warning: could not enable per-monitor DPI awareness v2: {e}");
        }
    }
    spawn_hard_watchdog();
    let code = match std::env::args().nth(1).as_deref() {
        None => run_interactive(),
        Some("--selftest") => selftest::run(),
        Some(_) => {
            eprintln!("usage: snap-prototype [--selftest]");
            2
        }
    };
    std::process::exit(code);
}

fn run_interactive() -> i32 {
    let overlay = match Overlay::create() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("error: cannot create overlay window: {e}");
            return 1;
        }
    };
    let hwnd = overlay.hwnd;
    if let Err(e) = unsafe { RegisterHotKey(Some(hwnd), HOTKEY_START, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_F12.0 as u32) } {
        eprintln!("error: could not register hotkey {HOTKEY_TEXT} (another app probably owns it): {e}");
        return 1;
    }
    if !overlay.excluded_from_capture {
        eprintln!("note: WDA_EXCLUDEFROMCAPTURE unavailable; the overlay is hidden before copying instead");
    }
    println!("snap-prototype ready. {HOTKEY_TEXT}: capture mode. Ctrl+C in this console: quit.");
    let worker = Worker::start(hwnd);
    worker.request_prewarm();
    let mut app = App { overlay, worker, session: None };
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if !app.handle(&msg) {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    0
}

struct Session {
    /// Dropping it removes the mouse hook.
    _hook: HookGuard,
    esc_registered: bool,
    started: Instant,
    sel: Selection,
    latest: (i32, i32),
    status: Status,
    /// Point for which the HWND-only fallback was already shown.
    fallback_at: Option<(i32, i32)>,
    /// Since when a submitted point has been waiting with no result arriving at
    /// all. Timed here rather than in the worker, so a stall anywhere (leaf query,
    /// ancestor walk, pre-warm) triggers the HWND fallback.
    waiting_since: Option<Instant>,
}

#[derive(Default)]
struct Status {
    uia_ms: f64,
    total_ms: f64,
    uia_slow: bool,
    hit_overlay: bool,
}

struct App {
    overlay: Overlay,
    worker: Worker,
    session: Option<Session>,
}

impl App {
    /// Returns true if the message was handled here.
    fn handle(&mut self, msg: &MSG) -> bool {
        match msg.message {
            WM_HOTKEY => match msg.wParam.0 as i32 {
                HOTKEY_START => self.start_capture(),
                HOTKEY_ESC => {
                    self.end_capture();
                }
                _ => {}
            },
            hook::WM_APP_MOVE => {
                let (x, y) = hook::latest_point();
                if let Some(s) = &mut self.session {
                    s.latest = (x, y);
                    s.waiting_since.get_or_insert_with(Instant::now);
                    self.worker.submit(x, y);
                }
            }
            hook::WM_APP_MOUSE => match MouseCmd::decode(msg.wParam.0, msg.lParam.0) {
                Some(MouseCmd::Commit) => self.commit(),
                Some(MouseCmd::Cancel) => {
                    self.end_capture();
                }
                Some(MouseCmd::Wheel(delta)) => {
                    if let Some(s) = &mut self.session {
                        let changed = if delta > 0 { s.sel.step_out() } else { s.sel.step_in() };
                        if changed {
                            self.repaint();
                        }
                    }
                }
                None => {}
            },
            worker::WM_APP_RESULT => {
                // Always drain, even if capture already ended.
                let results: Vec<Detection> = self.worker.results().collect();
                for d in results {
                    self.apply(d);
                }
            }
            worker::WM_APP_WARMED => {}
            WM_TIMER if msg.wParam.0 == TIMER_TICK => self.tick(),
            overlay::WM_APP_DISPLAY => {
                if self.session.is_some() {
                    eprintln!("display configuration changed; capture cancelled");
                    self.end_capture();
                }
            }
            _ => return false,
        }
        true
    }

    fn start_capture(&mut self) {
        if self.session.is_some() {
            return;
        }
        let hwnd = self.overlay.hwnd;
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        if let Err(e) = self.overlay.show() {
            eprintln!("error: cannot show overlay: {e}");
            self.overlay.hide();
            return;
        }
        mark_overlay_shown(true);
        let hook = match HookGuard::install(hwnd, (p.x, p.y)) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("error: {e}");
                self.overlay.hide();
                mark_overlay_shown(false);
                return;
            }
        };
        let esc_registered = unsafe { RegisterHotKey(Some(hwnd), HOTKEY_ESC, MOD_NOREPEAT, VK_ESCAPE.0 as u32) }.is_ok();
        if !esc_registered {
            eprintln!("warning: Esc could not be registered; use right click to cancel");
        }
        unsafe {
            SetTimer(Some(hwnd), TIMER_TICK, TICK_MS, None);
        }
        self.session = Some(Session {
            _hook: hook,
            esc_registered,
            started: Instant::now(),
            sel: Selection::default(),
            latest: (p.x, p.y),
            status: Status::default(),
            fallback_at: None,
            waiting_since: Some(Instant::now()),
        });
        self.worker.submit(p.x, p.y);
        self.worker.request_prewarm();
    }

    /// Leave capture mode: unhook, release Esc, hide the overlay. Returns the
    /// selection that was active. Safe to call when not capturing.
    fn end_capture(&mut self) -> Option<Rect> {
        let s = self.session.take()?;
        let hwnd = self.overlay.hwnd;
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_TICK);
            if s.esc_registered {
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ESC);
            }
        }
        let rect = s.sel.current().map(|l| l.rect);
        drop(s);
        self.overlay.hide();
        mark_overlay_shown(false);
        rect
    }

    fn commit(&mut self) {
        let Some(r) = self.end_capture() else { return };
        match capture_after_hide(r).and_then(|p| capture::copy_to_clipboard(self.overlay.hwnd, &p)) {
            Ok(()) => println!("copied {} x {} px at ({}, {}) to the clipboard", r.width(), r.height(), r.left, r.top),
            Err(e) => eprintln!("error: copy failed: {e}"),
        }
    }

    fn apply(&mut self, d: Detection) {
        let Some(s) = &mut self.session else { return };
        let current = (d.x, d.y) == s.latest;
        s.waiting_since = if current { None } else { Some(Instant::now()) };
        if !current && s.fallback_at == Some(s.latest) {
            // A late answer for an older point must not replace the fallback already
            // shown for the newest one (a click would copy the wrong element).
            return;
        }
        if current {
            s.fallback_at = None;
        }
        s.sel.update(d.levels, if d.is_final { Stage::Final } else { Stage::Leaf });
        s.status = Status { uia_ms: d.uia_ms, total_ms: d.total_ms, uia_slow: false, hit_overlay: d.hit_overlay };
        self.repaint();
    }

    fn tick(&mut self) {
        let Some(s) = &mut self.session else { return };
        if s.started.elapsed() >= CAPTURE_LIMIT {
            self.end_capture(); // clean up before logging: a console write can block
            eprintln!("capture mode ended by the {} s watchdog", CAPTURE_LIMIT.as_secs());
            return;
        }
        let slow = s.waiting_since.is_some_and(|t| t.elapsed() >= UIA_FALLBACK_AFTER);
        if slow && s.fallback_at != Some(s.latest) {
            s.fallback_at = Some(s.latest);
            s.sel.update(detect_hwnd_only(s.latest.0, s.latest.1), Stage::Fallback);
            s.status = Status { uia_slow: true, ..Status::default() };
            self.repaint();
        }
    }

    fn repaint(&mut self) {
        let Some(s) = &self.session else { return };
        let res = match s.sel.current() {
            Some(l) => {
                let (pos, len) = s.sel.position();
                let latency = if s.status.uia_slow {
                    format!("UIA > {} ms", UIA_FALLBACK_AFTER.as_millis())
                } else {
                    format!("{:.1} ms (total {:.1})", s.status.uia_ms, s.status.total_ms)
                };
                let warn = if s.status.hit_overlay { "  [hit overlay]" } else { "" };
                let text = format!(
                    "{} x {}   {}   {}   {}   level {}/{}{}",
                    l.rect.width(),
                    l.rect.height(),
                    l.kind,
                    latency,
                    l.source.label(),
                    pos,
                    len,
                    warn
                );
                self.overlay.set_highlight(Some((l.rect, &text)))
            }
            None => self.overlay.set_highlight(None),
        };
        if let Err(e) = res {
            eprintln!("warning: overlay paint failed: {e}");
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.end_capture();
    }
}

/// The overlay must already be hidden. Waits for the compositor to present a frame
/// without it, then copies the pixels.
pub fn capture_after_hide(r: Rect) -> windows::core::Result<capture::Pixels> {
    unsafe {
        let _ = DwmFlush();
    }
    capture::capture_screen(r)
}
