//! Putting a capture on the clipboard.

use std::thread;
use std::time::Duration;

use capta_core::dib;
use capta_core::image::Image;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_DIB;
use windows::core::{Error, Result};

/// Another app may hold the clipboard for a moment; try for up to 200 ms.
const OPEN_TRIES: u32 = 10;
const OPEN_PAUSE: Duration = Duration::from_millis(20);

/// Replace the clipboard contents with `image` as `CF_DIB`, which every
/// program that pastes images accepts.
pub fn copy_image(owner: HWND, image: &Image) -> Result<()> {
    let bytes = dib::write(image);
    // SAFETY: the global block is written within its size, and freed unless
    // SetClipboardData took ownership of it.
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let dst = GlobalLock(memory).cast::<u8>();
        if dst.is_null() {
            let _ = GlobalFree(Some(memory));
            return Err(Error::from_thread());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        let _ = GlobalUnlock(memory);

        let mut opened = OpenClipboard(Some(owner));
        for _ in 1..OPEN_TRIES {
            if opened.is_ok() {
                break;
            }
            thread::sleep(OPEN_PAUSE);
            opened = OpenClipboard(Some(owner));
        }
        if let Err(e) = opened {
            let _ = GlobalFree(Some(memory));
            return Err(e);
        }
        let result = EmptyClipboard().and_then(|()| SetClipboardData(u32::from(CF_DIB.0), Some(HANDLE(memory.0))));
        if result.is_err() {
            let _ = GlobalFree(Some(memory));
        }
        let _ = CloseClipboard();
        result.map(|_| ())
    }
}
