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
mod hotkeys;
mod log;
mod messages;
mod overlay;
mod preview;
mod saver;
mod screen;
mod scrolling;
mod tray;
mod uia;
mod updates;
mod watchdog;
mod window;

use capta_editor::language::tr;
use capta_editor::tr_format;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
use windows::core::{HSTRING, w};

fn main() {
    // All coordinates are physical pixels, on every monitor.
    // SAFETY: called first, before any window exists.
    let dpi_aware = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    // SAFETY: reads the current user's display language without arguments.
    let display = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    capta_editor::language::set_display_language(capta_core::settings::Language::from_display_language(display));
    let to_edit = editor::requested(std::env::args().skip(1));
    if to_edit.is_none()
        && let Ok(dir) = files::library_dir()
    {
        capta_editor::language::set(capta_editor::library::Library::saved_language(&dir));
    }
    // Held until the process ends. Taken before the log is opened, because
    // that may move away the file that the running tray writes to.
    let _only = to_edit.is_none().then(|| match editor::claim(w!("Local\\capta-tray")) {
        Ok(Some(claim)) => claim,
        _ => fatal(tr(
            "capta is already running. Look for its icon in the notification area.",
            "capta가 이미 실행 중입니다. 알림 영역에서 아이콘을 찾으세요.",
        )),
    });
    let name = if to_edit.is_some() { "editor" } else { "capta" };
    let log_ready = files::data_dir().and_then(|dir| log::init(&dir, name));
    std::panic::set_hook(Box::new(|info| log::error(format_args!("panic: {info}"))));
    if let Err(e) = &log_ready {
        fatal(&tr_format!(
            "capta cannot write its log in %LOCALAPPDATA%\\capta: {e}",
            "%LOCALAPPDATA%\\capta에 로그를 기록하지 못했습니다. {e}"
        ));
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

    if let Err(e) = watchdog::start() {
        log::error(format_args!("could not start the watchdog: {e}"));
        fatal(tr(
            "capta could not start its watchdog thread, so it will not capture.",
            "안전 감시 기능을 시작할 수 없어 캡처를 중단합니다.",
        ));
    }
    if let Err(e) = app::run() {
        log::error(format_args!("capta stopped: {e}"));
        fatal(&tr_format!("capta stopped because of an error: {e}", "오류로 capta를 종료합니다. {e}"));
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
