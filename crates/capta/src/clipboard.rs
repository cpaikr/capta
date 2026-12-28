//! Images and text on the Windows clipboard.

use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use capta_core::dib;
use capta_core::image::Image;
use capta_editor::library::CaptureId;
use capta_editor::{Pasted, files};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{Error, Result, w};

/// Another app may hold the clipboard for a moment; try for up to 200 ms.
const OPEN_TRIES: u32 = 10;
const OPEN_PAUSE: Duration = Duration::from_millis(20);

/// The clipboard while it is open. Dropping it closes it.
struct Open;

impl Open {
    fn new(owner: Option<HWND>) -> Result<Open> {
        // SAFETY: opening has no preconditions; closed again in Drop.
        let open = || unsafe { OpenClipboard(owner) };
        for _ in 1..OPEN_TRIES {
            if open().is_ok() {
                return Ok(Open);
            }
            thread::sleep(OPEN_PAUSE);
        }
        open().map(|()| Open)
    }

    /// A copy of what is there in `format`.
    #[expect(clippy::unused_self, reason = "proof that the clipboard is open")]
    fn bytes(&self, format: u32) -> Option<Vec<u8>> {
        // SAFETY: the clipboard is open. The handle belongs to it and stays
        // valid meanwhile, and only as many bytes as the block holds are read.
        unsafe {
            let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
            let size = GlobalSize(memory);
            let from = GlobalLock(memory).cast::<u8>();
            if from.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(from, size).to_vec();
            let _ = GlobalUnlock(memory);
            Some(bytes)
        }
    }

    #[expect(clippy::unused_self, reason = "proof that the clipboard is open")]
    fn files(&self) -> Vec<PathBuf> {
        // SAFETY: the clipboard is open, so its file list stays valid. Each
        // buffer has room for the name and its final zero.
        unsafe {
            let Ok(list) = GetClipboardData(u32::from(CF_HDROP.0)) else { return Vec::new() };
            let list = HDROP(list.0);
            let count = DragQueryFileW(list, u32::MAX, None);
            let name = |i| {
                let length = usize::try_from(DragQueryFileW(list, i, None)).unwrap_or(0);
                let mut name = vec![0; length + 1];
                DragQueryFileW(list, i, Some(&mut name));
                PathBuf::from(std::ffi::OsString::from_wide(&name[..length]))
            };
            (0..count).map(name).collect()
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: opened in `new`, on this thread.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Changes whenever something is put on the clipboard.
pub fn sequence() -> u32 {
    // SAFETY: no preconditions.
    unsafe { GetClipboardSequenceNumber() }
}

/// Offer PNG first for transparency and an opaque DIB for older apps. If it is the whole of a saved capture,
/// its number goes along in a format of capta's own: see [`capture`].
pub fn copy_image(owner: HWND, image: &Image, capture: Option<CaptureId>) -> Result<()> {
    let id = capture.map(|c| (own_format(), c.0.to_le_bytes().to_vec()));
    let mut formats = Vec::new();
    if image.pixels().iter().any(|p| p >> 24 != 255) {
        // SAFETY: the format name is a static, terminated string.
        let png = unsafe { RegisterClipboardFormatW(w!("PNG")) };
        if png == 0 {
            return Err(Error::from_thread());
        }
        formats.push((png, files::png(image).map_err(|_| Error::new(windows::Win32::Foundation::E_FAIL, "PNG"))?));
    }
    formats.push((u32::from(CF_DIB.0), dib::write(image)));
    formats.extend(id);
    replace(owner, &formats)
}

/// The capture that the image on the clipboard is the whole of, if the editor
/// copied it.
pub fn capture() -> Option<CaptureId> {
    let bytes = Open::new(None).ok()?.bytes(own_format())?;
    Some(CaptureId(i64::from_le_bytes(bytes.get(..8)?.try_into().ok()?)))
}

fn own_format() -> u32 {
    // SAFETY: registering a format name has no preconditions.
    unsafe { RegisterClipboardFormatW(w!("capta.capture")) }
}

pub fn copy_text(owner: HWND, text: &str) -> Result<()> {
    let bytes: Vec<u8> = text.replace('\n', "\r\n").encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    replace(owner, &[(u32::from(CF_UNICODETEXT.0), bytes)])
}

fn replace(owner: HWND, formats: &[(u32, Vec<u8>)]) -> Result<()> {
    // Prepared first, so the clipboard is open only for a moment.
    let blocks = formats.iter().map(|(format, bytes)| Ok((*format, Block::new(bytes)?)));
    let blocks = blocks.collect::<Result<Vec<_>>>()?;
    let _open = Open::new(Some(owner))?;
    // SAFETY: the clipboard is open.
    unsafe { EmptyClipboard()? };
    for (format, block) in blocks {
        block.give(format)?;
    }
    Ok(())
}

/// Memory to be handed to the clipboard. Dropping it frees it.
struct Block(HGLOBAL);

impl Block {
    fn new(bytes: &[u8]) -> Result<Block> {
        // SAFETY: the block is written within its size.
        unsafe {
            let block = Block(GlobalAlloc(GMEM_MOVEABLE, bytes.len())?);
            let to = GlobalLock(block.0).cast::<u8>();
            if to.is_null() {
                return Err(Error::from_thread());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
            let _ = GlobalUnlock(block.0);
            Ok(block)
        }
    }

    /// Put it on the clipboard, which must be open.
    fn give(self, format: u32) -> Result<()> {
        // SAFETY: from here on the memory belongs to the clipboard, unless
        // this fails.
        unsafe { SetClipboardData(format, Some(HANDLE(self.0.0)))? };
        std::mem::forget(self);
        Ok(())
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        // SAFETY: allocated in `new`, and not given away.
        unsafe {
            let _ = GlobalFree(Some(self.0));
        }
    }
}

/// The image or image files on the clipboard. A PNG comes first, because the
/// bitmap formats lose or garble transparency in many programs.
pub fn paste() -> Result<Pasted> {
    let open = Open::new(None)?;
    // SAFETY: registering a format name has no preconditions.
    let png = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    let image = open.bytes(png).and_then(|b| files::from_png(&b)).or_else(|| {
        let formats = [CF_DIBV5, CF_DIB].map(|f| u32::from(f.0));
        formats.into_iter().find_map(|f| dib::read(&open.bytes(f)?))
    });
    if let Some(image) = image {
        return Ok(Pasted::Image(image));
    }
    let files = open.files();
    Ok(if files.is_empty() { Pasted::Nothing } else { Pasted::Files(files) })
}

pub fn paste_text() -> Option<String> {
    let bytes = Open::new(None).ok()?.bytes(u32::from(CF_UNICODETEXT.0))?;
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
    Some(String::from_utf16_lossy(&units[..end]))
}
