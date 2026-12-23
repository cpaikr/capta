//! The overlay: one layered window over every monitor, drawn with per-pixel
//! alpha from a bitmap in memory.
//!
//! The window is click-through (`WS_EX_TRANSPARENT`), so the app underneath
//! still sees the mouse; the hook swallows the clicks. The window is created
//! once at startup and stays hidden between captures, because creating it took
//! 100-130 ms on a busy PC. The bitmap behind it is allocated per capture and
//! freed afterwards, so it does not count towards idle memory. Each frame
//! repaints and sends to the compositor only the rectangles that changed.
//!
//! The toolbar of a region being adjusted is drawn into the same bitmap, so
//! it is kept out of screen copies with the rest of the overlay, and its
//! clicks reach the capture through the mouse hook like any other.

use std::time::Instant;

use capta_core::capture::{ToolbarView, View};
use capta_core::geom::Rect;
use capta_core::highlight::LevelKind;
use capta_core::image::{Backdrop, Canvas, Image};
use capta_core::marks::{
    ACCENT, CENTER_DARK, CENTER_LIGHT, DASH_LIGHT, FIELD_BACKGROUND, FIELD_EDITING, FIELD_SELECTED, HANDLE_EDGE,
    HANDLE_FILL, LABEL_BACKGROUND, LOUPE_FRAME, Loupe, Marks, Style, TOOLBAR_BACKGROUND, TOOLBAR_EDGE, TOOLBAR_HOVER,
    label_text, scale,
};
use capta_core::toolbar::Control;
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
    /// Fonts made so far, by DPI and face.
    fonts: Vec<(u32, Face, HFONT)>,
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
            fonts: Vec::new(),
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
            None if view.toolbar.is_some() => format!("{}    Enter: copy", label_text(view)),
            None => label_text(view),
        };
        let text: Vec<u16> = text.encode_utf16().collect();
        let font = self.font_for(dpi, Face::Text);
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
        // An adjustable region has a dashed frame, which shows on any picture.
        let dashed = marks.handles.is_some();
        let lines: Vec<Rect> = marks.crosshair.iter().flatten().copied().map(to_canvas).collect();
        let handles: Vec<Rect> = marks.handles.iter().flatten().copied().map(to_canvas).collect();
        let edge = style.frame.max(1);
        // The toolbar goes over the other marks wherever they were repainted.
        let toolbar = marks
            .toolbar
            .filter(|t| dirty.iter().any(|d| d.intersect(&to_canvas(t.layout.bounds)).is_some()))
            .map(|t| self.toolbar_parts(&t, to_canvas));
        {
            let (w, h) = (self.surface.width(), self.surface.height());
            let mut canvas = Canvas::new(self.surface.pixels(), w, h).ok_or_else(Error::empty)?;
            for d in &dirty {
                canvas.paint_backdrop(*d, backdrop, selection);
                for part in frame.iter().filter_map(|f| f.intersect(d)) {
                    if dashed {
                        canvas.fill_dashed(part, style.dash, ACCENT, DASH_LIGHT);
                    } else {
                        canvas.fill(part, ACCENT);
                    }
                }
                for part in lines.iter().filter_map(|l| l.intersect(d)) {
                    canvas.fill(part, ACCENT);
                }
                for h in &handles {
                    if let Some(part) = h.intersect(d) {
                        canvas.fill(part, HANDLE_EDGE);
                    }
                    if let Some(part) = h.inflate(-edge).intersect(d) {
                        canvas.fill(part, HANDLE_FILL);
                    }
                }
            }
            if let Some(t) = &toolbar {
                t.paint(&mut canvas);
            }
        }
        if let Some(t) = &toolbar {
            t.write(self.surface.dc);
            let (w, h) = (self.surface.width(), self.surface.height());
            if let Some(mut canvas) = Canvas::new(self.surface.pixels(), w, h) {
                // GDI leaves alpha at zero where it drew text.
                canvas.make_opaque(t.bounds);
            }
        }
        // The loupe goes on top of everything and is always in `dirty`.
        if let Some(loupe) = marks.loupe {
            self.draw_loupe(&loupe.offset(-origin.x, -origin.y), magnified, style.zoom, (font, &text))?;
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

    /// Draw the loupe, given in canvas coordinates, with `label` in its font.
    fn draw_loupe(
        &mut self,
        loupe: &Loupe,
        magnified: Option<&Image>,
        zoom: i32,
        label: (HFONT, &[u16]),
    ) -> Result<()> {
        {
            let (w, h) = (self.surface.width(), self.surface.height());
            let mut canvas = Canvas::new(self.surface.pixels(), w, h).ok_or_else(Error::empty)?;
            canvas.fill(loupe.bounds, LOUPE_FRAME);
            match magnified {
                Some(m) => canvas.magnify(m, loupe.magnifier.top_left(), zoom),
                None => canvas.fill(loupe.magnifier, CENTER_DARK),
            }
            canvas.outline(loupe.center.inflate(1), 1, CENTER_DARK);
            canvas.outline(loupe.center, 1, CENTER_LIGHT);
            canvas.fill(loupe.label, LABEL_BACKGROUND);
        }
        draw_text(self.surface.dc, label.0, label.1, loupe.label, TEXT_COLOR);
        let (w, h) = (self.surface.width(), self.surface.height());
        if let Some(mut canvas) = Canvas::new(self.surface.pixels(), w, h) {
            // GDI leaves alpha at zero where it drew text.
            canvas.make_opaque(loupe.label);
        }
        Ok(())
    }

    /// Work out what to draw for the toolbar, in canvas coordinates: its
    /// shapes, and its text and icons with their fonts.
    fn toolbar_parts(&mut self, t: &ToolbarView, to_canvas: impl Fn(Rect) -> Rect) -> ToolbarParts {
        let layout = &t.layout;
        let dpi = layout.dpi;
        let text_font = self.font_for(dpi, Face::Text);
        let icon_font = self.font_for(dpi, Face::Icons);
        let thin = scale(1, dpi);
        let mut fills = vec![
            (to_canvas(layout.bounds), TOOLBAR_EDGE),
            (to_canvas(layout.bounds).inflate(-thin), TOOLBAR_BACKGROUND),
        ];
        let mut texts = Vec::new();
        for control in Control::ALL {
            let r = to_canvas(layout.rect(control));
            let hover = t.hover == Some(control);
            if let Some(field) = control.field() {
                let entry = t.entry.filter(|e| e.field == field);
                let shown = entry.map_or_else(|| field.of(t.region).to_string(), |e| e.text());
                let shown: Vec<u16> = shown.encode_utf16().collect();
                let (tw, th) = measure(self.surface.dc, text_font, &shown);
                let text_left = r.left + (r.width() - tw) / 2;
                let text_top = r.top + (r.height() - th) / 2;
                if let Some(e) = entry {
                    fills.push((r, ACCENT));
                    fills.push((r.inflate(-thin), FIELD_EDITING));
                    if e.fresh && tw > 0 {
                        // The size the next digit replaces, shown selected.
                        let selected = Rect::new(text_left - thin, text_top, text_left + tw + thin, text_top + th);
                        fills.push((selected, FIELD_SELECTED));
                    } else {
                        // The caret, after the last digit.
                        let x = text_left + tw;
                        fills.push((Rect::new(x, text_top, x + thin, text_top + th), CENTER_LIGHT));
                    }
                } else {
                    fills.push((r, if hover { ACCENT } else { TOOLBAR_EDGE }));
                    fills.push((r.inflate(-thin), FIELD_BACKGROUND));
                }
                texts.push((shown, r, text_font, TEXT_COLOR));
            } else {
                let (icon, background) = match control {
                    Control::Capture => (ICON_CAPTURE, Some(if hover { ACCENT_HOVER } else { ACCENT })),
                    Control::Edit => (ICON_EDIT, hover.then_some(TOOLBAR_HOVER)),
                    Control::Again => (ICON_AGAIN, hover.then_some(TOOLBAR_HOVER)),
                    Control::Cancel | Control::Width | Control::Height => (ICON_CANCEL, hover.then_some(TOOLBAR_HOVER)),
                };
                if let Some(b) = background {
                    fills.push((r, b));
                }
                texts.push((icon.encode_utf16().collect(), r, icon_font, TEXT_COLOR));
            }
        }
        texts.push(("\u{d7}".encode_utf16().collect(), to_canvas(layout.times), text_font, DIM_TEXT_COLOR));
        ToolbarParts { bounds: to_canvas(layout.bounds), fills, texts }
    }

    /// Send the bitmap to the compositor: all of it, or only `dirty`.
    fn push(&self, dirty: Option<Rect>) -> Result<()> {
        update_layered(self.hwnd, self.surface.dc, self.desktop, dirty)
    }

    fn font_for(&mut self, dpi: u32, face: Face) -> HFONT {
        if let Some((_, _, font)) = self.fonts.iter().find(|(d, f, _)| *d == dpi && *f == face) {
            return *font;
        }
        let font = match face {
            Face::Text => create_font(scale(12, dpi)),
            Face::Icons => create_font_face(scale(16, dpi), ICON_FONT),
        };
        self.fonts.push((dpi, face, font));
        font
    }
}

/// Which font: Segoe UI for text, or Windows 11's icon font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Face {
    Text,
    Icons,
}

const ICON_FONT: windows::core::PCWSTR = w!("Segoe Fluent Icons");
/// Camera, Edit, Refresh and Cancel in Segoe Fluent Icons.
const ICON_CAPTURE: &str = "\u{E722}";
const ICON_EDIT: &str = "\u{E70F}";
const ICON_AGAIN: &str = "\u{E72C}";
const ICON_CANCEL: &str = "\u{E711}";
const ACCENT_HOVER: u32 = 0xFFFF_A640;
/// GDI colours, `0x00BBGGRR`.
const TEXT_COLOR: u32 = 0x00FF_FFFF;
const DIM_TEXT_COLOR: u32 = 0x00B0_B0B0;

/// The toolbar, worked out and ready to draw: shapes first, then text.
struct ToolbarParts {
    bounds: Rect,
    /// Rectangles filled in order, each over the ones before.
    fills: Vec<(Rect, u32)>,
    /// Text centred in a rectangle, in a font and GDI colour.
    texts: Vec<(Vec<u16>, Rect, HFONT, u32)>,
}

impl ToolbarParts {
    fn paint(&self, canvas: &mut Canvas<'_>) {
        for (r, color) in &self.fills {
            canvas.fill(*r, *color);
        }
    }

    fn write(&self, dc: HDC) {
        for (text, r, font, color) in &self.texts {
            draw_text(dc, *font, text, *r, *color);
        }
    }
}

/// Segoe UI with letters `height` pixels tall. Delete it with
/// `release_font` once no longer needed.
pub(crate) fn create_font(height: i32) -> HFONT {
    create_font_face(height, w!("Segoe UI"))
}

fn create_font_face(height: i32, face: windows::core::PCWSTR) -> HFONT {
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
            face,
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
        for (_, _, font) in self.fonts.drain(..) {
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

/// Draw `text` centred in `area`, in `color` (`0x00BBGGRR`).
pub(crate) fn draw_text(dc: HDC, font: HFONT, text: &[u16], area: Rect, color: u32) {
    let mut text = text.to_vec();
    let mut r = RECT { left: area.left, top: area.top, right: area.right, bottom: area.bottom };
    // SAFETY: valid DC and font; DrawTextW reads `text` and writes only `r`.
    unsafe {
        SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(color));
        DrawTextW(dc, &mut text, &raw mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    }
}
