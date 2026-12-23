//! The editor's thread for the library, so that saving and opening never hold
//! up the window.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use capta_core::edit::{Document, ImageId};
use capta_core::image::Image;

use crate::draw::Painter;
use crate::library::{CaptureId, Library, Memory, Saved, Source};

/// How many captures the strip shows.
const RECENT: u32 = 40;

pub enum Job {
    Add(CaptureId, Image),
    AddPicture(CaptureId, ImageId, Image),
    Keep(CaptureId, Document, Image),
    Load(CaptureId),
    /// Load a capture as one finished image, to add it to another.
    Flatten(CaptureId),
    Recent,
    Remember(Memory),
}

pub enum Done {
    Loaded(CaptureId, Result<Box<Saved>, String>),
    Flattened(Result<Image, String>),
    Recent(Vec<(CaptureId, Image)>),
    Failed(String),
}

pub struct Storage {
    dir: PathBuf,
    /// Gone while the thread is being ended.
    jobs: Option<Sender<Job>>,
    done: Receiver<Done>,
    thread: Option<JoinHandle<()>>,
}

impl Storage {
    /// Start the thread. `wake` is called when there is something to
    /// [`Storage::next`].
    pub fn start(dir: &Path, library: Result<Library, String>, wake: impl Fn() + Send + 'static) -> Storage {
        let (jobs, inbox) = mpsc::channel();
        let (outbox, done) = mpsc::channel();
        let work = move || {
            let mut painter = None;
            for job in inbox {
                if let Some(answer) = carry_out(library.as_ref(), job, &mut painter) {
                    // Nobody listens any more while the editor closes.
                    let _ = outbox.send(answer);
                    wake();
                }
            }
        };
        let thread = thread::Builder::new().name("storage".into()).spawn(work).ok();
        Storage { dir: dir.to_owned(), jobs: Some(jobs), done, thread }
    }

    pub fn send(&self, job: Job) {
        if let Some(jobs) = &self.jobs {
            // Only fails when the thread is gone, which ends the process.
            let _ = jobs.send(job);
        }
    }

    pub fn next(&self) -> Option<Done> {
        self.done.try_recv().ok()
    }

    /// Wait until everything sent so far is written, and take no more.
    pub fn finish(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    /// Start a new capture with this picture.
    pub fn add(&self, image: Image) -> Result<CaptureId, String> {
        let id = Library::reserve(&self.dir)?;
        self.send(Job::Add(id, image));
        Ok(id)
    }
}

fn carry_out(library: Result<&Library, &String>, job: Job, painter: &mut Option<Painter>) -> Option<Done> {
    let library = library.map_err(Clone::clone);
    let result = match job {
        Job::Load(id) => return Some(Done::Loaded(id, library.and_then(|l| l.load(id)).map(Box::new))),
        Job::Flatten(id) => {
            let saved = library.and_then(|l| l.load(id));
            let flat = saved.and_then(|s| flatten(painter.get_or_insert_with(Painter::new), &s));
            return Some(Done::Flattened(flat));
        }
        Job::Recent => {
            let small = |l: &Library| {
                let ids = l.recent(RECENT)?;
                Ok(ids.into_iter().filter_map(|id| Some((id, l.small(id).ok()?))).collect())
            };
            return Some(library.and_then(small).map_or_else(Done::Failed, Done::Recent));
        }
        Job::Add(id, image) => library.and_then(|l| l.add(id, &image, &Source::default())),
        Job::AddPicture(id, number, image) => library.and_then(|l| l.add_picture(id, number, &image)),
        Job::Keep(id, doc, small) => library.and_then(|l| l.keep(id, &doc, &small)),
        Job::Remember(memory) => library.and_then(|l| l.remember(&memory)),
    };
    result.err().map(Done::Failed)
}

fn flatten(painter: &mut Painter, saved: &Saved) -> Result<Image, String> {
    painter.clear();
    let large = || "This capture is too large to add.".to_owned();
    for (id, image) in &saved.images {
        painter.store(*id, image).map_err(|_| large())?;
    }
    painter.flatten(&saved.doc, saved.doc.canvas).ok_or_else(large)
}
