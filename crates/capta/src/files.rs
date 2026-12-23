//! capta's folder in the user's local app data: settings, log and library.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use capta_core::settings::{DEFAULT_FILE, Settings, SettingsError};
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

/// The capture library's folder.
pub fn library_dir() -> std::io::Result<PathBuf> {
    Ok(data_dir()?.join("library"))
}

fn settings_path() -> std::io::Result<PathBuf> {
    Ok(data_dir()?.join("settings.toml"))
}

#[derive(Debug)]
pub enum LoadError {
    Read(std::io::Error),
    Invalid(SettingsError),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Read(e) => write!(f, "could not read settings.toml: {e}"),
            LoadError::Invalid(e) => write!(f, "settings.toml: {e}"),
        }
    }
}

/// Read the settings. A missing file means the defaults.
pub fn load_settings() -> Result<Settings, LoadError> {
    let path = settings_path().map_err(LoadError::Read)?;
    match fs::read_to_string(path) {
        Ok(text) => Settings::parse(&text).map_err(LoadError::Invalid),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(LoadError::Read(e)),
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
    // SAFETY: plain ShellExecuteW calls with valid strings. A result above 32
    // means success.
    let opened = unsafe { ShellExecuteW(Some(owner), w!("open"), &file, None, None, SW_SHOWNORMAL) };
    if opened.0 as usize > 32 {
        return Ok(());
    }
    // SAFETY: as above.
    let notepad = unsafe { ShellExecuteW(Some(owner), w!("open"), w!("notepad.exe"), &file, None, SW_SHOWNORMAL) };
    if notepad.0 as usize > 32 {
        Ok(())
    } else {
        Err(std::io::Error::other(format!("ShellExecuteW failed with code {}", notepad.0 as usize)))
    }
}
