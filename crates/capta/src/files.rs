//! capta's folder in the user's local app data: settings, log and library.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::Command;

use capta_core::settings::{DEFAULT_FILE, Settings};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

/// `%LOCALAPPDATA%\capta`, created if missing.
pub fn data_dir() -> std::io::Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| std::io::Error::new(ErrorKind::NotFound, "LOCALAPPDATA is not set"))?;
    let dir = PathBuf::from(base).join("capta");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn library_dir() -> std::io::Result<PathBuf> {
    Ok(data_dir()?.join("library"))
}

pub fn settings_path() -> std::io::Result<PathBuf> {
    Ok(data_dir()?.join("settings.toml"))
}

/// Read the settings. A missing file means the defaults.
pub fn load_settings() -> Result<Settings, String> {
    let unreadable = |e: std::io::Error| format!("could not read settings.toml: {e}");
    let path = settings_path().map_err(unreadable)?;
    match fs::read_to_string(path) {
        Ok(text) => Settings::parse(&text).map_err(|e| format!("settings.toml: {e}")),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(unreadable(e)),
    }
}

/// Open the settings file in the program Windows uses for `.toml` files, or in
/// Notepad if there is none. Writes the default file first if it is missing.
pub fn open_settings(owner: HWND) -> std::io::Result<()> {
    let path = settings_path()?;
    if !path.exists() {
        fs::write(&path, DEFAULT_FILE)?;
    }
    let file = HSTRING::from(path.as_os_str());
    // SAFETY: a plain ShellExecuteW call with valid strings. A result above 32
    // means success.
    let opened = unsafe { ShellExecuteW(Some(owner), w!("open"), &file, None, None, SW_SHOWNORMAL) };
    if opened.0 as usize <= 32 {
        Command::new("notepad.exe").arg(path).spawn()?;
    }
    Ok(())
}
