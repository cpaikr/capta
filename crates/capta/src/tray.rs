//! The notification-area icon, its menu, and the messages it shows.

use capta_core::geom::Rect;
use capta_core::image::{Canvas, Image};
use capta_core::marks::{ACCENT, LOUPE_FRAME};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_ERROR, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, GetSystemMetrics, HICON,
    ICONINFO, MF_SEPARATOR, MF_STRING, PostMessageW, SM_CXSMICON, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_NULL,
};
use windows::core::{PCWSTR, Result, w};

use crate::messages::WM_APP_TRAY;

const ICON_ID: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Capture,
    Repeat,
    Delay,
    CancelDelay,
    OpenEditor,
    OpenSettings,
    Exit,
}

impl Command {
    fn text(self) -> PCWSTR {
        match self {
            Command::Capture => w!("&Capture region\tCtrl+Alt+F12"),
            Command::Repeat => w!("&Repeat last region\tCtrl+Alt+F11"),
            Command::Delay => w!("Capture after a &delay"),
            Command::CancelDelay => w!("Cancel the &delayed capture"),
            Command::OpenEditor => w!("Open &editor\tCtrl+Alt+F10"),
            Command::OpenSettings => w!("Open &settings file"),
            Command::Exit => w!("E&xit"),
        }
    }
}

/// The menu's entries, with a delay entry that cancels one already counting
/// down.
fn menu(counting_down: bool) -> [Command; 6] {
    let delay = if counting_down { Command::CancelDelay } else { Command::Delay };
    [Command::Capture, Command::Repeat, delay, Command::OpenEditor, Command::OpenSettings, Command::Exit]
}

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
}

impl Tray {
    /// Create the icon image. Call [`Tray::add`] to show it.
    pub fn new(hwnd: HWND) -> Result<Tray> {
        Ok(Tray { hwnd, icon: make_icon()? })
    }

    /// Show the icon. Call again after Explorer restarts.
    pub fn add(&self) -> Result<()> {
        let mut data = self.data();
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = WM_APP_TRAY;
        data.hIcon = self.icon;
        copy_wide(&mut data.szTip, "capta: Ctrl+Alt+F12 to capture");
        // SAFETY: `data` is fully initialised and outlives the call.
        unsafe { Shell_NotifyIconW(NIM_ADD, &raw const data) }.ok()
    }

    /// Show a notification from the icon.
    pub fn notify(&self, title: &str, text: &str, error: bool) {
        let mut data = self.data();
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = if error { NIIF_ERROR } else { NIIF_WARNING };
        copy_wide(&mut data.szInfoTitle, title);
        copy_wide(&mut data.szInfo, text);
        // SAFETY: as in `add`. A notification that cannot be shown is already
        // in the log, so a failure here is ignored.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &raw const data);
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>().try_into().unwrap_or(0),
            hWnd: self.hwnd,
            uID: ICON_ID,
            ..Default::default()
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let data = self.data();
        // SAFETY: removes our own icon, then destroys the icon image we made.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &raw const data);
            let _ = DestroyIcon(self.icon);
        }
    }
}

/// Show the menu at the cursor and wait for a choice. This runs a modal loop
/// that dispatches other messages, so call it without holding app state.
pub fn show_menu(hwnd: HWND, counting_down: bool) -> Option<Command> {
    let entries = menu(counting_down);
    // SAFETY: the menu is destroyed before returning. SetForegroundWindow and
    // the WM_NULL post are what Windows needs to close the menu when the user
    // clicks elsewhere.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (i, command) in entries.iter().enumerate() {
            if *command == Command::Exit {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            let _ = AppendMenuW(menu, MF_STRING, i + 1, command.text());
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&raw mut at);
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            at.x,
            at.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        let index = usize::try_from(chosen.0).ok()?.checked_sub(1)?;
        entries.get(index).copied()
    }
}

fn copy_wide(dst: &mut [u16], text: &str) {
    let mut units = text.encode_utf16().take(dst.len() - 1).collect::<Vec<_>>();
    units.push(0);
    dst[..units.len()].copy_from_slice(&units);
}

/// A dark square with an orange selection frame and a crosshair, drawn at the
/// size the notification area uses.
fn make_icon() -> Result<HICON> {
    // SAFETY: GetSystemMetrics has no preconditions.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    let image = icon_pixels(size);
    // SAFETY: the colour bitmap is built from exactly size * size pixels, and
    // the mask is all zeros; with a 32-bit colour bitmap the alpha channel
    // decides transparency. Both are copied into the icon and deleted here.
    unsafe {
        let color = CreateBitmap(size, size, 1, 32, Some(image.pixels().as_ptr().cast()));
        let mask = CreateBitmap(size, size, 1, 1, None);
        let info = ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() };
        let icon = CreateIconIndirect(&raw const info);
        let _ = DeleteObject(mask.into());
        let _ = DeleteObject(color.into());
        icon
    }
}

fn icon_pixels(size: i32) -> Image {
    let mut px = vec![0; usize::try_from(size * size).unwrap_or(0)];
    let line = (size / 16).max(1);
    if let Some(mut c) = Canvas::new(&mut px, size, size) {
        let all = c.bounds();
        c.fill(all.inflate(-line), LOUPE_FRAME);
        c.outline(all, line * 2, ACCENT);
        let mid = size / 2;
        c.fill(
            Rect::new(mid - line / 2 - size / 5, mid - line / 2, mid + (line + 1) / 2 + size / 5, mid + (line + 1) / 2),
            ACCENT,
        );
        c.fill(
            Rect::new(mid - line / 2, mid - line / 2 - size / 5, mid + (line + 1) / 2, mid + (line + 1) / 2 + size / 5),
            ACCENT,
        );
    }
    Image::from_pixels(size, size, px)
        .unwrap_or_else(|| Image::from_pixels(1, 1, vec![ACCENT]).expect("a 1 x 1 image is valid"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_wide_truncates_and_terminates() {
        let mut buf = [7u16; 4];
        copy_wide(&mut buf, "abcdef");
        assert_eq!(buf, [u16::from(b'a'), u16::from(b'b'), u16::from(b'c'), 0]);
    }

    #[test]
    fn icon_is_opaque_at_the_edge_and_centre() {
        let image = icon_pixels(16);
        let at = |x: i32, y: i32| image.pixels()[usize::try_from(y * 16 + x).expect("in range")];
        assert_eq!(at(0, 0), ACCENT);
        assert_eq!(at(8, 8), ACCENT);
        assert_eq!(at(4, 4), LOUPE_FRAME);
    }
}
