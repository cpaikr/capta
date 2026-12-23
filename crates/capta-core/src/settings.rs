//! The settings file: what it may contain and what it means.

use std::fmt;
use std::time::Duration;

/// Where a capture's pixels come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptureMode {
    /// Copy every monitor when the capture starts and select from that picture.
    /// Menus and tooltips stay in the shot.
    #[default]
    Frozen,
    /// Keep the screen moving and copy it after the overlay is hidden.
    Live,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub capture: CaptureMode,
    /// Draw the mouse pointer, as it was when the capture started, into the
    /// result.
    pub include_cursor: bool,
    /// Keep a dragged region or a clicked highlight on screen to be adjusted
    /// until Enter, instead of copying it at once.
    pub adjust_region: bool,
    /// How long a delayed capture counts down.
    pub delay: Duration,
    /// How long the preview of a capture stays in the corner. Zero shows none.
    pub preview: Duration,
}

/// The longest delay and preview the settings file accepts, in seconds.
pub const MAX_SECONDS: u64 = 60;

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            capture: CaptureMode::Frozen,
            include_cursor: false,
            adjust_region: false,
            delay: Duration::from_secs(3),
            preview: Duration::from_secs(5),
        }
    }
}

/// Written when the file does not exist yet, so the owner sees every setting.
pub const DEFAULT_FILE: &str = r#"# capta settings. Changes apply from the next capture.

# "frozen": the screen stops when a capture starts, so menus and tooltips stay
#           in the shot.
# "live":   the screen keeps moving, and is copied when the drag ends.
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
        key: &'static str,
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

impl std::error::Error for SettingsError {}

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
            match key.as_str() {
                "capture" => {
                    settings.capture = match value.as_str() {
                        Some("frozen") => CaptureMode::Frozen,
                        Some("live") => CaptureMode::Live,
                        _ => return Err(SettingsError::Invalid { key: "capture", expected: "\"frozen\" or \"live\"" }),
                    }
                }
                "include_cursor" => {
                    settings.include_cursor = value
                        .as_bool()
                        .ok_or(SettingsError::Invalid { key: "include_cursor", expected: "true or false" })?;
                }
                "adjust_region" => {
                    settings.adjust_region = value
                        .as_bool()
                        .ok_or(SettingsError::Invalid { key: "adjust_region", expected: "true or false" })?;
                }
                "delay_seconds" => {
                    settings.delay = seconds(value, 1).ok_or(SettingsError::Invalid {
                        key: "delay_seconds",
                        expected: "a whole number from 1 to 60",
                    })?;
                }
                "preview_seconds" => {
                    settings.preview = seconds(value, 0).ok_or(SettingsError::Invalid {
                        key: "preview_seconds",
                        expected: "a whole number from 0 to 60",
                    })?;
                }
                other => return Err(SettingsError::UnknownKey(other.to_owned())),
            }
        }
        Ok(settings)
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
    fn the_default_file_gives_the_defaults() {
        assert_eq!(Settings::parse(DEFAULT_FILE), Ok(Settings::default()));
        assert_eq!(
            Settings::default(),
            Settings {
                capture: CaptureMode::Frozen,
                include_cursor: false,
                adjust_region: false,
                delay: Duration::from_secs(3),
                preview: Duration::from_secs(5)
            }
        );
    }

    #[test]
    fn files_from_earlier_versions_still_load() {
        // The default file milestones 1 and 2 wrote, which lacks the newer keys.
        let earlier =
            "# capta settings. Changes apply from the next capture.\n\ncapture = \"live\"\n\ninclude_cursor = true\n";
        assert_eq!(
            Settings::parse(earlier),
            Ok(Settings { capture: CaptureMode::Live, include_cursor: true, ..Settings::default() })
        );
    }

    #[test]
    fn adjusting_and_the_delay_can_be_set() {
        assert_eq!(
            Settings::parse("adjust_region = true\ndelay_seconds = 10"),
            Ok(Settings { adjust_region: true, delay: Duration::from_secs(10), ..Settings::default() })
        );
        assert_eq!(Settings::parse("delay_seconds = 60").map(|s| s.delay), Ok(Duration::from_mins(1)));
        for bad in ["0", "61", "-3", "2.5", "\"3\""] {
            assert_eq!(
                Settings::parse(&format!("delay_seconds = {bad}")).map_err(|e| e.to_string()),
                Err("\"delay_seconds\" must be a whole number from 1 to 60".into()),
                "{bad}"
            );
        }
        assert_eq!(
            Settings::parse("adjust_region = 1").map_err(|e| e.to_string()),
            Err("\"adjust_region\" must be true or false".into())
        );
    }

    #[test]
    fn the_preview_can_be_set_and_turned_off() {
        assert_eq!(Settings::parse("preview_seconds = 0").map(|s| s.preview), Ok(Duration::ZERO));
        assert_eq!(Settings::parse("preview_seconds = 12").map(|s| s.preview), Ok(Duration::from_secs(12)));
        assert_eq!(
            Settings::parse("preview_seconds = -1").map_err(|e| e.to_string()),
            Err("\"preview_seconds\" must be a whole number from 0 to 60".into())
        );
    }

    #[test]
    fn missing_keys_keep_their_defaults() {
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
        assert_eq!(Settings::parse("captur = \"live\""), Err(SettingsError::UnknownKey("captur".into())));
        assert_eq!(
            Settings::parse("capture = \"Live\"").map_err(|e| e.to_string()),
            Err("\"capture\" must be \"frozen\" or \"live\"".into())
        );
        assert_eq!(
            Settings::parse("include_cursor = \"yes\"").map_err(|e| e.to_string()),
            Err("\"include_cursor\" must be true or false".into())
        );
        let syntax = Settings::parse("# comment\ncapture = frozen").expect_err("bare word");
        assert!(matches!(syntax, SettingsError::Syntax { line: 2, .. }), "{syntax:?}");
        let shown = syntax.to_string();
        assert!(shown.starts_with("line 2: ") && !shown.contains('\n') && !shown.contains("frozen"), "{shown}");
    }
}
