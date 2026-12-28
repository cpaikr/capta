//! The notification-area icon, its menu, and the messages it shows.

use capta_core::marks::icon;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_ERROR, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyMenu, GetSystemMetrics, HICON, ICONINFO, MF_SEPARATOR,
    MF_STRING, PostMessageW, SM_CXSMICON, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WM_NULL,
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
            Command::Capture => w!("&Capture region\tPrint Screen"),
            Command::Repeat => w!("&Repeat last region\tCtrl+Alt+F11"),
            Command::Delay => w!("Capture after a &delay"),
            Command::CancelDelay => w!("Cancel the &delayed capture"),
            Command::OpenEditor => w!("Open &editor\tCtrl+Alt+F10"),
            Command::OpenSettings => w!("Open &settings file"),
            Command::Exit => w!("E&xit"),
        }
    }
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
        copy_wide(&mut data.szTip, "capta: Print Screen to capture");
        // SAFETY: `data` is fully initialised and outlives the call.
        unsafe { Shell_NotifyIconW(NIM_ADD, &raw const data) }.ok()
    }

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
        // SAFETY: removes our own icon.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &raw const data);
        }
    }
}

/// Show the menu at the cursor and wait for a choice. This runs a modal loop
/// that dispatches other messages, so call it without holding app state.
pub fn show_menu(hwnd: HWND, counting_down: bool) -> Option<Command> {
    let delay = if counting_down { Command::CancelDelay } else { Command::Delay };
    let entries = [Command::Capture, Command::Repeat, delay, Command::OpenEditor, Command::OpenSettings, Command::Exit];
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
        let at = crate::screen::cursor_pos();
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

/// The program's icon, at the size the notification area uses.
fn make_icon() -> Result<HICON> {
    // SAFETY: GetSystemMetrics has no preconditions.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    let image = icon(size);
    // SAFETY: the colour bitmap is built from exactly size * size pixels, and
    // the mask is all zeros; with a 32-bit colour bitmap the alpha channel
    // decides transparency. Both are copied into the icon and deleted here.
    unsafe {
        let color = CreateBitmap(size, size, 1, 32, Some(image.pixels().as_ptr().cast()));
        let mask = CreateBitmap(size, size, 1, 1, None);
        let info = ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() };
        let made = CreateIconIndirect(&raw const info);
        let _ = DeleteObject(mask.into());
        let _ = DeleteObject(color.into());
        made
    }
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
}
