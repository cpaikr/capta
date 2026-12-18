//! Which mouse and keyboard input the hooks swallow during capture.
//!
//! The overlay lets clicks through to the apps underneath, so the hook has to
//! eat buttons and the wheel. It must also keep each app's view of the buttons
//! consistent: an app that saw a press must see its release, and an app that
//! never saw a press must not get a release. The capture keys follow the same
//! rule, and a key's auto-repeat goes wherever its first press went.

use crate::capture::Event;
use crate::geom::Point;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
    X1,
    X2,
}

impl Button {
    const fn bit(self) -> u8 {
        match self {
            Button::Left => 1,
            Button::Right => 2,
            Button::Middle => 4,
            Button::X1 => 8,
            Button::X2 => 16,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Move,
    Down(Button),
    Up(Button),
    /// The vertical wheel, by how much; positive is away from the person.
    Wheel(i32),
    /// The horizontal wheel.
    SideWheel,
    /// Anything else the hook sees.
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Let it through untouched.
    Pass,
    /// Let the cursor move, and tell the app where it is now.
    Moved,
    /// Keep it from the apps underneath. With `report`, tell the app about it.
    Swallow { report: bool },
}

/// A key that means something during capture. Every other key reaches the
/// apps as usual, and so do these while the capture does not want them (see
/// [`Keys`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    /// Acts as the mouse button: takes the highlight, or finishes a region.
    Enter,
    /// Sets a corner of a region from the keyboard.
    Space,
    Escape,
    /// Leaves capture and starts it again after the delay (the D key).
    Delay,
    /// Moves between the toolbar's size fields.
    Tab,
    /// Deletes a digit in a size field.
    Backspace,
    /// A digit, 0 to 9, typed into a size field. Larger values mean their
    /// last digit.
    Digit(u8),
}

impl Key {
    /// The keys that work in every phase of a capture.
    pub const CAPTURE: [Key; 8] =
        [Key::Left, Key::Right, Key::Up, Key::Down, Key::Enter, Key::Space, Key::Escape, Key::Delay];

    /// Every key, in the order of [`Key::index`].
    pub const ALL: [Key; 20] = [
        Key::Left,
        Key::Right,
        Key::Up,
        Key::Down,
        Key::Enter,
        Key::Space,
        Key::Escape,
        Key::Delay,
        Key::Tab,
        Key::Backspace,
        Key::Digit(0),
        Key::Digit(1),
        Key::Digit(2),
        Key::Digit(3),
        Key::Digit(4),
        Key::Digit(5),
        Key::Digit(6),
        Key::Digit(7),
        Key::Digit(8),
        Key::Digit(9),
    ];

    /// A number below 20 for each key, used for bit sets and messages.
    pub const fn index(self) -> usize {
        match self {
            Key::Left => 0,
            Key::Right => 1,
            Key::Up => 2,
            Key::Down => 3,
            Key::Enter => 4,
            Key::Space => 5,
            Key::Escape => 6,
            Key::Delay => 7,
            Key::Tab => 8,
            Key::Backspace => 9,
            Key::Digit(d) => 10 + (d % 10) as usize,
        }
    }

    pub fn from_index(index: usize) -> Option<Key> {
        Key::ALL.get(index).copied()
    }

    const fn bit(self) -> u32 {
        1 << self.index()
    }
}

/// A key going down or up, as the keyboard hook sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyInput {
    pub key: Key,
    pub down: bool,
    pub shift: bool,
    /// Ctrl, Alt or Windows is held. Such a press belongs to another shortcut,
    /// so it is let through.
    pub other_modifiers: bool,
}

/// A capture key pressed during capture, for the capture to act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
    pub key: Key,
    pub shift: bool,
    /// Sent by the keyboard's auto-repeat while the key is held.
    pub repeat: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyVerdict {
    Pass,
    /// Keep it from the apps underneath. With a press, tell the app about it.
    Swallow(Option<Press>),
}

/// A set of keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys(u32);

impl Keys {
    /// What every capture wants: the keys of [`Key::CAPTURE`].
    pub const CAPTURE: Keys = Keys(0xFF);
    /// Tab, wanted while a region is adjusted with its toolbar.
    pub const TAB: Keys = Keys(1 << 8);
    /// Digits and Backspace, wanted while a size field is edited.
    pub const TEXT: Keys = Keys(0xF_FE00);

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn from_bits(bits: u32) -> Keys {
        Keys(bits)
    }

    #[must_use]
    pub const fn with(self, other: Keys) -> Keys {
        Keys(self.0 | other.0)
    }

    pub const fn has(self, key: Key) -> bool {
        self.0 & key.bit() != 0
    }
}

impl FromIterator<Key> for Keys {
    fn from_iter<I: IntoIterator<Item = Key>>(keys: I) -> Keys {
        Keys(keys.into_iter().fold(0, |bits, k| bits | k.bit()))
    }
}

/// Per-capture state of the hooks: which presses they swallowed.
#[derive(Clone, Copy, Debug, Default)]
pub struct Filter {
    swallowed: u8,
    keys_swallowed: u32,
    /// Swallowed keys whose press belonged to an earlier capture: their
    /// repeats and release are swallowed without being reported.
    keys_silent: u32,
    /// Keys whose press reached an app: down when the capture started,
    /// pressed with Ctrl, Alt or Windows, or pressed while the capture did
    /// not want them. Their repeats and release belong to that app.
    keys_theirs: u32,
}

impl Filter {
    /// A filter for a capture that starts while `held` keys are down, and
    /// while `owed` keys, swallowed by the capture before, are still down.
    pub fn new(held: Keys, owed: Keys) -> Filter {
        Filter { keys_theirs: held.0 & !owed.0, keys_swallowed: owed.0, keys_silent: owed.0, ..Filter::default() }
    }

    /// Keys whose press was swallowed and whose release has not come yet.
    pub fn owed_keys(&self) -> Keys {
        Keys(self.keys_swallowed)
    }

    /// Decide a key while the capture wants the keys in `wanted`.
    pub fn decide_key(&mut self, k: KeyInput, wanted: Keys) -> KeyVerdict {
        let bit = k.key.bit();
        if self.keys_theirs & bit != 0 {
            if !k.down {
                self.keys_theirs &= !bit;
            }
            return KeyVerdict::Pass;
        }
        match (k.down, self.keys_swallowed & bit != 0) {
            (true, true) if self.keys_silent & bit != 0 => KeyVerdict::Swallow(None),
            // Auto-repeat of a press the capture took, whatever else is held.
            (true, true) => KeyVerdict::Swallow(Some(Press { key: k.key, shift: k.shift, repeat: true })),
            (true, false) if k.other_modifiers || !wanted.has(k.key) => {
                self.keys_theirs |= bit;
                KeyVerdict::Pass
            }
            (true, false) => {
                self.keys_swallowed |= bit;
                KeyVerdict::Swallow(Some(Press { key: k.key, shift: k.shift, repeat: false }))
            }
            (false, true) => {
                self.keys_swallowed &= !bit;
                self.keys_silent &= !bit;
                KeyVerdict::Swallow(None)
            }
            (false, false) => KeyVerdict::Pass,
        }
    }

    /// After capture ends: swallow only the repeats and release of a key whose
    /// press was swallowed, so that key never reaches an app half pressed.
    pub fn drain_key(&mut self, k: KeyInput) -> KeyVerdict {
        let bit = k.key.bit();
        if self.keys_swallowed & bit == 0 {
            return KeyVerdict::Pass;
        }
        if !k.down {
            self.keys_swallowed &= !bit;
            self.keys_silent &= !bit;
        }
        KeyVerdict::Swallow(None)
    }

    pub fn decide(&mut self, input: Input) -> Verdict {
        match input {
            Input::Move => Verdict::Moved,
            Input::Wheel(_) => Verdict::Swallow { report: true },
            Input::SideWheel => Verdict::Swallow { report: false },
            Input::Other => Verdict::Pass,
            Input::Down(b) => {
                self.swallowed |= b.bit();
                Verdict::Swallow { report: reports(b) }
            }
            // This press reached an app before the capture started, so the
            // release must reach it too, or that app keeps a stuck button.
            Input::Up(b) if self.swallowed & b.bit() == 0 => Verdict::Pass,
            Input::Up(b) => {
                self.swallowed &= !b.bit();
                Verdict::Swallow { report: reports(b) }
            }
        }
    }

    /// After capture ends: let everything through except the release of a
    /// press that was swallowed, which no app expects. Reports nothing.
    pub fn drain(&mut self, input: Input) -> Verdict {
        match input {
            Input::Up(b) if self.swallowed & b.bit() != 0 => {
                self.swallowed &= !b.bit();
                Verdict::Swallow { report: false }
            }
            _ => Verdict::Pass,
        }
    }

    /// Whether a swallowed press, of a button or a key, still waits for its
    /// release.
    pub fn holding(&self) -> bool {
        self.swallowed != 0 || self.keys_swallowed != 0
    }
}

/// The left button drags or clicks; releasing the right one cancels. The
/// others are only swallowed.
const fn reports(b: Button) -> bool {
    matches!(b, Button::Left | Button::Right)
}

/// The capture event for a button the hook reported.
pub fn button_event(button: Button, down: bool, at: Point) -> Option<Event> {
    match (button, down) {
        (Button::Left, true) => Some(Event::LeftDown(at)),
        (Button::Left, false) => Some(Event::LeftUp(at)),
        (Button::Right, false) => Some(Event::Cancel),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_whose_press_came_before_the_capture_passes() {
        let mut f = Filter::default();
        assert_eq!(f.decide(Input::Up(Button::Left)), Verdict::Pass);
        assert_eq!(f.decide(Input::Down(Button::Left)), Verdict::Swallow { report: true });
        assert_eq!(f.decide(Input::Move), Verdict::Moved);
        assert_eq!(f.decide(Input::Up(Button::Left)), Verdict::Swallow { report: true });
        assert_eq!(f.decide(Input::Up(Button::Left)), Verdict::Pass, "only one release per swallowed press");
    }

    #[test]
    fn buttons_are_tracked_separately() {
        let mut f = Filter::default();
        f.decide(Input::Down(Button::Right));
        assert_eq!(f.decide(Input::Up(Button::X1)), Verdict::Pass);
        f.decide(Input::Down(Button::X2));
        assert_eq!(f.decide(Input::Up(Button::X1)), Verdict::Pass, "X1 and X2 differ");
        assert_eq!(f.decide(Input::Up(Button::X2)), Verdict::Swallow { report: false });
        assert_eq!(f.decide(Input::Up(Button::Right)), Verdict::Swallow { report: true });
    }

    #[test]
    fn the_wheel_is_reported_and_the_rest_swallowed_silently() {
        let mut f = Filter::default();
        assert_eq!(f.decide(Input::Wheel(-120)), Verdict::Swallow { report: true });
        assert_eq!(f.decide(Input::SideWheel), Verdict::Swallow { report: false });
        assert_eq!(f.decide(Input::Down(Button::Middle)), Verdict::Swallow { report: false });
        assert_eq!(f.decide(Input::Up(Button::Middle)), Verdict::Swallow { report: false });
        assert_eq!(f.decide(Input::Other), Verdict::Pass);
    }

    #[test]
    fn draining_swallows_only_the_releases_still_owed() {
        let mut f = Filter::default();
        f.decide(Input::Down(Button::Left));
        f.decide(Input::Down(Button::X1));
        assert!(f.holding());
        assert_eq!(f.drain(Input::Move), Verdict::Pass, "the cursor moves freely");
        assert_eq!(f.drain(Input::Wheel(120)), Verdict::Pass);
        assert_eq!(f.drain(Input::SideWheel), Verdict::Pass);
        assert_eq!(f.drain(Input::Down(Button::Right)), Verdict::Pass, "new presses reach the apps");
        assert_eq!(f.drain(Input::Up(Button::Right)), Verdict::Pass);
        assert_eq!(f.drain(Input::Up(Button::Left)), Verdict::Swallow { report: false });
        assert!(f.holding());
        assert_eq!(f.drain(Input::Up(Button::X1)), Verdict::Swallow { report: false });
        assert!(!f.holding());
        assert_eq!(f.drain(Input::Up(Button::Left)), Verdict::Pass, "owed once only");
    }

    const ALL: Keys = Keys::CAPTURE.with(Keys::TAB).with(Keys::TEXT);

    fn key(key: Key, down: bool) -> KeyInput {
        KeyInput { key, down, shift: false, other_modifiers: false }
    }

    fn press(key: Key, repeat: bool) -> KeyVerdict {
        KeyVerdict::Swallow(Some(Press { key, shift: false, repeat }))
    }

    #[test]
    fn capture_keys_are_swallowed_with_their_repeats_and_release() {
        let mut f = Filter::default();
        assert_eq!(f.decide_key(key(Key::Right, true), ALL), press(Key::Right, false));
        assert!(f.holding());
        assert_eq!(f.decide_key(key(Key::Right, true), ALL), press(Key::Right, true));
        let shifted = KeyInput { shift: true, ..key(Key::Right, true) };
        assert_eq!(
            f.decide_key(shifted, ALL),
            KeyVerdict::Swallow(Some(Press { key: Key::Right, shift: true, repeat: true })),
            "Shift pressed while the arrow is held"
        );
        assert_eq!(f.decide_key(key(Key::Right, false), ALL), KeyVerdict::Swallow(None));
        assert!(!f.holding());
        assert_eq!(f.decide_key(key(Key::Right, false), ALL), KeyVerdict::Pass, "one release per press");
    }

    #[test]
    fn keys_with_ctrl_alt_or_windows_pass() {
        let mut f = Filter::default();
        let ctrl = KeyInput { other_modifiers: true, ..key(Key::Left, true) };
        assert_eq!(f.decide_key(ctrl, ALL), KeyVerdict::Pass);
        assert_eq!(f.decide_key(key(Key::Left, false), ALL), KeyVerdict::Pass, "its release passes too");
        // A key taken first stays taken when Ctrl joins it.
        f.decide_key(key(Key::Enter, true), ALL);
        assert_eq!(
            f.decide_key(KeyInput { other_modifiers: true, ..key(Key::Enter, true) }, ALL),
            press(Key::Enter, true)
        );
        assert_eq!(
            f.decide_key(KeyInput { other_modifiers: true, ..key(Key::Enter, false) }, ALL),
            KeyVerdict::Swallow(None)
        );
    }

    #[test]
    fn a_key_held_since_before_the_capture_belongs_to_its_app() {
        let mut f = Filter::new([Key::Space].into_iter().collect(), Keys::default());
        assert!(!f.holding());
        assert_eq!(f.decide_key(key(Key::Space, true), ALL), KeyVerdict::Pass, "its auto-repeat");
        assert_eq!(f.decide_key(key(Key::Space, false), ALL), KeyVerdict::Pass);
        assert_eq!(
            f.decide_key(key(Key::Space, true), ALL),
            press(Key::Space, false),
            "the next press is the capture's"
        );
    }

    #[test]
    fn a_key_let_through_with_ctrl_stays_with_its_app_after_ctrl_is_released() {
        let mut f = Filter::default();
        assert_eq!(f.decide_key(KeyInput { other_modifiers: true, ..key(Key::Left, true) }, ALL), KeyVerdict::Pass);
        // Ctrl goes up first; Left auto-repeats and is released.
        assert_eq!(f.decide_key(key(Key::Left, true), ALL), KeyVerdict::Pass);
        assert_eq!(f.decide_key(key(Key::Left, false), ALL), KeyVerdict::Pass);
        assert!(!f.holding());
        assert_eq!(f.decide_key(key(Key::Left, true), ALL), press(Key::Left, false), "the next press is the capture's");
    }

    #[test]
    fn a_key_the_last_capture_took_is_swallowed_silently_by_the_next() {
        let mut last = Filter::default();
        last.decide_key(key(Key::Delay, true), ALL);
        let mut f = Filter::new([Key::Delay].into_iter().collect(), last.owed_keys());
        assert!(f.holding());
        assert_eq!(f.decide_key(key(Key::Delay, true), ALL), KeyVerdict::Swallow(None), "a repeat is not a new press");
        assert_eq!(f.decide_key(key(Key::Delay, false), ALL), KeyVerdict::Swallow(None));
        assert!(!f.holding());
        assert_eq!(f.decide_key(key(Key::Delay, true), ALL), press(Key::Delay, false));
        assert_eq!(f.owed_keys(), [Key::Delay].into_iter().collect());
    }

    #[test]
    fn draining_swallows_only_what_a_taken_key_still_owes() {
        let mut f = Filter::default();
        f.decide_key(key(Key::Enter, true), ALL);
        f.decide_key(key(Key::Down, true), ALL);
        f.decide_key(key(Key::Down, false), ALL);
        assert!(f.holding());
        assert_eq!(f.drain_key(key(Key::Down, true)), KeyVerdict::Pass, "a new press reaches the app");
        assert_eq!(f.drain_key(key(Key::Enter, true)), KeyVerdict::Swallow(None), "still auto-repeating");
        assert_eq!(f.drain_key(key(Key::Enter, false)), KeyVerdict::Swallow(None));
        assert!(!f.holding());
        assert_eq!(f.drain_key(key(Key::Enter, true)), KeyVerdict::Pass);
    }

    #[test]
    fn keys_and_buttons_are_both_owed() {
        let mut f = Filter::default();
        f.decide(Input::Down(Button::Left));
        f.decide_key(key(Key::Escape, true), ALL);
        f.drain(Input::Up(Button::Left));
        assert!(f.holding(), "Esc is still down");
        f.drain_key(key(Key::Escape, false));
        assert!(!f.holding());
    }

    #[test]
    fn every_key_has_its_own_bit_and_index() {
        let all = Key::ALL.iter().enumerate().fold(0u32, |bits, (i, k)| {
            assert_eq!(bits & k.bit(), 0, "{k:?}");
            assert_eq!(k.index(), i);
            assert_eq!(Key::from_index(i), Some(*k));
            bits | k.bit()
        });
        assert_eq!(all, ALL.bits());
        assert_eq!(Key::CAPTURE.into_iter().collect::<Keys>(), Keys::CAPTURE);
        assert_eq!([Key::Tab].into_iter().collect::<Keys>(), Keys::TAB);
        let text: Keys = (0..10).map(Key::Digit).chain([Key::Backspace]).collect();
        assert_eq!(text, Keys::TEXT);
        assert_eq!(Key::Digit(13), Key::Digit(13), "kept as given");
        assert_eq!(Key::Digit(13).index(), Key::Digit(3).index(), "but counted by its last digit");
    }

    #[test]
    fn keys_the_capture_does_not_want_pass_with_their_repeats_and_release() {
        let mut f = Filter::default();
        let digit = key(Key::Digit(4), true);
        assert_eq!(f.decide_key(digit, Keys::CAPTURE), KeyVerdict::Pass);
        // A field is now edited, but this key went to the app: it stays there.
        assert_eq!(f.decide_key(digit, ALL), KeyVerdict::Pass, "its auto-repeat");
        assert_eq!(f.decide_key(key(Key::Digit(4), false), ALL), KeyVerdict::Pass);
        assert_eq!(f.decide_key(digit, ALL), press(Key::Digit(4), false), "the next press is the capture's");
        // And a press the capture took keeps its release when it stops wanting it.
        assert_eq!(f.decide_key(key(Key::Digit(4), false), Keys::CAPTURE), KeyVerdict::Swallow(None));
        assert!(!f.holding());
        assert_eq!(f.decide_key(key(Key::Tab, true), Keys::CAPTURE), KeyVerdict::Pass);
    }

    #[test]
    fn reported_buttons_map_to_capture_events() {
        let p = Point::new(-3, 4);
        assert_eq!(button_event(Button::Left, true, p), Some(Event::LeftDown(p)));
        assert_eq!(button_event(Button::Left, false, p), Some(Event::LeftUp(p)));
        assert_eq!(button_event(Button::Right, false, p), Some(Event::Cancel));
        assert_eq!(button_event(Button::Right, true, p), None, "cancel on release, so the app never sees half a click");
        assert_eq!(button_event(Button::Middle, false, p), None);
    }
}
