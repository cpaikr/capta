//! Last line of defence against a stuck capture.
//!
//! During capture the mouse hook swallows every click on its own thread, so a
//! hung UI thread would leave the desktop dimmed and unclickable. This thread
//! ends the whole process when the UI thread stops showing signs of life while
//! capture mode is on, or when capture mode outlives its limit. Windows then
//! removes the hook and the overlay with the process.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use capta_core::capture::CAPTURE_LIMIT;
use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

/// The UI thread beats on every capture event and on a 50 ms timer.
const STALL_LIMIT: Duration = Duration::from_secs(3);
/// The UI thread ends capture itself at [`CAPTURE_LIMIT`]; this is the
/// backstop if it fails to.
const HARD_LIMIT: Duration = CAPTURE_LIMIT.saturating_add(Duration::from_secs(5));
const CHECK_EVERY: Duration = Duration::from_millis(250);

static EPOCH: OnceLock<Instant> = OnceLock::new();
/// Milliseconds since `EPOCH` when capture mode began, or 0 outside it.
static ARMED_AT: AtomicU64 = AtomicU64::new(0);
static LAST_BEAT: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    // +1 keeps 0 free to mean "not armed".
    u64::try_from(EPOCH.get_or_init(Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX - 1) + 1
}

pub fn start() -> std::io::Result<()> {
    now_ms();
    thread::Builder::new().name("watchdog".into()).spawn(watch)?;
    Ok(())
}

fn watch() {
    let mut last_check = Instant::now();
    loop {
        thread::sleep(CHECK_EVERY);
        // If this thread itself slept far too long, the whole process or PC
        // was paused (a debugger, a VM, modern standby). The UI thread has had
        // no chance to beat either, so start counting again. The UI thread
        // ends the capture itself on its next event, as its time is up.
        if last_check.elapsed() > STALL_LIMIT {
            beat();
            let now = now_ms();
            let _ = ARMED_AT.fetch_update(Ordering::AcqRel, Ordering::Acquire, |at| (at != 0).then_some(now));
        }
        last_check = Instant::now();
        let armed = ARMED_AT.load(Ordering::Acquire);
        if armed == 0 {
            continue;
        }
        let now = now_ms();
        let stalled = now.saturating_sub(LAST_BEAT.load(Ordering::Acquire)) > millis(STALL_LIMIT);
        let too_long = now.saturating_sub(armed) > millis(HARD_LIMIT);
        if stalled || too_long {
            // Nothing first, not even a log line: a write can block, and ending
            // the process is what removes the hook. Not ExitProcess either,
            // which runs DLL detach code that can deadlock.
            // SAFETY: terminating our own process with a pseudo handle.
            unsafe {
                let _ = TerminateProcess(GetCurrentProcess(), 3);
            }
        }
    }
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// Capture mode is on while this lives.
pub struct Armed(());

impl Armed {
    pub fn arm() -> Armed {
        beat();
        ARMED_AT.store(now_ms(), Ordering::Release);
        Armed(())
    }
}

impl Drop for Armed {
    fn drop(&mut self) {
        ARMED_AT.store(0, Ordering::Release);
    }
}

/// The UI thread is alive.
pub fn beat() {
    LAST_BEAT.store(now_ms(), Ordering::Release);
}
