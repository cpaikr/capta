//! One capture, from the hotkey until it is taken or abandoned.
//!
//! The app feeds in events and carries out what comes back. Nothing here knows
//! about windows, hooks or clocks, so every way in and out of capture mode can
//! be tested without a desktop.

use std::time::Duration;

use crate::geom::{Point, Rect};

/// A capture ends by itself after this long, so a person who cannot find the
/// way out is never stuck with swallowed clicks for longer.
pub const CAPTURE_LIMIT: Duration = Duration::from_secs(60);

/// Something that happened during capture. Points are physical pixels on the
/// virtual desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Moved(Point),
    LeftDown(Point),
    LeftUp(Point),
    /// Esc, or the right button released.
    Cancel,
    /// Time since the capture started.
    Elapsed(Duration),
    /// Monitors were added, removed, moved or resized.
    DisplayChanged,
    /// The PC is about to sleep.
    Suspending,
}

/// What the app should do after an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing visible changed.
    Stay,
    /// Draw the overlay again from [`Session::view`].
    Redraw,
    /// Leave capture mode: remove the hook and the overlay, then act on the end.
    End(End),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Copy this area of the desktop.
    Take(Rect),
    Cancelled,
    TimedOut,
    DisplayChanged,
    Suspending,
}

/// What the overlay shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub cursor: Point,
    /// The area being dragged, once the drag has started.
    pub selection: Option<Rect>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Waiting for the left button.
    Aiming,
    /// The left button is down but has not moved far enough to be a drag.
    Pressed {
        anchor: Point,
    },
    Dragging {
        anchor: Point,
    },
}

#[derive(Clone, Debug)]
pub struct Session {
    desktop: Rect,
    drag_threshold: i32,
    cursor: Point,
    phase: Phase,
}

impl Session {
    /// `desktop` bounds every monitor. A press becomes a drag once the cursor
    /// moves `drag_threshold` pixels or more on either axis.
    pub fn start(desktop: Rect, cursor: Point, drag_threshold: i32) -> Session {
        Session { desktop, drag_threshold: drag_threshold.max(1), cursor: clamp(cursor, desktop), phase: Phase::Aiming }
    }

    pub fn view(&self) -> View {
        let selection = match self.phase {
            Phase::Dragging { anchor } => Rect::spanning(anchor, self.cursor).intersect(&self.desktop),
            Phase::Aiming | Phase::Pressed { .. } => None,
        };
        View { cursor: self.cursor, selection }
    }

    pub fn handle(&mut self, event: Event) -> Step {
        match event {
            Event::Moved(p) => self.move_to(p),
            Event::LeftDown(p) => {
                if self.phase != Phase::Aiming {
                    return Step::Stay;
                }
                self.move_to(p);
                self.phase = Phase::Pressed { anchor: self.cursor };
                Step::Redraw
            }
            Event::LeftUp(p) => {
                self.move_to(p);
                match self.phase {
                    Phase::Dragging { .. } => match self.view().selection {
                        Some(r) => Step::End(End::Take(r)),
                        None => Step::End(End::Cancelled),
                    },
                    // A click is not a region. Milestone 2 makes it take the
                    // highlighted element; until then the capture carries on.
                    Phase::Pressed { .. } => {
                        self.phase = Phase::Aiming;
                        Step::Redraw
                    }
                    Phase::Aiming => Step::Stay,
                }
            }
            Event::Cancel => Step::End(End::Cancelled),
            Event::Elapsed(t) if t >= CAPTURE_LIMIT => Step::End(End::TimedOut),
            Event::Elapsed(_) => Step::Stay,
            Event::DisplayChanged => Step::End(End::DisplayChanged),
            Event::Suspending => Step::End(End::Suspending),
        }
    }

    fn move_to(&mut self, p: Point) -> Step {
        let p = clamp(p, self.desktop);
        if p == self.cursor {
            return Step::Stay;
        }
        self.cursor = p;
        if let Phase::Pressed { anchor } = self.phase
            && ((p.x - anchor.x).abs() >= self.drag_threshold || (p.y - anchor.y).abs() >= self.drag_threshold)
        {
            self.phase = Phase::Dragging { anchor };
        }
        Step::Redraw
    }
}

/// Keep a point on a pixel of `r`. The cursor cannot leave the monitors, but a
/// hook can report a point from just before a display change.
fn clamp(p: Point, r: Rect) -> Point {
    Point::new(p.x.clamp(r.left, (r.right - 1).max(r.left)), p.y.clamp(r.top, (r.bottom - 1).max(r.top)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two monitors, the second left of and above the main one.
    const DESKTOP: Rect = Rect::new(-1920, -200, 1920, 1080);

    fn start_at(x: i32, y: i32) -> Session {
        Session::start(DESKTOP, Point::new(x, y), 4)
    }

    #[test]
    fn drag_takes_the_region_including_both_corner_pixels() {
        let mut s = start_at(-100, -100);
        assert_eq!(s.handle(Event::LeftDown(Point::new(-100, -100))), Step::Redraw);
        assert_eq!(s.view().selection, None, "not a drag yet");
        assert_eq!(s.handle(Event::Moved(Point::new(-50, -60))), Step::Redraw);
        assert_eq!(s.view().selection, Some(Rect::new(-100, -100, -49, -59)));
        assert_eq!(s.handle(Event::LeftUp(Point::new(20, 30))), Step::End(End::Take(Rect::new(-100, -100, 21, 31))));
    }

    #[test]
    fn dragging_up_and_left_gives_the_same_region() {
        let mut s = start_at(500, 500);
        s.handle(Event::LeftDown(Point::new(500, 500)));
        s.handle(Event::Moved(Point::new(400, 450)));
        assert_eq!(s.handle(Event::LeftUp(Point::new(400, 450))), Step::End(End::Take(Rect::new(400, 450, 501, 501))));
    }

    #[test]
    fn a_click_without_a_drag_keeps_capturing() {
        let mut s = start_at(10, 10);
        s.handle(Event::LeftDown(Point::new(10, 10)));
        s.handle(Event::Moved(Point::new(13, 7)));
        assert_eq!(s.view().selection, None, "3 px is under the threshold of 4");
        assert_eq!(s.handle(Event::LeftUp(Point::new(13, 7))), Step::Redraw);
        // The next press starts a fresh drag from its own point.
        s.handle(Event::LeftDown(Point::new(100, 100)));
        s.handle(Event::Moved(Point::new(104, 100)));
        assert_eq!(s.handle(Event::LeftUp(Point::new(104, 100))), Step::End(End::Take(Rect::new(100, 100, 105, 101))));
    }

    #[test]
    fn a_drag_shrunk_back_to_its_start_takes_one_pixel() {
        let mut s = start_at(0, 0);
        s.handle(Event::LeftDown(Point::new(0, 0)));
        s.handle(Event::Moved(Point::new(50, 50)));
        assert_eq!(s.handle(Event::LeftUp(Point::new(0, 0))), Step::End(End::Take(Rect::new(0, 0, 1, 1))));
    }

    #[test]
    fn a_release_without_a_press_is_ignored() {
        let mut s = start_at(0, 0);
        assert_eq!(s.handle(Event::LeftUp(Point::new(0, 0))), Step::Stay);
        assert_eq!(s.handle(Event::LeftDown(Point::new(5, 5))), Step::Redraw);
        assert_eq!(s.handle(Event::LeftDown(Point::new(9, 9))), Step::Stay, "a second press changes nothing");
    }

    #[test]
    fn points_outside_the_desktop_are_clamped() {
        let mut s = start_at(-5000, 9000);
        assert_eq!(s.view().cursor, Point::new(-1920, 1079));
        s.handle(Event::LeftDown(Point::new(1900, -200)));
        s.handle(Event::Moved(Point::new(3000, -900)));
        assert_eq!(s.view().cursor, Point::new(1919, -200));
        assert_eq!(
            s.handle(Event::LeftUp(Point::new(3000, -150))),
            Step::End(End::Take(Rect::new(1900, -200, 1920, -149)))
        );
    }

    #[test]
    fn moving_to_the_same_pixel_needs_no_redraw() {
        let mut s = start_at(1, 1);
        assert_eq!(s.handle(Event::Moved(Point::new(1, 1))), Step::Stay);
        assert_eq!(s.handle(Event::Moved(Point::new(2, 1))), Step::Redraw);
    }

    #[test]
    fn every_other_way_out_ends_the_capture() {
        for phase_setup in [false, true] {
            for (event, end) in [
                (Event::Cancel, End::Cancelled),
                (Event::Elapsed(CAPTURE_LIMIT), End::TimedOut),
                (Event::DisplayChanged, End::DisplayChanged),
                (Event::Suspending, End::Suspending),
            ] {
                let mut s = start_at(0, 0);
                if phase_setup {
                    s.handle(Event::LeftDown(Point::new(0, 0)));
                    s.handle(Event::Moved(Point::new(40, 40)));
                }
                assert_eq!(s.handle(event), Step::End(end), "{event:?} while dragging: {phase_setup}");
            }
        }
    }

    #[test]
    fn time_under_the_limit_changes_nothing() {
        let mut s = start_at(0, 0);
        assert_eq!(s.handle(Event::Elapsed(CAPTURE_LIMIT.saturating_sub(Duration::from_millis(1)))), Step::Stay);
    }
}
