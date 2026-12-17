//! The small countdown shown while a delayed capture waits.
//!
//! It never takes the focus, so a menu the person opens meanwhile stays open,
//! and it is kept out of screen copies. Clicking it cancels the delay. It is
//! destroyed, and gone from the screen, before the capture starts.

use std::sync::atomic::{AtomicIsize, Ordering};

use capta_core::geom::{Point, Rect};
use capta_core::image::Canvas;
use capta_core::marks::{ACCENT, LOUPE_FRAME};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, IDC_HAND, LoadCursorW, MA_NOACTIVATE, PostMessageW,
    RegisterClassExW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowDisplayAffinity, SetWindowPos,
    WDA_EXCLUDEFROMCAPTURE, WM_LBUTTONUP, WM_MOUSEACTIVATE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{Error, PCWSTR, Result, w};

use crate::messages::WM_APP_COUNTDOWN_CLICKED;
use crate::overlay::{create_font, draw_text, release_font, update_layered};
use crate::screen::{self, Dib};

const CLASS: PCWSTR = w!("capta.countdown");
/// Side of the square and its distance from the screen's corner, at 100 %
/// scaling.
const SIDE: i32 = 56;
const MARGIN: i32 = 16;

/// The window told about clicks on the countdown.
static NOTIFY: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn countdown_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        #[expect(clippy::cast_possible_wrap, reason = "small constant")]
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONUP => {
            let target = HWND(NOTIFY.load(Ordering::Relaxed) as *mut _);
            // SAFETY: posting never waits.
            let _ = unsafe { PostMessageW(Some(target), WM_APP_COUNTDOWN_CLICKED, WPARAM(0), LPARAM(0)) };
            LRESULT(0)
        }
        // SAFETY: default handling with the arguments we were given.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Register the window class, telling `notify` about clicks. Call once at
/// startup.
pub fn register(notify: HWND) -> Result<()> {
    NOTIFY.store(notify.0 as isize, Ordering::Relaxed);
    // SAFETY: the class struct is fully initialised and the name is static.
    unsafe {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>().try_into().unwrap_or(0),
            lpfnWndProc: Some(countdown_proc),
            hInstance: GetModuleHandleW(None)?.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_HAND)?,
            ..Default::default()
        };
        if RegisterClassExW(&raw const class) == 0 {
            return Err(Error::from_thread());
        }
    }
    Ok(())
}

/// The countdown on screen. Dropping it destroys the window.
pub struct Countdown {
    hwnd: HWND,
    area: Rect,
    surface: Dib,
    font: windows::Win32::Graphics::Gdi::HFONT,
    shown: u64,
}

impl Countdown {
    /// Show `seconds` in the top-right corner of the work area of the monitor
    /// at `near`.
    pub fn show(near: Point, seconds: u64) -> Result<Countdown> {
        let (_, dpi) = screen::monitor_at(near);
        let scale = |px: i32| (px * i32::try_from(dpi).unwrap_or(96) + 48) / 96;
        let work = screen::monitor(near).work;
        let side = scale(SIDE);
        let area = Rect::at(Point::new(work.right - scale(MARGIN) - side, work.top + scale(MARGIN)), side, side);
        let surface = Dib::new(side, side)?;
        // SAFETY: a window of our own class; destroyed in Drop, or below if
        // drawing it fails.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS,
                w!("capta countdown"),
                WS_POPUP,
                area.left,
                area.top,
                side,
                side,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?
        };
        let mut countdown = Countdown { hwnd, area, surface, font: create_font(side * 3 / 5), shown: 0 };
        // SAFETY: our own window. Without exclusion it is still destroyed
        // before the capture starts.
        unsafe {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        }
        countdown.draw(seconds)?;
        // SAFETY: our own window; shown without taking the focus.
        unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
        }
        Ok(countdown)
    }

    /// Show `seconds`, if that is not already shown.
    pub fn set(&mut self, seconds: u64) -> Result<()> {
        if seconds == self.shown { Ok(()) } else { self.draw(seconds) }
    }

    fn draw(&mut self, seconds: u64) -> Result<()> {
        let (w, h) = (self.surface.width(), self.surface.height());
        {
            let mut canvas = Canvas::new(self.surface.pixels(), w, h).ok_or_else(Error::empty)?;
            let all = canvas.bounds();
            canvas.fill(all, LOUPE_FRAME);
            canvas.outline(all, (w / 28).max(1), ACCENT);
        }
        let text: Vec<u16> = seconds.to_string().encode_utf16().collect();
        draw_text(self.surface.dc, self.font, &text, Rect::new(0, 0, w, h));
        if let Some(mut canvas) = Canvas::new(self.surface.pixels(), w, h) {
            // GDI leaves alpha at zero where it drew text.
            canvas.make_opaque(Rect::new(0, 0, w, h));
        }
        update_layered(self.hwnd, self.surface.dc, self.area, None)?;
        self.shown = seconds;
        Ok(())
    }
}

impl Drop for Countdown {
    fn drop(&mut self) {
        release_font(self.surface.dc, self.font);
        // SAFETY: our own window. Waiting for the compositor to show a frame
        // without it keeps it out of a capture that starts next, even where
        // it cannot be kept out of screen copies.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            let _ = DwmFlush();
        }
    }
}
