//! UIA worker thread. Holds the only [`Detector`] (COM MTA). The UI thread hands it
//! the latest cursor point without waiting; points that arrive while a query runs
//! overwrite each other, so the worker always resolves the newest position and
//! stale ones are dropped. Results go through a channel, and a payload-free
//! `WM_APP_RESULT` wakes the UI thread: first the innermost element as soon as it is
//! known, then the full ancestor chain (skipped if a newer point arrived meanwhile).

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Instant;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::detect::{Detection, Detector};

/// Wake-up only; drain results with [`Worker::results`]. Carries no pointer, so a
/// message posted by another process cannot cause anything but an extra drain.
pub const WM_APP_RESULT: u32 = WM_APP + 3;
/// wParam = number of windows newly pre-warmed, lParam = milliseconds taken.
pub const WM_APP_WARMED: u32 = WM_APP + 4;

#[derive(Default)]
struct Job {
    latest: Option<(i32, i32)>,
    warm: bool,
    quit: bool,
}

struct Shared {
    job: Mutex<Job>,
    wake: Condvar,
}

pub struct Worker {
    shared: Arc<Shared>,
    results: Receiver<Detection>,
}

impl Worker {
    pub fn start(target: HWND) -> Worker {
        let shared = Arc::new(Shared { job: Mutex::new(Job::default()), wake: Condvar::new() });
        let (tx, results) = channel();
        let s = shared.clone();
        let target = target.0 as isize;
        thread::Builder::new()
            .name("uia-worker".into())
            .spawn(move || run(s, tx, HWND(target as *mut _)))
            .expect("spawn uia worker");
        Worker { shared, results }
    }

    /// Replace the pending point. Never blocks on UIA: the lock is only ever held
    /// for a field swap.
    pub fn submit(&self, x: i32, y: i32) {
        self.shared.job.lock().unwrap().latest = Some((x, y));
        self.shared.wake.notify_one();
    }

    /// Pre-warm visible windows whenever no point query is pending.
    pub fn request_prewarm(&self) {
        self.shared.job.lock().unwrap().warm = true;
        self.shared.wake.notify_one();
    }

    /// Results that have arrived so far, oldest first. Never blocks.
    pub fn results(&self) -> impl Iterator<Item = Detection> + '_ {
        self.results.try_iter()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Not joined: a query stuck in a hung provider must not block shutdown.
        self.shared.job.lock().unwrap().quit = true;
        self.shared.wake.notify_one();
    }
}

fn run(s: Arc<Shared>, tx: Sender<Detection>, target: HWND) {
    let mut det = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        match Detector::new() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("fatal: cannot create UI Automation client: {e}");
                std::process::exit(1);
            }
        }
    };
    let send = |d: Detection| {
        if tx.send(d).is_ok() {
            let _ = unsafe { PostMessageW(Some(target), WM_APP_RESULT, WPARAM(0), LPARAM(0)) };
        }
    };
    loop {
        let (point, warm) = {
            let mut job = s.job.lock().unwrap();
            while job.latest.is_none() && !job.warm && !job.quit {
                job = s.wake.wait(job).unwrap();
            }
            if job.quit {
                return;
            }
            match job.latest.take() {
                Some(p) => (Some(p), false),
                None => (None, std::mem::take(&mut job.warm)),
            }
        };
        if let Some((x, y)) = point {
            let mut on_leaf = |d: &Detection| send(d.clone());
            let stale = || s.job.lock().unwrap().latest.is_some();
            if let Some(d) = det.detect(x, y, &mut on_leaf, &stale) {
                send(d);
            }
        } else if warm {
            let t = Instant::now();
            let n = det.prewarm(|| {
                let job = s.job.lock().unwrap();
                job.latest.is_some() || job.quit
            });
            {
                let mut job = s.job.lock().unwrap();
                if job.latest.is_some() {
                    // Interrupted by a cursor query: resume warming afterwards.
                    job.warm = true;
                }
            }
            let ms = t.elapsed().as_millis() as isize;
            let _ = unsafe { PostMessageW(Some(target), WM_APP_WARMED, WPARAM(n), LPARAM(ms)) };
        }
    }
}
