//! Monitors, copying screen pixels, and the mouse pointer.

use std::thread;
use std::time::{Duration, Instant};

use capta_core::geom::{Point, Rect};
use capta_core::highlight::Monitor;
use capta_core::image::Image;
use capta_core::toolbar::Screen;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, EnumDisplayMonitors, GdiFlush, GetDC, GetMonitorInfoW, HBITMAP, HDC, HGDIOBJ, HMONITOR,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, CopyIcon, DI_NORMAL, DestroyIcon, DrawIconEx, GetCursorInfo, GetCursorPos, GetIconInfo,
    GetSystemMetrics, HICON, ICONINFO, SM_CXDOUBLECLK, SM_CXDRAG, SM_CXVIRTUALSCREEN, SM_CYDOUBLECLK, SM_CYDRAG,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SetCursorPos,
};
use windows::core::{BOOL, Error, Result};

/// The rectangle around every monitor, in physical pixels.
pub fn virtual_desktop() -> Rect {
    // SAFETY: GetSystemMetrics has no preconditions.
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        Rect::at(Point::new(x, y), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN))
    }
}

/// Every monitor's rectangle.
pub fn monitors() -> Vec<Rect> {
    unsafe extern "system" fn add(_: HMONITOR, _: HDC, r: *mut RECT, list: LPARAM) -> BOOL {
        // SAFETY: `list` is the vector passed to EnumDisplayMonitors below,
        // which outlives the enumeration, and `r` is the monitor's rectangle
        // for this call.
        unsafe {
            let list = &mut *(list.0 as *mut Vec<Rect>);
            if let Some(r) = r.as_ref() {
                list.push(rect_from(*r));
            }
        }
        true.into()
    }
    let mut list: Vec<Rect> = Vec::new();
    // SAFETY: the callback only pushes onto `list`, which lives until
    // EnumDisplayMonitors returns.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM((&raw mut list) as isize));
    }
    list
}

/// Every monitor with its effective DPI.
pub fn screens() -> Vec<Screen> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, r: *mut RECT, list: LPARAM) -> BOOL {
        // SAFETY: as in `monitors`; the handle is valid for this call.
        unsafe {
            let list = &mut *(list.0 as *mut Vec<Screen>);
            if let Some(r) = r.as_ref() {
                let (mut dpi, mut unused) = (96, 96);
                if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut dpi, &raw mut unused).is_err() {
                    dpi = 96;
                }
                list.push(Screen { rect: rect_from(*r), dpi });
            }
        }
        true.into()
    }
    let mut list: Vec<Screen> = Vec::new();
    // SAFETY: the callback only pushes onto `list`, which lives until
    // EnumDisplayMonitors returns.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM((&raw mut list) as isize));
    }
    list
}

/// The monitor nearest to `p`, and its effective DPI.
pub fn monitor_at(p: Point) -> (Rect, u32) {
    let (monitor, info) = monitor_info(p);
    let (mut dpi, mut unused) = (96, 96);
    // SAFETY: a monitor handle from MonitorFromPoint and valid out pointers.
    if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut dpi, &raw mut unused) }.is_err() {
        dpi = 96;
    }
    (info.map_or_else(virtual_desktop, |i| rect_from(i.rcMonitor)), dpi)
}

/// The monitor nearest to `p`, with and without the taskbar.
pub fn monitor(p: Point) -> Monitor {
    match monitor_info(p).1 {
        Some(info) => Monitor { full: rect_from(info.rcMonitor), work: rect_from(info.rcWork) },
        None => Monitor { full: virtual_desktop(), work: virtual_desktop() },
    }
}

fn monitor_info(p: Point) -> (HMONITOR, Option<MONITORINFO>) {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>().try_into().unwrap_or(0), ..Default::default() };
    // SAFETY: valid out pointer; MONITOR_DEFAULTTONEAREST always gives a monitor.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: p.x, y: p.y }, MONITOR_DEFAULTTONEAREST);
        let ok = GetMonitorInfoW(monitor, &raw mut info).as_bool();
        (monitor, ok.then_some(info))
    }
}

pub fn cursor_pos() -> Point {
    let mut p = POINT::default();
    // SAFETY: valid out pointer. On failure the point stays at the origin.
    unsafe {
        let _ = GetCursorPos(&raw mut p);
    }
    Point::new(p.x, p.y)
}

/// Wait until the compositor has shown two more frames, so a window hidden
/// just before is gone from the screen, but at most 100 ms. `DwmFlush` waits
/// for the next frame with a change, which can take seconds when nothing else
/// on screen moves (seen when repeating a region).
pub fn wait_for_frames() {
    const FRAMES: u64 = 2;
    const LIMIT: Duration = Duration::from_millis(100);
    let refreshes = || {
        let mut timing =
            DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>().try_into().unwrap_or(0), ..Default::default() };
        // SAFETY: valid out pointer of the size given in cbSize; a null window
        // asks about the whole desktop.
        unsafe { DwmGetCompositionTimingInfo(HWND::default(), &raw mut timing) }.ok().map(|()| timing.cRefresh)
    };
    let Some(first) = refreshes() else {
        thread::sleep(Duration::from_millis(35));
        return;
    };
    let started = Instant::now();
    while started.elapsed() < LIMIT {
        thread::sleep(Duration::from_millis(2));
        if refreshes().is_some_and(|n| n >= first + FRAMES) {
            return;
        }
    }
}

/// Move the mouse pointer to `p`, or as near as a monitor allows, and return
/// where that is. Between monitors of different sizes part of the desktop has
/// no monitor, and Windows keeps the pointer off it. The position is worked out
/// here rather than read back: with the mouse hook installed, the pointer
/// lands a moment later, and reading it at once could give where it was. The
/// hook does not report these moves.
pub fn move_pointer(p: Point) -> Point {
    let on = monitor(p).full;
    let p = Point::new(p.x.clamp(on.left, on.right - 1), p.y.clamp(on.top, on.bottom - 1));
    // SAFETY: SetCursorPos has no preconditions; on failure the pointer stays.
    unsafe {
        let _ = SetCursorPos(p.x, p.y);
    }
    p
}

/// How far the mouse must move with the button down before it counts as a
/// drag, as set in Windows.
pub fn drag_threshold() -> i32 {
    // SAFETY: GetSystemMetrics has no preconditions.
    unsafe { GetSystemMetrics(SM_CXDRAG).max(GetSystemMetrics(SM_CYDRAG)) }
}

/// How soon, and how near, a second click must follow the first to make a
/// double-click, as set in Windows: the time, and the pixels allowed on
/// either side.
pub fn double_click() -> (Duration, i32) {
    // SAFETY: neither call has preconditions.
    unsafe {
        let time = Duration::from_millis(GetDoubleClickTime().into());
        let reach = GetSystemMetrics(SM_CXDOUBLECLK).max(GetSystemMetrics(SM_CYDOUBLECLK)) / 2;
        (time, reach)
    }
}

fn rect_from(r: RECT) -> Rect {
    Rect::new(r.left, r.top, r.right, r.bottom)
}

/// A 32-bit top-down DIB section selected into its own memory DC. The pixels
/// can be read and written directly once `GdiFlush` has run.
pub struct Dib {
    pub dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    width: i32,
    height: i32,
}

impl Dib {
    pub fn new(width: i32, height: i32) -> Result<Dib> {
        if width <= 0 || height <= 0 {
            return Err(Error::empty());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>().try_into().unwrap_or(0),
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: every handle is checked, and released below or in Drop.
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return Err(Error::from_thread());
            }
            let mut bits = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(Some(dc), &raw const info, DIB_RGB_COLORS, &raw mut bits, None, 0) {
                Ok(b) if !bits.is_null() => b,
                Ok(b) => {
                    let _ = DeleteObject(b.into());
                    let _ = DeleteDC(dc);
                    return Err(Error::empty());
                }
                Err(e) => {
                    let _ = DeleteDC(dc);
                    return Err(e);
                }
            };
            let old = SelectObject(dc, bitmap.into());
            Ok(Dib { dc, bitmap, old, bits: bits.cast(), width, height })
        }
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    /// The pixels, after waiting for GDI to finish drawing into them.
    pub fn pixels(&mut self) -> &mut [u32] {
        let len = usize::try_from(self.width).unwrap_or(0) * usize::try_from(self.height).unwrap_or(0);
        // SAFETY: the DIB section holds width * height pixels and stays alive
        // and selected while `self` does; GdiFlush makes GDI's writes visible,
        // and `&mut self` keeps any other access out.
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, len)
        }
    }

    pub fn snapshot(&mut self) -> Option<Image> {
        let (width, height) = (self.width, self.height);
        Image::from_pixels(width, height, self.pixels().to_vec())
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        // SAFETY: deselect before deleting, as GDI requires.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Copy `area` of the screen. Windows excluded from capture, such as the
/// overlay, are left out. `CAPTUREBLT` is not used: with the compositor on,
/// layered windows such as menus and tooltips are copied without it, and it
/// can make the pointer flicker.
pub fn copy(area: Rect) -> Result<Image> {
    let mut dib = Dib::new(area.width(), area.height())?;
    // SAFETY: the screen DC is released on every path.
    let copied = unsafe {
        let screen = GetDC(None);
        let result = BitBlt(dib.dc, 0, 0, area.width(), area.height(), Some(screen), area.left, area.top, SRCCOPY);
        ReleaseDC(None, screen);
        result
    };
    copied?;
    let mut image = dib.snapshot().ok_or_else(Error::empty)?;
    image.make_opaque();
    Ok(image)
}

/// The mouse pointer as it looked when a capture started.
pub struct Pointer {
    icon: HICON,
    /// Where the pointer image's top-left corner goes on the desktop.
    at: Point,
}

impl Pointer {
    /// `None` when the pointer is hidden, for example while typing.
    pub fn take() -> Option<Pointer> {
        let mut info = CURSORINFO { cbSize: size_of::<CURSORINFO>().try_into().unwrap_or(0), ..Default::default() };
        // SAFETY: valid out pointers. The copied icon is destroyed in Drop, and
        // GetIconInfo's bitmaps are deleted here.
        unsafe {
            GetCursorInfo(&raw mut info).ok()?;
            if info.flags != CURSOR_SHOWING || info.hCursor.is_invalid() {
                return None;
            }
            let icon = CopyIcon(HICON(info.hCursor.0)).ok()?;
            let mut icon_info = ICONINFO::default();
            let hotspot = if GetIconInfo(icon, &raw mut icon_info).is_ok() {
                let _ = DeleteObject(icon_info.hbmMask.into());
                if !icon_info.hbmColor.is_invalid() {
                    let _ = DeleteObject(icon_info.hbmColor.into());
                }
                Point::new(
                    i32::try_from(icon_info.xHotspot).unwrap_or(0),
                    i32::try_from(icon_info.yHotspot).unwrap_or(0),
                )
            } else {
                Point::default()
            };
            Some(Pointer { icon, at: Point::new(info.ptScreenPos.x - hotspot.x, info.ptScreenPos.y - hotspot.y) })
        }
    }

    /// Draw the pointer into `image`, which shows the desktop from `origin`.
    pub fn draw_into(&self, image: &mut Image, origin: Point) -> Result<()> {
        let mut dib = Dib::new(image.width(), image.height())?;
        dib.pixels().copy_from_slice(image.pixels());
        // SAFETY: drawing into our own DIB with an icon we own.
        unsafe {
            DrawIconEx(dib.dc, self.at.x - origin.x, self.at.y - origin.y, self.icon, 0, 0, 0, None, DI_NORMAL)?;
        }
        image.pixels_mut().copy_from_slice(dib.pixels());
        image.make_opaque();
        Ok(())
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        // SAFETY: the icon is our own copy.
        unsafe {
            let _ = DestroyIcon(self.icon);
        }
    }
}
