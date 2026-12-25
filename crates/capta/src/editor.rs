//! The editor's process: starting it, telling it what to open, and what its
//! window needs from Windows.
//!
//! There is one editor at a time. Its process has a hidden window, the inbox,
//! that other processes post to; see [`WM_APP_OPEN`].

use std::cell::OnceCell;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use capta_core::geom::{Point, Rect};
use capta_core::image::Image;
use capta_editor::library::CaptureId;
use capta_editor::{Ask, Host, Open, Pasted, Start};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, INPUT, SendInput};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW,
    GetMessageW, GetWindowThreadProcessId, MSG, PostMessageW, PostQuitMessage, RegisterClassExW, WM_DESTROY,
    WM_ENDSESSION, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{Error, Owned, PCWSTR, w};

use crate::messages::{WM_APP_CLOSING, WM_APP_OPEN};
use crate::{clipboard, dialogs, files, log, screen};

/// The first argument of the editor's process. What to open follows as the
/// number of `Open::code`.
const ARGUMENT: &str = "--edit";
const CLASS: PCWSTR = w!("capta.editor");
/// How long a second editor waits for the first to be ready to be told.
const HANDOVER: Duration = Duration::from_secs(10);
/// How long a shutdown may wait for the last edits. Windows itself gives a
/// process about 5 s.
const SHUTDOWN: Duration = Duration::from_secs(4);

/// What to open, if the command line asks for the editor.
pub fn requested(mut arguments: impl Iterator<Item = String>) -> Option<Open> {
    (arguments.next()? == ARGUMENT)
        .then(|| arguments.next().and_then(|code| code.parse().ok()).map_or(Open::Nothing, Open::from_code))
}

pub fn is_running() -> bool {
    inbox().is_some()
}

fn inbox() -> Option<HWND> {
    // SAFETY: a lookup by class name.
    unsafe { FindWindowW(CLASS, None) }.ok().filter(|h| !h.is_invalid())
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
        if let Err(e) = AllowSetForegroundWindow(process) {
            log::warn(format_args!("the editor may open behind other windows: {e}"));
        }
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
    let ended = capta_editor::run(Start { library, open, host: Box::new(Windows::new()) });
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
    sender: Sender<Ask>,
    asked: Receiver<Ask>,
    /// Makes the window look at `asked`, once it is there.
    wake: Option<Wake>,
    /// The editor's window, once it has been in front.
    window: HWND,
    inbox: Option<JoinHandle<()>>,
    /// Told when everything is saved.
    closed: Option<Sender<()>>,
    dialog: Option<JoinHandle<()>>,
}

type Wake = Arc<dyn Fn() + Send + Sync>;

impl Windows {
    fn new() -> Windows {
        let (sender, asked) = mpsc::channel();
        Windows { sender, asked, wake: None, window: HWND::default(), inbox: None, closed: None, dialog: None }
    }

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

    /// Show a dialog on a thread of its own, so that the window behind it
    /// keeps drawing and hearing from the tray. The dialog blocks its input.
    fn dialog(&mut self, show: impl FnOnce(HWND) -> Ask + Send + 'static) {
        // Its keys pressed twice arrive here before it blocks the window.
        if self.dialog.as_ref().is_some_and(|d| !d.is_finished()) {
            return;
        }
        let Some(wake) = self.wake.clone() else { return };
        // A number, because handles cannot cross threads.
        let owner = self.owner().0 as isize;
        let sender = self.sender.clone();
        let work = move || {
            // SAFETY: joins this thread to an apartment of its own, which
            // dialogs need, and leaves it when the dialog is gone.
            let joined = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            let _ = sender.send(show(HWND(owner as *mut _)));
            if joined {
                // SAFETY: as above.
                unsafe { CoUninitialize() };
            }
            wake();
        };
        match thread::Builder::new().name("dialog".into()).spawn(work) {
            Ok(thread) => self.dialog = Some(thread),
            Err(e) => log::error(format_args!("could not start a dialog's thread: {e}")),
        }
    }
}

fn unopened(e: &Error) -> String {
    log::warn(format_args!("dialog: {e}"));
    format!("The dialog could not be opened: {e}")
}

impl Host for Windows {
    fn screen(&self) -> Option<(Rect, f32)> {
        // The main screen has the origin, and the window opens on it.
        let (_, dpi) = screen::monitor_at(Point::default());
        Some((screen::monitor(Point::default()).work, f32::from(u16::try_from(dpi).ok()?) / 96.0))
    }

    fn connect(&mut self, wake: Wake) {
        self.wake = Some(wake.clone());
        let (closed, told) = mpsc::channel();
        self.closed = Some(closed);
        let inbox = Inbox { sender: self.sender.clone(), wake, closed: told };
        let listen = move || {
            if let Err(e) = listen(inbox) {
                log::error(format_args!("the editor cannot be told what to open: {e}"));
            }
        };
        match thread::Builder::new().name("inbox".into()).spawn(listen) {
            Ok(thread) => self.inbox = Some(thread),
            Err(e) => log::error(format_args!("could not start the editor's inbox: {e}")),
        }
    }

    fn asked(&mut self) -> Option<Ask> {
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

    fn copy(&mut self, image: &Image, capture: Option<CaptureId>) -> Result<(), String> {
        clipboard::copy_image(self.owner(), image, capture).map_err(|e| busy(&e))
    }

    fn copy_text(&mut self, text: &str) -> Result<(), String> {
        clipboard::copy_text(self.owner(), text).map_err(|e| busy(&e))
    }

    fn choose_images(&mut self) {
        self.dialog(|owner| Ask::Images(dialogs::open_images(owner).map_err(|e| unopened(&e))));
    }

    fn choose_target(&mut self) {
        self.dialog(|owner| Ask::Target(dialogs::save_image(owner).map_err(|e| unopened(&e))));
    }

    fn closing(&mut self) {
        // From now on another process finds no editor, and starts one that
        // waits for this one to end.
        if let Some(inbox) = inbox() {
            // SAFETY: posting never waits.
            let _ = unsafe { PostMessageW(Some(inbox), WM_APP_CLOSING, WPARAM(0), LPARAM(0)) };
        }
    }

    fn closed(&mut self) {
        // The inbox may be holding up Windows' shutdown for this.
        self.closed = None;
        if let Some(thread) = self.inbox.take() {
            // Told again, because the first time may have come before its
            // window was there.
            let started = Instant::now();
            while !thread.is_finished() && started.elapsed() < Duration::from_secs(1) {
                self.closing();
                thread::sleep(Duration::from_millis(5));
            }
        }
        // What was asked for while the window was closing.
        for ask in self.asked.try_iter() {
            if let Ask::Open(open @ (Open::Capture(_) | Open::Clipboard)) = ask
                && let Err(e) = show(open)
            {
                log::error(format_args!("could not start another editor: {e}"));
            }
        }
    }
}

fn busy(e: &Error) -> String {
    log::warn(format_args!("clipboard: {e}"));
    "The clipboard is in use by another program. Try again.".into()
}

/// What the inbox's window needs, on its thread.
struct Inbox {
    sender: Sender<Ask>,
    wake: Wake,
    /// Disconnected when everything is saved.
    closed: Receiver<()>,
}

thread_local! {
    static INBOX: OnceCell<Inbox> = const { OnceCell::new() };
}

impl Inbox {
    fn ask(&self, ask: Ask) {
        // Only fails when the editor has closed.
        let _ = self.sender.send(ask);
        (self.wake)();
    }
}

/// Receive what other processes ask for, and hear when Windows shuts down, on
/// a thread of its own. winit's own window tells nobody about a shutdown.
fn listen(inbox: Inbox) -> windows::core::Result<()> {
    INBOX.with(|cell| {
        let _ = cell.set(inbox);
    });
    // SAFETY: plain class registration, a window that is never shown, and its
    // message loop, all on this thread. It is a top-level window because
    // message-only ones do not hear of a shutdown.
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
            WS_EX_TOOLWINDOW,
            CLASS,
            w!("capta editor"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;
        let mut msg = MSG::default();
        while GetMessageW(&raw mut msg, None, 0, 0).0 > 0 {
            DispatchMessageW(&raw const msg);
        }
    }
    Ok(())
}

unsafe extern "system" fn inbox_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let with = |act: &dyn Fn(&Inbox)| INBOX.with(|cell| cell.get().into_iter().for_each(act));
    match msg {
        WM_APP_OPEN => with(&|inbox| inbox.ask(Ask::Open(Open::from_code(lparam.0 as i64)))),
        WM_ENDSESSION if wparam.0 != 0 => with(&|inbox| {
            // Windows ends the process once this returns.
            inbox.ask(Ask::End);
            let _ = inbox.closed.recv_timeout(SHUTDOWN);
        }),
        WM_APP_CLOSING => {
            // SAFETY: our own window, on its own thread.
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        // SAFETY: ends this thread's message loop.
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        // SAFETY: default handling with the arguments we were given.
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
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
