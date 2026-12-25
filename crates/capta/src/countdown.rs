//! The small countdown shown while a delayed capture waits.
//!
//! It never takes the focus, so a menu the person opens meanwhile stays open,
//! and it is kept out of screen copies. Clicking it cancels the delay. It is
//! destroyed, and gone from the screen, before the capture starts.

use capta_core::geom::{Point, Rect};
use capta_core::image::Canvas;
use capta_core::marks::{ACCENT, LOUPE_FRAME, scale};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, MA_NOACTIVATE, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use windows::core::{Error, PCWSTR, Result, w};

use crate::messages::{WM_APP_COUNTDOWN_CLICKED, post};
use crate::overlay::{create_font, create_window, draw_text, release_font, show_on_top, update_layered};
use crate::screen::{self, Dib};

const CLASS: PCWSTR = w!("capta.countdown");
/// Side of the square and its distance from the screen's corner, at 100 %
/// scaling.
const SIDE: i32 = 56;
const MARGIN: i32 = 16;

unsafe extern "system" fn countdown_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // Where hovering activates windows (a mouse setting), Windows asks
        // this and overlooks WS_EX_NOACTIVATE.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE.cast_signed() as isize),
        WM_LBUTTONUP => {
            post(WM_APP_COUNTDOWN_CLICKED, WPARAM(0), LPARAM(0));
            LRESULT(0)
        }
        // SAFETY: default handling with the arguments we were given.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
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
        let work = screen::monitor(near).work;
        let (side, margin) = (scale(SIDE, dpi), scale(MARGIN, dpi));
        let area = Rect::at(Point::new(work.right - margin - side, work.top + margin), side, side);
        let surface = Dib::new(side, side)?;
        let style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let hwnd = create_window(CLASS, Some(countdown_proc), w!("capta countdown"), style, area)?;
        let mut countdown = Countdown { hwnd, area, surface, font: create_font(side * 3 / 5), shown: 0 };
        // SAFETY: our own window. Without exclusion it is still destroyed
        // before the capture starts.
        unsafe {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        }
        countdown.draw(seconds)?;
        show_on_top(hwnd)?;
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
        draw_text(self.surface.dc, self.font, &text, Rect::new(0, 0, w, h), 0x00FF_FFFF);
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
        // SAFETY: our own window.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
        // Waiting until it is off the screen keeps it out of a capture that
        // starts next, even where it cannot be kept out of screen copies.
        crate::screen::wait_for_frames();
    }
}
