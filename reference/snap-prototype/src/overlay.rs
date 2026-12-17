//! Full-virtual-desktop overlay: one layered, click-through, topmost, no-activate
//! popup with a per-pixel-alpha surface (dim everywhere, clear hole + border around
//! the selection, and a small label).
//!
//! Click-through matters twice: input must not land on the overlay, and
//! WindowFromPoint / UIA ElementFromPoint must see the app underneath. A layered
//! window with WS_EX_TRANSPARENT is skipped by window hit-testing; the self-test
//! measures whether UIA agrees.

use std::time::Instant;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, Result, w};

use crate::canvas::{BORDER, CLEAR, Canvas, DIM, LABEL_BG, place_label};
use crate::detect::{monitor_at, virtual_desktop};
use crate::geom::Rect;

/// Posted to the overlay when the display configuration changed.
pub const WM_APP_DISPLAY: u32 = WM_APP + 5;

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // The overlay deliberately spans monitors with different DPIs. Do not let the
        // default handling resize it; positions are all physical pixels anyway.
        WM_DPICHANGED => LRESULT(0),
        WM_DISPLAYCHANGE => {
            let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_DISPLAY, WPARAM(0), LPARAM(0)) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

struct Surface {
    dib: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    origin: (i32, i32),
    w: i32,
    h: i32,
}

pub struct Overlay {
    pub hwnd: HWND,
    mem_dc: HDC,
    surface: Option<Surface>,
    /// Canvas-space rects currently painted with something other than DIM.
    drawn: Vec<Rect>,
    font: Option<(u32, HFONT)>,
    /// SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) succeeded.
    pub excluded_from_capture: bool,
    pub visible: bool,
}

impl Overlay {
    pub fn create() -> Result<Overlay> {
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(overlay_proc),
                hInstance: instance,
                lpszClassName: w!("SnapPrototypeOverlay"),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            if RegisterClassExW(&class) == 0 {
                return Err(Error::from_thread());
            }
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("SnapPrototypeOverlay"),
                w!("snap-prototype overlay"),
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
            // Keeps the overlay out of screenshots, including our own BitBlt (the
            // commit path also hides it first, so this is belt and braces).
            let excluded_from_capture = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_ok();
            let mem_dc = CreateCompatibleDC(None);
            if mem_dc.is_invalid() {
                return Err(Error::from_thread());
            }
            Ok(Overlay { hwnd, mem_dc, surface: None, drawn: Vec::new(), font: None, excluded_from_capture, visible: false })
        }
    }

    fn ensure_surface(&mut self, desk: Rect) -> Result<()> {
        if let Some(s) = &self.surface
            && s.origin == (desk.left, desk.top) && s.w == desk.width() && s.h == desk.height() {
                return Ok(());
            }
        self.free_surface();
        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: desk.width(),
                    biHeight: -desk.height(), // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let dib = CreateDIBSection(Some(self.mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old = SelectObject(self.mem_dc, dib.into());
            self.surface = Some(Surface {
                dib,
                old,
                bits: bits as *mut u32,
                origin: (desk.left, desk.top),
                w: desk.width(),
                h: desk.height(),
            });
        }
        Ok(())
    }

    fn free_surface(&mut self) {
        if let Some(s) = self.surface.take() {
            unsafe {
                SelectObject(self.mem_dc, s.old);
                let _ = DeleteObject(s.dib.into());
            }
        }
    }

    fn canvas(&mut self) -> Option<Canvas<'_>> {
        let s = self.surface.as_ref()?;
        // SAFETY: the DIB section stays selected and alive while `self.surface` holds
        // it; GdiFlush is called before reading pixels written by GDI.
        let px = unsafe { std::slice::from_raw_parts_mut(s.bits, (s.w * s.h) as usize) };
        Some(Canvas { px, w: s.w, h: s.h })
    }

    /// Cover the current virtual desktop, fully dimmed, and show without activating.
    pub fn show(&mut self) -> Result<()> {
        let desk = virtual_desktop();
        self.ensure_surface(desk)?;
        self.drawn.clear();
        if let Some(mut c) = self.canvas() {
            let all = c.bounds();
            c.fill(all, DIM);
        }
        self.push(None)?;
        unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
        }
        self.visible = true;
        Ok(())
    }

    /// Toggle WDA_EXCLUDEFROMCAPTURE (the self-test turns it off briefly as a control).
    pub fn set_capture_exclusion(&self, on: bool) -> bool {
        let affinity = if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
        unsafe { SetWindowDisplayAffinity(self.hwnd, affinity).is_ok() }
    }

    pub fn hide(&mut self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.visible = false;
    }

    /// Repaint the selection. `sel` is in screen coordinates. Only the previously and
    /// newly painted areas are touched and pushed to the compositor.
    pub fn set_highlight(&mut self, sel: Option<(Rect, &str)>) -> Result<()> {
        let Some(s) = &self.surface else { return Ok(()) };
        let origin = s.origin;
        let canvas = Rect::new(0, 0, s.w, s.h);
        let old = std::mem::take(&mut self.drawn);
        let mut dirty: Option<Rect> = old.iter().copied().reduce(|a, b| a.union(&b));
        if let Some(mut c) = self.canvas() {
            for r in &old {
                c.fill(*r, DIM);
            }
        }
        if let Some((screen_rect, text)) = sel {
            let dpi = monitor_dpi(screen_rect);
            let border = scale(3, dpi);
            let hole = screen_rect.offset(-origin.0, -origin.1);
            // Keep border and label on the selection's own monitor. At its edges (whole
            // screen, maximized window) the border moves inside the selection.
            let monitor = monitor_at(screen_rect.left + screen_rect.width() / 2, screen_rect.top + screen_rect.height() / 2)
                .full
                .offset(-origin.0, -origin.1);
            let bounds = if monitor.contains_approx(&hole, 0) { monitor } else { canvas };
            let outer = hole.inflate(border).intersect(&bounds).unwrap_or(hole);
            let inner = hole.intersect(&bounds.inflate(-border)).unwrap_or(hole);
            if let Some(mut c) = self.canvas() {
                c.fill(outer, BORDER);
                c.fill(inner, CLEAR);
            }
            // After the fills: the label may have to sit inside the selection.
            let label = self.draw_label(outer, bounds, text, dpi);
            self.drawn.push(outer);
            dirty = Some(dirty.map_or(outer, |d| d.union(&outer)));
            if let Some(l) = label {
                self.drawn.push(l);
                dirty = dirty.map(|d| d.union(&l));
            }
        }
        if let Some(d) = dirty { self.push(Some(d)) } else { Ok(()) }
    }

    /// Draws the label background + text; returns its canvas rect.
    fn draw_label(&mut self, outer: Rect, bounds: Rect, text: &str, dpi: u32) -> Option<Rect> {
        let font = self.font_for(dpi);
        let pad = scale(4, dpi);
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut measure = RECT::default();
        unsafe {
            SelectObject(self.mem_dc, font.into());
            DrawTextW(self.mem_dc, &mut wide, &mut measure, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        }
        let r = place_label(outer, measure.right + 2 * pad, measure.bottom + 2 * pad, scale(2, dpi), bounds);
        if let Some(mut c) = self.canvas() {
            c.fill(r, LABEL_BG);
        }
        unsafe {
            SetBkMode(self.mem_dc, TRANSPARENT);
            SetTextColor(self.mem_dc, COLORREF(0x00FF_FFFF));
            let mut tr = RECT { left: r.left + pad, top: r.top + pad, right: r.right - pad, bottom: r.bottom - pad };
            DrawTextW(self.mem_dc, &mut wide, &mut tr, DT_SINGLELINE | DT_NOPREFIX);
            let _ = GdiFlush();
        }
        // GDI writes alpha 0 for text pixels; the label background is opaque anyway.
        self.canvas()?.make_opaque(r);
        Some(r)
    }

    fn font_for(&mut self, dpi: u32) -> HFONT {
        if let Some((d, f)) = self.font {
            if d == dpi {
                return f;
            }
            self.release_font(f);
        }
        let f = unsafe {
            CreateFontW(
                -(scale(12, dpi)),
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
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
        };
        self.font = Some((dpi, f));
        f
    }

    /// A font still selected into the DC cannot be deleted; swap in a stock one first.
    fn release_font(&self, f: HFONT) {
        unsafe {
            SelectObject(self.mem_dc, GetStockObject(DEFAULT_GUI_FONT));
            let _ = DeleteObject(f.into());
        }
    }

    fn push(&self, dirty: Option<Rect>) -> Result<()> {
        let Some(s) = &self.surface else { return Ok(()) };
        let dst = POINT { x: s.origin.0, y: s.origin.1 };
        let size = SIZE { cx: s.w, cy: s.h };
        let src = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let dirty = dirty.and_then(|d| d.intersect(&Rect::new(0, 0, s.w, s.h)));
        let dirty_rect = dirty.map(|d| RECT { left: d.left, top: d.top, right: d.right, bottom: d.bottom });
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            hdcDst: HDC::default(),
            pptDst: &dst,
            psize: &size,
            hdcSrc: self.mem_dc,
            pptSrc: &src,
            crKey: COLORREF(0),
            pblend: &blend,
            dwFlags: ULW_ALPHA,
            prcDirty: dirty_rect.as_ref().map_or(std::ptr::null(), |r| r as *const RECT),
        };
        unsafe {
            if !UpdateLayeredWindowIndirect(self.hwnd, &info).as_bool() {
                return Err(Error::from_thread());
            }
        }
        Ok(())
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.hide();
        self.free_surface();
        unsafe {
            if let Some((_, f)) = self.font.take() {
                self.release_font(f);
            }
            let _ = DeleteDC(self.mem_dc);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

pub fn monitor_dpi(r: Rect) -> u32 {
    let center = POINT { x: r.left + r.width() / 2, y: r.top + r.height() / 2 };
    let (mut x, mut y) = (96u32, 96u32);
    unsafe {
        let m = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
        if GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_err() {
            x = 96;
        }
    }
    x
}

fn scale(px: i32, dpi: u32) -> i32 {
    (px * dpi as i32 + 48) / 96
}

/// Paint timing helper for diagnostics.
pub fn timed<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let t = Instant::now();
    let v = f();
    (v, t.elapsed().as_secs_f64() * 1000.0)
}
