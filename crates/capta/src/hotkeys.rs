//! The tray owns the global shortcuts. The editor stages a settings file,
//! then asks the tray to register its keys and commit the file together.
use std::fs;
use std::io::Write as _;
use std::path::Path;

use capta_core::settings::{DEFAULT_FILE, Settings};
use capta_core::shortcuts::{self, Shortcut, Shortcuts};
use capta_editor::language::tr;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey, VK_F1,
    VK_SNAPSHOT,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW};
use windows::core::w;

use crate::{files, log, messages::WM_APP_SETTINGS};

/// Use the combination itself as the ID so reassigning it never loses the key.
fn binding(key: Shortcut) -> (i32, HOT_KEY_MODIFIERS, u32) {
    let mut mods = MOD_NOREPEAT;
    if key.modifiers.contains("Ctrl") {
        mods |= MOD_CONTROL;
    }
    if key.modifiers.contains("Alt") {
        mods |= MOD_ALT;
    }
    if key.modifiers.contains("Shift") {
        mods |= MOD_SHIFT;
    }
    let vk = match key.key {
        "Print Screen" => u32::from(VK_SNAPSHOT.0),
        name if name.len() == 1 => u32::from(name.as_bytes()[0]),
        name => u32::from(VK_F1.0) + name[1..].parse::<u32>().expect("validated function key") - 1,
    };
    let id = ((mods.0 & 7) << 8 | vk).cast_signed();
    (id, mods, vk)
}

pub fn action(active: Shortcuts, id: usize) -> Option<usize> {
    active.iter().position(|k| k.is_some_and(|key| usize::try_from(binding(key).0) == Ok(id)))
}

pub fn bind(hwnd: HWND, key: Shortcut) -> bool {
    let (id, mods, vk) = binding(key);
    // SAFETY: register a validated combination on the tray's own thread.
    if let Err(e) = unsafe { RegisterHotKey(Some(hwnd), id, mods, vk) } {
        log::error(format_args!("could not register {key}: {e}"));
        return false;
    }
    true
}

fn unbind(hwnd: HWND, key: Shortcut) {
    // SAFETY: this ID belongs to this window's shortcut set.
    if let Err(e) = unsafe { UnregisterHotKey(Some(hwnd), binding(key).0) } {
        log::error(format_args!("could not unregister {key}: {e}"));
    }
}

const SAVED: usize = 1;
const CONFLICT: usize = 2;

pub fn commit(hwnd: HWND, active: &mut Shortcuts) -> LRESULT {
    let Ok(path) = files::settings_path() else { return LRESULT(0) };
    let pending = path.with_extension("pending");
    let Ok(text) = fs::read_to_string(&pending) else { return LRESULT(0) };
    let Ok(next) = Settings::parse(&text) else { return LRESULT(0) };
    let keys = next.shortcuts;
    let result = shortcuts::apply(
        active,
        keys,
        |key| {
            bind(hwnd, key)
                .then_some(())
                .ok_or_else(|| CONFLICT + keys.iter().position(|k| *k == Some(key)).unwrap_or_default())
        },
        |key| unbind(hwnd, key),
        || {
            fs::rename(&pending, &path).map_err(|e| {
                log::error(format_args!("could not save settings: {e}"));
                0
            })
        },
    );
    LRESULT(result.err().unwrap_or(SAVED).cast_signed())
}

fn stage(path: &Path, original: Settings, next: Settings) -> Result<(), String> {
    let source = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => DEFAULT_FILE.to_owned(),
        Err(e) => return Err(e.to_string()),
    };
    if Settings::parse(&source) != Ok(original) {
        return Err(tr(
            "Settings changed elsewhere. Reopen Settings.",
            "설정 파일이 변경되었습니다. 설정을 다시 여세요.",
        )
        .into());
    }
    let text = next.updated(&source)?;
    let mut file = fs::File::create_new(path.with_extension("pending")).map_err(|e| e.to_string())?;
    file.write_all(text.as_bytes()).and_then(|()| file.sync_all()).map_err(|e| e.to_string())
}

pub fn save(original: Settings, next: Settings) -> Result<(), String> {
    let path = files::settings_path().map_err(|e| e.to_string())?;
    let pending = path.with_extension("pending");
    // Only one editor instance can stage settings. Discard a crashed editor's draft.
    let _ = fs::remove_file(&pending);
    stage(&path, original, next)?;
    let mut reply = 0;
    // SAFETY: no pointers cross processes. Windows writes to reply before returning.
    let answered = unsafe {
        FindWindowW(w!("capta.tray"), None).is_ok_and(|tray| {
            SendMessageTimeoutW(
                tray,
                WM_APP_SETTINGS,
                WPARAM(0),
                LPARAM(0),
                SMTO_BLOCK | SMTO_ABORTIFHUNG,
                2000,
                Some(&raw mut reply),
            )
            .0 != 0
        })
    };
    if answered && reply == SAVED {
        return Ok(());
    }
    let _ = fs::remove_file(pending);
    if let Some(Some(key)) = next.shortcuts.get(reply.wrapping_sub(CONFLICT)) {
        return Err(format!(
            "{key} {}",
            tr("is unavailable. Try another shortcut.", "단축키를 사용할 수 없습니다. 다른 키를 선택하세요.")
        ));
    }
    Err(tr(
        "Could not save. Check that capta is running in the tray.",
        "저장하지 못했습니다. 트레이에서 capta가 실행 중인지 확인하세요.",
    )
    .into())
}
