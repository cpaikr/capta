//! The overlay: one layered window over every monitor, drawn with per-pixel
//! alpha from a bitmap in memory.
//!
//! The window is click-through (`WS_EX_TRANSPARENT`), so the app underneath
//! still sees the mouse; the hook swallows the clicks. The window is created
//! once at startup and stays hidden between captures, because creating it took
//! 100-130 ms on a busy PC. The bitmap behind it is allocated per capture and
//! freed afterwards, so it does not count towards idle memory. Each frame
//! repaints and sends to the compositor only the rectangles that changed.

use std::time::Instant;

use capta_core::capture::View;
use capta_core::geom::Rect;
use capta_core::highlight::LevelKind;
use capta_core::image::{Backdrop, Canvas, Image};
use capta_core::marks::{ACCENT, CENTER_DARK, CENTER_LIGHT, LABEL_BACKGROUND, LOUPE_FRAME, Marks, Style, label_text};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, DEFAULT_CHARSET,
    DEFAULT_GUI_FONT, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, FW_NORMAL,
    GetStockObject, GetTextExtentPoint32W, HDC, HFONT, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, IDC_ARROW, LoadCursorW, MA_NOACTIVATE,
    RegisterClassExW, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowDisplayAffinity,
    SetWindowPos, ShowWindow, ULW_ALPHA, UPDATELAYEREDWINDOWINFO, UpdateLayeredWindowIndirect, WDA_EXCLUDEFROMCAPTURE,
    WM_DPICHANGED, WM_MOUSEACTIVATE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Error, Result, w};

use crate::screen::{Dib, monitor_at};

const CLASS: windows::core::PCWSTR = w!("capta.overlay");

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // The overlay spans monitors with different scaling on purpose, and
        // works in physical pixels. Keep Windows from resizing it.
        WM_DPICHANGED => LRESULT(0),
        #[expect(clippy::cast_possible_wrap, reason = "small constant")]
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // SAFETY: default handling with the arguments we were given.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The overlay's window, hidden while no capture runs.
pub struct OverlayWindow {
    hwnd: HWND,
    /// Whether the overlay is kept out of screen copies, so the live
    /// magnifier can copy the screen without copying the overlay.
    pub excluded_from_capture: bool,
}

impl OverlayWindow {
    /// Register the class and create the hidden window. Call once at startup.
    pub fn create() -> Result<OverlayWindow> {
        // SAFETY: the class struct is fully initialised and the name is
        // static. The window is destroyed in Drop.
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>().try_into().unwrap_or(0),
                lpfnWndProc: Some(overlay_proc),
                hInstance: instance,
                lpszClassName: CLASS,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            if RegisterClassExW(&raw const class) == 0 {
                return Err(Error::from_thread());
            }
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS,
                w!("capta"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(instance),
                None,
            )?;
            let excluded_from_capture = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_ok();
            Ok(OverlayWindow { hwnd, excluded_from_capture })
        }
    }
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        // SAFETY: our own window.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// The overlay while a capture runs. Dropping it hides the window and frees
/// the bitmap.
pub struct Overlay {
    hwnd: HWND,
    desktop: Rect,
    surface: Dib,
    font: Option<(u32, HFONT)>,
    /// What the last frame drew, to work out what the next one must repaint.
    last: Option<(Marks, Style)>,
    pub excluded_from_capture: bool,
    /// Milliseconds per frame, from the start of painting to the last push.
    pub frame_ms: Vec<f64>,
}

impl Overlay {
    /// Cover `desktop`, draw the first frame and show the window.
    pub fn show(
        window: &OverlayWindow,
        desktop: Rect,
        backdrop: Backdrop<'_>,
        view: &View,
        magnified: Option<&Image>,
    ) -> Result<Overlay> {
        let surface = Dib::new(desktop.width(), desktop.height())?;
        let mut overlay = Overlay {
            hwnd: window.hwnd,
            desktop,
            surface,
            font: None,
            last: None,
            excluded_from_capture: window.excluded_from_capture,
            frame_ms: Vec::new(),
        };
        // The first frame also moves and sizes the window to `desktop`. If a
        // step fails, dropping `overlay` hides the window again.
        overlay.draw(backdrop, view, magnified)?;
        // SAFETY: our own window; shown without taking the focus.
        unsafe {
            SetWindowPos(
                overlay.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
        }
        Ok(overlay)
    }

    /// Make the next frame repaint everything, for a new backdrop.
    pub fn repaint_all(&mut self) {
        self.last = None;
    }

    /// Draw `view`, repainting only what changed since the last frame.
    /// `magnified` holds the pixels around the cursor, or `None` to show black.
    pub fn draw(&mut self, backdrop: Backdrop<'_>, view: &View, magnified: Option<&Image>) -> Result<()> {
        let started = Instant::now();
        let (monitor, dpi) = monitor_at(view.cursor);
        let style = Style::for_dpi(dpi);
        let text = match view.level.and_then(level_word) {
            Some(word) => format!("{}    {word}", label_text(view)),
            None if view.adjusting => format!("{}    Enter: copy", label_text(view)),
            None => label_text(view),
        };
        let text: Vec<u16> = text.encode_utf16().collect();
        let font = self.font_for(dpi);
        let label_size = measure(self.surface.dc, font, &text);
        let marks = Marks::layout(view, monitor, &style, label_size);
        let origin = self.desktop.top_left();
        let to_canvas = |r: Rect| r.offset(-origin.x, -origin.y);
        let dirty: Vec<Rect> = match &self.last {
            Some((old, old_style)) if *old_style == style => old
                .changed(&marks, &style)
                .into_iter()
                .filter_map(|r| r.intersect(&self.desktop))
                .map(to_canvas)
                .collect(),
            _ => vec![to_canvas(self.desktop)],
        };

        let selection = marks.selection.map(to_canvas);
        let frame: Vec<Rect> = match (marks.frame(&style), selection) {
            (Some(f), Some(s)) => to_canvas(f).subtract(&s),
            _ => Vec::new(),
        };
        let lines = marks.crosshair.map(to_canvas);
        let handles: Vec<Rect> = marks.handles.iter().flatten().copied().map(to_canvas).collect();
        let loupe = marks.loupe;
        let label = to_canvas(loupe.label);
        {
            let (w, h) = (self.surface.width(), self.surface.height());
            let mut canvas = Canvas::new(self.surface.pixels(), w, h).ok_or_else(Error::empty)?;
            for d in &dirty {
                canvas.paint_backdrop(*d, backdrop, selection);
                for mark in frame.iter().chain(&lines).chain(&handles) {
                    if let Some(part) = mark.intersect(d) {
                        canvas.fill(part, ACCENT);
                    }
                }
            }
            // The loupe goes on top of everything and is always in `dirty`.
            canvas.fill(to_canvas(loupe.bounds), LOUPE_FRAME);
            let zoomed_area = to_canvas(loupe.magnifier);
            match magnified {
                Some(m) => canvas.magnify(m, zoomed_area.top_left(), style.zoom),
                None => canvas.fill(zoomed_area, CENTER_DARK),
            }
            let center = to_canvas(loupe.center);
            canvas.outline(center.inflate(1), 1, CENTER_DARK);
            canvas.outline(center, 1, CENTER_LIGHT);
            canvas.fill(label, LABEL_BACKGROUND);
        }
        draw_text(self.surface.dc, font, &text, label);
        let (w, h) = (self.surface.width(), self.surface.height());
        if let Some(mut canvas) = Canvas::new(self.surface.pixels(), w, h) {
            // GDI leaves alpha at zero where it drew text.
            canvas.make_opaque(label);
        }

        let full = self.last.is_none();
        self.last = Some((marks, style));
        if full {
            self.push(None)?;
        } else {
            for d in &dirty {
                self.push(Some(*d))?;
            }
        }
        self.frame_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        Ok(())
    }

    /// Send the bitmap to the compositor: all of it, or only `dirty`.
    fn push(&self, dirty: Option<Rect>) -> Result<()> {
        update_layered(self.hwnd, self.surface.dc, self.desktop, dirty)
    }

    fn font_for(&mut self, dpi: u32) -> HFONT {
        if let Some((d, font)) = self.font {
            if d == dpi {
                return font;
            }
            release_font(self.surface.dc, font);
        }
        let font = create_font(i32::try_from((12 * dpi + 48) / 96).unwrap_or(12));
        self.font = Some((dpi, font));
        font
    }
}

/// Segoe UI with letters `height` pixels tall. Delete it with
/// `release_font` once no longer needed.
pub(crate) fn create_font(height: i32) -> HFONT {
    // SAFETY: creates a font the caller owns.
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            FW_NORMAL.0.try_into().unwrap_or(400),
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        )
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // SAFETY: our own window, which outlives every capture.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        // The window keeps a copy of its last bitmap, as large as the desktop.
        // Replace it with one pixel so it does not stay in memory while idle.
        if let Ok(pixel) = Dib::new(1, 1) {
            let _ = update_layered(
                self.hwnd,
                pixel.dc,
                Rect::new(self.desktop.left, self.desktop.top, self.desktop.left + 1, self.desktop.top + 1),
                None,
            );
        }
        if let Some((_, font)) = self.font.take() {
            release_font(self.surface.dc, font);
        }
    }
}

/// The word for a highlighted level in the label. Elements need none: the
/// highlight shows what they are.
fn level_word(kind: LevelKind) -> Option<&'static str> {
    match kind {
        LevelKind::Element | LevelKind::ChildWindow => None,
        LevelKind::Window => Some("Window"),
        LevelKind::WorkArea => Some("Screen without taskbar"),
        LevelKind::Screen => Some("Screen"),
    }
}

/// Give a layered window the bitmap in `dc`, placed at `area`: all of it, or
/// only `dirty` (in bitmap coordinates).
pub(crate) fn update_layered(hwnd: HWND, dc: HDC, area: Rect, dirty: Option<Rect>) -> Result<()> {
    let position = POINT { x: area.left, y: area.top };
    let size = SIZE { cx: area.width(), cy: area.height() };
    let source = POINT::default();
    let blend = BLENDFUNCTION {
        #[expect(clippy::cast_possible_truncation, reason = "small constants")]
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        #[expect(clippy::cast_possible_truncation, reason = "small constants")]
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let dirty = dirty.map(|d| RECT { left: d.left, top: d.top, right: d.right, bottom: d.bottom });
    let info = UPDATELAYEREDWINDOWINFO {
        cbSize: size_of::<UPDATELAYEREDWINDOWINFO>().try_into().unwrap_or(0),
        hdcDst: HDC::default(),
        pptDst: &raw const position,
        psize: &raw const size,
        hdcSrc: dc,
        pptSrc: &raw const source,
        crKey: COLORREF(0),
        pblend: &raw const blend,
        dwFlags: ULW_ALPHA,
        prcDirty: dirty.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
    };
    // SAFETY: every pointer in `info` refers to a local that outlives the call.
    if unsafe { UpdateLayeredWindowIndirect(hwnd, &raw const info) }.as_bool() {
        Ok(())
    } else {
        Err(Error::from_thread())
    }
}

/// A font still selected into a DC cannot be deleted, so swap in a stock one.
pub(crate) fn release_font(dc: HDC, font: HFONT) {
    // SAFETY: stock objects need no cleanup; the font is ours.
    unsafe {
        SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
        let _ = DeleteObject(font.into());
    }
}

fn measure(dc: HDC, font: HFONT, text: &[u16]) -> (i32, i32) {
    let mut size = SIZE::default();
    // SAFETY: valid DC, font and out pointer.
    unsafe {
        SelectObject(dc, font.into());
        let _ = GetTextExtentPoint32W(dc, text, &raw mut size);
    }
    (size.cx, size.cy)
}

pub(crate) fn draw_text(dc: HDC, font: HFONT, text: &[u16], area: Rect) {
    let mut text = text.to_vec();
    let mut r = RECT { left: area.left, top: area.top, right: area.right, bottom: area.bottom };
    // SAFETY: valid DC and font; DrawTextW reads `text` and writes only `r`.
    unsafe {
        SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00FF_FFFF));
        DrawTextW(dc, &mut text, &raw mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    }
}
