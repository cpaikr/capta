//! Screen pixels -> memory -> clipboard.

use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_DIB;
use windows::core::{Error, Result};

use crate::canvas::dib_bytes;
use crate::geom::Rect;

pub struct Pixels {
    pub w: i32,
    pub h: i32,
    /// Top-down BGRA.
    pub data: Vec<u32>,
}

impl Pixels {
    /// Share of identical pixels (ignoring alpha), for the self-test.
    pub fn same_share(&self, o: &Pixels) -> f64 {
        if self.w != o.w || self.h != o.h || self.data.is_empty() {
            return 0.0;
        }
        let same = self.data.iter().zip(&o.data).filter(|(a, b)| (*a ^ *b) & 0x00FF_FFFF == 0).count();
        same as f64 / self.data.len() as f64
    }
}

/// Copy a screen rect (physical virtual-desktop pixels) into memory.
pub fn capture_screen(r: Rect) -> Result<Pixels> {
    let (w, h) = (r.width(), r.height());
    if w <= 0 || h <= 0 {
        return Err(Error::empty());
    }
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let result = CreateDIBSection(Some(mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).and_then(|dib| {
            let old = SelectObject(mem, dib.into());
            let blt = BitBlt(mem, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY | CAPTUREBLT);
            let _ = GdiFlush();
            let data = blt.map(|_| std::slice::from_raw_parts(bits as *const u32, (w * h) as usize).to_vec());
            SelectObject(mem, old);
            let _ = DeleteObject(dib.into());
            data
        });
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        Ok(Pixels { w, h, data: result? })
    }
}

/// Replace the clipboard contents with the image as CF_DIB.
pub fn copy_to_clipboard(owner: HWND, p: &Pixels) -> Result<()> {
    let bytes = dib_bytes(p.w, p.h, &p.data);
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let dst = GlobalLock(mem) as *mut u8;
        if dst.is_null() {
            let _ = GlobalFree(Some(mem));
            return Err(Error::from_thread());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        let _ = GlobalUnlock(mem);

        // Another app may hold the clipboard briefly.
        let mut opened = OpenClipboard(Some(owner));
        for _ in 0..10 {
            if opened.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            opened = OpenClipboard(Some(owner));
        }
        if let Err(e) = opened {
            let _ = GlobalFree(Some(mem));
            return Err(e);
        }
        let result = EmptyClipboard().and_then(|_| SetClipboardData(CF_DIB.0 as u32, Some(HANDLE(mem.0))));
        if result.is_err() {
            // Ownership only passes to the system on success.
            let _ = GlobalFree(Some(mem));
        }
        let _ = CloseClipboard();
        result.map(|_| ())
    }
}
