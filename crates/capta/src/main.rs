//! capta: a light screenshot tool that lives in the notification area.
//! `ARCHITECTURE.md` describes how the parts fit together.

// No console window. Errors go to the log file and to tray notifications.
#![windows_subsystem = "windows"]

mod app;
mod clipboard;
mod countdown;
mod detection;
mod dialogs;
mod editor;
mod files;
mod hook;
mod log;
mod messages;
mod overlay;
mod preview;
mod saver;
mod screen;
mod tray;
mod uia;
mod watchdog;
mod window;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
use windows::core::{HSTRING, w};

fn main() {
    // All coordinates are physical pixels, on every monitor.
    // SAFETY: called first, before any window exists.
    let dpi_aware = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    let to_edit = editor::requested(std::env::args().skip(1));
    let name = if to_edit.is_some() { "editor" } else { "capta" };
    let log_ready = files::data_dir().and_then(|dir| log::init(&dir, name));
    std::panic::set_hook(Box::new(|info| log::error(format_args!("panic: {info}"))));
    if let Err(e) = &log_ready {
        fatal(&format!("capta cannot write its log in %LOCALAPPDATA%\\capta: {e}"));
    }
    if let Err(e) = dpi_aware {
        log::warn(format_args!("per-monitor DPI awareness is unavailable: {e}"));
    }

    if let Some(open) = to_edit {
        if let Err(e) = editor::run(open) {
            log::error(format_args!("editor: {e}"));
            fatal(&e);
        }
        return;
    }

    // SAFETY: a named mutex that lives until the process ends. Only its
    // existence matters.
    let already_running = unsafe {
        let mutex = CreateMutexW(None, false, w!("Local\\capta-tray"));
        mutex.is_err() || GetLastError() == ERROR_ALREADY_EXISTS
    };
    if already_running {
        log::info("another capta is already running; exiting");
        fatal("capta is already running. Look for its icon in the notification area.");
    }

    if let Err(e) = watchdog::start() {
        log::error(format_args!("could not start the watchdog: {e}"));
        fatal("capta could not start its watchdog thread, so it will not capture.");
    }
    if let Err(e) = app::run() {
        log::error(format_args!("capta stopped: {e}"));
        fatal(&format!("capta stopped because of an error: {e}"));
    }
}

/// Tell the person, since there is no console, and exit.
fn fatal(text: &str) -> ! {
    // SAFETY: a modal message box with valid strings and no owner.
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("capta"), MB_OK | MB_ICONERROR);
    }
    std::process::exit(1);
}
