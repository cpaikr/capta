//! The settings file: what it may contain and what it means.

use std::fmt;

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub capture: CaptureMode,
    /// Draw the mouse pointer, as it was when the capture started, into the
    /// result.
    pub include_cursor: bool,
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
                other => return Err(SettingsError::UnknownKey(other.to_owned())),
            }
        }
        Ok(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_file_gives_the_defaults() {
        assert_eq!(Settings::parse(DEFAULT_FILE), Ok(Settings::default()));
        assert_eq!(Settings::default(), Settings { capture: CaptureMode::Frozen, include_cursor: false });
    }

    #[test]
    fn missing_keys_keep_their_defaults() {
        assert_eq!(Settings::parse(""), Ok(Settings::default()));
        assert_eq!(
            Settings::parse("capture = \"live\"\n"),
            Ok(Settings { capture: CaptureMode::Live, include_cursor: false })
        );
        assert_eq!(
            Settings::parse("include_cursor = true"),
            Ok(Settings { capture: CaptureMode::Frozen, include_cursor: true })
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
