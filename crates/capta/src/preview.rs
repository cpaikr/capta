//! The small preview in the corner after a capture. Clicking it opens the
//! capture in the editor.
//!
//! Like the countdown it never takes the focus, is kept out of screen copies,
//! and is destroyed before the next capture starts.

use capta_core::geom::{Point, Rect};
use capta_core::image::{Canvas, Image};
use capta_core::marks::{ACCENT, LOUPE_FRAME, scale};
use capta_core::preview::Layout;
use capta_editor::library::shrink;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, MA_NOACTIVATE, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_RBUTTONUP, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use windows::core::{Error, PCWSTR, Result, w};

use crate::messages::{WM_APP_PREVIEW_CLICKED, post};
use crate::overlay::{create_font, create_window, draw_text, release_font, show_on_top, update_layered};
use crate::screen::{self, Dib};

const CLASS: PCWSTR = w!("capta.preview");
/// The bar's edge, as on the capture toolbar.
const EDGE: u32 = 0xFF50_5050;
/// Behind a picture that does not fill its room.
const ROOM: u32 = 0xFF2E_2E2E;
/// GDI colours, `0x00BBGGRR`.
const TEXT: u32 = 0x00F2_F2F2;
const QUIET: u32 = 0x00B8_B8B8;

unsafe extern "system" fn preview_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE.cast_signed() as isize),
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let right = WPARAM((msg == WM_RBUTTONUP).into());
            post(WM_APP_PREVIEW_CLICKED, right, LPARAM(0));
            LRESULT(0)
        }
        // SAFETY: default handling with the arguments we were given.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The preview on screen. Dropping it destroys the window.
pub struct Preview {
    hwnd: HWND,
    layout: Layout,
    excluded: bool,
}

impl Preview {
    /// Show `small`, a small version of a capture, on the monitor at `near`.
    pub fn show(near: Point, small: &Image) -> Result<Preview> {
        let (_, dpi) = screen::monitor_at(near);
        let layout = Layout::place(screen::monitor(near).work, dpi, small.width(), small.height());
        let area = layout.bounds;
        let mut surface = Dib::new(area.width(), area.height())?;
        draw(&mut surface, &layout, dpi, small)?;
        let style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let hwnd = create_window(CLASS, Some(preview_proc), w!("capta preview"), style, area)?;
        // SAFETY: our own window.
        let excluded = unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) }.is_ok();
        let preview = Preview { hwnd, layout, excluded };
        update_layered(hwnd, surface.dc, area, None)?;
        show_on_top(hwnd)?;
        Ok(preview)
    }

    pub fn contains(&self, p: Point) -> bool {
        self.layout.bounds.contains(p)
    }

    /// Whether `p` is on the button that only closes it.
    pub fn closes_at(&self, p: Point) -> bool {
        let corner = self.layout.bounds.top_left();
        self.layout.close.offset(corner.x, corner.y).contains(p)
    }
}

fn draw(surface: &mut Dib, layout: &Layout, dpi: u32, small: &Image) -> Result<()> {
    let (w, h) = (surface.width(), surface.height());
    let picture = shrink(small, layout.picture.width().max(layout.picture.height()));
    {
        let mut canvas = Canvas::new(surface.pixels(), w, h).ok_or_else(Error::empty)?;
        let all = canvas.bounds();
        canvas.fill(all, LOUPE_FRAME);
        canvas.fill(Rect::new(0, 0, w, layout.caption.top), ROOM);
        canvas.draw(&picture, layout.picture.top_left());
        canvas.outline(all, scale(1, dpi), EDGE);
        // An orange line under the picture ties it to the caption that says
        // what a click does.
        canvas.fill(Rect::new(0, layout.caption.top, w, layout.caption.top + scale(1, dpi)), ACCENT);
    }
    let font = create_font(scale(12, dpi));
    let write = |text: &str, area, color| {
        draw_text(surface.dc, font, &text.encode_utf16().collect::<Vec<_>>(), area, color);
    };
    write("Copied. Click to edit", layout.caption, TEXT);
    write("\u{d7}", layout.close, QUIET);
    release_font(surface.dc, font);
    // GDI leaves alpha at zero where it drew text.
    let mut canvas = Canvas::new(surface.pixels(), w, h).ok_or_else(Error::empty)?;
    canvas.make_opaque(Rect::new(0, 0, w, h));
    Ok(())
}

impl Drop for Preview {
    fn drop(&mut self) {
        // SAFETY: our own window.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
        // Only a window that screen copies can see must be gone from the
        // screen before a capture starts.
        if !self.excluded {
            screen::wait_for_frames();
        }
    }
}
