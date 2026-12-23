//! The editor's process: starting it, telling it what to open, and what its
//! window needs from Windows.
//!
//! There is one editor at a time. Its process has a hidden window that other
//! processes post to; see [`WM_APP_OPEN`].

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use capta_core::image::Image;
use capta_editor::{Host, Open, Pasted, Start};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, INPUT, SendInput};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowExW, GetMessageW,
    GetWindowThreadProcessId, HWND_MESSAGE, MSG, PostMessageW, RegisterClassExW, WINDOW_EX_STYLE, WINDOW_STYLE,
    WNDCLASSEXW,
};
use windows::core::{Error, Owned, PCWSTR, w};

use crate::messages::WM_APP_OPEN;
use crate::{clipboard, dialogs, files, log};

/// The first argument of the editor's process. What to open follows as the
/// number of `Open::code`.
const ARGUMENT: &str = "--edit";
const CLASS: PCWSTR = w!("capta.editor");
/// How long a second editor waits for the first to be ready to be told.
const HANDOVER: Duration = Duration::from_secs(10);

/// What to open, if the command line asks for the editor.
pub fn requested(mut arguments: impl Iterator<Item = String>) -> Option<Open> {
    (arguments.next()? == ARGUMENT)
        .then(|| arguments.next().and_then(|code| code.parse().ok()).map_or(Open::Nothing, Open::from_code))
}

pub fn is_running() -> bool {
    inbox().is_some()
}

fn inbox() -> Option<HWND> {
    // SAFETY: a lookup by class name among message-only windows.
    unsafe { FindWindowExW(Some(HWND_MESSAGE), None, CLASS, None) }.ok().filter(|h| !h.is_invalid())
}

/// Show `open` in the editor, starting it if it is not running.
pub fn show(open: Open) -> Result<(), String> {
    if let Some(inbox) = inbox() {
        return tell(inbox, open).map_err(|e| e.to_string());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let child = Command::new(exe).arg(ARGUMENT).arg(open.code().to_string()).spawn().map_err(|e| e.to_string())?;
    let_forward(child.id());
    Ok(())
}

/// Let another process come to the front. When Windows refuses, its window
/// opens behind and its taskbar button flashes.
fn let_forward(process: u32) {
    // Only the program that had the last input may pass this on, and the
    // clicks of a capture were swallowed before they reached any program. An
    // empty mouse event of our own makes that program capta.
    let nothing = [INPUT::default()];
    // SAFETY: no preconditions; the size is that of the struct passed.
    unsafe {
        SendInput(&nothing, size_of::<INPUT>().try_into().unwrap_or(0));
        let _ = AllowSetForegroundWindow(process);
    }
}

fn tell(inbox: HWND, open: Open) -> windows::core::Result<()> {
    let mut process = 0;
    // SAFETY: a valid out pointer.
    unsafe {
        GetWindowThreadProcessId(inbox, Some(&raw mut process));
    }
    let_forward(process);
    // SAFETY: posting never waits.
    unsafe { PostMessageW(Some(inbox), WM_APP_OPEN, WPARAM(0), LPARAM(code(open))) }
}

#[expect(clippy::cast_possible_truncation, reason = "capta is built for 64-bit Windows only")]
const fn code(open: Open) -> isize {
    open.code() as isize
}

/// Run the editor until its window is closed. If there is one already, that
/// one shows `open` instead.
pub fn run(open: Open) -> Result<(), String> {
    let started = Instant::now();
    let _only = loop {
        if let Some(claim) = claim().map_err(|e| e.to_string())? {
            break claim;
        }
        if let Some(inbox) = inbox() {
            return tell(inbox, open).map_err(|e| e.to_string());
        }
        // The other one is starting, or saving before it ends.
        if started.elapsed() > HANDOVER {
            return Err("Another editor is open but does not answer.".into());
        }
        thread::sleep(Duration::from_millis(50));
    };
    let library = files::library_dir().map_err(|e| e.to_string())?;
    log::info("editor started");
    let (sender, asked) = mpsc::channel();
    let host = Box::new(Windows { sender: Some(sender), asked, window: HWND::default() });
    let ended = capta_editor::run(Start { library, open, host });
    log::info("editor closed");
    ended
}

/// The right to be the only editor, held until the process ends.
fn claim() -> windows::core::Result<Option<Owned<HANDLE>>> {
    // SAFETY: a named mutex of which only the existence matters, closed when
    // dropped. The error code is read before anything else can change it.
    unsafe {
        let mutex = CreateMutexW(None, false, w!("Local\\capta-editor"))?;
        let taken = GetLastError() == ERROR_ALREADY_EXISTS;
        let mutex = Owned::new(mutex);
        Ok((!taken).then_some(mutex))
    }
}

/// Windows, as the editor's window sees it.
struct Windows {
    /// For the inbox's thread, until it starts.
    sender: Option<Sender<Open>>,
    asked: Receiver<Open>,
    /// The editor's window, once it has been in front.
    window: HWND,
}

impl Windows {
    /// The editor's window, to own dialogs and the clipboard. A copy can be
    /// ready only after the user went on to another program, so it is
    /// remembered.
    fn owner(&mut self) -> HWND {
        // SAFETY: no preconditions. Only this thread's windows are looked at.
        let active = unsafe { GetActiveWindow() };
        if !active.is_invalid() {
            self.window = active;
        }
        self.window
    }
}

impl Host for Windows {
    fn connect(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        let Some(sender) = self.sender.take() else { return };
        let listen = move || {
            if let Err(e) = listen(&sender, &*wake) {
                log::error(format_args!("the editor cannot be told what to open: {e}"));
            }
        };
        if let Err(e) = thread::Builder::new().name("inbox".into()).spawn(listen) {
            log::error(format_args!("could not start the editor's inbox: {e}"));
        }
    }

    fn asked(&mut self) -> Option<Open> {
        // Called for every frame.
        self.owner();
        self.asked.try_recv().ok()
    }

    fn paste(&mut self) -> Result<Pasted, String> {
        clipboard::paste().map_err(|e| busy(&e))
    }

    fn paste_text(&mut self) -> Option<String> {
        clipboard::paste_text()
    }

    fn copy(&mut self, image: &Image) -> Result<(), String> {
        clipboard::copy_image(self.owner(), image).map_err(|e| busy(&e))
    }

    fn copy_text(&mut self, text: &str) -> Result<(), String> {
        clipboard::copy_text(self.owner(), text).map_err(|e| busy(&e))
    }

    fn choose_images(&mut self) -> Result<Vec<PathBuf>, String> {
        dialogs::open_images(self.owner()).map_err(|e| format!("The dialog could not be opened: {e}"))
    }

    fn choose_target(&mut self) -> Result<Option<PathBuf>, String> {
        dialogs::save_image(self.owner()).map_err(|e| format!("The dialog could not be opened: {e}"))
    }
}

fn busy(e: &Error) -> String {
    log::warn(format_args!("clipboard: {e}"));
    "The clipboard is in use by another program. Try again.".into()
}

/// Receive what other processes ask for, on a thread of its own.
fn listen(sender: &Sender<Open>, wake: &dyn Fn()) -> windows::core::Result<()> {
    // SAFETY: plain class registration, a message-only window and its message
    // loop, all on this thread.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>().try_into().unwrap_or(0),
            lpfnWndProc: Some(inbox_proc),
            hInstance: instance,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&raw const class) == 0 {
            return Err(Error::from_thread());
        }
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            w!("capta editor"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance),
            None,
        )?;
        let mut msg = MSG::default();
        while GetMessageW(&raw mut msg, None, 0, 0).0 > 0 {
            // Posted messages all pass here, so the window needs no state.
            if msg.message == WM_APP_OPEN {
                if sender.send(Open::from_code(msg.lParam.0 as i64)).is_err() {
                    return Ok(());
                }
                wake();
            } else {
                DispatchMessageW(&raw const msg);
            }
        }
    }
    Ok(())
}

unsafe extern "system" fn inbox_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: default handling with the arguments we were given.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use capta_editor::library::CaptureId;

    use super::*;

    #[test]
    fn the_command_line_says_what_to_open() {
        let read = |line: &[&str]| requested(line.iter().map(|s| (*s).to_owned()));
        assert_eq!(read(&[]), None, "the tray");
        assert_eq!(read(&["--other"]), None);
        assert_eq!(read(&["--edit"]), Some(Open::Nothing));
        assert_eq!(read(&["--edit", "-1"]), Some(Open::Clipboard));
        assert_eq!(read(&["--edit", "1766000000000"]), Some(Open::Capture(CaptureId(1_766_000_000_000))));
    }
}
