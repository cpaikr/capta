//! Only the tray checks for releases. Neither HTTP nor a user prompt runs on its input thread.
use std::ffi::c_void;
use std::fs;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use capta_core::updates::{Checks, Notice};
use capta_editor::language::{self, tr};
use capta_editor::tr_format;
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_DISABLE_AUTHENTICATION, WINHTTP_DISABLE_COOKIES, WINHTTP_DISABLE_REDIRECTS,
    WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_ICONINFORMATION, MB_OK, MB_YESNO, MessageBoxW, SW_SHOWNORMAL};
use windows::core::{HSTRING, PCWSTR, w};

use crate::{files, tray::Tray};

pub struct Updates {
    checks: Checks,
    path: Option<PathBuf>,
    pending: Option<Receiver<Vec<u8>>>,
}

fn enabled() -> bool {
    files::load_settings().is_ok_and(|s| s.automatic_updates)
}

impl Updates {
    pub fn new() -> Self {
        let path = files::data_dir().ok().map(|dir| dir.join("updates.json"));
        let checks =
            path.as_ref().and_then(|p| fs::read(p).ok()).map_or_else(Checks::default, |data| Checks::restore(&data));
        Self { checks, path, pending: None }
    }

    fn save(&self) {
        if let Some(path) = &self.path {
            let temp = path.with_extension("pending");
            if fs::write(&temp, self.checks.snapshot()).and_then(|()| fs::rename(temp, path)).is_err() {
                crate::log::warn("could not save update check history");
            }
        }
    }

    pub fn available(&self) -> Option<String> {
        self.checks.available()
    }

    /// Check the clock once a minute. Poll faster only while waiting for a reply.
    pub fn interval_ms(&self) -> u32 {
        if self.pending.is_some() { 500 } else { 60_000 }
    }

    pub fn check(&mut self, manual: bool) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        if !self.checks.begin(now, manual, manual || enabled()) {
            return;
        }
        self.save();
        let (send, receive) = mpsc::channel();
        self.pending = Some(receive);
        // A failed spawn also disconnects the channel, like a failed request.
        let _ = thread::Builder::new().name("release check".into()).spawn(move || {
            let _ = send.send(fetch().unwrap_or_default());
        });
    }

    /// Defer results while selecting, scrolling or waiting for a delayed capture.
    pub fn tick(&mut self, tray: &Tray) {
        if let Some(receive) = &self.pending {
            let body = match receive.try_recv() {
                Ok(data) => data,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Vec::new(),
            };
            self.pending = None;
            let notice = self.checks.finish(&body, enabled());
            self.save();
            match notice {
                Notice::Silent => {}
                Notice::Failed => tray.inform(
                    "capta",
                    tr(
                        "Couldn’t check for updates. Try again from the tray menu.",
                        "업데이트를 확인하지 못했습니다. 트레이 메뉴에서 다시 시도하세요.",
                    ),
                ),
                Notice::Current => {
                    let version = env!("CARGO_PKG_VERSION");
                    tray.inform(
                        "capta",
                        &tr_format!("capta {version} is up to date.", "capta {version}은 최신 버전입니다."),
                    );
                }
                Notice::Available(version) => tray.inform(
                    &tr_format!("capta {version} is available", "새 버전 capta {version} 출시"),
                    &tr_format!(
                        "Choose “Get capta {version}…” in the tray menu to download it.",
                        "트레이 메뉴에서 “capta {version} 다운로드…”를 선택하세요."
                    ),
                ),
            }
        } else {
            self.check(false);
        }
    }

    pub fn guide(&self) {
        let Some(version) = self.available() else { return };
        let current = language::current();
        let _ = thread::Builder::new().spawn(move || {
            language::set(current);
            let text = tr_format!(
                "Download capta.exe for {version}. Close the editor and exit capta from the tray. Replace your copy of capta.exe, then run it again.\n\nOpen GitHub Releases?",
                "버전 {version}의 capta.exe를 다운로드하세요. 편집기를 닫고 트레이 메뉴에서 capta를 종료하세요. 기존 capta.exe를 새 파일로 교체한 후 다시 실행하세요.\n\nGitHub 릴리스 페이지를 여시겠어요?"
            );
            // SAFETY: no window owner, live strings and a fixed HTTPS destination.
            unsafe {
                if MessageBoxW(None, &HSTRING::from(text), w!("capta"), MB_YESNO | MB_ICONINFORMATION) == IDYES {
                    let url = w!("https://github.com/cpaikr/capta/releases");
                    if ShellExecuteW(None, w!("open"), url, None, None, SW_SHOWNORMAL).0 as usize <= 32 {
                        let error = tr("Couldn’t open the browser.", "브라우저를 열지 못했습니다.");
                        let message = format!("{error}\nhttps://github.com/cpaikr/capta/releases");
                        MessageBoxW(None, &HSTRING::from(message), w!("capta"), MB_OK);
                    }
                }
            }
        });
    }
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Option<Self> {
        if raw.is_null() { None } else { Some(Self(raw)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: each successful open transfers one unique handle to this wrapper.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn fetch() -> Option<Vec<u8>> {
    let started = Instant::now();
    // SAFETY: synchronous WinHTTP calls. Parents outlive child handles, the strings
    // are static, and each writable buffer is live and sized for the supplied length.
    unsafe {
        let session =
            Handle::new(WinHttpOpen(w!("capta"), WINHTTP_ACCESS_TYPE_NO_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 4000, 4000, 4000, 4000).ok()?;
        let host = Handle::new(WinHttpConnect(session.0, w!("api.github.com"), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            host.0,
            w!("GET"),
            w!("/repos/cpaikr/capta/releases/latest"),
            PCWSTR::null(),
            PCWSTR::null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let disable = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(Some(request.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&disable.to_ne_bytes())).ok()?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, null_mut()).ok()?;
        let mut status = 0_u32;
        let mut size = 4;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &raw mut size,
            null_mut(),
        )
        .ok()?;
        if status != 200 {
            return None;
        }
        let mut body = Vec::new();
        let mut buffer = [0_u8; 8192];
        while started.elapsed() < Duration::from_secs(15) {
            let mut read = 0;
            WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), 8192, &raw mut read).ok()?;
            if read == 0 {
                return Some(body);
            }
            if body.len() + read as usize > 512 * 1024 {
                return None;
            }
            body.extend_from_slice(&buffer[..read as usize]);
        }
        None
    }
}
