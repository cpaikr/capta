//! The low-level mouse and keyboard hooks that swallow clicks and the capture
//! keys during capture.
//!
//! The overlay lets input through, so without these hooks a drag would also
//! select text or move windows in the app underneath, and an arrow key would
//! move its caret. Both hooks run on one thread of their own with its own
//! message loop, so painting on the UI thread never delays the system's mouse
//! or keyboard. Their callbacks never wait: they read and write atomics and
//! this thread's own state, call `GetAsyncKeyState` and `PostMessageW`, and
//! return. Which input they swallow is decided by `capta_core::input::Filter`.
//!
//! When capture ends while a swallowed button or key is still held, the hooks
//! stay for up to [`DRAIN_LIMIT_MS`] to swallow its release too (and a key's
//! auto-repeat), because an app that never saw the press may act on a lone
//! release (a lone right release opens a context menu, a lone X release goes
//! back a page). They let everything else through meanwhile.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use capta_core::geom::Point;
use capta_core::input::{Button, Filter, Input, Key, KeyInput, KeyVerdict, Keys, Press, Verdict};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_0, VK_1, VK_2, VK_3, VK_4, VK_5, VK_6, VK_7, VK_8, VK_9, VK_BACK, VK_CONTROL,
    VK_D, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_LWIN, VK_MENU, VK_NUMPAD0, VK_NUMPAD1, VK_NUMPAD2, VK_NUMPAD3, VK_NUMPAD4,
    VK_NUMPAD5, VK_NUMPAD6, VK_NUMPAD7, VK_NUMPAD8, VK_NUMPAD9, VK_RETURN, VK_RIGHT, VK_RWIN, VK_SHIFT, VK_SPACE,
    VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW,
    PostMessageW, PostQuitMessage, PostThreadMessageW, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_TIMER,
    WM_XBUTTONDOWN, WM_XBUTTONUP, XBUTTON1,
};

use crate::messages::{WM_APP_BUTTON, WM_APP_HOOK_DRAIN, WM_APP_KEY, WM_APP_MOVE, WM_APP_WHEEL};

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
/// The keys a draining hook thread still owes a release, as `Keys` bits. A
/// capture that starts meanwhile is hooked first, so its own hook sees those
/// keys' repeats and release, and must swallow them silently too.
static OWED_KEYS: AtomicU32 = AtomicU32::new(0);
/// The keys the capture wants now, as `Keys` bits; see [`want_keys`].
static WANTED_KEYS: AtomicU32 = AtomicU32::new(Keys::CAPTURE.bits());

thread_local! {
    /// These live on the hook thread, which is the only thread calling the
    /// hooks, so they need no locks.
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

/// The virtual keys the hooks look at, and the key each one is. The digits
/// on the number pad count as digits.
const KEY_CODES: [(VIRTUAL_KEY, Key); 30] = [
    (VK_LEFT, Key::Left),
    (VK_RIGHT, Key::Right),
    (VK_UP, Key::Up),
    (VK_DOWN, Key::Down),
    (VK_RETURN, Key::Enter),
    (VK_SPACE, Key::Space),
    (VK_ESCAPE, Key::Escape),
    (VK_D, Key::Delay),
    (VK_TAB, Key::Tab),
    (VK_BACK, Key::Backspace),
    (VK_0, Key::Digit(0)),
    (VK_1, Key::Digit(1)),
    (VK_2, Key::Digit(2)),
    (VK_3, Key::Digit(3)),
    (VK_4, Key::Digit(4)),
    (VK_5, Key::Digit(5)),
    (VK_6, Key::Digit(6)),
    (VK_7, Key::Digit(7)),
    (VK_8, Key::Digit(8)),
    (VK_9, Key::Digit(9)),
    (VK_NUMPAD0, Key::Digit(0)),
    (VK_NUMPAD1, Key::Digit(1)),
    (VK_NUMPAD2, Key::Digit(2)),
    (VK_NUMPAD3, Key::Digit(3)),
    (VK_NUMPAD4, Key::Digit(4)),
    (VK_NUMPAD5, Key::Digit(5)),
    (VK_NUMPAD6, Key::Digit(6)),
    (VK_NUMPAD7, Key::Digit(7)),
    (VK_NUMPAD8, Key::Digit(8)),
    (VK_NUMPAD9, Key::Digit(9)),
];

fn key_of(vk: u32) -> Option<Key> {
    KEY_CODES.iter().find(|(code, _)| u32::from(code.0) == vk).map(|(_, key)| *key)
}

/// Tell the keyboard hook which keys the capture wants now. The others pass
/// to the apps, as do the repeats and release of a press that did. Never
/// waits.
pub fn want_keys(keys: Keys) {
    WANTED_KEYS.store(keys.bits(), Ordering::Release);
}

/// Whether a key is down now. Never waits.
fn pressed(vk: VIRTUAL_KEY) -> bool {
    // SAFETY: GetAsyncKeyState has no preconditions. The high bit is set
    // while the key is down.
    unsafe { GetAsyncKeyState(i32::from(vk.0)) < 0 }
}

fn encode_press(press: Press) -> WPARAM {
    WPARAM(press.key.index() | usize::from(press.shift) << 8 | usize::from(press.repeat) << 9)
}

/// Read a `WM_APP_KEY` message: which capture key went down.
pub fn decode_press(wparam: WPARAM) -> Option<Press> {
    let key = Key::from_index(wparam.0 & 0xFF)?;
    Some(Press { key, shift: wparam.0 & 1 << 8 != 0, repeat: wparam.0 & 1 << 9 != 0 })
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

/// Run `decide` on this thread's filter, which is told whether capture is
/// over. Once it is, and no release is owed any more, end the hook thread.
fn filter<T>(decide: impl FnOnce(&mut Filter, bool) -> T) -> T {
    let draining = DRAINING.get();
    FILTER.with(|f| {
        let mut filter = f.get();
        let verdict = decide(&mut filter, draining);
        f.set(filter);
        if draining {
            OWED_KEYS.store(filter.owed_keys().bits(), Ordering::Release);
        }
        if draining && !filter.holding() {
            // SAFETY: only sets this thread's quit flag; never waits.
            unsafe { PostQuitMessage(0) };
        }
        verdict
    })
}

#[expect(clippy::cast_possible_wrap, reason = "HC_ACTION is 0")]
const ACTION: i32 = HC_ACTION as i32;

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == ACTION {
        // SAFETY: for WH_MOUSE_LL with HC_ACTION, lParam points to an
        // MSLLHOOKSTRUCT that lives for this call.
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        #[expect(clippy::cast_possible_truncation, reason = "mouse messages fit in u32")]
        let input = classify(wparam.0 as u32, info);
        let verdict = filter(|f, draining| if draining { f.drain(input) } else { f.decide(input) });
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

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == ACTION {
        // SAFETY: for WH_KEYBOARD_LL with HC_ACTION, lParam points to a
        // KBDLLHOOKSTRUCT that lives for this call.
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if let Some(key) = key_of(info.vkCode) {
            #[expect(clippy::cast_possible_truncation, reason = "keyboard messages fit in u32")]
            let message = wparam.0 as u32;
            // The state of the other keys is already up to date here; only
            // the key being reported is not.
            let input = KeyInput {
                key,
                down: message == WM_KEYDOWN || message == WM_SYSKEYDOWN,
                shift: pressed(VK_SHIFT),
                other_modifiers: [VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(pressed),
            };
            let wanted = Keys::from_bits(WANTED_KEYS.load(Ordering::Acquire));
            match filter(|f, draining| if draining { f.drain_key(input) } else { f.decide_key(input, wanted) }) {
                KeyVerdict::Pass => {}
                KeyVerdict::Swallow(press) => {
                    if let Some(press) = press {
                        post(WM_APP_KEY, encode_press(press), LPARAM(0));
                    }
                    return LRESULT(1);
                }
            }
        }
    }
    // SAFETY: passing the event on, with the arguments we were given.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// The installed hooks. Dropping this tells the hook thread to stop
/// swallowing; the thread unhooks itself as soon as no release is owed, within
/// [`DRAIN_LIMIT_MS`]. It is not joined, so a held button or key never delays
/// the UI thread.
pub struct Hook {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl Hook {
    /// Install the mouse and keyboard hooks, sending their messages to
    /// `target`. `start` is the cursor point to report until the first move.
    pub fn install(target: HWND, start: Point) -> Result<Hook, String> {
        TARGET.store(target.0 as isize, Ordering::Relaxed);
        want_keys(Keys::CAPTURE);
        LATEST.store(pack(start), Ordering::Release);
        MOVE_PENDING.store(false, Ordering::Release);
        // Set when the UI thread stops waiting. A hook thread that gets going
        // after that must remove its hooks at once, or clicks and keys stay
        // swallowed with nobody listening.
        let abandoned = Arc::new(AtomicBool::new(false));
        let gave_up = Arc::clone(&abandoned);
        let (tx, rx) = mpsc::channel();
        let join = thread::Builder::new()
            .name("input-hook".into())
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
                Err(format!("the hooks were not ready within {} s", INSTALL_TIMEOUT.as_secs()))
            }
        }
    }
}

fn run_hook_thread(tx: &mpsc::Sender<Result<u32, String>>, gave_up: &AtomicBool) {
    let mut msg = MSG::default();
    // SAFETY: plain Win32 calls on this thread with valid out pointers. Both
    // hooks are removed on every path out of this function.
    unsafe {
        // Windows silently removes a low-level hook that keeps missing its
        // time limit, so do not let a busy PC starve this thread.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        // Make sure this thread has a message queue before handing out its id.
        let _ = PeekMessageW(&raw mut msg, None, 0, 0, PM_NOREMOVE);
        let module = GetModuleHandleW(None).ok().map(Into::into);
        let hooks =
            SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0).and_then(|mouse| {
                match SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), module, 0) {
                    Ok(keyboard) => Ok([mouse, keyboard]),
                    Err(e) => {
                        let _ = UnhookWindowsHookEx(mouse);
                        Err(e)
                    }
                }
            });
        match hooks {
            Ok(hooks) => {
                // Keys already down belong to the app that saw them go down.
                // The hooks are called only once this thread asks for
                // messages, so a key pressed since they were installed either
                // shows here as down and is let through, or is not down yet
                // and is the capture's: either way each press and its release
                // go to the same place.
                let held = KEY_CODES.into_iter().filter(|(vk, _)| pressed(*vk)).map(|(_, k)| k).collect();
                let owed = Keys::from_bits(OWED_KEYS.load(Ordering::Acquire));
                FILTER.with(|f| f.set(Filter::new(held, owed)));
                // Send first, then check: either the installer gets our id after
                // it gave up and stops us, or we see its flag (SeqCst on both).
                let delivered = tx.send(Ok(GetCurrentThreadId())).is_ok();
                if delivered && !gave_up.load(Ordering::SeqCst) {
                    while GetMessageW(&raw mut msg, None, 0, 0).0 > 0 {
                        if msg.message == WM_APP_HOOK_DRAIN {
                            DRAINING.set(true);
                            OWED_KEYS.store(FILTER.get().owed_keys().bits(), Ordering::Release);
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
                unhook(hooks);
                if DRAINING.get() {
                    OWED_KEYS.store(0, Ordering::Release);
                }
            }
            Err(e) => {
                let _ = tx.send(Err(format!("SetWindowsHookExW failed: {e}")));
            }
        }
    }
}

/// Remove both hooks. Kept apart so every path out of the hook thread does
/// the same.
fn unhook(hooks: [HHOOK; 2]) {
    for hook in hooks {
        // SAFETY: hooks this thread installed and has not removed yet.
        unsafe {
            let _ = UnhookWindowsHookEx(hook);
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
    fn presses_round_trip() {
        for key in Key::ALL {
            for (shift, repeat) in [(false, false), (true, false), (false, true), (true, true)] {
                let press = Press { key, shift, repeat };
                assert_eq!(decode_press(encode_press(press)), Some(press));
            }
        }
        assert_eq!(decode_press(WPARAM(20)), None);
    }

    #[test]
    fn capture_keys_are_recognised_by_their_virtual_key() {
        assert_eq!(key_of(u32::from(VK_LEFT.0)), Some(Key::Left));
        assert_eq!(key_of(0x44), Some(Key::Delay), "D");
        assert_eq!(key_of(u32::from(VK_RETURN.0)), Some(Key::Enter));
        assert_eq!(key_of(0x37), Some(Key::Digit(7)));
        assert_eq!(key_of(u32::from(VK_NUMPAD7.0)), Some(Key::Digit(7)));
        assert_eq!(key_of(u32::from(VK_TAB.0)), Some(Key::Tab));
        assert_eq!(key_of(u32::from(VK_BACK.0)), Some(Key::Backspace));
        assert_eq!(key_of(0x41), None, "A");
        assert_eq!(key_of(0x10), None, "Shift");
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
