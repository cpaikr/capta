//! The notification-area icon, its menu, and the messages it shows.

use capta_core::shortcuts::Shortcuts;
use capta_editor::language::tr;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_ERROR, NIIF_INFO, NIIF_NOSOUND, NIIF_WARNING, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFY_ICON_INFOTIP_FLAGS, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, GetSystemMetrics, HICON, IMAGE_ICON, LR_DEFAULTCOLOR,
    LoadImageW, MF_SEPARATOR, MF_STRING, PostMessageW, SM_CXSMICON, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_NULL,
};
use windows::core::{HSTRING, PCWSTR, Result};

use crate::messages::WM_APP_TRAY;

const ICON_ID: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Capture,
    Repeat,
    Delay,
    CancelDelay,
    OpenEditor,
    Settings,
    OpenSettings,
    CheckUpdates,
    Releases,
    Exit,
}

impl Command {
    fn text(self, active: Shortcuts, version: Option<&str>) -> HSTRING {
        let (name, shortcut) = match self {
            Command::Capture => (tr("&Capture region", "영역 캡처(&C)"), active[0]),
            Command::Repeat => (tr("&Repeat last region", "마지막 영역 다시 캡처(&R)"), active[1]),
            Command::Delay => (tr("Capture after a &delay", "예약 캡처(&D)"), None),
            Command::CancelDelay => (tr("Cancel the &delayed capture", "예약 캡처 취소(&D)"), None),
            Command::OpenEditor => (tr("Open &editor", "편집기 열기(&E)"), active[2]),
            Command::Settings => (tr("&Settings…", "설정(&S)…"), None),
            Command::OpenSettings => (tr("Open settings &file", "설정 파일 열기(&F)"), None),
            Command::CheckUpdates => (tr("Check for &updates…", "업데이트 확인(&U)…"), None),
            Command::Releases => {
                let version = version.unwrap_or_default();
                return HSTRING::from(capta_editor::tr_format!("Get capta {version}…", "capta {version} 다운로드…"));
            }
            Command::Exit => (tr("E&xit", "종료(&X)"), None),
        };
        shortcut.map_or_else(|| HSTRING::from(name), |key| HSTRING::from(format!("{name}\t{key}")))
    }
}

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    pub active: Shortcuts,
}

impl Tray {
    /// Create the icon image. Call [`Tray::add`] to show it.
    pub fn new(hwnd: HWND) -> Result<Tray> {
        Ok(Tray { hwnd, icon: make_icon()?, active: [None; 3] })
    }

    /// Show the icon. Call again after Explorer restarts.
    pub fn add(&self) -> Result<()> {
        let mut data = self.data();
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = WM_APP_TRAY;
        data.hIcon = self.icon;
        copy_wide(&mut data.szTip, &tip(self.active));
        // SAFETY: `data` is fully initialised and outlives the call.
        unsafe { Shell_NotifyIconW(NIM_ADD, &raw const data) }.ok()
    }

    pub fn update_tip(&self) {
        let mut data = self.data();
        data.uFlags = NIF_TIP;
        copy_wide(&mut data.szTip, &tip(self.active));
        // SAFETY: same icon and lifetime as in add.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &raw const data);
        }
    }

    pub fn notify(&self, title: &str, text: &str, error: bool) {
        self.balloon(title, text, if error { NIIF_ERROR } else { NIIF_WARNING });
    }

    pub fn inform(&self, title: &str, text: &str) {
        self.balloon(title, text, NIIF_INFO | NIIF_NOSOUND);
    }

    fn balloon(&self, title: &str, text: &str, flags: NOTIFY_ICON_INFOTIP_FLAGS) {
        let mut data = self.data();
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = flags;
        copy_wide(&mut data.szInfoTitle, title);
        copy_wide(&mut data.szInfo, text);
        // SAFETY: as in `add`. Windows may suppress notifications.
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
        // SAFETY: Windows copies the notification icon. We own the handle returned by LoadImageW.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &raw const data);
            let _ = DestroyIcon(self.icon);
        }
    }
}

/// Show the menu at the cursor and wait for a choice. This runs a modal loop
/// that dispatches other messages, so call it without holding app state.
pub fn show_menu(hwnd: HWND, counting_down: bool, active: Shortcuts, version: Option<&str>) -> Option<Command> {
    let delay = if counting_down { Command::CancelDelay } else { Command::Delay };
    let mut entries = vec![
        Command::Capture,
        Command::Repeat,
        delay,
        Command::OpenEditor,
        Command::Settings,
        Command::OpenSettings,
        Command::CheckUpdates,
    ];
    if version.is_some() {
        entries.push(Command::Releases);
    }
    entries.push(Command::Exit);
    // SAFETY: the menu is destroyed before returning. SetForegroundWindow and
    // the WM_NULL post are what Windows needs to close the menu when the user
    // clicks elsewhere.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (i, command) in entries.iter().enumerate() {
            if *command == Command::Exit {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            let _ = AppendMenuW(menu, MF_STRING, i + 1, &command.text(active, version));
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

fn tip(active: Shortcuts) -> String {
    active[0].map_or_else(|| "capta".into(), |key| format!("capta: {key}{}", tr(" to capture", "으로 캡처")))
}

fn copy_wide(dst: &mut [u16], text: &str) {
    let mut units = text.encode_utf16().take(dst.len() - 1).collect::<Vec<_>>();
    units.push(0);
    dst[..units.len()].copy_from_slice(&units);
}

/// The program's icon, at the size the notification area uses.
fn make_icon() -> Result<HICON> {
    // SAFETY: resource 1 in capta.rc belongs to this executable. A pointer
    // with only its low word set names an integer resource (MAKEINTRESOURCE).
    unsafe {
        let module = GetModuleHandleW(None)?;
        let size = GetSystemMetrics(SM_CXSMICON).max(16);
        let resource = PCWSTR(std::ptr::without_provenance(1));
        let icon = LoadImageW(Some(module.into()), resource, IMAGE_ICON, size, size, LR_DEFAULTCOLOR)?;
        Ok(HICON(icon.0))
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
