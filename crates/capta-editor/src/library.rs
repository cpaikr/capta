//! Saved captures: for each one a folder with its pictures as PNG files, and a
//! row in a database with its edits.
//!
//! Both processes use it at the same time: both add captures, and the editor
//! changes them.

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
use crate::language::{Language, tr};

/// The longest side of the small pictures in the list of recent captures.
pub const THUMBNAIL: i32 = 320;
/// How long to wait for the other process.
const BUSY: Duration = Duration::from_secs(5);
/// The layout of the database, kept in its `user_version`.
const VERSION: i32 = 2;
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

/// Fill behind the pictures and marks, shared across captures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Background {
    #[default]
    Transparent,
    White,
    Black,
}

/// What the editor remembers from one time to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    /// None follows the Windows display language until the first explicit choice.
    pub language: Option<Language>,
    pub background: Background,
    pub looks: Looks,
    pub layout: Layout,
    /// The window's size in points.
    pub window: Option<(f32, f32)>,
    pub maximized: bool,
    pub recent: bool,
}

impl Memory {
    pub fn language(&self) -> Language {
        self.language.unwrap_or_else(crate::language::display_language)
    }
}

/// The strip reads just one page, even if Trash holds years of captures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Listing {
    pub trash: bool,
    pub page: u32,
}

pub struct Library {
    dir: PathBuf,
    db: Connection,
}

fn gone() -> &'static str {
    tr("This capture is no longer in the library.", "이 캡처는 보관함에 없습니다.")
}

/// A sentence for the log or the user.
type Result<T> = std::result::Result<T, String>;

#[expect(clippy::needless_pass_by_value, reason = "for map_err")]
fn failed(e: rusqlite::Error) -> String {
    format!("{} {e}", tr("The capture library could not be used:", "보관함을 사용할 수 없습니다."))
}

fn unwritable(e: &std::io::Error) -> String {
    format!("{} {e}", tr("The capture library could not be written:", "보관함에 저장하지 못했습니다."))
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
        if !(0..=VERSION).contains(&version) {
            return Err(tr(
                "The capture library was made by a newer version of capta.",
                "더 최신 버전의 capta에서 만든 보관함입니다.",
            )
            .into());
        }
        if version == 0 {
            setup.execute_batch(TABLES).map_err(failed)?;
        }
        if version < 2 {
            setup
                .execute_batch(
                    "ALTER TABLE capture ADD COLUMN trashed INTEGER NOT NULL DEFAULT 0;
                                 CREATE INDEX by_listing ON capture(trashed, id);",
                )
                .map_err(failed)?;
            setup.pragma_update(None, "user_version", VERSION).map_err(failed)?;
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
            return Err(if crate::language::korean() {
                format!("보관함에 이 캡처의 {}번 이미지가 없습니다.", p.image.0)
            } else {
                format!("Picture {} of this capture is not in the library.", p.image.0)
            });
        }
        let edits = serde_json::to_string(doc).map_err(|e| e.to_string())?;
        let row = params![id.0, edits, doc.canvas.width(), doc.canvas.height()];
        let sql = "UPDATE capture SET edits = ?2, width = ?3, height = ?4 WHERE id = ?1";
        if self.db.execute(sql, row).map_err(failed)? == 0 {
            return Err(gone().into());
        }
        files::write(&self.thumbnail(id), small)
    }

    pub fn load(&self, id: CaptureId) -> Result<Saved> {
        let sql = "SELECT trashed, edits FROM capture WHERE id = ?1";
        let (trashed, edits): (bool, Option<String>) = self
            .db
            .query_row(sql, [id.0], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(failed)?
            .ok_or_else(gone)?;
        if trashed {
            return Err(tr(
                "Restore this capture from Trash in Recent.",
                "최근 캡처의 휴지통에서 이 캡처를 복원하세요.",
            )
            .into());
        }
        let Some(edits) = edits else {
            let first = files::read(&self.picture(id, ImageId(0)))?;
            let mut doc = Document::new();
            doc.add_picture(ImageId(0), first.width(), first.height());
            return Ok(Saved { doc, images: vec![(ImageId(0), first)], next: ImageId(1) });
        };
        let doc: Document = serde_json::from_str(&edits).map_err(|_| {
            tr("The edits of this capture could not be read.", "이 캡처의 편집 내역을 읽을 수 없습니다.")
        })?;
        let used: std::collections::BTreeSet<u32> = doc.pictures.iter().map(|p| p.image.0).collect();
        let images = used.into_iter().map(ImageId);
        let images = images.map(|i| Ok((i, files::read(&self.picture(id, i))?))).collect::<Result<_>>()?;
        // Pictures no longer used keep their number, since they stay on disk.
        let next = (0..u32::MAX).map(ImageId).find(|i| !self.picture(id, *i).exists());
        let next = next.ok_or(tr("This capture holds too many pictures.", "이 캡처에 이미지가 너무 많습니다."))?;
        Ok(Saved { doc, images, next })
    }

    /// The latest captures, newest first.
    pub fn recent(&self, count: u32) -> Result<Vec<CaptureId>> {
        self.list(Listing::default(), count, 0)
    }

    pub(crate) fn set_trashed(&self, ids: &[CaptureId], trash: bool) -> Result<()> {
        let sql = "UPDATE capture SET trashed = ?2 WHERE id = ?1";
        let tx = self.db.unchecked_transaction().map_err(failed)?;
        for id in ids {
            if tx.execute(sql, params![id.0, trash]).map_err(failed)? == 0 {
                return Err(gone().into());
            }
        }
        tx.commit().map_err(failed)
    }

    pub(crate) fn list(&self, listing: Listing, count: u32, offset: i64) -> Result<Vec<CaptureId>> {
        let sql = "SELECT id FROM capture WHERE trashed = ?1 ORDER BY id DESC LIMIT ?2 OFFSET ?3";
        let mut rows = self.db.prepare(sql).map_err(failed)?;
        let ids = rows.query_map(params![listing.trash, count, offset], |r| r.get(0).map(CaptureId)).map_err(failed)?;
        ids.collect::<std::result::Result<_, _>>().map_err(failed)
    }

    pub fn small(&self, id: CaptureId) -> Result<Image> {
        files::read(&self.thumbnail(id))
    }

    /// The tray only needs the preference, and must not create or migrate a library.
    pub fn saved_language(dir: &Path) -> Language {
        let Ok(db) = Connection::open_with_flags(dir.join("library.db"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        else {
            return crate::language::display_language();
        };
        Self::read_memory(&db).language()
    }

    pub fn memory(&self) -> Memory {
        Self::read_memory(&self.db)
    }

    fn read_memory(db: &Connection) -> Memory {
        let sql = "SELECT value FROM state WHERE name = 'editor'";
        let json: Option<String> = db.query_row(sql, [], |r| r.get(0)).optional().ok().flatten();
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
        let rows = y * i64::from(h) / down..(y + 1) * i64::from(h) / down;
        for x in 0..across {
            let columns = x * i64::from(w) / across..(x + 1) * i64::from(w) / across;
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
    use crate::scratch::Scratch;

    fn plain(width: i32, height: i32, color: u32) -> Image {
        let count = usize::try_from(width * height).expect("a size");
        Image::from_pixels(width, height, vec![color; count]).expect("the sizes agree")
    }

    #[test]
    fn scrolling_capture_round_trips_through_dib_and_library() {
        use capta_core::{
            dib,
            geom::Point,
            scroll::{Mode, Progress, Stitch},
        };
        let original = Image::from_pixels(120, 420, (0..120 * 420).map(|i| 0xff00_0000 | i).collect()).unwrap();
        let frame = |y| original.crop(Point::new(0, 0), Rect::new(0, y, 120, y + 120)).unwrap();
        let mut stitch = Stitch::new(frame(0), Mode::Manual).unwrap();
        assert_eq!(stitch.push(frame(0)), Progress::Same);
        assert_eq!(stitch.push(frame(200)), Progress::Lost);
        for y in [55, 120, 165, 230, 300] {
            assert_eq!(stitch.push(frame(y)), Progress::Joined);
        }
        let image = stitch.finish();
        assert_eq!(image, original);
        assert_eq!(dib::read(&dib::write(&image)).unwrap(), original);
        let dir = Scratch::new("library-scroll");
        let library = Library::open(&dir).unwrap();
        let id = Library::reserve(&dir).unwrap();
        library.add(id, &image, &Source::default()).unwrap();
        assert_eq!(library.load(id).unwrap().images, vec![(ImageId(0), original)]);
        assert_eq!(library.small(id).unwrap().height(), 320);
    }

    #[test]
    fn a_new_capture_opens_as_it_was_taken() {
        let dir = Scratch::new("library-new");
        let library = Library::open(&dir).expect("open");
        let id = Library::reserve(&dir).expect("a place");
        let image = plain(700, 400, 0xFF11_2233);
        library.add(id, &image, &Source::default()).expect("add");
        let saved = library.load(id).expect("load");
        assert_eq!(saved.doc.canvas, Rect::new(0, 0, 700, 400));
        assert_eq!(saved.images, vec![(ImageId(0), image)]);
        let small = library.small(id).expect("a small picture");
        assert_eq!((small.width(), small.height(), small.pixels()[0]), (320, 182, 0xFF11_2233));
    }

    #[test]
    fn edits_and_pasted_pictures_come_back() {
        let dir = Scratch::new("library-edits");
        let library = Library::open(&dir).expect("open");
        let id = Library::reserve(&dir).expect("a place");
        let (first, second) = (plain(100, 50, 0xFF00_0000), plain(30, 30, 0xFFFF_FFFF));
        library.add(id, &first, &Source::default()).expect("add");
        let Saved { mut doc, next, .. } = library.load(id).expect("load");
        assert_eq!(next, ImageId(1));
        doc.add_picture(ImageId(1), 30, 30);
        doc.marks.push(Mark::new(Shape::Box { area: Rect::new(1, 2, 30, 40) }, Color(0xE5_3935), 3));
        library.add_picture(id, ImageId(1), &second).expect("add a picture");
        library.keep(id, &doc, &first).expect("keep");
        // As another process would see it.
        let saved = Library::open(&dir).expect("open").load(id).expect("load");
        let images = vec![(ImageId(0), first), (ImageId(1), second)];
        assert_eq!(saved, Saved { doc, images, next: ImageId(2) });
    }

    #[test]
    fn captures_of_one_moment_stay_apart_and_the_newest_comes_first() {
        let dir = Scratch::new("library-order");
        let library = Library::open(&dir).expect("open");
        let ids: Vec<CaptureId> = (0..4).map(|_| Library::reserve(&dir).expect("a place")).collect();
        assert!(ids.windows(2).all(|w| w[0].0 < w[1].0), "{ids:?}");
        for id in &ids {
            library.add(*id, &plain(4, 4, 0xFF00_0000), &Source::default()).expect("add");
        }
        assert_eq!(library.recent(2).expect("recent"), vec![ids[3], ids[2]]);
    }

    #[test]
    fn an_existing_library_keeps_its_captures_and_settings_through_trash_and_restore() {
        let dir = Scratch::new("library-upgrade");
        fs::create_dir_all(&*dir).expect("folder");
        let db = Connection::open(dir.join("library.db")).expect("database");
        db.execute_batch(
            "CREATE TABLE capture (id INTEGER PRIMARY KEY, app TEXT NOT NULL,
            title TEXT NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, edits TEXT);
            CREATE TABLE state (name TEXT PRIMARY KEY, value TEXT NOT NULL);
            INSERT INTO state VALUES ('editor', '{\"recent\":true}');
            PRAGMA user_version = 1;",
        )
        .expect("old schema");
        let old = Library { db, dir: dir.to_path_buf() };
        let id = Library::reserve(&dir).expect("id");
        old.add(id, &plain(16, 16, 0xFF12_3456), &Source::default()).expect("add");
        drop(old);
        let library = Library::open(&dir).expect("upgrade");
        assert_eq!(library.memory(), Memory { recent: true, ..Memory::default() });
        assert_eq!(library.recent(1).expect("list"), [id]);
        let saved = library.load(id).expect("load");
        library.set_trashed(&[id], true).expect("trash");
        drop(library);
        let library = Library::open(&dir).expect("restart");
        assert!(library.recent(1).expect("list").is_empty());
        assert!(library.load(id).expect_err("a stale clipboard link cannot reopen it").contains("Trash"));
        assert_eq!(library.list(Listing { trash: true, page: 0 }, 1, 0).expect("trash"), [id]);
        library.set_trashed(&[id], false).expect("restore");
        assert_eq!(library.load(id).expect("restored"), saved);
        assert!(library.set_trashed(&[id, CaptureId(0)], true).is_err());
        assert_eq!(library.recent(1).expect("batch rolled back"), [id]);
    }

    #[test]
    fn processes_that_open_a_new_library_together_all_can() {
        for round in 0..20 {
            let dir = Scratch::new(&format!("library-together-{round}"));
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
        let dir = Scratch::new("library-refused");
        let library = Library::open(&dir).expect("open");
        let id = Library::reserve(&dir).expect("a place");
        let image = plain(10, 10, 0xFF00_0000);
        library.add_picture(id, ImageId(0), &image).expect("only the file");
        let mut doc = Document::new();
        doc.add_picture(ImageId(0), 10, 10);
        assert!(library.keep(id, &doc, &image).is_err(), "there is no row for it");
        library.add(id, &image, &Source::default()).expect("add");
        library.keep(id, &doc, &image).expect("keep");
        doc.add_picture(ImageId(1), 10, 10);
        assert!(library.keep(id, &doc, &image).is_err(), "its second picture is missing");
        assert_eq!(library.load(id).expect("still opens").doc.pictures.len(), 1);
    }

    #[test]
    fn what_the_editor_remembers_survives_and_defaults_when_missing() {
        let dir = Scratch::new("library-memory");
        let library = Library::open(&dir).expect("open");
        assert_eq!(library.memory(), Memory::default());
        let mut memory = Memory { background: Background::Black, window: Some((1200.0, 800.0)), ..Memory::default() };
        memory.looks.outline.size = 6;
        library.remember(&memory).expect("remember");
        library.remember(&memory).expect("remember again");
        assert_eq!(library.memory(), memory);
    }
}
