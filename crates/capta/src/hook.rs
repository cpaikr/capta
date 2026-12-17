//! The low-level mouse hook that swallows clicks during capture.
//!
//! The overlay lets input through, so without this hook a drag would also
//! select text or move windows in the app underneath. The hook runs on its own
//! thread with its own message loop, so painting on the UI thread never delays
//! the system's mouse. Its callback never waits: it reads and writes atomics,
//! calls `PostMessageW` and returns. Which input it swallows is decided by
//! `capta_core::input::Filter`.
//!
//! When capture ends while a swallowed button is still held, the hook stays
//! for up to [`DRAIN_LIMIT_MS`] to swallow that button's release too, because
//! an app that never saw the press may act on a lone release (a lone right
//! release opens a context menu, a lone X release goes back a page). It lets
//! everything else through meanwhile.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use capta_core::geom::Point;
use capta_core::input::{Button, Filter, Input, Verdict};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, PostMessageW,
    PostQuitMessage, PostThreadMessageW, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx, WH_MOUSE_LL, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WM_TIMER, WM_XBUTTONDOWN, WM_XBUTTONUP, XBUTTON1,
};

use crate::messages::{WM_APP_BUTTON, WM_APP_HOOK_DRAIN, WM_APP_MOVE, WM_APP_WHEEL};

/// How long the UI thread waits for the hook to be installed.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(2);
/// After capture, the longest the hook waits for owed releases.
const DRAIN_LIMIT_MS: u32 = 3000;

/// The window that receives the hook's messages.
static TARGET: AtomicIsize = AtomicIsize::new(0);
/// The newest cursor point, packed by [`pack`].
static LATEST: AtomicU64 = AtomicU64::new(0);
/// A move message is on its way, so the next move need not post another.
static MOVE_PENDING: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// These live on the hook thread, which is the only thread calling the
    /// hook, so they need no locks.
    static FILTER: Cell<Filter> = Cell::new(Filter::default());
    /// Capture is over; see [`Filter::drain`].
    static DRAINING: Cell<bool> = const { Cell::new(false) };
}

// A point travels in one LPARAM, which is only wide enough on 64-bit Windows.
const _: () = assert!(size_of::<isize>() == 8);

#[expect(clippy::cast_sign_loss, reason = "bit-for-bit packing of signed coordinates")]
fn pack(p: Point) -> u64 {
    (u64::from(p.x as u32) << 32) | u64::from(p.y as u32)
}

#[expect(clippy::cast_possible_truncation, clippy::cast_possible_wrap, reason = "inverse of pack")]
fn unpack(v: u64) -> Point {
    Point::new((v >> 32) as u32 as i32, v as u32 as i32)
}

#[expect(
    clippy::cast_possible_wrap,
    clippy::cast_possible_truncation,
    reason = "bit-for-bit; isize is 64 bits wide, asserted above"
)]
fn point_lparam(p: Point) -> LPARAM {
    LPARAM(pack(p) as isize)
}

/// The newest cursor point the hook saw. Also re-arms the move message, so call
/// it when handling `WM_APP_MOVE`.
pub fn latest_point() -> Point {
    MOVE_PENDING.store(false, Ordering::Release);
    unpack(LATEST.load(Ordering::Acquire))
}

const BUTTONS: [Button; 5] = [Button::Left, Button::Right, Button::Middle, Button::X1, Button::X2];

/// Read a `WM_APP_BUTTON` message: which button, whether it went down, and
/// where.
pub fn decode_button(wparam: WPARAM, lparam: LPARAM) -> Option<(Button, bool, Point)> {
    let button = *BUTTONS.get(wparam.0 >> 1)?;
    #[expect(clippy::cast_sign_loss, reason = "bit-for-bit, see pack")]
    let point = unpack(lparam.0 as u64);
    Some((button, wparam.0 & 1 == 1, point))
}

fn encode_button(button: Button, down: bool) -> WPARAM {
    let index = BUTTONS.iter().position(|b| *b == button).unwrap_or(0);
    WPARAM((index << 1) | usize::from(down))
}

#[expect(clippy::cast_sign_loss, reason = "bit-for-bit; decode_wheel undoes it")]
fn encode_wheel(delta: i32) -> WPARAM {
    WPARAM(delta as isize as usize)
}

/// Read a `WM_APP_WHEEL` message: how far the wheel turned, positive away
/// from the person.
#[expect(clippy::cast_possible_truncation, clippy::cast_possible_wrap, reason = "inverse of encode_wheel")]
pub fn decode_wheel(wparam: WPARAM) -> i32 {
    wparam.0 as isize as i32
}

fn classify(message: u32, info: &MSLLHOOKSTRUCT) -> Input {
    let x_button = || if (info.mouseData >> 16) as u16 == XBUTTON1 { Button::X1 } else { Button::X2 };
    match message {
        WM_MOUSEMOVE => Input::Move,
        // The high word is the signed distance turned.
        WM_MOUSEWHEEL => Input::Wheel(i32::from(((info.mouseData >> 16) as u16).cast_signed())),
        WM_MOUSEHWHEEL => Input::SideWheel,
        WM_LBUTTONDOWN => Input::Down(Button::Left),
        WM_LBUTTONUP => Input::Up(Button::Left),
        WM_RBUTTONDOWN => Input::Down(Button::Right),
        WM_RBUTTONUP => Input::Up(Button::Right),
        WM_MBUTTONDOWN => Input::Down(Button::Middle),
        WM_MBUTTONUP => Input::Up(Button::Middle),
        WM_XBUTTONDOWN => Input::Down(x_button()),
        WM_XBUTTONUP => Input::Up(x_button()),
        _ => Input::Other,
    }
}

fn post(message: u32, wparam: WPARAM, lparam: LPARAM) {
    let target = HWND(TARGET.load(Ordering::Relaxed) as *mut _);
    // SAFETY: posting never waits. If the queue is full the message is lost,
    // and a lost move is replaced by the next one.
    let _ = unsafe { PostMessageW(Some(target), message, wparam, lparam) };
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    #[expect(clippy::cast_possible_wrap, reason = "HC_ACTION is 0")]
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_MOUSE_LL with HC_ACTION, lParam points to an
        // MSLLHOOKSTRUCT that lives for this call.
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        #[expect(clippy::cast_possible_truncation, reason = "mouse messages fit in u32")]
        let input = classify(wparam.0 as u32, info);
        let draining = DRAINING.get();
        let verdict = FILTER.with(|f| {
            let mut filter = f.get();
            let verdict = if draining { filter.drain(input) } else { filter.decide(input) };
            f.set(filter);
            if draining && !filter.holding() {
                // SAFETY: only sets this thread's quit flag; never waits.
                unsafe { PostQuitMessage(0) };
            }
            verdict
        });
        let at = Point::new(info.pt.x, info.pt.y);
        match verdict {
            Verdict::Pass => {}
            Verdict::Moved => {
                LATEST.store(pack(at), Ordering::Release);
                if !MOVE_PENDING.swap(true, Ordering::AcqRel) {
                    post(WM_APP_MOVE, WPARAM(0), LPARAM(0));
                }
            }
            Verdict::Swallow { report } => {
                if report {
                    match input {
                        Input::Down(button) | Input::Up(button) => {
                            let down = matches!(input, Input::Down(_));
                            post(WM_APP_BUTTON, encode_button(button, down), point_lparam(at));
                        }
                        Input::Wheel(delta) => post(WM_APP_WHEEL, encode_wheel(delta), LPARAM(0)),
                        Input::Move | Input::SideWheel | Input::Other => {}
                    }
                }
                return LRESULT(1);
            }
        }
    }
    // SAFETY: passing the event on, with the arguments we were given.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// The installed hook. Dropping it tells the hook thread to stop swallowing;
/// the thread unhooks itself as soon as no release is owed, within
/// [`DRAIN_LIMIT_MS`]. It is not joined, so a held button never delays the UI
/// thread.
pub struct Hook {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl Hook {
    /// Install the hook, sending its messages to `target`. `start` is the
    /// cursor point to report until the first move.
    pub fn install(target: HWND, start: Point) -> Result<Hook, String> {
        TARGET.store(target.0 as isize, Ordering::Relaxed);
        LATEST.store(pack(start), Ordering::Release);
        MOVE_PENDING.store(false, Ordering::Release);
        // Set when the UI thread stops waiting. A hook thread that gets going
        // after that must remove its hook at once, or clicks stay swallowed
        // with nobody listening.
        let abandoned = Arc::new(AtomicBool::new(false));
        let gave_up = Arc::clone(&abandoned);
        let (tx, rx) = mpsc::channel();
        let join = thread::Builder::new()
            .name("mouse-hook".into())
            .spawn(move || run_hook_thread(&tx, &gave_up))
            .map_err(|e| format!("could not start the hook thread: {e}"))?;
        match rx.recv_timeout(INSTALL_TIMEOUT) {
            Ok(Ok(thread_id)) => Ok(Hook { thread_id, join: Some(join) }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                abandoned.store(true, Ordering::SeqCst);
                // The id may have arrived just now: stop that thread's loop too.
                if let Ok(Ok(thread_id)) = rx.try_recv() {
                    drop(Hook { thread_id, join: Some(join) });
                }
                Err(format!("the mouse hook was not ready within {} s", INSTALL_TIMEOUT.as_secs()))
            }
        }
    }
}

fn run_hook_thread(tx: &mpsc::Sender<Result<u32, String>>, gave_up: &AtomicBool) {
    let mut msg = MSG::default();
    // SAFETY: plain Win32 calls on this thread with valid out pointers. The
    // hook is removed on every path out of this function.
    unsafe {
        // Windows silently removes a low-level hook that keeps missing its
        // time limit, so do not let a busy PC starve this thread.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        // Make sure this thread has a message queue before handing out its id.
        let _ = PeekMessageW(&raw mut msg, None, 0, 0, PM_NOREMOVE);
        let module = GetModuleHandleW(None).ok().map(Into::into);
        match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0) {
            Ok(hook) => {
                FILTER.with(|f| f.set(Filter::default()));
                // Send first, then check: either the installer gets our id after
                // it gave up and stops us, or we see its flag (SeqCst on both).
                let delivered = tx.send(Ok(GetCurrentThreadId())).is_ok();
                if delivered && !gave_up.load(Ordering::SeqCst) {
                    while GetMessageW(&raw mut msg, None, 0, 0).0 > 0 {
                        if msg.message == WM_APP_HOOK_DRAIN {
                            DRAINING.set(true);
                            if !FILTER.get().holding() {
                                break;
                            }
                            // A thread timer: its WM_TIMER ends the loop below.
                            SetTimer(None, 0, DRAIN_LIMIT_MS, None);
                        } else if msg.message == WM_TIMER {
                            break;
                        }
                    }
                }
                let _ = UnhookWindowsHookEx(hook);
            }
            Err(e) => {
                let _ = tx.send(Err(format!("SetWindowsHookExW failed: {e}")));
            }
        }
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        // SAFETY: posting to the hook thread's queue never waits.
        let posted = unsafe { PostThreadMessageW(self.thread_id, WM_APP_HOOK_DRAIN, WPARAM(0), LPARAM(0)) };
        if posted.is_err() {
            // The thread has already ended, or its queue is unusable: wait
            // for it, since nothing else would end it.
            // SAFETY: as above.
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_round_trip_including_negative_ones() {
        for p in [Point::new(0, 0), Point::new(-1920, -1080), Point::new(5119, -1), Point::new(i32::MIN, i32::MAX)] {
            assert_eq!(unpack(pack(p)), p);
        }
    }

    #[test]
    fn buttons_round_trip() {
        let at = Point::new(-7, 9);
        for button in BUTTONS {
            for down in [false, true] {
                assert_eq!(decode_button(encode_button(button, down), point_lparam(at)), Some((button, down, at)));
            }
        }
        assert_eq!(decode_button(WPARAM(99), LPARAM(0)), None);
    }

    #[test]
    fn wheel_distances_round_trip() {
        for delta in [120, -120, 7, -360, i32::from(i16::MIN)] {
            assert_eq!(decode_wheel(encode_wheel(delta)), delta);
        }
    }

    #[test]
    fn x_buttons_are_told_apart() {
        let info = |data: u32| MSLLHOOKSTRUCT { mouseData: data << 16, ..Default::default() };
        assert_eq!(classify(WM_XBUTTONDOWN, &info(1)), Input::Down(Button::X1));
        assert_eq!(classify(WM_XBUTTONUP, &info(2)), Input::Up(Button::X2));
        assert_eq!(classify(WM_MOUSEHWHEEL, &info(0)), Input::SideWheel);
        assert_eq!(classify(WM_MOUSEWHEEL, &info(0xFF88)), Input::Wheel(-120));
        assert_eq!(classify(WM_MOUSEWHEEL, &info(240)), Input::Wheel(240));
        assert_eq!(classify(0x0999, &info(0)), Input::Other);
    }
}
