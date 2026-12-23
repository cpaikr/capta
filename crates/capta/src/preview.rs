//! The small preview in the corner after a capture. Clicking it opens the
//! capture in the editor.
//!
//! Like the countdown it never takes the focus, is kept out of screen copies,
//! and is destroyed before the next capture starts.

use std::sync::atomic::{AtomicIsize, Ordering};

use capta_core::geom::{Point, Rect};
use capta_core::image::{Canvas, Image};
use capta_core::marks::{ACCENT, LOUPE_FRAME, scale};
use capta_core::preview::Layout;
use capta_editor::library::shrink;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, IDC_HAND, LoadCursorW, MA_NOACTIVATE, PostMessageW,
    RegisterClassExW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowDisplayAffinity, SetWindowPos,
    WDA_EXCLUDEFROMCAPTURE, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_RBUTTONUP, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{Error, PCWSTR, Result, w};

use crate::messages::WM_APP_PREVIEW_CLICKED;
use crate::overlay::{create_font, draw_text, release_font, update_layered};
use crate::screen::{self, Dib};

const CLASS: PCWSTR = w!("capta.preview");
/// The bar's edge, as on the capture toolbar.
const EDGE: u32 = 0xFF50_5050;
/// Behind a picture that does not fill its room.
const ROOM: u32 = 0xFF2E_2E2E;
/// GDI colours, `0x00BBGGRR`.
const TEXT: u32 = 0x00F2_F2F2;
const QUIET: u32 = 0x00B8_B8B8;

/// The window told about clicks on the preview.
static NOTIFY: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn preview_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        #[expect(clippy::cast_possible_wrap, reason = "small constant")]
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let target = HWND(NOTIFY.load(Ordering::Relaxed) as *mut _);
            let right = WPARAM((msg == WM_RBUTTONUP).into());
            // SAFETY: posting never waits.
            let _ = unsafe { PostMessageW(Some(target), WM_APP_PREVIEW_CLICKED, right, LPARAM(0)) };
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
            lpfnWndProc: Some(preview_proc),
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
        // SAFETY: a window of our own class; destroyed in Drop.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS,
                w!("capta preview"),
                WS_POPUP,
                area.left,
                area.top,
                area.width(),
                area.height(),
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?
        };
        // SAFETY: our own window.
        let excluded = unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) }.is_ok();
        let preview = Preview { hwnd, layout, excluded };
        update_layered(hwnd, surface.dc, area, None)?;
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
