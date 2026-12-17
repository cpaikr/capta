//! Low-level mouse hook for capture mode.
//!
//! The overlay is click-through (WS_EX_TRANSPARENT), so mouse input would reach the
//! app underneath. The hook swallows buttons and wheel while capture mode is on and
//! forwards them to the UI thread as posted messages. It runs on its own thread with
//! its own message loop so that painting on the UI thread can never delay the
//! system mouse. The callback only touches atomics and calls `PostMessageW`; it
//! never waits on a lock, the UI thread or UI Automation.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Posted to the overlay when the cursor moved; read the point with [`latest_point`].
pub const WM_APP_MOVE: u32 = WM_APP + 1;
/// Posted to the overlay for a swallowed click/wheel. wParam = [`MouseCmd::code`],
/// lParam = wheel delta.
pub const WM_APP_MOUSE: u32 = WM_APP + 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseCmd {
    /// Left button released (after a swallowed press): copy and exit.
    Commit,
    /// Right button released: cancel.
    Cancel,
    /// Wheel; positive = away from the user (step out to ancestor).
    Wheel(i16),
}

impl MouseCmd {
    fn encode(self) -> (usize, isize) {
        match self {
            MouseCmd::Commit => (1, 0),
            MouseCmd::Cancel => (2, 0),
            MouseCmd::Wheel(d) => (3, d as isize),
        }
    }

    pub fn decode(wparam: usize, lparam: isize) -> Option<MouseCmd> {
        match wparam {
            1 => Some(MouseCmd::Commit),
            2 => Some(MouseCmd::Cancel),
            3 => Some(MouseCmd::Wheel(lparam as i16)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Let the event through untouched.
    Pass,
    /// Cursor moved: let it through and report the new position.
    Move,
    /// Eat the event; optionally report a command.
    Swallow(Option<MouseCmd>),
}

/// Pure per-event decision logic. Commands fire on button *release*, and only if the
/// matching press was also swallowed, so the app underneath never sees half a click.
/// A release whose press happened before capture started (and so reached the app)
/// is passed through, so the app does not keep a stuck drag or mouse capture.
#[derive(Clone, Copy, Debug, Default)]
pub struct InputFilter {
    /// Bit per button (left, right, middle, X) whose press we swallowed.
    down: u8,
}

const LEFT: u8 = 1;
const RIGHT: u8 = 2;
const MIDDLE: u8 = 4;
const XBUTTON: u8 = 8;

impl InputFilter {
    pub fn on(&mut self, msg: u32, wheel_delta: i16) -> Decision {
        let (button, is_down, cmd) = match msg {
            WM_MOUSEMOVE => return Decision::Move,
            WM_MOUSEWHEEL => return Decision::Swallow((wheel_delta != 0).then_some(MouseCmd::Wheel(wheel_delta))),
            WM_MOUSEHWHEEL => return Decision::Swallow(None),
            WM_LBUTTONDOWN => (LEFT, true, None),
            WM_LBUTTONUP => (LEFT, false, Some(MouseCmd::Commit)),
            WM_RBUTTONDOWN => (RIGHT, true, None),
            WM_RBUTTONUP => (RIGHT, false, Some(MouseCmd::Cancel)),
            WM_MBUTTONDOWN => (MIDDLE, true, None),
            WM_MBUTTONUP => (MIDDLE, false, None),
            WM_XBUTTONDOWN => (XBUTTON, true, None),
            WM_XBUTTONUP => (XBUTTON, false, None),
            _ => return Decision::Pass,
        };
        if is_down {
            self.down |= button;
            Decision::Swallow(None)
        } else if self.down & button != 0 {
            self.down &= !button;
            Decision::Swallow(cmd)
        } else {
            Decision::Pass
        }
    }
}

static TARGET: AtomicIsize = AtomicIsize::new(0);
static LATEST: AtomicU64 = AtomicU64::new(0);
static MOVE_PENDING: AtomicBool = AtomicBool::new(false);

thread_local! {
    static FILTER: Cell<InputFilter> = Cell::new(InputFilter::default());
}

fn pack(x: i32, y: i32) -> u64 {
    ((x as u32 as u64) << 32) | (y as u32 as u64)
}

fn unpack(v: u64) -> (i32, i32) {
    ((v >> 32) as u32 as i32, v as u32 as i32)
}

/// Latest cursor position seen by the hook, in physical virtual-desktop pixels.
/// Also re-arms the move notification, so call it when handling `WM_APP_MOVE`.
pub fn latest_point() -> (i32, i32) {
    MOVE_PENDING.store(false, Ordering::Release);
    unpack(LATEST.load(Ordering::Acquire))
}

fn post(msg: u32, wparam: usize, lparam: isize) {
    let target = HWND(TARGET.load(Ordering::Relaxed) as *mut _);
    // Never blocks. If the queue is full the event is simply lost.
    let _ = unsafe { PostMessageW(Some(target), msg, WPARAM(wparam), LPARAM(lparam)) };
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_MOUSE_LL with HC_ACTION, lParam points to an MSLLHOOKSTRUCT.
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let wheel = (info.mouseData >> 16) as u16 as i16;
        let decision = FILTER.with(|f| {
            let mut filter = f.get();
            let d = filter.on(wparam.0 as u32, wheel);
            f.set(filter);
            d
        });
        match decision {
            Decision::Pass => {}
            Decision::Move => {
                LATEST.store(pack(info.pt.x, info.pt.y), Ordering::Release);
                // Coalesce: at most one move message in flight.
                if !MOVE_PENDING.swap(true, Ordering::AcqRel) {
                    post(WM_APP_MOVE, 0, 0);
                }
            }
            Decision::Swallow(cmd) => {
                if let Some(cmd) = cmd {
                    let (w, l) = cmd.encode();
                    post(WM_APP_MOUSE, w, l);
                }
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Installed hook. Dropping it unhooks and joins the hook thread; process exit
/// (including a panic, which aborts) also removes the hook.
pub struct HookGuard {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl HookGuard {
    pub fn install(target: HWND, start: (i32, i32)) -> Result<HookGuard, String> {
        TARGET.store(target.0 as isize, Ordering::Relaxed);
        LATEST.store(pack(start.0, start.1), Ordering::Release);
        MOVE_PENDING.store(false, Ordering::Release);
        // Set if we give up waiting; a hook thread that starts late must then remove
        // its hook instead of swallowing clicks with nobody listening.
        let abandoned = Arc::new(AtomicBool::new(false));
        let gave_up = abandoned.clone();
        let (tx, rx) = mpsc::channel();
        let join = thread::Builder::new()
            .name("mouse-hook".into())
            .spawn(move || unsafe {
                let mut msg = MSG::default();
                // Make sure this thread has a message queue before we hand out its id.
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                let module = GetModuleHandleW(None).ok().map(|m| m.into());
                match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0) {
                    Ok(hook) => {
                        FILTER.with(|f| f.set(InputFilter::default()));
                        // Send first, then check: either the installer sees our id
                        // after it gave up, or we see its flag (SeqCst on both sides).
                        let delivered = tx.send(Ok(GetCurrentThreadId())).is_ok();
                        if delivered && !gave_up.load(Ordering::SeqCst) {
                            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {}
                        }
                        let _ = UnhookWindowsHookEx(hook);
                    }
                    Err(e) => {
                        let _ = tx.send(Err(format!("SetWindowsHookExW failed: {e}")));
                    }
                }
            })
            .map_err(|e| format!("spawning hook thread failed: {e}"))?;
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Ok(thread_id)) => Ok(HookGuard { thread_id, join: Some(join) }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                abandoned.store(true, Ordering::SeqCst);
                // The id may have arrived just now: stop that thread's loop too.
                if let Ok(Ok(thread_id)) = rx.try_recv() {
                    drop(HookGuard { thread_id, join: Some(join) });
                }
                Err("hook thread did not start within 2 s".into())
            }
        }
    }
}

impl Drop for HookGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_commits_on_release_only_after_swallowed_press() {
        let mut f = InputFilter::default();
        // Release without a press we saw (button held before capture started): the
        // app got the press, so it must get the release too.
        assert_eq!(f.on(WM_LBUTTONUP, 0), Decision::Pass);
        assert_eq!(f.on(WM_LBUTTONDOWN, 0), Decision::Swallow(None));
        assert_eq!(f.on(WM_MOUSEMOVE, 0), Decision::Move);
        assert_eq!(f.on(WM_LBUTTONUP, 0), Decision::Swallow(Some(MouseCmd::Commit)));
        assert_eq!(f.on(WM_LBUTTONUP, 0), Decision::Pass, "no double commit");
    }

    #[test]
    fn right_click_cancels_and_wheel_reports_delta() {
        let mut f = InputFilter::default();
        assert_eq!(f.on(WM_RBUTTONDOWN, 0), Decision::Swallow(None));
        assert_eq!(f.on(WM_RBUTTONUP, 0), Decision::Swallow(Some(MouseCmd::Cancel)));
        assert_eq!(f.on(WM_MOUSEWHEEL, 120), Decision::Swallow(Some(MouseCmd::Wheel(120))));
        assert_eq!(f.on(WM_MOUSEWHEEL, -240), Decision::Swallow(Some(MouseCmd::Wheel(-240))));
        assert_eq!(f.on(WM_MBUTTONDOWN, 0), Decision::Swallow(None));
        assert_eq!(f.on(WM_MBUTTONUP, 0), Decision::Swallow(None));
        assert_eq!(f.on(WM_XBUTTONUP, 0), Decision::Pass);
        assert_eq!(f.on(0x0999, 0), Decision::Pass);
    }

    #[test]
    fn command_and_point_round_trip() {
        for cmd in [MouseCmd::Commit, MouseCmd::Cancel, MouseCmd::Wheel(-120), MouseCmd::Wheel(360)] {
            let (w, l) = cmd.encode();
            assert_eq!(MouseCmd::decode(w, l), Some(cmd));
        }
        for p in [(0, 0), (-1920, -1080), (5119, -1), (i32::MIN, i32::MAX)] {
            assert_eq!(unpack(pack(p.0, p.1)), p);
        }
    }
}
