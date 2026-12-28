//! The three system-wide actions, in capture, repeat, editor order.
use std::fmt;

pub const NAMES: [&str; 3] = ["capture_shortcut", "repeat_shortcut", "editor_shortcut"];
pub const MODIFIERS: [&str; 8] = ["", "Ctrl", "Alt", "Shift", "Ctrl+Alt", "Ctrl+Shift", "Alt+Shift", "Ctrl+Alt+Shift"];
// F12 is reserved by Windows for the debugger.
pub const KEYS: &[&str] = &[
    "Print Screen",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "A",
    "B",
    "C",
    "D",
    "E",
    "F",
    "G",
    "H",
    "I",
    "J",
    "K",
    "L",
    "M",
    "N",
    "O",
    "P",
    "Q",
    "R",
    "S",
    "T",
    "U",
    "V",
    "W",
    "X",
    "Y",
    "Z",
    "0",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub modifiers: &'static str,
    pub key: &'static str,
}

pub type Shortcuts = [Option<Shortcut>; 3];
pub const DEFAULTS: Shortcuts = [
    Some(Shortcut { modifiers: "", key: "Print Screen" }),
    Some(Shortcut { modifiers: "Ctrl+Alt", key: "F11" }),
    Some(Shortcut { modifiers: "Ctrl+Alt", key: "F10" }),
];

impl Shortcut {
    pub fn parse(text: &str) -> Option<Self> {
        let (mods, key) = text.rsplit_once('+').unwrap_or(("", text));
        let shortcut =
            Self { modifiers: *MODIFIERS.iter().find(|&&m| m == mods)?, key: *KEYS.iter().find(|&&k| k == key)? };
        (shortcut.valid() && shortcut.to_string() == text).then_some(shortcut)
    }

    pub fn valid(self) -> bool {
        self.key.len() != 1 || self.modifiers.contains("Ctrl") || self.modifiers.contains("Alt")
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.modifiers.is_empty() {
            write!(f, "{}+", self.modifiers)?;
        }
        f.write_str(self.key)
    }
}

pub fn duplicate(keys: Shortcuts) -> Option<Shortcut> {
    keys.iter().enumerate().find_map(|(i, &k)| k.filter(|_| keys[..i].contains(&k)))
}

/// Acquire new combinations before releasing old ones. Swapping actions
/// keeps both registrations. A failed commit also releases the new keys.
pub fn apply<E>(
    active: &mut Shortcuts,
    next: Shortcuts,
    mut bind: impl FnMut(Shortcut) -> Result<(), E>,
    mut unbind: impl FnMut(Shortcut),
    commit: impl FnOnce() -> Result<(), E>,
) -> Result<(), E> {
    let mut added = Vec::new();
    let result = next
        .into_iter()
        .flatten()
        .filter(|k| !active.contains(&Some(*k)))
        .try_for_each(|key| {
            bind(key)?;
            added.push(key);
            Ok(())
        })
        .and_then(|()| commit());
    if result.is_ok() {
        for key in active.iter().flatten() {
            if !next.contains(&Some(*key)) {
                unbind(*key);
            }
        }
        *active = next;
    } else {
        for key in added {
            unbind(key);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_registration_or_write_preserves_working_keys() {
        let mut active = DEFAULTS;
        let mut next = DEFAULTS;
        next[0] = Shortcut::parse("F6");
        next[1] = Shortcut::parse("Ctrl+Shift+S");
        for fail_bind in [true, false] {
            let mut released = vec![];
            let result = apply(
                &mut active,
                next,
                |key| if fail_bind && Some(key) == next[1] { Err(1) } else { Ok(()) },
                |key| released.push(Some(key)),
                || Err(2),
            );
            assert_eq!(result, Err(if fail_bind { 1 } else { 2 }));
            assert_eq!(released, next[..if fail_bind { 1 } else { 2 }]);
            assert_eq!(active, DEFAULTS);
        }
        active.swap(0, 1);
        apply(&mut active, DEFAULTS, |_| panic!(), |_| panic!(), || Ok::<_, ()>(())).unwrap();
        assert_eq!(active, DEFAULTS);
    }
}
