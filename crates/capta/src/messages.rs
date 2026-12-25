//! Every private message, hotkey and timer number the tray process uses.

use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// The tray process's hidden window, as a number because handles cannot cross
/// threads.
static CONTROL: AtomicIsize = AtomicIsize::new(0);

/// Send what [`post`] is given to `window` from now on.
pub fn send_to(window: HWND) {
    CONTROL.store(window.0 as isize, Ordering::Relaxed);
}

/// Post a message to the tray process's hidden window, from any thread. Never
/// waits. If the queue is full the message is lost.
pub fn post(message: u32, wparam: WPARAM, lparam: LPARAM) {
    let window = HWND(CONTROL.load(Ordering::Relaxed) as *mut _);
    // SAFETY: posting has no preconditions.
    let _ = unsafe { PostMessageW(Some(window), message, wparam, lparam) };
}

/// From the mouse hook: the cursor moved. Read the point with
/// `hook::latest_point`.
pub const WM_APP_MOVE: u32 = WM_APP + 1;
/// From the mouse hook: a swallowed button the capture cares about. See
/// `hook::decode_button`.
pub const WM_APP_BUTTON: u32 = WM_APP + 2;
/// From the shell: something happened to the tray icon.
pub const WM_APP_TRAY: u32 = WM_APP + 3;
/// To the hook thread, not a window: capture is over, so stop swallowing and
/// unhook once every swallowed press has had its release.
pub const WM_APP_HOOK_DRAIN: u32 = WM_APP + 4;
/// From the mouse hook: the wheel turned. See `hook::decode_wheel`.
pub const WM_APP_WHEEL: u32 = WM_APP + 5;
/// From the detection thread: answers are waiting in `Detection::results`.
pub const WM_APP_FOUND: u32 = WM_APP + 6;
/// From the keyboard hook: a capture key went down. See `hook::decode_press`.
pub const WM_APP_KEY: u32 = WM_APP + 7;
/// From the countdown window: it was clicked, which cancels the delay.
pub const WM_APP_COUNTDOWN_CLICKED: u32 = WM_APP + 8;
/// From the storage thread: a capture is saved, or could not be. See
/// `Saver::saved`.
pub const WM_APP_SAVED: u32 = WM_APP + 9;
/// From the preview: it was clicked, with the right button if `wparam` is 1.
pub const WM_APP_PREVIEW_CLICKED: u32 = WM_APP + 10;
/// To the editor's inbox, from any process: show what `lparam` says. See
/// `Open::code`.
pub const WM_APP_OPEN: u32 = WM_APP + 11;
/// To the editor's inbox, from its own window: take no more requests.
pub const WM_APP_CLOSING: u32 = WM_APP + 12;

pub const HOTKEY_CAPTURE: i32 = 1;
pub const HOTKEY_REPEAT: i32 = 3;
pub const HOTKEY_EDITOR: i32 = 4;

/// Checks the capture's time limit while the mouse is still.
pub const TIMER_CAPTURE: usize = 1;
/// Carries out a command chosen from the tray menu once the menu has faded.
pub const TIMER_AFTER_MENU: usize = 2;
/// Updates the countdown of a delayed capture.
pub const TIMER_COUNTDOWN: usize = 3;
/// Takes the preview away.
pub const TIMER_PREVIEW: usize = 4;
