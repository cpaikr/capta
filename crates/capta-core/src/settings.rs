//! The settings file: what it may contain and what it means.

use std::fmt;
use std::time::Duration;

use crate::shortcuts::{self, Shortcut, Shortcuts};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    English,
    Korean,
}

impl Language {
    pub fn from_display_language(id: u16) -> Self {
        if id & 0x03ff == 0x12 { Self::Korean } else { Self::English }
    }

    pub fn pick<T>(self, english: T, korean: T) -> T {
        match self {
            Self::English => english,
            Self::Korean => korean,
        }
    }
}

/// Where a capture's pixels come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureMode {
    /// Copy every monitor when the capture starts and select from that picture.
    /// Menus and tooltips stay in the shot.
    Frozen,
    /// Keep the screen moving and copy it after the overlay is hidden.
    Live,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub shortcuts: Shortcuts,
    pub capture: CaptureMode,
    /// Draw the mouse pointer, as it was when the capture started, into the
    /// result.
    pub include_cursor: bool,
    /// Keep the selection on screen to be adjusted, instead of copying it at once.
    pub adjust_region: bool,
    /// How long a delayed capture counts down.
    pub delay: Duration,
    /// How long the preview of a capture stays in the corner. Zero shows none.
    pub preview: Duration,
    pub automatic_updates: bool,
}

/// The longest delay and preview the settings file accepts, in seconds.
pub const MAX_SECONDS: u64 = 60;

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            shortcuts: shortcuts::DEFAULTS,
            capture: CaptureMode::Frozen,
            include_cursor: false,
            adjust_region: false,
            delay: Duration::from_secs(3),
            preview: Duration::from_secs(5),
            automatic_updates: true,
        }
    }
}

/// Written when the file does not exist yet, so the owner sees every setting.
pub const DEFAULT_FILE: &str = r#"# capta settings. Save shortcuts in Settings or restart capta after editing here.
capture_shortcut = "Print Screen"
repeat_shortcut = "Ctrl+Alt+F11"
editor_shortcut = "Ctrl+Alt+F10"

# "frozen": the screen stops when a capture starts, so menus and tooltips stay
#           in the shot.
# "live":   the screen keeps moving, and is copied when the selection is done.
capture = "frozen"

# true: draw the mouse pointer into the capture, where it was when the capture
# started.
include_cursor = false

# true: a dragged region or a clicked highlight stays on screen, so its edges
# can be moved with the mouse or the arrow keys, or its size typed into the
# toolbar below it. Enter, a click in the region or the capture button
# copies it; Esc cancels. Double-click a highlight to copy it right away.
# false: a region is copied as soon as the drag ends, a highlight when clicked.
adjust_region = false

# Seconds a delayed capture counts down, from 1 to 60. Start one from the tray
# menu, or press D during a capture.
delay_seconds = 3

# Seconds a small preview of each capture stays in the corner of the screen,
# up to 60. Click it to open the capture in the editor. 0: no preview.
preview_seconds = 5

# Check GitHub daily. Downloads are always manual.
automatic_updates = true
"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsError {
    /// Not valid TOML. `line` counts from 1; 0 when the parser gave no place.
    Syntax {
        line: usize,
        message: String,
    },
    UnknownKey(String),
    Invalid {
        key: String,
        expected: &'static str,
    },
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SettingsError::Syntax { line: 0, message } => write!(f, "{message}"),
            SettingsError::Syntax { line, message } => write!(f, "line {line}: {message}"),
            SettingsError::UnknownKey(key) => write!(f, "unknown setting \"{key}\""),
            SettingsError::Invalid { key, expected } => write!(f, "\"{key}\" must be {expected}"),
        }
    }
}

impl Settings {
    /// Read the settings file. A missing key keeps its default; anything
    /// unknown or malformed is an error, so a typo is never silently ignored.
    pub fn parse(text: &str) -> Result<Settings, SettingsError> {
        let table: toml::Table = text.parse().map_err(|e: toml::de::Error| SettingsError::Syntax {
            line: e.span().map_or(0, |span| text[..span.start.min(text.len())].matches('\n').count() + 1),
            // One line, without the quoted file text, so it fits a
            // notification and the log.
            message: e.message().trim().replace('\n', " "),
        })?;
        let mut settings = Settings::default();
        for (key, value) in &table {
            let invalid = |expected| SettingsError::Invalid { key: key.clone(), expected };
            let flag = || value.as_bool().ok_or_else(|| invalid("true or false"));
            if let Some(index) = shortcuts::NAMES.iter().position(|name| name == key) {
                settings.shortcuts[index] = match value.as_str() {
                    Some("Off") => None,
                    text => Some(
                        text.and_then(Shortcut::parse)
                            .ok_or_else(|| invalid("a shortcut such as Ctrl+Alt+F10 or Off"))?,
                    ),
                };
                continue;
            }
            match key.as_str() {
                "capture" => {
                    settings.capture = match value.as_str() {
                        Some("frozen") => CaptureMode::Frozen,
                        Some("live") => CaptureMode::Live,
                        _ => return Err(invalid("\"frozen\" or \"live\"")),
                    }
                }
                "include_cursor" => settings.include_cursor = flag()?,
                "automatic_updates" => settings.automatic_updates = flag()?,
                "adjust_region" => settings.adjust_region = flag()?,
                "delay_seconds" => {
                    settings.delay = seconds(value, 1).ok_or_else(|| invalid("a whole number from 1 to 60"))?;
                }
                "preview_seconds" => {
                    settings.preview = seconds(value, 0).ok_or_else(|| invalid("a whole number from 0 to 60"))?;
                }
                other => return Err(SettingsError::UnknownKey(other.to_owned())),
            }
        }
        if shortcuts::duplicate(settings.shortcuts).is_some() {
            return Err(SettingsError::Invalid { key: "shortcuts".into(), expected: "different for each action" });
        }
        Ok(settings)
    }

    /// Keep file comments and ordering, including comments after a value.
    pub fn updated(&self, source: &str) -> Result<String, String> {
        Self::parse(source).map_err(|e| e.to_string())?;
        let mut doc = source.parse::<toml_edit::DocumentMut>().map_err(|e| e.to_string())?;
        let mut set = |key: &str, mut value: toml_edit::Value| {
            if let Some(old) = doc.get(key).and_then(toml_edit::Item::as_value) {
                *value.decor_mut() = old.decor().clone();
            }
            doc[key] = toml_edit::Item::Value(value);
        };
        for (name, key) in shortcuts::NAMES.into_iter().zip(self.shortcuts) {
            set(name, key.map_or_else(|| "Off".to_owned(), |k| k.to_string()).into());
        }
        set("capture", if self.capture == CaptureMode::Frozen { "frozen" } else { "live" }.into());
        set("include_cursor", self.include_cursor.into());
        set("automatic_updates", self.automatic_updates.into());
        set("adjust_region", self.adjust_region.into());
        set("delay_seconds", self.delay.as_secs().cast_signed().into());
        set("preview_seconds", self.preview.as_secs().cast_signed().into());
        let text = doc.to_string();
        Self::parse(&text).map_err(|e| e.to_string())?;
        Ok(text)
    }
}

/// A whole number of seconds from `least` to [`MAX_SECONDS`].
fn seconds(value: &toml::Value, least: u64) -> Option<Duration> {
    let seconds = u64::try_from(value.as_integer()?).ok()?;
    (least..=MAX_SECONDS).contains(&seconds).then(|| Duration::from_secs(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_can_be_edited_without_losing_comments() {
        let mut next = Settings::default();
        next.shortcuts[0] = Shortcut::parse("Ctrl+Shift+S");
        next.shortcuts[1] = None;
        assert!(next.automatic_updates);
        next.automatic_updates = false;
        next.preview = Duration::ZERO;
        let text = next.updated("# note\npreview_seconds = 5 # time\n").unwrap();
        assert!(text.contains("# note") && text.contains("0 # time"));
        assert_eq!(Settings::parse(&text), Ok(next));
        for key in ["A", "Shift+A", "Ctrl+Alt+F10", "F12", "+F3", "Ctrl+Typo"] {
            assert!(Settings::parse(&format!("capture_shortcut = '{key}'")).is_err());
        }
        assert_eq!(Language::from_display_language(0x0412), Language::Korean);
        assert_eq!(Language::from_display_language(0x0409), Language::English);
    }

    #[test]
    fn the_default_file_gives_the_defaults() {
        assert_eq!(Settings::parse(DEFAULT_FILE), Ok(Settings::default()));
    }

    #[test]
    fn adjusting_and_the_delay_can_be_set() {
        assert_eq!(
            Settings::parse("adjust_region = true\ndelay_seconds = 10"),
            Ok(Settings { adjust_region: true, delay: Duration::from_secs(10), ..Settings::default() })
        );
        assert_eq!(Settings::parse("delay_seconds = 60").map(|s| s.delay), Ok(Duration::from_mins(1)));
    }

    #[test]
    fn the_preview_can_be_set_and_turned_off() {
        assert_eq!(Settings::parse("preview_seconds = 0").map(|s| s.preview), Ok(Duration::ZERO));
        assert_eq!(Settings::parse("preview_seconds = 12").map(|s| s.preview), Ok(Duration::from_secs(12)));
    }

    #[test]
    fn missing_keys_keep_their_defaults() {
        // Files that earlier versions wrote lack the newer keys.
        assert_eq!(Settings::parse(""), Ok(Settings::default()));
        assert_eq!(
            Settings::parse("capture = \"live\"\n"),
            Ok(Settings { capture: CaptureMode::Live, ..Settings::default() })
        );
        assert_eq!(
            Settings::parse("include_cursor = true"),
            Ok(Settings { include_cursor: true, ..Settings::default() })
        );
    }

    #[test]
    fn mistakes_are_reported_by_key() {
        let delay = "\"delay_seconds\" must be a whole number from 1 to 60";
        for (text, problem) in [
            ("captur = \"live\"", "unknown setting \"captur\""),
            ("capture = \"Live\"", "\"capture\" must be \"frozen\" or \"live\""),
            ("include_cursor = \"yes\"", "\"include_cursor\" must be true or false"),
            ("automatic_updates = 1", "\"automatic_updates\" must be true or false"),
            ("adjust_region = 1", "\"adjust_region\" must be true or false"),
            ("delay_seconds = 0", delay),
            ("delay_seconds = 61", delay),
            ("delay_seconds = -3", delay),
            ("delay_seconds = 2.5", delay),
            ("delay_seconds = \"3\"", delay),
            ("preview_seconds = -1", "\"preview_seconds\" must be a whole number from 0 to 60"),
        ] {
            assert_eq!(Settings::parse(text).map_err(|e| e.to_string()), Err(problem.into()), "{text}");
        }
        let syntax = Settings::parse("# comment\ncapture = frozen").expect_err("bare word");
        assert!(matches!(syntax, SettingsError::Syntax { line: 2, .. }), "{syntax:?}");
        let shown = syntax.to_string();
        assert!(shown.starts_with("line 2: ") && !shown.contains('\n') && !shown.contains("frozen"), "{shown}");
    }
}
