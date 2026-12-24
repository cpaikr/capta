//! Saved captures: for each one a folder with its pictures as PNG files, and a
//! row in a database with its edits.
//!
//! Both processes use it at the same time. The tray adds captures and the
//! editor changes them.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use capta_core::edit::{Document, ImageId, Looks};
use capta_core::image::Image;
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::files;

/// The longest side of the small pictures in the list of recent captures.
pub const THUMBNAIL: i32 = 320;
/// How long to wait for the other process.
const BUSY: Duration = Duration::from_secs(5);
/// The layout of the database, kept in its `user_version`.
const VERSION: i32 = 1;
const TABLES: &str = "
    CREATE TABLE capture (
        id INTEGER PRIMARY KEY,
        app TEXT NOT NULL,
        title TEXT NOT NULL,
        width INTEGER NOT NULL,
        height INTEGER NOT NULL,
        edits TEXT
    );
    CREATE TABLE state (name TEXT PRIMARY KEY, value TEXT NOT NULL);
";

/// When the capture was taken, in milliseconds since 1970, which also names
/// its folder. Two in the same millisecond get neighbouring numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CaptureId(pub i64);

/// Where a capture came from. Empty for a pasted or opened image.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Source {
    pub app: String,
    pub title: String,
}

/// A capture as it was left.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub doc: Document,
    pub images: Vec<(ImageId, Image)>,
    /// The first number free for another picture.
    pub next: ImageId,
}

/// How the tools are arranged around the image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    /// Bars above and below it.
    #[default]
    Rows,
    /// Small bars that lie over it.
    Floating,
}

/// What the editor remembers from one time to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub looks: Looks,
    pub layout: Layout,
    /// The window's size in points.
    pub window: Option<(f32, f32)>,
    pub maximized: bool,
    pub recent: bool,
}

pub struct Library {
    dir: PathBuf,
    db: Connection,
}

const GONE: &str = "This capture is no longer in the library.";

/// A sentence for the log or the user.
type Result<T> = std::result::Result<T, String>;

#[expect(clippy::needless_pass_by_value, reason = "for map_err")]
fn failed(e: rusqlite::Error) -> String {
    format!("The capture library could not be used: {e}")
}

fn unwritable(e: &std::io::Error) -> String {
    format!("The capture library could not be written: {e}")
}

impl CaptureId {
    /// The number of a capture taken now, if it is still free.
    pub fn now() -> CaptureId {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        CaptureId(i64::try_from(now).unwrap_or(0))
    }
}

impl Library {
    pub fn open(dir: &Path) -> Result<Library> {
        fs::create_dir_all(dir).map_err(|e| unwritable(&e))?;
        let mut db = Connection::open(dir.join("library.db")).map_err(failed)?;
        // The other process may be writing.
        db.busy_timeout(BUSY).map_err(failed)?;
        // SQLite does not wait by itself while a new database changes to WAL.
        let started = Instant::now();
        while let Err(e) = db.pragma_update(None, "journal_mode", "WAL") {
            if e.sqlite_error_code() != Some(ErrorCode::DatabaseBusy) || started.elapsed() > BUSY {
                return Err(failed(e));
            }
            thread::sleep(Duration::from_millis(10));
        }
        db.pragma_update(None, "synchronous", "NORMAL").map_err(failed)?;
        let setup = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(failed)?;
        let version: i32 = setup.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(failed)?;
        match version {
            VERSION => {}
            0 => {
                setup.execute_batch(TABLES).map_err(failed)?;
                setup.pragma_update(None, "user_version", VERSION).map_err(failed)?;
            }
            _ => return Err("The capture library was made by a newer version of capta.".into()),
        }
        setup.commit().map_err(failed)?;
        Ok(Library { dir: dir.to_owned(), db })
    }

    /// Set a place aside for a new capture.
    pub fn reserve(dir: &Path) -> Result<CaptureId> {
        let CaptureId(mut id) = CaptureId::now();
        loop {
            match fs::create_dir(dir.join(id.to_string())) {
                Ok(()) => return Ok(CaptureId(id)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => id += 1,
                Err(e) if e.kind() == ErrorKind::NotFound => fs::create_dir_all(dir).map_err(|e| unwritable(&e))?,
                Err(e) => return Err(unwritable(&e)),
            }
        }
    }

    fn picture(&self, id: CaptureId, image: ImageId) -> PathBuf {
        self.dir.join(id.0.to_string()).join(format!("{}.png", image.0))
    }

    fn thumbnail(&self, id: CaptureId) -> PathBuf {
        self.dir.join(id.0.to_string()).join("small.png")
    }

    /// Add a capture in the place set aside for it. The picture is written
    /// before the row, so there is never a row without its picture.
    pub fn add(&self, id: CaptureId, image: &Image, source: &Source) -> Result<()> {
        // It is missing if the place could not be set aside at the time.
        fs::create_dir_all(self.dir.join(id.0.to_string())).map_err(|e| unwritable(&e))?;
        self.add_picture(id, ImageId(0), image)?;
        files::write(&self.thumbnail(id), &shrink(image, THUMBNAIL))?;
        let row = params![id.0, source.app, source.title, image.width(), image.height()];
        let sql = "INSERT INTO capture (id, app, title, width, height) VALUES (?1, ?2, ?3, ?4, ?5)";
        self.db.execute(sql, row).map_err(failed)?;
        Ok(())
    }

    /// Add a picture that was pasted onto a capture. Pictures never change
    /// once written.
    pub fn add_picture(&self, id: CaptureId, image: ImageId, picture: &Image) -> Result<()> {
        files::write(&self.picture(id, image), picture)
    }

    /// Keep the edits, once the pictures they use have been added.
    pub fn keep(&self, id: CaptureId, doc: &Document, small: &Image) -> Result<()> {
        if let Some(p) = doc.pictures.iter().find(|p| !self.picture(id, p.image).exists()) {
            return Err(format!("Picture {} of this capture is not in the library.", p.image.0));
        }
        let edits = serde_json::to_string(doc).map_err(|e| e.to_string())?;
        let row = params![id.0, edits, doc.canvas.width(), doc.canvas.height()];
        let sql = "UPDATE capture SET edits = ?2, width = ?3, height = ?4 WHERE id = ?1";
        if self.db.execute(sql, row).map_err(failed)? == 0 {
            return Err(GONE.into());
        }
        files::write(&self.thumbnail(id), small)
    }

    pub fn load(&self, id: CaptureId) -> Result<Saved> {
        let sql = "SELECT edits FROM capture WHERE id = ?1";
        let edits: Option<Option<String>> = self.db.query_row(sql, [id.0], |r| r.get(0)).optional().map_err(failed)?;
        let edits = edits.ok_or(GONE)?;
        let Some(edits) = edits else {
            let first = files::read(&self.picture(id, ImageId(0)))?;
            let mut doc = Document::new();
            doc.add_picture(ImageId(0), first.width(), first.height());
            return Ok(Saved { doc, images: vec![(ImageId(0), first)], next: ImageId(1) });
        };
        let doc: Document = serde_json::from_str(&edits).map_err(|_| "The edits of this capture could not be read.")?;
        let mut used: Vec<u32> = doc.pictures.iter().map(|p| p.image.0).collect();
        used.sort_unstable();
        used.dedup();
        let images = used.into_iter().map(ImageId);
        let images = images.map(|i| Ok((i, files::read(&self.picture(id, i))?))).collect::<Result<_>>()?;
        // Pictures no longer used keep their number, since they stay on disk.
        let next = (0..u32::MAX).map(ImageId).find(|i| !self.picture(id, *i).exists());
        let next = next.ok_or("This capture holds too many pictures.")?;
        Ok(Saved { doc, images, next })
    }

    /// The latest captures, newest first.
    pub fn recent(&self, count: u32) -> Result<Vec<CaptureId>> {
        let mut rows = self.db.prepare("SELECT id FROM capture ORDER BY id DESC LIMIT ?1").map_err(failed)?;
        let ids = rows.query_map([count], |r| r.get(0).map(CaptureId)).map_err(failed)?;
        ids.collect::<std::result::Result<_, _>>().map_err(failed)
    }

    pub fn small(&self, id: CaptureId) -> Result<Image> {
        files::read(&self.thumbnail(id))
    }

    pub fn memory(&self) -> Memory {
        let sql = "SELECT value FROM state WHERE name = 'editor'";
        let json: Option<String> = self.db.query_row(sql, [], |r| r.get(0)).optional().ok().flatten();
        json.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
    }

    pub fn remember(&self, memory: &Memory) -> Result<()> {
        let json = serde_json::to_string(memory).map_err(|e| e.to_string())?;
        let sql = "INSERT INTO state VALUES ('editor', ?1) ON CONFLICT DO UPDATE SET value = excluded.value";
        self.db.execute(sql, [json]).map_err(failed)?;
        Ok(())
    }
}

/// `image` averaged down so its longer side is at most `side`.
pub fn shrink(image: &Image, side: i32) -> Image {
    let (w, h) = (image.width(), image.height());
    let longer = w.max(h);
    if longer <= side {
        return image.clone();
    }
    let scaled = |v: i32| (i64::from(v) * i64::from(side) / i64::from(longer)).max(1);
    let (across, down) = (scaled(w), scaled(h));
    let at = |v: i64| usize::try_from(v).unwrap_or(0);
    let mut out = Vec::with_capacity(at(across * down));
    for y in 0..down {
        let rows = y * i64::from(h) / down..((y + 1) * i64::from(h) / down).max(y * i64::from(h) / down + 1);
        for x in 0..across {
            let from = x * i64::from(w) / across;
            let columns = from..((x + 1) * i64::from(w) / across).max(from + 1);
            let mut sums = [0_u64; 4];
            let mut count = 0;
            for row in rows.clone() {
                let start = row * i64::from(w);
                for p in &image.pixels()[at(start + columns.start)..at(start + columns.end)] {
                    for (sum, c) in sums.iter_mut().zip(p.to_le_bytes()) {
                        *sum += u64::from(c);
                    }
                    count += 1;
                }
            }
            out.push(u32::from_le_bytes(sums.map(|s| u8::try_from(s / count).unwrap_or(255))));
        }
    }
    let count = |v: i64| i32::try_from(v).unwrap_or(1);
    Image::from_pixels(count(across), count(down), out).unwrap_or_else(|| image.clone())
}

#[cfg(test)]
mod tests {
    use capta_core::edit::{Color, Mark, Shape};
    use capta_core::geom::Rect;

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("capta-library-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn plain(width: i32, height: i32, color: u32) -> Image {
        let count = usize::try_from(width * height).expect("a size");
        Image::from_pixels(width, height, vec![color; count]).expect("the sizes agree")
    }

    fn source() -> Source {
        Source { app: "excel.exe".into(), title: "Book1".into() }
    }

    #[test]
    fn a_new_capture_opens_as_it_was_taken() {
        let dir = scratch("new");
        let library = Library::open(&dir).expect("open");
        let id = Library::reserve(&dir).expect("a place");
        let image = plain(700, 400, 0xFF11_2233);
        library.add(id, &image, &source()).expect("add");
        let saved = library.load(id).expect("load");
        assert_eq!(saved.doc.canvas, Rect::new(0, 0, 700, 400));
        assert_eq!(saved.images, vec![(ImageId(0), image)]);
        let small = library.small(id).expect("a small picture");
        assert_eq!((small.width(), small.height(), small.pixels()[0]), (320, 182, 0xFF11_2233));
    }

    #[test]
    fn edits_and_pasted_pictures_come_back() {
        let dir = scratch("edits");
        let library = Library::open(&dir).expect("open");
        let id = Library::reserve(&dir).expect("a place");
        let (first, second) = (plain(100, 50, 0xFF00_0000), plain(30, 30, 0xFFFF_FFFF));
        library.add(id, &first, &source()).expect("add");
        let Saved { mut doc, next, .. } = library.load(id).expect("load");
        assert_eq!(next, ImageId(1));
        doc.add_picture(ImageId(1), 30, 30);
        doc.marks.push(Mark { shape: Shape::Box { area: Rect::new(1, 2, 30, 40) }, color: Color(0xE5_3935), size: 3 });
        library.add_picture(id, ImageId(1), &second).expect("add a picture");
        library.keep(id, &doc, &first).expect("keep");
        // As another process would see it.
        let saved = Library::open(&dir).expect("open").load(id).expect("load");
        let images = vec![(ImageId(0), first), (ImageId(1), second)];
        assert_eq!(saved, Saved { doc, images, next: ImageId(2) });
    }

    #[test]
    fn captures_of_one_moment_stay_apart_and_the_newest_comes_first() {
        let dir = scratch("order");
        let library = Library::open(&dir).expect("open");
        let ids: Vec<CaptureId> = (0..4).map(|_| Library::reserve(&dir).expect("a place")).collect();
        assert!(ids.windows(2).all(|w| w[0].0 < w[1].0), "{ids:?}");
        for id in &ids {
            library.add(*id, &plain(4, 4, 0xFF00_0000), &Source::default()).expect("add");
        }
        assert_eq!(library.recent(2).expect("recent"), vec![ids[3], ids[2]]);
    }

    #[test]
    fn processes_that_open_a_new_library_together_all_can() {
        for round in 0..20 {
            let dir = scratch(&format!("together-{round}"));
            thread::scope(|s| {
                let open = || Library::open(&dir).map(drop);
                let all: Vec<_> = (0..4).map(|_| s.spawn(open)).collect();
                for one in all {
                    one.join().expect("no panic").expect("opens");
                }
            });
        }
    }

    #[test]
    fn edits_that_cannot_be_kept_say_so() {
        let dir = scratch("refused");
        let library = Library::open(&dir).expect("open");
        let id = Library::reserve(&dir).expect("a place");
        let image = plain(10, 10, 0xFF00_0000);
        library.add_picture(id, ImageId(0), &image).expect("only the file");
        let mut doc = Document::new();
        doc.add_picture(ImageId(0), 10, 10);
        assert!(library.keep(id, &doc, &image).is_err(), "there is no row for it");
        library.add(id, &image, &source()).expect("add");
        library.keep(id, &doc, &image).expect("keep");
        doc.add_picture(ImageId(1), 10, 10);
        assert!(library.keep(id, &doc, &image).is_err(), "its second picture is missing");
        assert_eq!(library.load(id).expect("still opens").doc.pictures.len(), 1);
    }

    #[test]
    fn a_place_set_aside_but_never_filled_is_not_listed() {
        let dir = scratch("unfilled");
        let library = Library::open(&dir).expect("open");
        let id = Library::reserve(&dir).expect("a place");
        assert_eq!(library.recent(9).expect("recent"), vec![]);
        assert!(library.load(id).is_err());
    }

    #[test]
    fn what_the_editor_remembers_survives_and_defaults_when_missing() {
        let library = Library::open(&scratch("memory")).expect("open");
        assert_eq!(library.memory(), Memory::default());
        let mut memory = Memory { window: Some((1200.0, 800.0)), ..Memory::default() };
        memory.looks.outline.size = 6;
        library.remember(&memory).expect("remember");
        library.remember(&memory).expect("remember again");
        assert_eq!(library.memory(), memory);
    }
}
