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
use capta_core::image::{Backdrop, Image};
use capta_core::marks::{
    ACCENT, CENTER_DARK, CENTER_LIGHT, DASH_LIGHT, FIELD_BACKGROUND, FIELD_EDITING, FIELD_SELECTED, HANDLE_EDGE,
    HANDLE_FILL, LOUPE_FRAME, Loupe, Marks, Style, TOOLBAR_BACKGROUND, TOOLBAR_EDGE, TOOLBAR_HOVER, label_text, scale,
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
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, IDC_HAND, LoadCursorW, RegisterClassExW, SW_HIDE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowDisplayAffinity, SetWindowPos, ShowWindow,
    ULW_ALPHA, UPDATELAYEREDWINDOWINFO, UpdateLayeredWindowIndirect, WDA_EXCLUDEFROMCAPTURE, WINDOW_EX_STYLE,
    WM_DPICHANGED, WNDCLASSEXW, WNDPROC, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Error, PCWSTR, Result, w};

use crate::screen::{Dib, monitor_at};

const CLASS: PCWSTR = w!("capta.overlay");

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // The overlay spans monitors with different scaling on purpose, and
        // works in physical pixels. Keep Windows from resizing it.
        WM_DPICHANGED => LRESULT(0),
        // SAFETY: default handling with the arguments we were given.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// A static, click-through outline and dim backdrop. The selection overlay and its input
/// hooks are already gone, so the app keeps receiving wheel and drag input.
pub(crate) struct ScrollFrame(HWND);

impl ScrollFrame {
    pub(crate) fn show(area: Rect) -> Result<Self> {
        let (monitor, dpi) = monitor_at(area.center());
        let thickness = scale(2, dpi);
        let desktop = crate::screen::virtual_desktop();
        let bounds = capta_core::scroll::frame_bounds(area, monitor, desktop, thickness);
        let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let frame = Self(create_window(w!("capta.scroll.frame"), Some(overlay_proc), w!("capta"), style, desktop)?);
        // SAFETY: our own top-level window. Only an inset edge can be
        // visible in a screen copy if exclusion is unavailable.
        if let Err(error) = unsafe { SetWindowDisplayAffinity(frame.0, WDA_EXCLUDEFROMCAPTURE) }
            && !bounds.inflate(-thickness).encloses(&area)
        {
            return Err(error);
        }
        let mut surface = Dib::new(desktop.width(), desktop.height())?;
        capta_core::scroll::paint_frame(&mut surface.canvas(), desktop.top_left(), area, bounds, dpi);
        update_layered(frame.0, surface.dc, desktop, None)?;
        show_on_top(frame.0)?;
        Ok(frame)
    }
}

impl Drop for ScrollFrame {
    fn drop(&mut self) {
        // SAFETY: owned by this UI thread, including on partial startup.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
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
    /// Create the hidden window. Call once at startup.
    pub fn create() -> Result<OverlayWindow> {
        let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let hwnd = create_window(CLASS, Some(overlay_proc), w!("capta"), style, Rect::new(0, 0, 1, 1))?;
        // SAFETY: our own window.
        let excluded_from_capture = unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) }.is_ok();
        Ok(OverlayWindow { hwnd, excluded_from_capture })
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
        show_on_top(overlay.hwnd)?;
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
        let text: Vec<u16> = label_text(view, capta_editor::language::current()).encode_utf16().collect();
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
        let mut canvas = self.surface.canvas();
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
                if let Some(part) = h.inflate(-style.frame).intersect(d) {
                    canvas.fill(part, HANDLE_FILL);
                }
            }
        }
        // The toolbar goes over the other marks wherever they were repainted.
        if let Some(t) = marks.toolbar
            && dirty.iter().any(|d| d.intersect(&to_canvas(t.layout.bounds)).is_some())
        {
            self.draw_toolbar(&t, to_canvas);
        }
        // The loupe goes on top of everything and is always in `dirty`.
        if let Some(l) = marks.loupe {
            let loupe = Loupe {
                bounds: to_canvas(l.bounds),
                magnifier: to_canvas(l.magnifier),
                center: to_canvas(l.center),
                label: to_canvas(l.label),
            };
            self.draw_loupe(&loupe, magnified, style.zoom, (font, &text));
        }

        if let Some((pane, scale_dpi)) = marks.pane {
            use capta_core::scroll::Mode;
            let arrow_font = self.font_for(scale_dpi, Face::Text);
            for (mode, button) in pane.buttons(scale_dpi) {
                let r = to_canvas(button);
                if dirty.iter().any(|d| d.intersect(&r).is_some()) {
                    self.surface.canvas().fill(r, ACCENT);
                    let arrow = match mode {
                        Mode::Down => "↓",
                        Mode::Right => "→",
                        Mode::Both => "↘",
                        Mode::Manual => continue,
                    };
                    draw_text(&mut self.surface, arrow_font, &arrow.encode_utf16().collect::<Vec<_>>(), r, ON_ACCENT);
                }
            }
        }
        let full = self.last.is_none();
        self.last = Some((marks, style));
        let parts: Vec<Option<Rect>> = if full { vec![None] } else { dirty.into_iter().map(Some).collect() };
        for part in parts {
            update_layered(self.hwnd, self.surface.dc, self.desktop, part)?;
        }
        self.frame_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        Ok(())
    }

    /// Draw the loupe, given in canvas coordinates, with `label` in its font.
    fn draw_loupe(&mut self, loupe: &Loupe, magnified: Option<&Image>, zoom: i32, label: (HFONT, &[u16])) {
        let mut canvas = self.surface.canvas();
        canvas.fill(loupe.bounds, LOUPE_FRAME);
        match magnified {
            Some(m) => canvas.magnify(m, loupe.magnifier.top_left(), zoom),
            None => canvas.fill(loupe.magnifier, CENTER_DARK),
        }
        canvas.outline(loupe.center.inflate(1), 1, CENTER_DARK);
        canvas.outline(loupe.center, 1, CENTER_LIGHT);
        draw_text(&mut self.surface, label.0, label.1, loupe.label, TEXT_COLOR);
    }

    /// Draw the toolbar. `to_canvas` turns desktop into canvas coordinates.
    fn draw_toolbar(&mut self, t: &ToolbarView, to_canvas: impl Fn(Rect) -> Rect) {
        let layout = &t.layout;
        let dpi = layout.dpi;
        let text_font = self.font_for(dpi, Face::Text);
        let number = self.font_for(dpi, Face::Number);
        let s = |px| scale(px, dpi);
        let thin = scale(1, dpi);
        let bounds = to_canvas(layout.bounds);
        let mut canvas = self.surface.canvas();
        canvas.fill_rounded(bounds, s(7), TOOLBAR_BACKGROUND);
        for (before, after) in [(Control::Scroll, Control::Width), (Control::Height, Control::Again)] {
            let x = i32::midpoint(to_canvas(layout.rect(before)).right, to_canvas(layout.rect(after)).left);
            let y = bounds.center().y;
            canvas.fill(Rect::new(x, y - s(12), x + thin, y + s(12)), 0xFF60_6267);
        }
        for control in Control::ALL {
            let r = to_canvas(layout.rect(control));
            let hover = t.hover == Some(control);
            if let Some(field) = control.field() {
                let entry = t.entry.filter(|e| e.field == field);
                let shown = entry.map_or_else(|| field.of(t.region).to_string(), |e| e.text());
                let shown: Vec<u16> = shown.encode_utf16().collect();
                let (tw, th) = measure(self.surface.dc, number, &shown);
                let text_left = r.left + (r.width() - tw) / 2;
                let text_top = r.top + (r.height() - th) / 2;
                let mut canvas = self.surface.canvas();
                if let Some(e) = entry {
                    canvas.fill_rounded(r, s(4), ACCENT);
                    canvas.fill_rounded(r.inflate(-thin), s(3), FIELD_EDITING);
                    if e.fresh && tw > 0 {
                        // The size the next digit replaces, shown selected.
                        let selected = Rect::new(text_left - thin, text_top, text_left + tw + thin, text_top + th);
                        canvas.fill(selected, FIELD_SELECTED);
                    } else {
                        // The caret, after the last digit.
                        let x = text_left + tw;
                        canvas.fill(Rect::new(x, text_top, x + thin, text_top + th), CENTER_LIGHT);
                    }
                } else {
                    canvas.fill_rounded(r, s(4), if hover { ACCENT } else { TOOLBAR_EDGE });
                    canvas.fill_rounded(r.inflate(-thin), s(3), FIELD_BACKGROUND);
                }
                draw_text(&mut self.surface, number, &shown, r.inflate(-s(2)), TEXT_COLOR);
            } else {
                self.draw_button(control, r, hover, dpi);
            }
        }
        let times: Vec<u16> = "\u{d7}".encode_utf16().collect();
        draw_text(&mut self.surface, text_font, &times, to_canvas(layout.times), DIM_TEXT_COLOR);
    }

    fn draw_button(&mut self, control: Control, r: Rect, hover: bool, dpi: u32) {
        let s = |px| scale(px, dpi);
        let icon_font = self.font_for(dpi, Face::Icons);
        let caption = self.font_for(dpi, Face::Caption);
        let number = self.font_for(dpi, Face::Number);
        let background = match control {
            Control::Capture if hover => ACCENT_HOVER,
            Control::Capture => ACCENT,
            _ if hover => TOOLBAR_HOVER,
            _ => TOOLBAR_BACKGROUND,
        };
        self.surface.canvas().fill_rounded(r, s(4), background);
        let label = match control {
            Control::Capture => capta_editor::language::tr("Capture", "캡처"),
            Control::Edit => capta_editor::language::tr("Edit", "편집"),
            Control::Scroll => capta_editor::language::tr("Scroll", "스크롤"),
            Control::Again | Control::Cancel => "",
            Control::Width | Control::Height => unreachable!(),
        };
        let mut icon = r.inflate(-s(3));
        if !label.is_empty() {
            icon.bottom = r.top + s(29);
            let line = Rect::new(r.left + s(2), icon.bottom, r.right - s(2), r.bottom - s(2));
            let color = if control == Control::Capture { ON_ACCENT } else { TEXT_COLOR };
            draw_text(&mut self.surface, caption, &label.encode_utf16().collect::<Vec<_>>(), line, color);
        }
        let c = icon.center();
        let centered = |w, h| Rect::new(c.x - s(w), c.y - s(h), c.x + s(w), c.y + s(h));
        let mut canvas = self.surface.canvas();
        let (glyph, color) = match control {
            Control::Capture => {
                let ink = 0xFF20_1400;
                canvas.fill_rounded(centered(10, 7), s(2), ink);
                canvas.fill_rounded(Rect::new(c.x - s(4), c.y - s(9), c.x + s(4), c.y), s(2), ink);
                canvas.fill_rounded(centered(5, 5), s(5), background);
                canvas.fill_rounded(centered(3, 3), s(3), ink);
                return;
            }
            Control::Edit => (ICON_EDIT, 0x00FF_C988),
            Control::Scroll => {
                canvas.fill_rounded(centered(8, 10), s(3), 0xFF83_DFC8);
                canvas.fill_rounded(centered(8, 10).inflate(-s(2)), s(1), background);
                draw_text(&mut self.surface, number, &[0x2195], icon, 0x00C8_DF83);
                return;
            }
            Control::Again => (ICON_AGAIN, TEXT_COLOR),
            Control::Cancel => (ICON_CANCEL, TEXT_COLOR),
            Control::Width | Control::Height => unreachable!(),
        };
        draw_text(&mut self.surface, icon_font, &glyph.encode_utf16().collect::<Vec<_>>(), icon, color);
    }

    fn font_for(&mut self, dpi: u32, face: Face) -> HFONT {
        if let Some((_, _, font)) = self.fonts.iter().find(|(d, f, _)| *d == dpi && *f == face) {
            return *font;
        }
        let font = match face {
            Face::Text => create_font(scale(12, dpi)),
            Face::Icons => create_font_face(scale(18, dpi), ICON_FONT),
            Face::Caption => create_font_face(scale(12, dpi), w!("Segoe UI Semibold")),
            Face::Number => create_font(scale(14, dpi)),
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
    Caption,
    Number,
}

const ICON_FONT: windows::core::PCWSTR = w!("Segoe Fluent Icons");
/// Edit, Refresh and Cancel in Segoe Fluent Icons.
const ICON_EDIT: &str = "\u{E70F}";
const ICON_AGAIN: &str = "\u{E72C}";
const ICON_CANCEL: &str = "\u{E711}";
const ACCENT_HOVER: u32 = 0xFFFF_A02B;
/// GDI colours, `0x00BBGGRR`.
const TEXT_COLOR: u32 = 0x00F2_F2F2;
const DIM_TEXT_COLOR: u32 = 0x00B8_B8B8;
/// On the orange button.
const ON_ACCENT: u32 = 0x0000_1420;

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
            let _ = update_layered(self.hwnd, pixel.dc, Rect::at(self.desktop.top_left(), 1, 1), None);
        }
        for (_, _, font) in self.fonts.drain(..) {
            release_font(self.surface.dc, font);
        }
    }
}

/// Create a window of capta's own at `area`, not shown yet, whose messages
/// `proc` answers.
pub fn create_window(class: PCWSTR, proc: WNDPROC, title: PCWSTR, style: WINDOW_EX_STYLE, area: Rect) -> Result<HWND> {
    // SAFETY: the class struct is fully initialised and the names are static.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let info = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>().try_into().unwrap_or(0),
            lpfnWndProc: proc,
            hInstance: instance,
            lpszClassName: class,
            // Only the countdown and the preview are ever under the pointer.
            hCursor: LoadCursorW(None, IDC_HAND)?,
            ..Default::default()
        };
        // Fails when the class is there from an earlier window, which does no
        // harm. After any other failure there is no window either.
        RegisterClassExW(&raw const info);
        CreateWindowExW(
            style,
            class,
            title,
            WS_POPUP,
            area.left,
            area.top,
            area.width(),
            area.height(),
            None,
            None,
            Some(instance),
            None,
        )
    }
}

/// Show a window over all others, without giving it the focus.
pub fn show_on_top(hwnd: HWND) -> Result<()> {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
    // SAFETY: a window of our own.
    unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) }
}

/// Give a layered window the bitmap in `dc`, placed at `area`: all of it, or
/// only `dirty` (in bitmap coordinates).
pub(crate) fn update_layered(hwnd: HWND, dc: HDC, area: Rect, dirty: Option<Rect>) -> Result<()> {
    let position = POINT { x: area.left, y: area.top };
    let size = SIZE { cx: area.width(), cy: area.height() };
    let source = POINT::default();
    #[expect(clippy::cast_possible_truncation, reason = "small constants")]
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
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

/// Draw `text` centred in `area`, in `color` (`0x00BBGGRR`), and make `area`
/// opaque again, because GDI leaves alpha at zero where it draws text.
pub(crate) fn draw_text(surface: &mut Dib, font: HFONT, text: &[u16], area: Rect, color: u32) {
    let mut text = text.to_vec();
    let mut r = RECT { left: area.left, top: area.top, right: area.right, bottom: area.bottom };
    // SAFETY: valid DC and font; DrawTextW reads `text` and writes only `r`.
    unsafe {
        SelectObject(surface.dc, font.into());
        SetBkMode(surface.dc, TRANSPARENT);
        SetTextColor(surface.dc, COLORREF(color));
        DrawTextW(surface.dc, &mut text, &raw mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    }
    surface.canvas().make_opaque(area);
}
