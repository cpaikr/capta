//! Which mouse input the hook swallows during capture.
//!
//! The overlay lets clicks through to the apps underneath, so the hook has to
//! eat buttons and the wheel. It must also keep each app's view of the buttons
//! consistent: an app that saw a press must see its release, and an app that
//! never saw a press must not get a release.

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

/// Per-capture state of the hook: which presses it swallowed.
#[derive(Clone, Copy, Debug, Default)]
pub struct Filter {
    swallowed: u8,
}

impl Filter {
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

    /// Whether a swallowed press still waits for its release.
    pub fn holding(&self) -> bool {
        self.swallowed != 0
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
