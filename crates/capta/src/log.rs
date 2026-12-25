//! The log file. A tray app has no console, so this is where errors and
//! timings go.
//!
//! Never log window titles, element names, file contents or anything captured.
//! Sizes, positions, timings and error codes are fine.

use std::fmt::Display;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

use windows::Win32::System::SystemInformation::GetLocalTime;

/// Above this size the log is moved aside at startup, keeping one old file.
const KEEP_BYTES: u64 = 1024 * 1024;

static FILE: Mutex<Option<File>> = Mutex::new(None);

/// Open `<name>.log` in `dir`, moving a large one to `<name>.old.log` first.
/// Each process has its own, so neither moves the file the other writes to. If
/// another program holds it, such as a backup, it grows until a later start.
pub fn init(dir: &Path, name: &str) -> std::io::Result<()> {
    let path = dir.join(format!("{name}.log"));
    if fs::metadata(&path).is_ok_and(|m| m.len() > KEEP_BYTES) {
        let _ = fs::rename(&path, dir.join(format!("{name}.old.log")));
    }
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    *FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(file);
    Ok(())
}

pub fn info(message: impl Display) {
    write("INFO ", &message);
}

pub fn warn(message: impl Display) {
    write("WARN ", &message);
}

pub fn error(message: impl Display) {
    write("ERROR", &message);
}

fn write(level: &str, message: &dyn Display) {
    // SAFETY: GetLocalTime only fills in the returned struct.
    let t = unsafe { GetLocalTime() };
    let line = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} {level} {message}\r\n",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    );
    // A failed log write has nowhere else to go, so it is dropped.
    if let Some(file) = FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_mut() {
        let _ = file.write_all(line.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::OpenOptionsExt;

    use super::*;

    #[test]
    fn a_full_log_that_another_program_holds_goes_on() {
        const READ_AND_WRITE: u32 = 3;
        let dir = std::env::temp_dir().join(format!("capta-log-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("a folder");
        let path = dir.join("capta.log");
        fs::write(&path, vec![b'\n'; 2 << 20]).expect("a full log");
        // Without the right to rename or delete it.
        let held = OpenOptions::new().read(true).share_mode(READ_AND_WRITE).open(&path).expect("the log");
        assert!(init(&dir, "capta").is_ok());
        drop(held);
        FILE.lock().expect("the log").take();
        fs::remove_dir_all(&dir).expect("removed");
    }
}
