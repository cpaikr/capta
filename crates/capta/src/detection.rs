//! The detection thread, which owns UI Automation and answers the newest
//! cursor point only.
//!
//! The UI thread hands over a point by swapping it into one slot, and never
//! waits for an answer. Points that arrive while a lookup runs replace each
//! other, so the thread always looks up the newest. For each point it sends
//! the innermost element as soon as it has it, then the element's parents,
//! unless a newer point arrived meanwhile. Answers travel through a channel,
//! and a message without a payload wakes the UI thread to collect them.
//!
//! A program that has hung can hold this thread for up to UI Automation's
//! timeouts. The UI thread does not notice: its capture falls back to the
//! window after `capta_core::capture::FALLBACK_AFTER`, from [`windows_at`].

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use capta_core::geom::Point;
use capta_core::highlight::{Lookup, Stage};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::messages::WM_APP_FOUND;
use crate::uia::Uia;
use crate::{log, screen, window};

/// Walking up the parents stops after this long, and the levels end with the
/// window. Walking took 30-250 ms in the prototype.
const PARENT_BUDGET: Duration = Duration::from_millis(250);
/// A bound on the walk for providers that loop.
const MAX_PARENTS: usize = 40;

/// An answer for one point of one capture.
pub struct Found {
    pub capture: u64,
    pub lookup: Lookup,
    /// From taking the point to sending this answer.
    pub took: Duration,
}

#[derive(Default)]
struct Job {
    /// The newest point still to look up, with its capture's number.
    newest: Option<(u64, Point)>,
    warm: bool,
    quit: bool,
}

struct Shared {
    job: Mutex<Job>,
    wake: Condvar,
}

impl Shared {
    /// Every holder of the lock only swaps fields, so nobody waits long.
    fn job(&self) -> MutexGuard<'_, Job> {
        self.job.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Detection {
    shared: Arc<Shared>,
    results: Receiver<Found>,
}

impl Detection {
    /// Start the thread. It wakes `target` with `WM_APP_FOUND` when answers
    /// are waiting.
    pub fn start(target: HWND) -> std::io::Result<Detection> {
        let shared = Arc::new(Shared { job: Mutex::new(Job::default()), wake: Condvar::new() });
        let (tx, results) = mpsc::channel();
        let theirs = Arc::clone(&shared);
        let target = target.0 as isize;
        thread::Builder::new().name("detection".into()).spawn(move || run(&theirs, &tx, HWND(target as *mut _)))?;
        Ok(Detection { shared, results })
    }

    /// Look up `p` for capture number `capture`, replacing any point still
    /// waiting.
    pub fn look_up(&self, capture: u64, p: Point) {
        self.shared.job().newest = Some((capture, p));
        self.shared.wake.notify_one();
    }

    /// Wake visible windows whenever no point is waiting.
    pub fn warm_up(&self) {
        self.shared.job().warm = true;
        self.shared.wake.notify_one();
    }

    /// Forget the point still waiting, at the end of a capture.
    pub fn forget(&self) {
        self.shared.job().newest = None;
    }

    /// Answers that have arrived, oldest first. Never waits.
    pub fn results(&self) -> impl Iterator<Item = Found> + '_ {
        self.results.try_iter()
    }
}

impl Drop for Detection {
    fn drop(&mut self) {
        // Not joined: a lookup stuck in a hung program must not delay exit.
        self.shared.job().quit = true;
        self.shared.wake.notify_one();
    }
}

/// What the window manager alone knows at `p`. Returns at once, whatever the
/// program there is doing, so the UI thread may call it.
pub fn windows_at(p: Point) -> Lookup {
    let hit = window::at(p);
    Lookup {
        at: p,
        stage: Stage::Windows,
        elements: Vec::new(),
        children: hit.as_ref().map(|h| h.children.clone()).unwrap_or_default(),
        window: hit.map(|h| h.frame),
        monitor: screen::monitor(p),
    }
}

fn run(shared: &Shared, tx: &Sender<Found>, target: HWND) {
    // SAFETY: joins this thread to the multithreaded apartment, which UI
    // Automation clients should use. The thread lives until the process ends.
    let joined = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut uia = match joined.ok().and_then(|()| Uia::new()) {
        Ok(uia) => Some(uia),
        Err(e) => {
            // Highlighting then works with windows only.
            log::error(format_args!("UI Automation is unavailable, so only windows are highlighted: {e}"));
            None
        }
    };
    let send = |found: Found| {
        if tx.send(found).is_ok() {
            // SAFETY: posting never waits. The message carries nothing, so a
            // stray copy only makes the UI thread look for answers.
            let _ = unsafe { PostMessageW(Some(target), WM_APP_FOUND, WPARAM(0), LPARAM(0)) };
        }
    };
    loop {
        let (point, warm) = {
            let mut job = shared.job();
            while job.newest.is_none() && !job.warm && !job.quit {
                job = shared.wake.wait(job).unwrap_or_else(PoisonError::into_inner);
            }
            if job.quit {
                return;
            }
            match job.newest.take() {
                Some(point) => (Some(point), false),
                None => (None, std::mem::take(&mut job.warm)),
            }
        };
        let newer_waiting = || {
            let job = shared.job();
            job.newest.is_some() || job.quit
        };
        if let Some((capture, p)) = point {
            answer(uia.as_ref(), p, &newer_waiting, &mut |lookup, took| send(Found { capture, lookup, took }));
        } else if warm && let Some(uia) = uia.as_mut() {
            let started = Instant::now();
            let woken = uia.warm_up(newer_waiting);
            let mut job = shared.job();
            if job.newest.is_some() {
                // Interrupted by a point: carry on afterwards.
                job.warm = true;
            }
            drop(job);
            log::info(format_args!("woke {woken} windows in {:.0} ms", started.elapsed().as_secs_f64() * 1000.0));
        }
    }
}

/// Look up `p`: the leaf as soon as it is known, then the full levels. Gives
/// up on the parents once `newer_waiting` says a newer point arrived.
fn answer(uia: Option<&Uia>, p: Point, newer_waiting: &dyn Fn() -> bool, send: &mut dyn FnMut(Lookup, Duration)) {
    let started = Instant::now();
    let hit = window::at(p);
    let top = hit.as_ref().map(|h| h.top);
    let mut lookup = Lookup {
        at: p,
        stage: Stage::Final,
        elements: Vec::new(),
        children: hit.as_ref().map(|h| h.children.clone()).unwrap_or_default(),
        window: hit.map(|h| h.frame),
        monitor: screen::monitor(p),
    };
    // Without UI Automation, over capta's own window, or with the program not
    // answering, the windows are the answer.
    let Some(uia) = uia else {
        send(lookup, started.elapsed());
        return;
    };
    let Ok(Some(leaf)) = uia.element_at(p) else {
        send(lookup, started.elapsed());
        return;
    };
    // The window level comes from the window manager, whose frame leaves out
    // the invisible borders, so the window's own element is not used.
    if uia.is_window(&leaf, top) {
        send(lookup, started.elapsed());
        return;
    }
    lookup.elements.extend(leaf.rect());
    send(Lookup { stage: Stage::Leaf, ..lookup.clone() }, started.elapsed());

    // The walk gets its own budget, so a slow leaf does not cut it short.
    let walk_started = Instant::now();
    let mut current = leaf;
    for _ in 0..MAX_PARENTS {
        if newer_waiting() {
            return;
        }
        if walk_started.elapsed() > PARENT_BUDGET {
            break;
        }
        let Some(parent) = uia.parent(&current) else { break };
        if uia.is_window(&parent, top) {
            break;
        }
        lookup.elements.extend(parent.rect());
        current = parent;
    }
    send(lookup, started.elapsed());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Read-only lookup times on a grid over every monitor, like the
    /// prototype's self-test but without the overlay. It needs a desktop, so
    /// it only runs when asked for:
    /// `cargo test -p capta --release -- --ignored --nocapture lookup_times`.
    /// `CAPTA_PROBE_POINTS` and `CAPTA_PROBE_PAUSE_MS` pick other points and a
    /// pause before each. Prints counts and times only.
    #[test]
    #[ignore = "needs a desktop; prints lookup times on this PC"]
    fn lookup_times() {
        use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
        // SAFETY: the test thread joins the multithreaded apartment, as the
        // detection thread does, and sets the same DPI awareness as capta.
        let uia = unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().expect("COM");
            Uia::new().expect("UI Automation")
        };
        let mut uia = uia;
        let warm = Instant::now();
        let woken = uia.warm_up(|| false);
        println!("woke {woken} windows in {:.0} ms", warm.elapsed().as_secs_f64() * 1000.0);

        let desktop = screen::virtual_desktop();
        let mut points = Vec::new();
        // CAPTA_PROBE_POINTS="x,y;x,y" probes those points, ten times each.
        if let Ok(list) = std::env::var("CAPTA_PROBE_POINTS") {
            for pair in list.split(';') {
                let (x, y) = pair.split_once(',').expect("x,y");
                let p = Point::new(x.trim().parse().expect("x"), y.trim().parse().expect("y"));
                points.extend(std::iter::repeat_n(p, 10));
            }
        }
        let grid_rows = if points.is_empty() { 8 } else { 0 };
        for gy in 0..grid_rows {
            for gx in 0..6 {
                let p = Point::new(
                    desktop.left + desktop.width() * (2 * gx + 1) / 12,
                    desktop.top + desktop.height() * (2 * gy + 1) / 16,
                );
                points.push(p);
            }
        }
        let (mut leaf_ms, mut final_ms, mut windows_ms) = (Vec::new(), Vec::new(), Vec::new());
        let (mut with_elements, mut levels) = (0, Vec::new());
        // CAPTA_PROBE_PAUSE_MS waits that long before each point.
        let pause = std::env::var("CAPTA_PROBE_PAUSE_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        for p in &points {
            std::thread::sleep(Duration::from_millis(pause));
            let t = Instant::now();
            let _ = windows_at(*p);
            windows_ms.push(t.elapsed().as_secs_f64() * 1000.0);
            let mut first = None;
            let mut last = None;
            answer(Some(&uia), *p, &|| false, &mut |lookup, took| {
                first.get_or_insert(took);
                last = Some((lookup, took));
            });
            let (lookup, took) = last.expect("always answers");
            leaf_ms.push(first.expect("answered").as_secs_f64() * 1000.0);
            final_ms.push(took.as_secs_f64() * 1000.0);
            if !lookup.elements.is_empty() {
                with_elements += 1;
            }
            levels.push(capta_core::highlight::chain(&lookup, desktop).len());
        }
        let stats = |name: &str, v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            let at = |q: usize| v[(v.len() - 1) * q / 100];
            println!("{name}: n={} median {:.1} ms, p95 {:.1} ms, max {:.1} ms", v.len(), at(50), at(95), at(100));
        };
        stats("first answer", &mut leaf_ms);
        stats("full levels", &mut final_ms);
        stats("windows only", &mut windows_ms);
        levels.sort_unstable();
        println!("points with elements: {with_elements}/{}; levels per point: {levels:?}", points.len());
    }
}
