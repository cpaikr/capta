//! Every private message, hotkey and timer number the tray process uses.

use windows::Win32::UI::WindowsAndMessaging::WM_APP;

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

pub const HOTKEY_CAPTURE: i32 = 1;
/// Registered only during capture, so Esc reaches other apps the rest of the
/// time.
pub const HOTKEY_ESC: i32 = 2;

/// Checks the capture's time limit while the mouse is still.
pub const TIMER_CAPTURE: usize = 1;
/// Starts a capture chosen from the tray menu once the menu has faded.
pub const TIMER_MENU_CAPTURE: usize = 2;
