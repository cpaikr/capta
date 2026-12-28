//! The editor's thread for the library, so that saving and opening never hold
//! up the window.
//!
//! What cannot be written is kept and tried again, until it is written or the
//! window closes. The window can therefore move on to another capture as soon
//! as it has handed over the edits of the last.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use capta_core::edit::{Document, ImageId};
use capta_core::image::Image;

use crate::draw::Painter;
use crate::language::{self, tr};
use crate::library::{CaptureId, Library, Listing, Memory, Saved, Source};

/// How many captures the strip shows.
const RECENT: u32 = 40;
/// How long to wait before trying again to write what failed.
const AGAIN: Duration = Duration::from_secs(2);
/// How long the window waits for it before it closes, or warns.
const PATIENCE: Duration = Duration::from_secs(3);

/// Something to write that must not be lost.
pub enum Write {
    /// A new capture with its first picture.
    Add(Image),
    AddPicture(ImageId, Image),
    /// The edits, with a small version of the result.
    Keep(Document, Image),
}

pub enum Job {
    Write(CaptureId, Write),
    Load(CaptureId),
    /// Load a capture as one finished image, to add it to another. The number
    /// comes back with it.
    Flatten(CaptureId, u32, crate::library::Background),
    List(Listing),
    Trash(Vec<CaptureId>, bool),
    Remember(Memory),
    /// Say when everything before this was tried, and what still failed.
    Flush(Sender<Result<(), String>>),
}

pub enum Done {
    Loaded(CaptureId, Result<Box<Saved>, String>),
    Flattened(u32, Result<Image, String>),
    Listed(Listing, Result<Page, String>),
    Trashed(Vec<CaptureId>, bool, Result<(), String>),
    PreferenceFailed,
    /// Something could not be written, and is tried again until it is.
    Failed(String),
    /// Everything is written after all.
    Recovered,
}

pub struct Page {
    pub captures: Vec<(CaptureId, Option<Image>)>,
    pub more: bool,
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
        let answer = move |answer| {
            // Nobody listens any more while the editor closes.
            let _ = outbox.send(answer);
            wake();
        };
        let dir = dir.to_owned();
        let known = library.is_ok();
        let mut worker =
            Worker { dir: dir.clone(), library, known, painter: None, owed: Vec::new(), behind: false, answer };
        let language = language::current();
        let thread = thread::Builder::new()
            .name("storage".into())
            .spawn(move || {
                language::set(language);
                worker.run(&inbox);
            })
            .ok();
        Storage { dir, jobs: Some(jobs), done, thread }
    }

    pub fn send(&self, job: Job) {
        if let Some(jobs) = &self.jobs {
            // Only fails if the thread did not start, which `flush` reports.
            let _ = jobs.send(job);
        }
    }

    pub fn next(&self) -> Option<Done> {
        self.done.try_recv().ok()
    }

    /// Wait until everything sent so far is written, or has failed. Another
    /// program that holds the library must not freeze the window for long.
    pub fn flush(&self) -> Result<(), String> {
        if self.jobs.is_none() {
            // `finish` has written what could be.
            return Ok(());
        }
        let (answer, written) = mpsc::channel();
        self.send(Job::Flush(answer));
        match written.recv_timeout(PATIENCE) {
            Ok(written) => written,
            Err(RecvTimeoutError::Timeout) => {
                Err(tr("Some edits are still being saved.", "편집 내용을 저장하고 있습니다.").into())
            }
            Err(RecvTimeoutError::Disconnected) => {
                Err(tr("The capture library stopped.", "보관함이 응답하지 않습니다.").into())
            }
        }
    }

    /// Wait until what was sent so far is written or has failed, and take no more.
    pub fn finish(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    /// Start a new capture with this picture.
    pub fn add(&self, image: Image) -> CaptureId {
        // Without a folder, writing makes one as soon as it can.
        let id = Library::reserve(&self.dir).unwrap_or_else(|_| CaptureId::now());
        self.send(Job::Write(id, Write::Add(image)));
        id
    }
}

struct Worker<F> {
    dir: PathBuf,
    /// Tried again whenever it is needed, if it could not be opened.
    library: Result<Library, String>,
    /// It could be opened at the start, so the window knows what it remembers.
    /// Otherwise the window has the defaults, which must not replace that.
    known: bool,
    painter: Option<Painter>,
    /// What could not be written yet, oldest first.
    owed: Vec<(CaptureId, Write)>,
    /// The window was told that something could not be written.
    behind: bool,
    answer: F,
}

impl<F: FnMut(Done)> Worker<F> {
    fn run(&mut self, inbox: &Receiver<Job>) {
        loop {
            let wait = if self.owed.is_empty() { Duration::MAX } else { AGAIN };
            match inbox.recv_timeout(wait) {
                Ok(job) => self.carry_out(job),
                Err(RecvTimeoutError::Timeout) => _ = self.settle(),
                Err(RecvTimeoutError::Disconnected) => {
                    // The last chance.
                    let _ = self.settle();
                    return;
                }
            }
        }
    }

    fn carry_out(&mut self, job: Job) {
        match job {
            Job::Write(id, write) => {
                if matches!(write, Write::Keep(..)) {
                    self.owed.retain(|(owed, w)| *owed != id || !matches!(w, Write::Keep(..)));
                }
                self.owed.push((id, write));
                let _ = self.settle();
            }
            Job::Load(id) => {
                let saved = self.load(id).map(Box::new);
                (self.answer)(Done::Loaded(id, saved));
            }
            Job::Flatten(id, number, background) => {
                self.painter.get_or_insert_default().set_background(background);
                let flat = self.load(id).and_then(|s| flatten(self.painter.get_or_insert_default(), &s));
                (self.answer)(Done::Flattened(number, flat));
            }
            Job::List(listing) => {
                let result = self.library().and_then(|library| {
                    let offset = i64::from(listing.page) * i64::from(RECENT);
                    let mut ids = library.list(listing, RECENT + 1, offset)?;
                    let more = ids.len() > RECENT as usize;
                    ids.truncate(RECENT as usize);
                    // A missing thumbnail must never make a capture impossible to restore.
                    let captures = ids.into_iter().map(|id| (id, library.small(id).ok())).collect();
                    Ok(Page { captures, more })
                });
                (self.answer)(Done::Listed(listing, result));
            }
            Job::Trash(ids, trash) => {
                let result = self.ready(&ids).and_then(|library| library.set_trashed(&ids, trash));
                (self.answer)(Done::Trashed(ids, trash, result));
            }
            Job::Remember(memory) => {
                language::set(memory.language());
                if !self.known || self.library().and_then(|l| l.remember(&memory)).is_err() {
                    (self.answer)(Done::PreferenceFailed);
                }
            }
            Job::Flush(done) => {
                let _ = done.send(self.settle());
            }
        }
    }

    fn library(&mut self) -> Result<&Library, String> {
        if self.library.is_err() {
            self.library = Library::open(&self.dir);
        }
        self.library.as_ref().map_err(Clone::clone)
    }

    /// Try to write everything that is owed, and tell the window when that
    /// begins to fail and when it works again.
    fn settle(&mut self) -> Result<(), String> {
        let written = self.write();
        match &written {
            Err(text) if !self.behind => (self.answer)(Done::Failed(text.clone())),
            Ok(()) if self.behind => (self.answer)(Done::Recovered),
            _ => {}
        }
        self.behind = written.is_err();
        written
    }

    /// What belongs to a capture stays in order: its edits are not written
    /// before the pictures they use.
    fn write(&mut self) -> Result<(), String> {
        if self.owed.is_empty() {
            return Ok(());
        }
        let mut owed = std::mem::take(&mut self.owed);
        let mut stuck = Vec::new();
        let mut result = Ok(());
        match self.library() {
            Err(text) => result = Err(text),
            Ok(library) => owed.retain(|(id, write)| {
                if stuck.contains(id) {
                    return true;
                }
                let written = match write {
                    Write::Add(image) => library.add(*id, image, &Source::default()),
                    Write::AddPicture(number, image) => library.add_picture(*id, *number, image),
                    Write::Keep(doc, small) => library.keep(*id, doc, small),
                };
                let Err(text) = written else { return false };
                stuck.push(*id);
                if result.is_ok() {
                    result = Err(text);
                }
                true
            }),
        }
        self.owed = owed;
        result
    }

    fn load(&mut self, id: CaptureId) -> Result<Saved, String> {
        self.ready(&[id])?.load(id)
    }

    fn ready(&mut self, ids: &[CaptureId]) -> Result<&Library, String> {
        let _ = self.settle();
        if self.owed.iter().any(|(owed, _)| ids.contains(owed)) {
            // The library has only an older state of it.
            return Err(tr(
                "This capture is still being saved. Try again in a moment.",
                "캡처를 저장하고 있습니다. 잠시 후 다시 시도하세요.",
            )
            .into());
        }
        self.library()
    }
}

fn flatten(painter: &mut Painter, saved: &Saved) -> Result<Image, String> {
    painter.clear();
    let large = || tr("This capture is too large to add.", "이 캡처는 너무 커서 추가할 수 없습니다.").to_owned();
    for (id, image) in &saved.images {
        painter.store(*id, image).ok_or_else(large)?;
    }
    painter.flatten(&saved.doc, saved.doc.canvas).ok_or_else(large)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::scratch::Scratch;

    /// As `Storage::flush`, but however long it takes. On a busy computer that
    /// one gives up, which here would look like something that failed.
    fn flush(storage: &Storage) -> Result<(), String> {
        let (answer, written) = mpsc::channel();
        storage.send(Job::Flush(answer));
        written.recv().expect("an answer")
    }

    #[test]
    fn what_could_not_be_written_is_written_later_and_in_order() {
        let dir = Scratch::new("storage");
        let storage = Storage::start(&dir, Library::open(&dir), || {});
        let image = |color| Image::from_pixels(20, 10, vec![color; 200]).expect("the sizes agree");
        let id = storage.add(image(0xFF11_1111));
        flush(&storage).expect("written");
        // Something in the way of the second picture.
        let blocked = dir.join(id.0.to_string()).join("1.png");
        fs::create_dir_all(blocked.join("in the way")).expect("a folder");
        let mut doc = Library::open(&dir).expect("open").load(id).expect("load").doc;
        doc.add_picture(ImageId(1), 20, 10);
        storage.send(Job::Write(id, Write::AddPicture(ImageId(1), image(0xFF22_2222))));
        storage.send(Job::Write(id, Write::Keep(doc.clone(), image(0xFF33_3333))));
        assert!(flush(&storage).is_err());
        assert!(matches!(storage.next(), Some(Done::Failed(_))));
        let saved = Library::open(&dir).expect("open").load(id).expect("it still opens");
        assert_eq!(saved.doc.pictures.len(), 1, "edits never refer to a picture that is not there");
        storage.send(Job::Trash(vec![id], true));
        assert!(flush(&storage).is_err());
        assert!(matches!(storage.next(), Some(Done::Trashed(target, true, Err(_))) if target == [id]));
        assert_eq!(Library::open(&dir).expect("open").recent(1).expect("recent"), [id]);
        // The window can be on another capture by now.
        let other = storage.add(image(0xFF44_4444));
        assert!(flush(&storage).is_err());
        assert!(Library::open(&dir).expect("open").load(other).is_ok(), "one that is stuck does not block others");
        fs::remove_dir_all(&blocked).expect("out of the way");
        flush(&storage).expect("written after all");
        assert!(matches!(storage.next(), Some(Done::Recovered)));
        assert_eq!(Library::open(&dir).expect("open").load(id).expect("load").doc, doc);
    }
}
