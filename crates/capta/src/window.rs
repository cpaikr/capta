//! Windows under a point, from the window manager alone.
//!
//! None of these calls sends a message to another program's window
//! (`WindowFromPoint` sends `WM_NCHITTEST` only to windows of the calling
//! thread), so they return at once even when the program under the cursor has
//! hung. That makes them safe on the UI thread, for the fallback.

use capta_core::geom::{Point, Rect};
use capta_editor::library::Source;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_PARENT, GA_ROOT, GetAncestor, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, WindowFromPoint,
};
use windows::core::{BOOL, Owned, PWSTR};

/// The windows of another program under a point.
pub struct Hit {
    pub top: HWND,
    /// The top-level window's visible frame.
    pub frame: Rect,
    /// Visible child windows from the one under the point outwards, without
    /// the top-level window.
    pub children: Vec<Rect>,
}

/// The windows under `p`, or `None` when there is no window there or it is
/// one of capta's own.
pub fn at(p: Point) -> Option<Hit> {
    // SAFETY: window-manager queries with valid arguments; a stale handle only
    // makes them fail.
    unsafe {
        let hit = WindowFromPoint(POINT { x: p.x, y: p.y });
        if hit.is_invalid() {
            return None;
        }
        let top = GetAncestor(hit, GA_ROOT);
        let top = if top.is_invalid() { hit } else { top };
        if process_of(top) == GetCurrentProcessId() {
            return None;
        }
        let mut children = Vec::new();
        let mut h = hit;
        while !h.is_invalid() && h != top {
            if IsWindowVisible(h).as_bool() {
                children.push(window_rect(h));
            }
            h = GetAncestor(h, GA_PARENT);
        }
        Some(Hit { top, frame: frame(top), children })
    }
}

/// The visible frame of a top-level window, without the invisible resize
/// borders and shadow that `GetWindowRect` includes.
pub fn frame(h: HWND) -> Rect {
    let mut r = RECT::default();
    // SAFETY: the out pointer and its size match.
    let ok = unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut r).cast(),
            u32::try_from(size_of::<RECT>()).unwrap_or(0),
        )
    };
    let r = rect_from(r);
    if ok.is_ok() && !r.is_empty() { r } else { window_rect(h) }
}

fn window_rect(h: HWND) -> Rect {
    let mut r = RECT::default();
    // SAFETY: valid out pointer. On failure the rectangle stays empty, which
    // the highlight rules drop.
    unsafe {
        let _ = GetWindowRect(h, &raw mut r);
    }
    rect_from(r)
}

fn process_of(h: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: valid out pointer.
    unsafe {
        GetWindowThreadProcessId(h, Some(&raw mut pid));
    }
    pid
}

fn rect_from(r: RECT) -> Rect {
    Rect::new(r.left, r.top, r.right, r.bottom)
}

/// The program and window title at `p`, for the library. Never log these.
/// Windows keeps the titles itself, so a hung program is not asked for its
/// title.
pub fn source_at(p: Point) -> Source {
    let Some(hit) = at(p) else { return Source::default() };
    let mut title = [0; 512];
    // SAFETY: a stale handle only makes this fail, and the buffer's size is
    // passed with it.
    let length = usize::try_from(unsafe { GetWindowTextW(hit.top, &mut title) }).unwrap_or(0);
    Source { app: program_of(hit.top).unwrap_or_default(), title: String::from_utf16_lossy(&title[..length]) }
}

/// The file name of the program a window belongs to.
fn program_of(h: HWND) -> Option<String> {
    let mut path = [0; 1024];
    let mut length = u32::try_from(path.len()).ok()?;
    // SAFETY: the process handle is closed when dropped, and `length` is the
    // buffer's size.
    unsafe {
        let process = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_of(h)).ok()?);
        let name = PWSTR(path.as_mut_ptr());
        QueryFullProcessImageNameW(*process, PROCESS_NAME_WIN32, name, &raw mut length).ok()?;
    }
    let path = String::from_utf16_lossy(&path[..usize::try_from(length).ok()?]);
    path.rsplit('\\').next().map(str::to_owned)
}

/// Visible top-level windows of other programs that are not minimised or
/// hidden by the shell, and at least 50 pixels on each side.
pub fn visible_top_windows() -> Vec<HWND> {
    unsafe extern "system" fn add(h: HWND, list: LPARAM) -> BOOL {
        // SAFETY: `list` is the vector passed to EnumWindows below, which
        // outlives the enumeration and is used by nothing else meanwhile.
        let list = unsafe { &mut *(list.0 as *mut Vec<HWND>) };
        // SAFETY: plain queries about a window handed to us by EnumWindows.
        unsafe {
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                return true.into();
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
            let r = frame(h);
            if cloaked == 0 && process_of(h) != GetCurrentProcessId() && r.width() >= 50 && r.height() >= 50 {
                list.push(h);
            }
        }
        true.into()
    }
    let mut list: Vec<HWND> = Vec::new();
    // SAFETY: the callback only pushes onto `list`, which lives until
    // EnumWindows returns.
    unsafe {
        let _ = EnumWindows(Some(add), LPARAM((&raw mut list) as isize));
    }
    list
}
