//! What the editor needs from the system it runs on.

use std::path::PathBuf;
use std::sync::Arc;

use capta_core::geom::Rect;
use capta_core::image::Image;
use capta_core::settings::Settings;

use crate::library::CaptureId;

/// What the editor is asked to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    Capture(CaptureId),
    Settings,
    /// The image on the clipboard, as something new.
    Clipboard,
    /// Only come to the front.
    Nothing,
}

/// What the clipboard holds that can be put on an image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pasted {
    Image(Image),
    Files(Vec<PathBuf>),
    Nothing,
}

/// What reaches the window from outside.
pub enum Ask {
    /// Another process wants something shown.
    Open(Open),
    /// The answer to [`Host::choose_images`]. Empty when the user changed
    /// their mind.
    Images(Result<Vec<PathBuf>, String>),
    /// The answer to [`Host::choose_target`].
    Target(Result<Option<PathBuf>, String>),
    /// The system is about to end the process.
    End,
}

/// Errors are sentences to show to the user.
pub trait Host {
    /// The main screen without its taskbar, in pixels, and how many pixels a
    /// point has there. The window opens inside it.
    fn screen(&self) -> Option<(Rect, f32)> {
        None
    }

    /// Called once, when the window is there. `wake` makes it call
    /// [`Host::asked`] soon, and can be called from any thread.
    fn connect(&mut self, wake: Arc<dyn Fn() + Send + Sync>);

    /// The next thing that came from outside.
    fn asked(&mut self) -> Option<Ask>;

    fn preferences(&self) -> Result<Settings, String>;
    fn apply_preferences(&mut self, original: Settings, settings: Settings) -> Result<(), String>;
    fn keyboard_settings(&mut self) -> Result<(), String>;

    fn paste(&mut self) -> Result<Pasted, String>;
    fn paste_text(&mut self) -> Option<String>;
    /// Put an image on the clipboard. `capture` is what it is the whole of, so
    /// that the capture can be opened again instead of the flat image.
    fn copy(&mut self, image: &Image, capture: Option<CaptureId>) -> Result<(), String>;
    fn copy_text(&mut self, text: &str) -> Result<(), String>;

    /// Let the user choose images to open. The answer comes through
    /// [`Host::asked`], and until then the window takes no input.
    fn choose_images(&mut self);
    /// Let the user choose where to save, as PNG or JPEG, in the same way.
    fn choose_target(&mut self);

    /// The window is closing: take no more requests from other processes.
    fn closing(&mut self) {}
    /// Update the capture controls in the tray process.
    fn language_changed(&mut self, _language: crate::language::Language) {}
    /// Everything is saved, and the process may end.
    fn closed(&mut self) {}
}

impl Open {
    /// One number for a command line or a window message.
    pub const fn code(self) -> i64 {
        match self {
            Open::Capture(CaptureId(id)) => id,
            Open::Nothing => 0,
            Open::Settings => -2,
            Open::Clipboard => -1,
        }
    }

    pub const fn from_code(code: i64) -> Open {
        match code {
            1.. => Open::Capture(CaptureId(code)),
            0 => Open::Nothing,
            -2 => Open::Settings,
            _ => Open::Clipboard,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_to_open_survives_as_a_number() {
        for open in [Open::Capture(CaptureId(1_766_000_000_000)), Open::Clipboard, Open::Nothing, Open::Settings] {
            assert_eq!(Open::from_code(open.code()), open);
        }
    }
}
