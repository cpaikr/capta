//! Folders for tests, which are gone when the test is over.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::{env, fs, process};

/// The place of a folder, or of a file, for one test.
pub struct Scratch(PathBuf);

impl Scratch {
    /// Nothing is there yet. `name` sets it apart from those of other tests.
    pub fn new(name: &str) -> Scratch {
        let scratch = Scratch(env::temp_dir().join(format!("capta-{}-{name}", process::id())));
        scratch.clear();
        scratch
    }

    fn clear(&self) {
        let _ = fs::remove_dir_all(&self.0).or_else(|_| fs::remove_file(&self.0));
    }
}

impl Deref for Scratch {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        self.clear();
    }
}
