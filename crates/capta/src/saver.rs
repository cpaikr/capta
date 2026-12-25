//! The storage thread: writes captures to the library, after capta tried to copy
//! them and without holding up anything else.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use capta_core::geom::Point;
use capta_core::image::Image;
use capta_editor::library::{CaptureId, Library, Source, shrink};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::messages::WM_APP_SAVED;

/// The longest side of the picture made for the preview: enough for a screen
/// at 250 %.
const PREVIEW: i32 = 600;

/// What to do with a capture besides saving it.
#[derive(Clone, Copy, Debug)]
pub struct After {
    /// Open it in the editor.
    pub edit: bool,
    /// Where it was taken, for the preview's place.
    pub near: Point,
    /// How long to show the preview, which says that the capture is copied.
    pub preview: Duration,
    /// The clipboard's number once the capture was on it, or 0 if it could not
    /// be copied.
    pub sequence: u32,
}

pub struct Saved {
    pub id: Result<CaptureId, String>,
    /// A small version for the preview.
    pub small: Image,
    pub after: After,
    pub took: Duration,
}

pub struct Saver {
    /// Gone while the thread is being ended.
    jobs: Option<Sender<(Image, Source, After)>>,
    saved: Receiver<Saved>,
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    /// Start the thread. It posts [`WM_APP_SAVED`] to `notify`, a number that
    /// stands for the window because handles cannot cross threads.
    pub fn start(library: PathBuf, notify: HWND) -> std::io::Result<Saver> {
        let (jobs, inbox) = mpsc::channel::<(Image, Source, After)>();
        let (outbox, saved) = mpsc::channel();
        let notify = notify.0 as isize;
        let work = move || {
            for (image, source, after) in inbox {
                let started = Instant::now();
                let id = save(&library, &image, &source);
                let answer = Saved { id, small: shrink(&image, PREVIEW), after, took: started.elapsed() };
                if outbox.send(answer).is_err() {
                    return;
                }
                // SAFETY: posting never waits.
                let _ = unsafe { PostMessageW(Some(HWND(notify as *mut _)), WM_APP_SAVED, WPARAM(0), LPARAM(0)) };
            }
        };
        let thread = thread::Builder::new().name("storage".into()).spawn(work)?;
        Ok(Saver { jobs: Some(jobs), saved, thread: Some(thread) })
    }

    pub fn save(&self, image: Image, source: Source, after: After) {
        if let Some(jobs) = &self.jobs {
            // Only fails when the thread is gone, which ends the process.
            let _ = jobs.send((image, source, after));
        }
    }

    pub fn saved(&self) -> Option<Saved> {
        self.saved.try_recv().ok()
    }

    /// Wait until everything is written, before the process ends.
    pub fn finish(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Saver {
    fn drop(&mut self) {
        self.finish();
    }
}

/// The library is opened for each capture, so the tray holds no database in
/// memory while idle.
fn save(dir: &Path, image: &Image, source: &Source) -> Result<CaptureId, String> {
    let library = Library::open(dir)?;
    let id = Library::reserve(dir)?;
    library.add(id, image, source)?;
    Ok(id)
}
