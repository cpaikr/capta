//! A single outstanding command. Never queue another scroll until the
//! preceding one has appeared on screen and been stitched.
use crate::uia::Uia;
use capta_core::geom::Rect;
use capta_core::scroll::Direction;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Accessibility::IUIAutomationScrollPattern;

pub(super) enum Motion {
    Waiting,
    Sample,
    Edge,
    Unavailable,
}

pub(super) struct Driver {
    cancelled: Arc<AtomicBool>,
    tx: Sender<Direction>,
    rx: Receiver<Motion>,
    sent: Option<Instant>,
    settled: Option<Instant>,
}

impl Drop for Driver {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

impl Driver {
    pub fn start(area: Rect) -> Option<Self> {
        let (tx, commands) = mpsc::channel();
        let (answers, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancelled);
        std::thread::Builder::new()
            .name("scroll".into())
            .spawn(move || {
                // SAFETY: this fresh worker owns its COM objects until run returns.
                if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok() {
                    run(area, &commands, &answers, &stop);
                    // SAFETY: balances this thread's successful initialisation.
                    unsafe {
                        CoUninitialize();
                    }
                }
            })
            .ok()?;
        Some(Self { cancelled, tx, rx, sent: None, settled: None })
    }
    pub fn poll(&mut self, dir: Direction) -> Motion {
        if let Some(at) = self.settled {
            return if at.elapsed() >= Duration::from_millis(240) { Motion::Sample } else { Motion::Waiting };
        }
        if let Some(at) = self.sent {
            match self.rx.try_recv() {
                Ok(Motion::Sample) => {
                    self.settled = Some(Instant::now());
                    Motion::Waiting
                }
                Ok(other) => {
                    self.accept();
                    other
                }
                Err(TryRecvError::Empty) if at.elapsed() < Duration::from_secs(3) => Motion::Waiting,
                Err(_) => Motion::Unavailable,
            }
        } else if self.tx.send(dir).is_ok() {
            self.sent = Some(Instant::now());
            Motion::Waiting
        } else {
            Motion::Unavailable
        }
    }
    pub fn accept(&mut self) {
        self.sent = None;
        self.settled = None;
    }
    pub fn stalled(&self) -> bool {
        self.settled.is_some_and(|at| at.elapsed() > Duration::from_secs(1))
    }
}

fn run(area: Rect, commands: &Receiver<Direction>, answers: &Sender<Motion>, stop: &AtomicBool) {
    let Ok(uia) = Uia::new() else { return };
    let Ok(Some(mut element)) = uia.element_at(area.center()) else { return };
    for _ in 0..40 {
        if stop.load(Ordering::Acquire) {
            return;
        }
        if element.rect() == Some(area)
            && let Some(pattern) = element.pattern()
        {
            // A two-axis sweep returns to the original horizontal position,
            // even when capture began partway across a document.
            // SAFETY: the pattern belongs to this worker's COM apartment.
            let start = unsafe { pattern.CurrentHorizontalScrollPercent() }.unwrap_or(0.0).max(0.0);
            while let Ok(dir) = commands.recv() {
                let motion = advance(&pattern, dir, start, stop).unwrap_or(Motion::Unavailable);
                if answers.send(motion).is_err() {
                    break;
                }
            }
            return;
        }
        let Some(parent) = uia.parent(&element) else { return };
        element = parent;
    }
}

fn advance(
    pattern: &IUIAutomationScrollPattern,
    dir: Direction,
    start: f64,
    stop: &AtomicBool,
) -> windows::core::Result<Motion> {
    let down = dir == Direction::Down;
    // SAFETY: live pattern on the creating thread. -1 leaves an axis alone.
    unsafe {
        let (pos, view) = if down {
            (pattern.CurrentVerticalScrollPercent()?, pattern.CurrentVerticalViewSize()?)
        } else {
            (pattern.CurrentHorizontalScrollPercent()?, pattern.CurrentHorizontalViewSize()?)
        };
        let Some(next) = capta_core::scroll::next_percent(dir, pos, view, start) else {
            return Ok(Motion::Unavailable);
        };
        if stop.load(Ordering::Acquire) {
            return Ok(Motion::Unavailable);
        }
        if (pos - next).abs() < 0.000_001 {
            return Ok(Motion::Edge);
        }
        if down {
            pattern.SetScrollPercent(-1.0, next)?;
        } else {
            pattern.SetScrollPercent(next, -1.0)?;
        }
        Ok(Motion::Sample)
    }
}
