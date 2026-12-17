//! One capture, from the hotkey until it is taken or abandoned.
//!
//! The app feeds in events with the time since the capture started, and
//! carries out what comes back. Nothing here knows about windows, hooks or
//! clocks, so every way in and out of capture mode can be tested without a
//! desktop.

use std::time::Duration;

use crate::geom::{Point, Rect};
use crate::highlight::{Highlight, LevelKind, Lookup, Stage, chain};

/// A capture ends by itself after this long, so a person who cannot find the
/// way out is never stuck with swallowed clicks for longer.
pub const CAPTURE_LIMIT: Duration = Duration::from_secs(60);
/// When the newest point has had no element answer for this long, its window
/// is highlighted instead. A slow app must not leave the highlight behind.
pub const FALLBACK_AFTER: Duration = Duration::from_millis(250);
/// Wheel movement for one step, as Windows reports one notch.
pub const WHEEL_NOTCH: i32 = 120;

/// Something that happened during capture. Points are physical pixels on the
/// virtual desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Moved(Point),
    LeftDown(Point),
    LeftUp(Point),
    /// The vertical wheel turned; positive is away from the person.
    /// [`WHEEL_NOTCH`] is one notch, and precise wheels send less.
    Wheel(i32),
    /// What the app found at a point it was asked to look up.
    Found(Lookup),
    /// Esc, or the right button released.
    Cancel,
    /// Time passed. Sent regularly, so time limits apply while the mouse is
    /// still.
    Tick,
    /// Monitors were added, removed, moved or resized.
    DisplayChanged,
    /// The PC is about to sleep.
    Suspending,
}

/// A lookup the app should start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookUp {
    /// Ask UI Automation, away from the UI thread, what is at this point. It
    /// replaces any point still waiting there, and the answers come back as
    /// [`Event::Found`] with [`Stage::Leaf`] and [`Stage::Final`].
    Element(Point),
    /// Find the windows at this point now, without UI Automation, and send
    /// them back at once as [`Event::Found`] with [`Stage::Windows`].
    Windows(Point),
}

/// What the app should do after an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The capture carries on.
    Carry {
        /// Draw the overlay again from [`Session::view`].
        redraw: bool,
        look_up: Option<LookUp>,
    },
    /// Leave capture mode: remove the hook and the overlay, then act on the end.
    End(End),
}

impl Step {
    pub const STAY: Step = Step::Carry { redraw: false, look_up: None };
    pub const REDRAW: Step = Step::Carry { redraw: true, look_up: None };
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
    /// The area a release would take: the drag once it has started, otherwise
    /// the highlighted level.
    pub selection: Option<Rect>,
    /// What the highlighted level is; `None` while dragging.
    pub level: Option<LevelKind>,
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
    /// Clicked before anything was highlighted: waiting for the windows at
    /// `at`, which the app looks up at once.
    Clicked {
        at: Point,
    },
}

/// The newest point sent for an element lookup and not yet answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Waiting {
    at: Point,
    /// Since when some point has been waiting. Moving on keeps the time, so a
    /// stuck lookup still falls back while the cursor moves.
    since: Duration,
}

#[derive(Clone, Debug)]
pub struct Session {
    desktop: Rect,
    drag_threshold: i32,
    cursor: Point,
    phase: Phase,
    highlight: Highlight,
    waiting: Option<Waiting>,
    /// The point whose windows were asked for because its answer was late.
    fallback_at: Option<Point>,
    /// Wheel movement short of a whole notch.
    wheel_rest: i32,
}

impl Session {
    /// `desktop` bounds every monitor. A press becomes a drag once the cursor
    /// moves `drag_threshold` pixels or more on either axis. The app should
    /// start the returned lookup for the starting point at once; `now` is the
    /// time since the capture started, from which its answer is awaited.
    pub fn start(desktop: Rect, cursor: Point, drag_threshold: i32, now: Duration) -> (Session, LookUp) {
        let cursor = clamp(cursor, desktop);
        let session = Session {
            desktop,
            drag_threshold: drag_threshold.max(1),
            cursor,
            phase: Phase::Aiming,
            highlight: Highlight::default(),
            waiting: Some(Waiting { at: cursor, since: now }),
            fallback_at: None,
            wheel_rest: 0,
        };
        (session, LookUp::Element(cursor))
    }

    pub fn view(&self) -> View {
        match self.phase {
            Phase::Dragging { anchor } => View {
                cursor: self.cursor,
                selection: Rect::spanning(anchor, self.cursor).intersect(&self.desktop),
                level: None,
            },
            Phase::Aiming | Phase::Pressed { .. } | Phase::Clicked { .. } => {
                let current = self.highlight.current();
                View { cursor: self.cursor, selection: current.map(|l| l.rect), level: current.map(|l| l.kind) }
            }
        }
    }

    /// Handle `event`, which happened `now` after the capture started.
    pub fn handle(&mut self, now: Duration, event: Event) -> Step {
        if now >= CAPTURE_LIMIT {
            return Step::End(End::TimedOut);
        }
        let step = match event {
            Event::Moved(p) => self.move_to(p, now),
            Event::LeftDown(p) => {
                if self.phase != Phase::Aiming {
                    return Step::STAY;
                }
                let moved = self.move_to(p, now);
                self.phase = Phase::Pressed { anchor: self.cursor };
                match moved {
                    Step::Carry { look_up, .. } => Step::Carry { redraw: true, look_up },
                    end @ Step::End(_) => end,
                }
            }
            Event::LeftUp(p) => {
                let moved = self.move_to(p, now);
                match self.phase {
                    Phase::Dragging { .. } => match self.view().selection {
                        Some(r) => Step::End(End::Take(r)),
                        None => Step::End(End::Cancelled),
                    },
                    // A click takes what is highlighted at that moment. With
                    // nothing highlighted under the click yet (the cursor
                    // outran the answers), it takes the windows at the click.
                    Phase::Pressed { .. } => {
                        if let Some(level) = self.highlight.current().filter(|l| l.rect.contains(self.cursor)) {
                            Step::End(End::Take(level.rect))
                        } else {
                            self.phase = Phase::Clicked { at: self.cursor };
                            Step::Carry { redraw: true, look_up: Some(LookUp::Windows(self.cursor)) }
                        }
                    }
                    Phase::Aiming => moved,
                    Phase::Clicked { .. } => Step::STAY,
                }
            }
            Event::Wheel(delta) => self.wheel(delta),
            Event::Found(lookup) => self.found(now, &lookup),
            Event::Cancel => Step::End(End::Cancelled),
            Event::Tick => Step::STAY,
            Event::DisplayChanged => Step::End(End::DisplayChanged),
            Event::Suspending => Step::End(End::Suspending),
        };
        match step {
            Step::Carry { redraw, look_up: None } => Step::Carry { redraw, look_up: self.fallback_due(now) },
            other => other,
        }
    }

    fn move_to(&mut self, p: Point, now: Duration) -> Step {
        let p = clamp(p, self.desktop);
        if p == self.cursor {
            return Step::STAY;
        }
        self.cursor = p;
        if let Phase::Pressed { anchor } = self.phase
            && ((p.x - anchor.x).abs() >= self.drag_threshold || (p.y - anchor.y).abs() >= self.drag_threshold)
        {
            // The highlight gives way to the drag, and nothing more is looked up.
            self.phase = Phase::Dragging { anchor };
            self.waiting = None;
            self.fallback_at = None;
        }
        let look_up = match self.phase {
            Phase::Aiming | Phase::Pressed { .. } => {
                let since = self.waiting.map_or(now, |w| w.since);
                self.waiting = Some(Waiting { at: p, since });
                Some(LookUp::Element(p))
            }
            Phase::Dragging { .. } | Phase::Clicked { .. } => None,
        };
        Step::Carry { redraw: true, look_up }
    }

    fn wheel(&mut self, delta: i32) -> Step {
        if !matches!(self.phase, Phase::Aiming | Phase::Pressed { .. }) {
            return Step::STAY;
        }
        self.wheel_rest = self.wheel_rest.saturating_add(delta);
        let steps = self.wheel_rest / WHEEL_NOTCH;
        self.wheel_rest -= steps * WHEEL_NOTCH;
        if steps != 0 && self.highlight.step(steps) { Step::REDRAW } else { Step::STAY }
    }

    fn found(&mut self, now: Duration, lookup: &Lookup) -> Step {
        match self.phase {
            Phase::Dragging { .. } => return Step::STAY,
            Phase::Clicked { at } => {
                if lookup.at != at {
                    return Step::STAY;
                }
                self.highlight.replace(chain(lookup, self.desktop), lookup.stage);
                return match self.highlight.current() {
                    Some(level) => Step::End(End::Take(level.rect)),
                    None => Step::End(End::Cancelled),
                };
            }
            Phase::Aiming | Phase::Pressed { .. } => {}
        }
        match lookup.stage {
            // Only the windows this session asked for.
            Stage::Windows if self.fallback_at != Some(lookup.at) => return Step::STAY,
            Stage::Windows => {}
            Stage::Leaf | Stage::Final => match &mut self.waiting {
                Some(w) if w.at == lookup.at => {
                    self.waiting = None;
                    self.fallback_at = None;
                }
                Some(w) => {
                    // Answers are still coming, so the next point gets its
                    // own time before falling back: a busy app that answers
                    // late goes back to elements once the cursor moves on.
                    w.since = now;
                    // But a late answer for an older point must not replace
                    // the windows already shown for the newest one.
                    if self.fallback_at == Some(w.at) {
                        return Step::STAY;
                    }
                }
                None => {}
            },
        }
        let before = self.view();
        self.highlight.replace(chain(lookup, self.desktop), lookup.stage);
        if self.view() == before { Step::STAY } else { Step::REDRAW }
    }

    /// Ask for the windows at the newest point once its answer is late.
    fn fallback_due(&mut self, now: Duration) -> Option<LookUp> {
        match self.phase {
            Phase::Aiming | Phase::Pressed { .. } => {
                let w = self.waiting?;
                if now.saturating_sub(w.since) >= FALLBACK_AFTER && self.fallback_at != Some(w.at) {
                    self.fallback_at = Some(w.at);
                    Some(LookUp::Windows(w.at))
                } else {
                    None
                }
            }
            // A click's windows are asked for once; the app answers at once.
            Phase::Clicked { .. } | Phase::Dragging { .. } => None,
        }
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
    use crate::highlight::Monitor;

    /// Two monitors, the second left of and above the main one.
    const DESKTOP: Rect = Rect::new(-1920, -200, 1920, 1080);
    const LEFT: Monitor = Monitor { full: Rect::new(-1920, -200, 0, 880), work: Rect::new(-1920, -200, 0, 832) };
    const MAIN: Monitor = Monitor { full: Rect::new(0, 0, 1920, 1080), work: Rect::new(0, 0, 1920, 1032) };
    const WINDOW: Rect = Rect::new(-1000, 0, -200, 600);
    const BUTTON: Rect = Rect::new(-900, 100, -800, 140);
    const PANE: Rect = Rect::new(-950, 50, -500, 400);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn pt(x: i32, y: i32) -> Point {
        Point::new(x, y)
    }

    fn start_at(x: i32, y: i32) -> Session {
        Session::start(DESKTOP, pt(x, y), 4, Duration::ZERO).0
    }

    /// What the app would find at `at` in a window at [`WINDOW`].
    fn found(at: Point, stage: Stage, elements: &[Rect]) -> Event {
        Event::Found(Lookup {
            at,
            stage,
            elements: elements.to_vec(),
            children: Vec::new(),
            window: Some(WINDOW).filter(|w| w.contains(at)),
            monitor: if at.x < 0 { LEFT } else { MAIN },
        })
    }

    fn windows(at: Point) -> Event {
        found(at, Stage::Windows, &[])
    }

    fn look(p: Point) -> Step {
        Step::Carry { redraw: true, look_up: Some(LookUp::Element(p)) }
    }

    fn fallback(p: Point) -> Step {
        Step::Carry { redraw: false, look_up: Some(LookUp::Windows(p)) }
    }

    /// A session at a point inside the button, with the button found.
    fn on_button() -> Session {
        let mut s = start_at(-850, 120);
        s.handle(ms(10), found(pt(-850, 120), Stage::Final, &[BUTTON, PANE]));
        s
    }

    #[test]
    fn start_asks_for_the_starting_point() {
        let (mut s, look_up) = Session::start(DESKTOP, pt(-5000, 9000), 4, ms(200));
        assert_eq!(look_up, LookUp::Element(pt(-1920, 1079)), "clamped to the desktop");
        assert_eq!(s.view(), View { cursor: pt(-1920, 1079), selection: None, level: None });
        // The wait counts from when the lookup was sent, not from the hotkey.
        assert_eq!(s.handle(ms(449), Event::Tick), Step::STAY);
        assert_eq!(s.handle(ms(450), Event::Tick), fallback(pt(-1920, 1079)));
    }

    #[test]
    fn drag_takes_the_region_including_both_corner_pixels() {
        let mut s = start_at(-100, -100);
        assert_eq!(s.handle(ms(1), Event::LeftDown(pt(-100, -100))), Step::REDRAW);
        assert_eq!(s.view().selection, None, "not a drag yet, and nothing highlighted");
        assert_eq!(s.handle(ms(2), Event::Moved(pt(-50, -60))), Step::REDRAW, "dragging looks nothing up");
        assert_eq!(
            s.view(),
            View { cursor: pt(-50, -60), selection: Some(Rect::new(-100, -100, -49, -59)), level: None }
        );
        assert_eq!(s.handle(ms(3), Event::LeftUp(pt(20, 30))), Step::End(End::Take(Rect::new(-100, -100, 21, 31))));
    }

    #[test]
    fn dragging_up_and_left_gives_the_same_region() {
        let mut s = start_at(500, 500);
        s.handle(ms(1), Event::LeftDown(pt(500, 500)));
        s.handle(ms(2), Event::Moved(pt(400, 450)));
        assert_eq!(s.handle(ms(3), Event::LeftUp(pt(400, 450))), Step::End(End::Take(Rect::new(400, 450, 501, 501))));
    }

    #[test]
    fn a_drag_shrunk_back_to_its_start_takes_one_pixel() {
        let mut s = start_at(0, 0);
        s.handle(ms(1), Event::LeftDown(pt(0, 0)));
        s.handle(ms(2), Event::Moved(pt(50, 50)));
        assert_eq!(s.handle(ms(3), Event::LeftUp(pt(0, 0))), Step::End(End::Take(Rect::new(0, 0, 1, 1))));
    }

    #[test]
    fn a_drag_hides_the_highlight_and_ignores_answers() {
        let mut s = on_button();
        assert_eq!(s.view().selection, Some(BUTTON));
        s.handle(ms(20), Event::LeftDown(pt(-850, 120)));
        assert_eq!(s.view().selection, Some(BUTTON), "a press alone keeps the highlight");
        s.handle(ms(30), Event::Moved(pt(-840, 130)));
        assert_eq!(s.view().level, None);
        assert_eq!(s.view().selection, Some(Rect::new(-850, 120, -839, 131)));
        assert_eq!(s.handle(ms(40), found(pt(-840, 130), Stage::Final, &[PANE])), Step::STAY);
        assert_eq!(s.handle(ms(50), Event::Wheel(WHEEL_NOTCH)), Step::STAY);
        assert_eq!(s.handle(ms(900), Event::Tick), Step::STAY, "no fallback while dragging");
    }

    #[test]
    fn a_click_takes_exactly_the_highlighted_level() {
        let mut s = on_button();
        assert_eq!(s.view().level, Some(LevelKind::Element));
        s.handle(ms(20), Event::LeftDown(pt(-850, 120)));
        s.handle(ms(25), Event::Moved(pt(-847, 117)));
        assert_eq!(s.view().selection, Some(BUTTON), "3 px is under the threshold of 4");
        assert_eq!(s.handle(ms(30), Event::LeftUp(pt(-847, 117))), Step::End(End::Take(BUTTON)));
    }

    #[test]
    fn each_wheel_notch_widens_then_narrows() {
        let mut s = on_button();
        let mut seen = vec![s.view()];
        while s.handle(ms(20), Event::Wheel(WHEEL_NOTCH)) == Step::REDRAW {
            seen.push(s.view());
        }
        let levels: Vec<_> =
            seen.iter().map(|v| (v.selection.expect("highlighted"), v.level.expect("a level"))).collect();
        assert_eq!(
            levels,
            [
                (BUTTON, LevelKind::Element),
                (PANE, LevelKind::Element),
                (WINDOW, LevelKind::Window),
                (LEFT.work, LevelKind::WorkArea),
                (LEFT.full, LevelKind::Screen),
            ]
        );
        assert_eq!(s.handle(ms(30), Event::Wheel(-2 * WHEEL_NOTCH)), Step::REDRAW);
        assert_eq!(s.view().selection, Some(WINDOW), "two notches at once are two steps");
        s.handle(ms(40), Event::LeftDown(pt(-850, 120)));
        assert_eq!(s.handle(ms(50), Event::LeftUp(pt(-850, 120))), Step::End(End::Take(WINDOW)));
    }

    #[test]
    fn precise_wheels_step_once_per_notch() {
        let mut s = on_button();
        assert_eq!(s.handle(ms(20), Event::Wheel(40)), Step::STAY);
        assert_eq!(s.handle(ms(21), Event::Wheel(40)), Step::STAY);
        assert_eq!(s.handle(ms(22), Event::Wheel(50)), Step::REDRAW);
        assert_eq!(s.view().selection, Some(PANE));
        // 10 left over; turning back needs a full notch from there.
        assert_eq!(s.handle(ms(23), Event::Wheel(-100)), Step::STAY);
        assert_eq!(s.handle(ms(24), Event::Wheel(-30)), Step::REDRAW);
        assert_eq!(s.view().selection, Some(BUTTON));
    }

    #[test]
    fn moving_asks_for_the_newest_point_and_shows_answers() {
        let mut s = start_at(-850, 120);
        assert_eq!(s.handle(ms(5), Event::Moved(pt(-850, 120))), Step::STAY, "same pixel");
        assert_eq!(s.handle(ms(5), Event::Moved(pt(-849, 120))), look(pt(-849, 120)));
        assert_eq!(s.handle(ms(8), Event::Moved(pt(-848, 120))), look(pt(-848, 120)));
        // The detection thread dropped -849 and answered -848 at once.
        assert_eq!(s.handle(ms(20), found(pt(-848, 120), Stage::Leaf, &[BUTTON])), Step::REDRAW);
        assert_eq!(s.view().selection, Some(BUTTON));
        assert_eq!(s.handle(ms(30), found(pt(-848, 120), Stage::Final, &[BUTTON, PANE])), Step::STAY);
        assert_eq!(s.handle(ms(1000), Event::Tick), Step::STAY, "answered, so no fallback");
    }

    #[test]
    fn a_late_answer_falls_back_to_the_window_then_is_replaced() {
        let mut s = start_at(-850, 120);
        assert_eq!(s.handle(ms(249), Event::Tick), Step::STAY);
        assert_eq!(s.handle(ms(250), Event::Tick), fallback(pt(-850, 120)));
        assert_eq!(s.handle(ms(251), windows(pt(-850, 120))), Step::REDRAW);
        assert_eq!(s.view().selection, Some(WINDOW));
        assert_eq!(s.handle(ms(300), Event::Tick), Step::STAY, "asked once per point");
        // The element answers while the cursor is still there: it replaces the window.
        assert_eq!(s.handle(ms(400), found(pt(-850, 120), Stage::Leaf, &[BUTTON])), Step::REDRAW);
        assert_eq!(s.view().selection, Some(BUTTON));
    }

    #[test]
    fn a_late_answer_for_an_older_point_does_not_replace_the_fallback() {
        let mut s = start_at(-850, 120);
        s.handle(ms(100), Event::Moved(pt(-700, 300)));
        // Still waiting since the start, so the newest point falls back at once.
        assert_eq!(s.handle(ms(260), Event::Tick), fallback(pt(-700, 300)));
        s.handle(ms(261), windows(pt(-700, 300)));
        assert_eq!(s.view().selection, Some(WINDOW));
        assert_eq!(s.handle(ms(400), found(pt(-850, 120), Stage::Final, &[BUTTON])), Step::STAY);
        assert_eq!(s.view().selection, Some(WINDOW));
        // Windows asked for another point are ignored too.
        assert_eq!(s.handle(ms(410), windows(pt(-850, 120))), Step::STAY);
    }

    #[test]
    fn a_moving_cursor_over_a_hung_app_keeps_the_window_current() {
        let mut s = start_at(-850, 120);
        s.handle(ms(260), Event::Tick);
        s.handle(ms(261), windows(pt(-850, 120)));
        for (i, x) in [-840, -830, -820].into_iter().enumerate() {
            let t = 300 + 60 * u64::try_from(i).expect("small");
            assert_eq!(s.handle(ms(t), Event::Moved(pt(x, 120))), look(pt(x, 120)));
            assert_eq!(s.handle(ms(t + 50), Event::Tick), fallback(pt(x, 120)), "no new 250 ms wait");
        }
    }

    #[test]
    fn a_busy_app_goes_back_to_elements_when_answers_catch_up() {
        let mut s = start_at(-850, 120);
        s.handle(ms(260), Event::Tick);
        s.handle(ms(261), windows(pt(-850, 120)));
        s.handle(ms(300), Event::Moved(pt(-840, 120)));
        assert_eq!(s.handle(ms(350), Event::Tick), fallback(pt(-840, 120)));
        s.handle(ms(351), windows(pt(-840, 120)));
        // The answer for the first point arrives: too old to show, but it
        // proves answers are coming.
        assert_eq!(s.handle(ms(360), found(pt(-850, 120), Stage::Final, &[BUTTON])), Step::STAY);
        assert_eq!(s.view().selection, Some(WINDOW));
        s.handle(ms(370), Event::Moved(pt(-830, 120)));
        assert_eq!(s.handle(ms(420), Event::Tick), Step::STAY, "a fresh wait for the next point");
        assert_eq!(s.handle(ms(450), found(pt(-840, 120), Stage::Final, &[BUTTON])), Step::REDRAW);
        assert_eq!(s.view().selection, Some(BUTTON));
    }

    #[test]
    fn an_older_answer_shows_and_restarts_the_wait() {
        let mut s = start_at(-850, 120);
        s.handle(ms(200), Event::Moved(pt(-700, 300)));
        assert_eq!(s.handle(ms(240), found(pt(-850, 120), Stage::Final, &[BUTTON])), Step::REDRAW);
        assert_eq!(s.view().selection, Some(BUTTON), "better than nothing");
        assert_eq!(s.handle(ms(400), Event::Tick), Step::STAY, "detection is alive: wait from 240 ms");
        assert_eq!(s.handle(ms(490), Event::Tick), fallback(pt(-700, 300)));
    }

    #[test]
    fn a_click_before_any_answer_takes_the_windows_at_the_click() {
        let mut s = start_at(-850, 120);
        s.handle(ms(5), Event::LeftDown(pt(-850, 120)));
        assert_eq!(
            s.handle(ms(6), Event::LeftUp(pt(-850, 120))),
            Step::Carry { redraw: true, look_up: Some(LookUp::Windows(pt(-850, 120))) }
        );
        assert_eq!(s.handle(ms(7), Event::Wheel(WHEEL_NOTCH)), Step::STAY);
        assert_eq!(s.handle(ms(8), found(pt(-1, 1), Stage::Final, &[])), Step::STAY, "another point");
        assert_eq!(s.handle(ms(8), windows(pt(-850, 120))), Step::End(End::Take(WINDOW)));
    }

    #[test]
    fn a_click_away_from_a_stale_highlight_takes_the_windows_at_the_click() {
        let mut s = on_button();
        // The cursor jumps past the window before any new answer arrives.
        s.handle(ms(20), Event::Moved(pt(-1800, 700)));
        assert_eq!(s.view().selection, Some(BUTTON), "still the old answer");
        s.handle(ms(21), Event::LeftDown(pt(-1800, 700)));
        assert_eq!(
            s.handle(ms(22), Event::LeftUp(pt(-1800, 700))),
            Step::Carry { redraw: true, look_up: Some(LookUp::Windows(pt(-1800, 700))) }
        );
        assert_eq!(s.handle(ms(23), windows(pt(-1800, 700))), Step::End(End::Take(LEFT.work)));
    }

    #[test]
    fn a_click_off_any_window_takes_the_work_area() {
        let mut s = start_at(-1800, 700);
        s.handle(ms(5), Event::LeftDown(pt(-1800, 700)));
        s.handle(ms(6), Event::LeftUp(pt(-1800, 700)));
        assert_eq!(s.handle(ms(7), windows(pt(-1800, 700))), Step::End(End::Take(LEFT.work)));
    }

    #[test]
    fn a_release_without_a_press_is_ignored() {
        let mut s = start_at(0, 0);
        assert_eq!(s.handle(ms(1), Event::LeftUp(pt(0, 0))), Step::STAY);
        assert_eq!(s.handle(ms(2), Event::LeftDown(pt(5, 5))), look(pt(5, 5)));
        assert_eq!(s.handle(ms(3), Event::LeftDown(pt(9, 9))), Step::STAY, "a second press changes nothing");
    }

    #[test]
    fn points_outside_the_desktop_are_clamped() {
        let mut s = start_at(0, 0);
        s.handle(ms(1), Event::LeftDown(pt(1900, -200)));
        s.handle(ms(2), Event::Moved(pt(3000, -900)));
        assert_eq!(s.view().cursor, pt(1919, -200));
        assert_eq!(
            s.handle(ms(3), Event::LeftUp(pt(3000, -150))),
            Step::End(End::Take(Rect::new(1900, -200, 1920, -149)))
        );
    }

    #[test]
    fn every_other_way_out_ends_the_capture() {
        for setup in ["aiming", "highlighted", "dragging", "clicked"] {
            for (event, end) in [
                (Event::Cancel, End::Cancelled),
                (Event::DisplayChanged, End::DisplayChanged),
                (Event::Suspending, End::Suspending),
            ] {
                let mut s = start_at(-850, 120);
                match setup {
                    "highlighted" => s = on_button(),
                    "dragging" => {
                        s.handle(ms(1), Event::LeftDown(pt(-850, 120)));
                        s.handle(ms(2), Event::Moved(pt(-800, 160)));
                    }
                    "clicked" => {
                        s.handle(ms(1), Event::LeftDown(pt(-850, 120)));
                        s.handle(ms(2), Event::LeftUp(pt(-850, 120)));
                    }
                    _ => {}
                }
                assert_eq!(s.handle(ms(100), event.clone()), Step::End(end), "{event:?} while {setup}");
                let mut late = s.clone();
                assert_eq!(late.handle(CAPTURE_LIMIT, event), Step::End(End::TimedOut), "while {setup}");
            }
        }
    }

    #[test]
    fn time_under_the_limit_changes_nothing() {
        let mut s = on_button();
        assert_eq!(s.handle(CAPTURE_LIMIT.saturating_sub(ms(1)), Event::Tick), Step::STAY);
        assert_eq!(s.handle(CAPTURE_LIMIT, Event::Tick), Step::End(End::TimedOut));
    }
}
