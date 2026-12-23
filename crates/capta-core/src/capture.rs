//! One capture, from the hotkey until it is taken or abandoned.
//!
//! The app feeds in events with the time since the capture started, and
//! carries out what comes back. Nothing here knows about windows, hooks or
//! clocks, so every way in and out of capture mode can be tested without a
//! desktop.
//!
//! The keys mean the same wherever they mean anything:
//!
//! - An arrow moves the pointer one pixel, ten with Shift, also while the
//!   button is held or a region has its first corner. While a region is being
//!   adjusted, it moves the active edges, and the pointer with them.
//! - Enter acts as the mouse button: it takes the highlight or finishes a
//!   region. Once a region is being adjusted, it copies it.
//! - Space sets the first corner of a region at the pointer, then the second.
//! - D leaves capture for a delayed one, and Esc cancels.
//!
//! While a size field on the toolbar of an adjusted region is edited, the
//! keys act on the field instead: digits and Backspace type, Enter or Tab
//! apply, Esc leaves the field, and the arrows, Space and D do nothing.

use std::time::Duration;

use crate::geom::{Point, Rect};
use crate::highlight::{Highlight, LevelKind, Lookup, Stage, chain};
use crate::input::{Key, Keys, Press};
use crate::marks::Style;
use crate::toolbar::{Control, Entry, Field, Layout, Screen, resize};

/// A capture ends by itself after this long without any input, so a person
/// who forgot it is never stuck with swallowed clicks and keys for longer.
pub const IDLE_LIMIT: Duration = Duration::from_mins(1);
/// A capture ends by itself after this long even while input keeps coming,
/// for example from a mouse that jitters on the desk.
pub const CAPTURE_LIMIT: Duration = Duration::from_mins(5);
/// When the newest point has had no element answer for this long, its window
/// is highlighted instead. A slow app must not leave the highlight behind.
pub const FALLBACK_AFTER: Duration = Duration::from_millis(250);
/// Wheel movement for one step, as Windows reports one notch.
pub const WHEEL_NOTCH: i32 = 120;
/// Pixels an arrow key moves, without and with Shift.
pub const NUDGE: i32 = 1;
pub const NUDGE_SHIFT: i32 = 10;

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
    /// A capture key went down.
    Key(Press),
    /// What the app found at a point it was asked to look up.
    Found(Lookup),
    /// The right button released.
    Cancel,
    /// Time passed. Sent regularly, so time limits apply while the mouse is
    /// still.
    Tick,
    /// Monitors were added, removed, moved or resized.
    DisplayChanged,
    /// The PC is about to sleep.
    Suspending,
}

impl Event {
    /// Whether the person did something, which keeps the capture from ending
    /// for want of input.
    fn is_input(&self) -> bool {
        matches!(self, Event::Moved(_) | Event::LeftDown(_) | Event::LeftUp(_) | Event::Wheel(_) | Event::Key(_))
    }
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
        /// Move the real mouse pointer here, because a key moved it. If it
        /// ends up elsewhere, report where with [`Event::Moved`].
        pointer: Option<Point>,
    },
    /// Leave capture mode: remove the hooks and the overlay, then act on the
    /// end.
    End(End),
}

impl Step {
    pub const STAY: Step = Step::Carry { redraw: false, look_up: None, pointer: None };
    pub const REDRAW: Step = Step::Carry { redraw: true, look_up: None, pointer: None };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Copy this area of the desktop.
    Take(Rect),
    /// Copy it, and open it in the editor.
    Edit(Rect),
    Cancelled,
    /// Count down, then start a new capture.
    Delay,
    TimedOut,
    DisplayChanged,
    Suspending,
}

/// What the overlay shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub cursor: Point,
    /// The area that would be taken: the region once it has started,
    /// otherwise the highlighted level.
    pub selection: Option<Rect>,
    /// What the highlighted level is; `None` for a region.
    pub level: Option<LevelKind>,
    /// The region waits to be adjusted, so it shows handles and this toolbar.
    pub toolbar: Option<ToolbarView>,
}

/// The toolbar of a region being adjusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolbarView {
    pub layout: Layout,
    /// The region it belongs to, whose size the fields show. Kept here so a
    /// new size repaints the toolbar even when the toolbar stays put.
    pub region: Rect,
    /// The control under the pointer.
    pub hover: Option<Control>,
    /// The size field being edited, which shows this text instead of the size.
    pub entry: Option<Entry>,
}

/// What a capture is set up with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// A press becomes a drag once the mouse moves this many pixels on either
    /// axis.
    pub drag_threshold: i32,
    /// What is selected, by a drag or by taking the highlight, stays on screen
    /// to be adjusted until Enter or a click inside it.
    pub adjust: bool,
    /// A press this soon after the click that selected a highlight, and no more
    /// than `double_click_reach` pixels from it on either axis, copies the
    /// highlight, whatever is under the pointer by then.
    pub double_click: Duration,
    pub double_click_reach: i32,
}

/// Which edges of an adjustable region move. All four move the whole region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "one flag per edge, read edge by edge")]
struct Edges {
    left: bool,
    top: bool,
    right: bool,
    bottom: bool,
}

impl Edges {
    const ALL: Edges = Edges { left: true, top: true, right: true, bottom: true };
}

/// A press on an adjustable region, still held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Grab {
    from: Point,
    start: Rect,
    /// It became a drag. Until then a press inside the region leaves it where
    /// it is, and releasing it is a click, which copies the region.
    dragged: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Waiting for the left button, Enter or Space.
    Aiming,
    /// The left button is down but has not moved far enough to be a drag.
    Pressed { anchor: Point },
    /// A region from `anchor` to the cursor, started with the mouse or Space.
    Dragging { anchor: Point },
    /// Clicked before anything was highlighted: waiting for the windows at
    /// `at`, which the app looks up at once.
    Clicked { at: Point },
    /// A finished region waits to be adjusted. Arrows move `edges`; a press
    /// picks the edges under it, and dragging moves them. With an `entry`, a
    /// size field on the toolbar is being edited; a press anywhere but in
    /// that field applies it first, so a press never starts a grab while a
    /// field is edited.
    Adjusting { region: Rect, edges: Edges, grab: Option<Grab>, entry: Option<Entry> },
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
    /// Every monitor, for placing the toolbar and sizing the grips.
    screens: Vec<Screen>,
    options: Options,
    cursor: Point,
    phase: Phase,
    highlight: Highlight,
    waiting: Option<Waiting>,
    /// The point whose windows were asked for because its answer was late.
    fallback_at: Option<Point>,
    /// Wheel movement short of a whole notch.
    wheel_rest: i32,
    /// When the person last did something.
    last_input: Duration,
    /// When and where a press on a highlight went down, while a second one
    /// there would make a double-click.
    last_press: Option<(Duration, Point)>,
}

impl Session {
    /// `desktop` bounds every monitor in `screens`. The app should start the
    /// returned lookup for the starting point at once; `now` is the time since
    /// the capture started, from which its answer is awaited.
    pub fn start(
        desktop: Rect,
        screens: &[Screen],
        cursor: Point,
        options: Options,
        now: Duration,
    ) -> (Session, LookUp) {
        let cursor = clamp(cursor, desktop);
        let session = Session {
            desktop,
            screens: screens.to_vec(),
            options: Options { drag_threshold: options.drag_threshold.max(1), ..options },
            cursor,
            phase: Phase::Aiming,
            highlight: Highlight::default(),
            waiting: Some(Waiting { at: cursor, since: now }),
            fallback_at: None,
            wheel_rest: 0,
            last_input: now,
            last_press: None,
        };
        (session, LookUp::Element(cursor))
    }

    /// The keys this capture wants from the keyboard hook now. The rest reach
    /// the apps.
    pub fn wanted_keys(&self) -> Keys {
        match self.phase {
            Phase::Adjusting { entry: Some(_), .. } => Keys::CAPTURE.with(Keys::TAB).with(Keys::TEXT),
            Phase::Adjusting { entry: None, .. } => Keys::CAPTURE.with(Keys::TAB),
            Phase::Aiming | Phase::Pressed { .. } | Phase::Dragging { .. } | Phase::Clicked { .. } => Keys::CAPTURE,
        }
    }

    fn toolbar(&self, region: Rect) -> Layout {
        Layout::place(region, &self.screens, self.desktop)
    }

    pub fn view(&self) -> View {
        match self.phase {
            Phase::Dragging { anchor } => View {
                cursor: self.cursor,
                selection: Rect::spanning(anchor, self.cursor).intersect(&self.desktop),
                level: None,
                toolbar: None,
            },
            Phase::Adjusting { region, grab, entry, .. } => {
                let layout = self.toolbar(region);
                // While an edge is dragged, the toolbar reacts to nothing.
                let hover = if grab.is_none() { layout.control_at(self.cursor) } else { None };
                let toolbar = ToolbarView { layout, region, hover, entry };
                View { cursor: self.cursor, selection: Some(region), level: None, toolbar: Some(toolbar) }
            }
            Phase::Aiming | Phase::Pressed { .. } | Phase::Clicked { .. } => {
                let current = self.highlight.current();
                View {
                    cursor: self.cursor,
                    selection: current.map(|l| l.rect),
                    level: current.map(|l| l.kind),
                    toolbar: None,
                }
            }
        }
    }

    /// Handle `event`, which happened `now` after the capture started.
    pub fn handle(&mut self, now: Duration, event: Event) -> Step {
        if now >= CAPTURE_LIMIT || now.saturating_sub(self.last_input) >= IDLE_LIMIT {
            return Step::End(End::TimedOut);
        }
        if event.is_input() {
            self.last_input = now;
        }
        let step = match event {
            Event::Moved(p) => self.move_to(p, now),
            Event::LeftDown(p) => self.left_down(p, now),
            Event::LeftUp(p) => {
                let moved = self.move_to(p, now);
                match &mut self.phase {
                    Phase::Dragging { .. } => self.finish_region(),
                    Phase::Pressed { .. } => self.click(),
                    Phase::Adjusting { region, edges, grab, .. } => match grab.take() {
                        Some(g) if *edges == Edges::ALL && !g.dragged => Step::End(End::Take(*region)),
                        _ => moved,
                    },
                    Phase::Aiming => moved,
                    Phase::Clicked { .. } => Step::STAY,
                }
            }
            Event::Wheel(delta) => self.wheel(delta),
            Event::Key(press) => self.key(press, now),
            Event::Found(lookup) => self.found(now, &lookup),
            Event::Cancel => Step::End(End::Cancelled),
            Event::Tick => Step::STAY,
            Event::DisplayChanged => Step::End(End::DisplayChanged),
            Event::Suspending => Step::End(End::Suspending),
        };
        match step {
            Step::Carry { redraw, look_up: None, pointer } => {
                Step::Carry { redraw, look_up: self.fallback_due(now), pointer }
            }
            other => other,
        }
    }

    fn left_down(&mut self, p: Point, now: Duration) -> Step {
        match self.phase {
            Phase::Aiming => {
                let moved = self.move_to(p, now);
                self.phase = Phase::Pressed { anchor: self.cursor };
                self.last_press = Some((now, self.cursor));
                match moved {
                    Step::Carry { look_up, .. } => Step::Carry { redraw: true, look_up, pointer: None },
                    end @ Step::End(_) => end,
                }
            }
            Phase::Adjusting { region, edges, entry, .. } => {
                self.move_to(p, now);
                self.press_adjusting(region, edges, entry, now)
            }
            Phase::Pressed { .. } | Phase::Dragging { .. } | Phase::Clicked { .. } => Step::STAY,
        }
    }

    /// A press on a region being adjusted, at the cursor: the second press of
    /// a double-click copies the region, a toolbar control acts at once, and
    /// anything else grabs the edges under it. Inside the region that is all
    /// of them, and a release without a drag copies it.
    fn press_adjusting(&mut self, region: Rect, edges: Edges, entry: Option<Entry>, now: Duration) -> Step {
        // What is under the press is decided on the toolbar as it was shown,
        // before an edited size moves it.
        let control = self.toolbar(region).control_at(self.cursor);
        let on_toolbar = self.toolbar(region).contains(self.cursor);
        let (region, entry) = match entry {
            Some(e) if control != Some(e.field.control()) => (self.apply(region, e), None),
            kept => (region, kept),
        };
        // Before anything else the press could mean: the click that selected a
        // highlight may have put an edge or the toolbar under the pointer.
        let reach = self.options.double_click_reach.unsigned_abs();
        if let Some((then, at)) = self.last_press.take()
            && now.saturating_sub(then) <= self.options.double_click
            && at.x.abs_diff(self.cursor.x) <= reach
            && at.y.abs_diff(self.cursor.y) <= reach
        {
            return Step::End(End::Take(region));
        }
        let adjusting = |grab, entry| Phase::Adjusting { region, edges, grab, entry };
        if on_toolbar {
            return match control {
                Some(Control::Capture) => Step::End(End::Take(region)),
                Some(Control::Edit) => Step::End(End::Edit(region)),
                Some(Control::Cancel) => Step::End(End::Cancelled),
                Some(Control::Again) => self.select_again(now),
                Some(Control::Width | Control::Height) | None => {
                    let field = control.and_then(Control::field);
                    let entry = match (entry, field) {
                        (Some(e), Some(f)) if e.field == f => Some(e),
                        (_, Some(f)) => Some(Entry::new(f, f.of(region))),
                        (_, None) => None,
                    };
                    self.phase = adjusting(None, entry);
                    Step::REDRAW
                }
            };
        }
        let grip = Style::for_dpi(self.toolbar(region).dpi).grip;
        let Some(grabbed) = edges_at(region, self.cursor, grip) else {
            self.phase = adjusting(None, entry);
            return Step::REDRAW;
        };
        let grab = Some(Grab { from: self.cursor, start: region, dragged: false });
        self.phase = Phase::Adjusting { region, edges: grabbed, grab, entry };
        Step::REDRAW
    }

    /// `region` with the size typed into `entry`, if one was typed.
    fn apply(&self, region: Rect, entry: Entry) -> Rect {
        entry.value().map_or(region, |v| resize(region, entry.field, v, self.desktop))
    }

    /// Drop the region and choose again, from a fresh look at the cursor.
    fn select_again(&mut self, now: Duration) -> Step {
        self.phase = Phase::Aiming;
        self.highlight = Highlight::default();
        self.waiting = Some(Waiting { at: self.cursor, since: now });
        self.fallback_at = None;
        self.wheel_rest = 0;
        Step::Carry { redraw: true, look_up: Some(LookUp::Element(self.cursor)), pointer: None }
    }

    /// A key while a size field is edited: it acts on the field only.
    fn edit(&mut self, press: Press) -> Step {
        let Phase::Adjusting { mut region, edges, grab, entry: Some(mut entry) } = self.phase else {
            return Step::STAY;
        };
        let entry = match press.key {
            Key::Digit(d) => {
                entry.type_digit(d);
                Some(entry)
            }
            Key::Backspace => {
                entry.backspace();
                Some(entry)
            }
            _ if press.repeat => return Step::STAY,
            Key::Tab => {
                region = self.apply(region, entry);
                let next = entry.field.other();
                Some(Entry::new(next, next.of(region)))
            }
            Key::Enter => {
                region = self.apply(region, entry);
                None
            }
            Key::Escape => None,
            Key::Left | Key::Right | Key::Up | Key::Down | Key::Space | Key::Delay => return Step::STAY,
        };
        self.phase = Phase::Adjusting { region, edges, grab, entry };
        Step::REDRAW
    }

    fn key(&mut self, press: Press, now: Duration) -> Step {
        if matches!(self.phase, Phase::Adjusting { entry: Some(_), .. }) {
            return self.edit(press);
        }
        let n = if press.shift { NUDGE_SHIFT } else { NUDGE };
        match press.key {
            Key::Left => self.nudge(-n, 0, now),
            Key::Right => self.nudge(n, 0, now),
            Key::Up => self.nudge(0, -n, now),
            Key::Down => self.nudge(0, n, now),
            // The rest act once per press, not on auto-repeat.
            _ if press.repeat => Step::STAY,
            Key::Escape => Step::End(End::Cancelled),
            Key::Delay => Step::End(End::Delay),
            Key::Enter => match self.phase {
                Phase::Aiming | Phase::Pressed { .. } => self.click(),
                Phase::Dragging { .. } => self.finish_region(),
                Phase::Adjusting { region, .. } => Step::End(End::Take(region)),
                Phase::Clicked { .. } => Step::STAY,
            },
            Key::Space => match self.phase {
                Phase::Aiming => self.start_region(self.cursor),
                Phase::Pressed { anchor } => self.start_region(anchor),
                Phase::Dragging { .. } => self.finish_region(),
                Phase::Adjusting { .. } | Phase::Clicked { .. } => Step::STAY,
            },
            Key::Tab => match self.phase {
                // Not while an edge is held: the drag would undo a typed size.
                Phase::Adjusting { region, edges, grab: None, entry: None } => {
                    let entry = Some(Entry::new(Field::Width, Field::Width.of(region)));
                    self.phase = Phase::Adjusting { region, edges, grab: None, entry };
                    Step::REDRAW
                }
                _ => Step::STAY,
            },
            Key::Backspace | Key::Digit(_) => Step::STAY,
        }
    }

    /// An arrow key: move the pointer, and with it the region being dragged
    /// or the edges being adjusted.
    fn nudge(&mut self, dx: i32, dy: i32, now: Duration) -> Step {
        let target = Point::new(self.cursor.x.saturating_add(dx), self.cursor.y.saturating_add(dy));
        let step = match &mut self.phase {
            Phase::Clicked { .. } => return Step::STAY,
            Phase::Adjusting { region, edges, grab: None, .. } => {
                let before = *region;
                *region = reshape(before, *edges, dx, dy, self.desktop);
                // The pointer moves as far as the edge did, so it stays on an
                // edge it was on when the edge stops.
                let moved = |old: i32, new: i32, moves: bool| if moves { new - old } else { 0 };
                let mx = moved(before.left, region.left, edges.left)
                    + moved(before.right, region.right, edges.right && !edges.left);
                let my = moved(before.top, region.top, edges.top)
                    + moved(before.bottom, region.bottom, edges.bottom && !edges.top);
                self.cursor = clamp(Point::new(self.cursor.x + mx, self.cursor.y + my), self.desktop);
                Step::REDRAW
            }
            Phase::Pressed { anchor } => {
                // A key moves on purpose, so it starts the drag at once
                // instead of waiting for the threshold meant for a shaky hand.
                let anchor = *anchor;
                self.start_region(anchor);
                self.move_to(target, now);
                Step::REDRAW
            }
            Phase::Adjusting { grab: Some(g), .. } => {
                // On purpose too, so a drag at once.
                g.dragged = true;
                self.move_to(target, now)
            }
            Phase::Aiming | Phase::Dragging { .. } => self.move_to(target, now),
        };
        match step {
            Step::Carry { redraw, look_up, .. } => Step::Carry { redraw, look_up, pointer: Some(self.cursor) },
            end @ Step::End(_) => end,
        }
    }

    /// The left button released, or Enter, without a region: select what is
    /// highlighted. With nothing highlighted under the cursor yet (it outran
    /// the answers), select the windows there.
    fn click(&mut self) -> Step {
        if let Some(level) = self.highlight.current().filter(|l| l.rect.contains(self.cursor)) {
            self.select(level.rect, Edges::ALL)
        } else {
            self.phase = Phase::Clicked { at: self.cursor };
            Step::Carry { redraw: true, look_up: Some(LookUp::Windows(self.cursor)), pointer: None }
        }
    }

    /// The highlight gives way to a region, and nothing more is looked up.
    fn start_region(&mut self, anchor: Point) -> Step {
        self.phase = Phase::Dragging { anchor };
        self.waiting = None;
        self.fallback_at = None;
        // The press that started a drag is no first click.
        self.last_press = None;
        Step::REDRAW
    }

    /// Select the region. The corner at the cursor is the active one, so the
    /// arrows go on moving what they moved.
    fn finish_region(&mut self) -> Step {
        let Phase::Dragging { anchor } = self.phase else { return Step::STAY };
        let Some(region) = self.view().selection else { return Step::End(End::Cancelled) };
        let right = self.cursor.x >= anchor.x;
        let bottom = self.cursor.y >= anchor.y;
        self.select(region, Edges { left: !right, top: !bottom, right, bottom })
    }

    /// Take `region`, or keep it to be adjusted, with the arrows moving
    /// `edges`.
    fn select(&mut self, region: Rect, edges: Edges) -> Step {
        if !self.options.adjust {
            return Step::End(End::Take(region));
        }
        self.phase = Phase::Adjusting { region, edges, grab: None, entry: None };
        Step::REDRAW
    }

    fn move_to(&mut self, p: Point, now: Duration) -> Step {
        let p = clamp(p, self.desktop);
        if p == self.cursor {
            return Step::STAY;
        }
        self.cursor = p;
        let threshold = self.options.drag_threshold;
        let is_drag = |from: Point| (p.x - from.x).abs() >= threshold || (p.y - from.y).abs() >= threshold;
        match &mut self.phase {
            Phase::Pressed { anchor } if is_drag(*anchor) => {
                let anchor = *anchor;
                self.start_region(anchor);
            }
            Phase::Adjusting { region, edges, grab: Some(g), .. } => {
                g.dragged |= is_drag(g.from);
                // An edge follows at once, for fine adjustments. The whole
                // region waits, so a shaky click copies it where it was.
                if g.dragged || *edges != Edges::ALL {
                    *region = reshape(g.start, *edges, p.x - g.from.x, p.y - g.from.y, self.desktop);
                }
            }
            _ => {}
        }
        let look_up = match self.phase {
            Phase::Aiming | Phase::Pressed { .. } => {
                let since = self.waiting.map_or(now, |w| w.since);
                self.waiting = Some(Waiting { at: p, since });
                Some(LookUp::Element(p))
            }
            Phase::Dragging { .. } | Phase::Clicked { .. } | Phase::Adjusting { .. } => None,
        };
        Step::Carry { redraw: true, look_up, pointer: None }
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
            Phase::Dragging { .. } | Phase::Adjusting { .. } => return Step::STAY,
            Phase::Clicked { at } => {
                if lookup.at != at {
                    return Step::STAY;
                }
                self.highlight.replace(chain(lookup, self.desktop), lookup.stage);
                return match self.highlight.current() {
                    Some(level) => self.select(level.rect, Edges::ALL),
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
            Phase::Clicked { .. } | Phase::Dragging { .. } | Phase::Adjusting { .. } => None,
        }
    }
}

/// Keep a point on a pixel of `r`. The cursor cannot leave the monitors, but a
/// hook can report a point from just before a display change.
fn clamp(p: Point, r: Rect) -> Point {
    Point::new(p.x.clamp(r.left, (r.right - 1).max(r.left)), p.y.clamp(r.top, (r.bottom - 1).max(r.top)))
}

/// The edges of `region` that a press at `p` grabs: those within `grip`
/// pixels, on either side, of the line an edge lies on; of two opposite ones
/// the nearer. Inside the region and away from every edge, all four, which
/// move the region.
fn edges_at(region: Rect, p: Point, grip: i32) -> Option<Edges> {
    // A pixel's distance from the line before pixel `line`, counted so that
    // the pixels on either side of it are both 0 away.
    let distance = |line: i32, at: i32| if at < line { line - 1 - at } else { at - line };
    let pick = |low: i32, high: i32, at: i32| {
        let (to_low, to_high) = (distance(low, at), distance(high, at));
        match (to_low < grip, to_high < grip) {
            // A thin region: the nearer edge, so both can still be grabbed.
            (true, true) => (to_low <= to_high, to_low > to_high),
            near => near,
        }
    };
    let alongside = |low: i32, high: i32, at: i32| at >= low - grip && at < high + grip;
    let (left, right) =
        if alongside(region.top, region.bottom, p.y) { pick(region.left, region.right, p.x) } else { (false, false) };
    let (top, bottom) =
        if alongside(region.left, region.right, p.x) { pick(region.top, region.bottom, p.y) } else { (false, false) };
    if left || top || right || bottom {
        Some(Edges { left, top, right, bottom })
    } else if region.contains(p) {
        Some(Edges::ALL)
    } else {
        None
    }
}

/// `start` with `edges` moved by `dx`, `dy`, kept on `desktop` and at least
/// one pixel wide and high. All four edges move the region without resizing
/// it.
fn reshape(start: Rect, edges: Edges, dx: i32, dy: i32, desktop: Rect) -> Rect {
    // `max` then `min` rather than `clamp`, which panics when the bounds cross.
    let within = |v: i32, low: i32, high: i32| v.max(low).min(high);
    if edges == Edges::ALL {
        let dx = within(dx, desktop.left - start.left, desktop.right - start.right);
        let dy = within(dy, desktop.top - start.top, desktop.bottom - start.bottom);
        return start.offset(dx, dy);
    }
    let mut r = start;
    if edges.left {
        r.left = within(r.left.saturating_add(dx), desktop.left, r.right - 1);
    }
    if edges.right {
        r.right = within(r.right.saturating_add(dx), r.left + 1, desktop.right);
    }
    if edges.top {
        r.top = within(r.top.saturating_add(dy), desktop.top, r.bottom - 1);
    }
    if edges.bottom {
        r.bottom = within(r.bottom.saturating_add(dy), r.top + 1, desktop.bottom);
    }
    r
}

/// Why the last region cannot be taken again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoRepeat {
    /// Nothing has been taken since capta started.
    NothingYet,
    /// Part of it is no longer on any monitor.
    OffScreen,
}

/// The region to take again: the last one taken, while every pixel of it is
/// still on one of `monitors`, which do not overlap.
pub fn repeat(last: Option<Rect>, monitors: &[Rect]) -> Result<Rect, NoRepeat> {
    let last = last.ok_or(NoRepeat::NothingYet)?;
    let area = |r: Rect| i64::from(r.width()) * i64::from(r.height());
    let covered: i64 = monitors.iter().filter_map(|m| m.intersect(&last)).map(area).sum();
    if !last.is_empty() && covered == area(last) { Ok(last) } else { Err(NoRepeat::OffScreen) }
}

/// The whole seconds a delay of `length` still has to run after `elapsed`,
/// rounded up, so the count starts at the full length and never shows 0.
/// `None` once it is over.
pub fn seconds_left(length: Duration, elapsed: Duration) -> Option<u64> {
    let left = length.checked_sub(elapsed).filter(|d| !d.is_zero())?;
    Some(u64::try_from(left.as_millis().div_ceil(1000)).unwrap_or(u64::MAX))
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
    const OPTIONS: Options =
        Options { drag_threshold: 4, adjust: false, double_click: Duration::from_millis(500), double_click_reach: 2 };
    const SCREENS: [Screen; 2] = [Screen { rect: LEFT.full, dpi: 96 }, Screen { rect: MAIN.full, dpi: 96 }];

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn pt(x: i32, y: i32) -> Point {
        Point::new(x, y)
    }

    fn start_at(x: i32, y: i32) -> Session {
        Session::start(DESKTOP, &SCREENS, pt(x, y), OPTIONS, Duration::ZERO).0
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
        Step::Carry { redraw: true, look_up: Some(LookUp::Element(p)), pointer: None }
    }

    fn fallback(p: Point) -> Step {
        Step::Carry { redraw: false, look_up: Some(LookUp::Windows(p)), pointer: None }
    }

    /// A session at a point inside the button, with the button found.
    fn on_button() -> Session {
        let mut s = start_at(-850, 120);
        s.handle(ms(10), found(pt(-850, 120), Stage::Final, &[BUTTON, PANE]));
        s
    }

    #[test]
    fn start_asks_for_the_starting_point() {
        let (mut s, look_up) = Session::start(DESKTOP, &SCREENS, pt(-5000, 9000), OPTIONS, ms(200));
        assert_eq!(look_up, LookUp::Element(pt(-1920, 1079)), "clamped to the desktop");
        assert_eq!(s.view(), View { cursor: pt(-1920, 1079), selection: None, level: None, toolbar: None });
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
            View { cursor: pt(-50, -60), selection: Some(Rect::new(-100, -100, -49, -59)), level: None, toolbar: None }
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
            Step::Carry { redraw: true, look_up: Some(LookUp::Windows(pt(-850, 120))), pointer: None }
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
            Step::Carry { redraw: true, look_up: Some(LookUp::Windows(pt(-1800, 700))), pointer: None }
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

    fn key(key: Key) -> Event {
        Event::Key(Press { key, shift: false, repeat: false })
    }

    fn shifted(key: Key) -> Event {
        Event::Key(Press { key, shift: true, repeat: false })
    }

    fn repeated(key: Key) -> Event {
        Event::Key(Press { key, shift: false, repeat: true })
    }

    fn adjusting_at(x: i32, y: i32) -> Session {
        Session::start(DESKTOP, &SCREENS, pt(x, y), Options { adjust: true, ..OPTIONS }, Duration::ZERO).0
    }

    #[test]
    fn arrows_move_the_pointer_and_look_up_each_point() {
        let mut s = start_at(-850, 120);
        assert_eq!(
            s.handle(ms(5), key(Key::Right)),
            Step::Carry { redraw: true, look_up: Some(LookUp::Element(pt(-849, 120))), pointer: Some(pt(-849, 120)) }
        );
        s.handle(ms(6), shifted(Key::Down));
        s.handle(ms(7), repeated(Key::Down));
        s.handle(ms(8), key(Key::Left));
        s.handle(ms(9), key(Key::Up));
        assert_eq!(s.view().cursor, pt(-850, 130), "1 + 10 + 1 down, 1 left, 1 up");
    }

    #[test]
    fn arrows_stop_at_the_desktop_edge() {
        let mut s = start_at(1919, 1079);
        assert_eq!(
            s.handle(ms(5), key(Key::Right)),
            Step::Carry { redraw: false, look_up: None, pointer: Some(pt(1919, 1079)) }
        );
        s.handle(ms(6), shifted(Key::Left));
        assert_eq!(s.view().cursor, pt(1909, 1079));
    }

    #[test]
    fn arrows_extend_a_held_drag_at_once() {
        let mut s = start_at(-500, 500);
        s.handle(ms(1), Event::LeftDown(pt(-500, 500)));
        // One pixel is under the threshold for the mouse, but a key means it.
        assert_eq!(
            s.handle(ms(2), key(Key::Right)).clone(),
            Step::Carry { redraw: true, look_up: None, pointer: Some(pt(-499, 500)) }
        );
        assert_eq!(s.view().selection, Some(Rect::new(-500, 500, -498, 501)));
        s.handle(ms(3), shifted(Key::Down));
        s.handle(ms(4), Event::Moved(pt(-480, 510)));
        s.handle(ms(5), key(Key::Right));
        assert_eq!(
            s.handle(ms(6), Event::LeftUp(pt(-479, 510))),
            Step::End(End::Take(Rect::new(-500, 500, -478, 511)))
        );
    }

    #[test]
    fn enter_takes_the_highlight_like_a_click() {
        let mut s = on_button();
        assert_eq!(s.handle(ms(20), key(Key::Enter)), Step::End(End::Take(BUTTON)));
        let mut s = start_at(-850, 120);
        assert_eq!(
            s.handle(ms(5), key(Key::Enter)),
            Step::Carry { redraw: true, look_up: Some(LookUp::Windows(pt(-850, 120))), pointer: None },
            "nothing found yet"
        );
        assert_eq!(s.handle(ms(6), windows(pt(-850, 120))), Step::End(End::Take(WINDOW)));
    }

    #[test]
    fn enter_while_the_button_is_held_acts_as_its_release() {
        let mut s = on_button();
        s.handle(ms(20), Event::LeftDown(pt(-850, 120)));
        assert_eq!(s.handle(ms(21), key(Key::Enter)), Step::End(End::Take(BUTTON)));
        let mut s = start_at(0, 0);
        s.handle(ms(1), Event::LeftDown(pt(0, 0)));
        s.handle(ms(2), Event::Moved(pt(30, 20)));
        assert_eq!(s.handle(ms(3), key(Key::Enter)), Step::End(End::Take(Rect::new(0, 0, 31, 21))));
    }

    #[test]
    fn space_sets_both_corners_and_enter_or_a_click_may_set_the_second() {
        let mut s = on_button();
        assert_eq!(s.handle(ms(20), key(Key::Space)), Step::REDRAW);
        assert_eq!(
            s.view(),
            View {
                cursor: pt(-850, 120),
                selection: Some(Rect::new(-850, 120, -849, 121)),
                level: None,
                toolbar: None
            }
        );
        assert_eq!(
            s.handle(ms(21), found(pt(-850, 120), Stage::Final, &[PANE])),
            Step::STAY,
            "answers no longer matter"
        );
        assert_eq!(s.handle(ms(22), repeated(Key::Space)), Step::STAY, "auto-repeat does not finish it");
        s.handle(ms(23), shifted(Key::Right));
        s.handle(ms(24), key(Key::Down));
        assert_eq!(s.handle(ms(25), key(Key::Space)), Step::End(End::Take(Rect::new(-850, 120, -839, 122))));

        let mut s = start_at(-850, 120);
        s.handle(ms(1), key(Key::Space));
        s.handle(ms(2), shifted(Key::Left));
        assert_eq!(s.handle(ms(3), key(Key::Enter)), Step::End(End::Take(Rect::new(-860, 120, -849, 121))));

        let mut s = start_at(-850, 120);
        s.handle(ms(1), key(Key::Space));
        s.handle(ms(2), Event::Moved(pt(-800, 150)));
        assert_eq!(s.handle(ms(3), Event::LeftDown(pt(-800, 150))), Step::STAY);
        assert_eq!(
            s.handle(ms(4), Event::LeftUp(pt(-800, 150))),
            Step::End(End::Take(Rect::new(-850, 120, -799, 151)))
        );
    }

    #[test]
    fn space_while_the_button_is_held_starts_the_region_at_the_press() {
        let mut s = start_at(10, 10);
        s.handle(ms(1), Event::LeftDown(pt(10, 10)));
        s.handle(ms(2), Event::Moved(pt(12, 11)));
        assert_eq!(s.handle(ms(3), key(Key::Space)), Step::REDRAW);
        assert_eq!(s.view().selection, Some(Rect::new(10, 10, 13, 12)));
    }

    #[test]
    fn d_asks_for_a_delay_and_esc_cancels_in_every_phase() {
        for (k, end) in [(Key::Delay, End::Delay), (Key::Escape, End::Cancelled)] {
            let mut s = start_at(0, 0);
            assert_eq!(s.handle(ms(1), repeated(k)), Step::STAY, "only a first press counts");
            assert_eq!(s.handle(ms(2), key(k)), Step::End(end));
            let mut s = start_at(0, 0);
            s.handle(ms(1), key(Key::Space));
            assert_eq!(s.handle(ms(2), key(k)), Step::End(end));
            let mut s = adjusting_at(0, 0);
            s.handle(ms(1), key(Key::Space));
            s.handle(ms(2), key(Key::Space));
            assert!(s.view().toolbar.is_some());
            assert_eq!(s.handle(ms(3), key(k)), Step::End(end));
        }
    }

    #[test]
    fn keys_wait_while_a_click_is_answered() {
        let mut s = start_at(-850, 120);
        s.handle(ms(1), key(Key::Enter));
        assert_eq!(s.handle(ms(2), key(Key::Right)), Step::STAY);
        assert_eq!(s.handle(ms(3), key(Key::Space)), Step::STAY);
        assert_eq!(s.handle(ms(4), key(Key::Enter)), Step::STAY);
        assert_eq!(s.view().cursor, pt(-850, 120));
    }

    /// A 101 x 51 region dragged from (100, 100) to (200, 150), kept for
    /// adjusting.
    fn adjusting() -> Session {
        let mut s = adjusting_at(100, 100);
        s.handle(ms(1), Event::LeftDown(pt(100, 100)));
        s.handle(ms(2), Event::Moved(pt(200, 150)));
        assert_eq!(s.handle(ms(3), Event::LeftUp(pt(200, 150))), Step::REDRAW);
        s
    }

    const REGION: Rect = Rect::new(100, 100, 201, 151);

    #[test]
    fn with_adjusting_on_a_region_stays_until_enter() {
        let mut s = adjusting();
        assert_eq!(s.view().selection, Some(REGION));
        assert!(s.view().toolbar.is_some());
        assert_eq!(s.handle(ms(4), Event::Wheel(WHEEL_NOTCH)), Step::STAY);
        assert_eq!(s.handle(ms(5), found(pt(200, 150), Stage::Final, &[BUTTON])), Step::STAY);
        assert_eq!(s.handle(ms(900), Event::Tick), Step::STAY, "nothing is looked up");
        assert_eq!(s.handle(ms(901), key(Key::Space)), Step::STAY);
        assert_eq!(s.handle(ms(902), repeated(Key::Enter)), Step::STAY);
        assert_eq!(s.handle(ms(903), key(Key::Enter)), Step::End(End::Take(REGION)));
    }

    #[test]
    fn arrows_move_the_corner_the_drag_ended_on() {
        let mut s = adjusting();
        assert_eq!(
            s.handle(ms(4), key(Key::Right)),
            Step::Carry { redraw: true, look_up: None, pointer: Some(pt(201, 150)) }
        );
        s.handle(ms(5), shifted(Key::Up));
        assert_eq!(s.view().selection, Some(Rect::new(100, 100, 202, 141)));
        assert_eq!(s.view().cursor, pt(201, 140), "the pointer stays on the corner");
        // Dragged up and left, the top-left corner is the one that moves.
        let mut s = adjusting_at(300, 300);
        s.handle(ms(1), Event::LeftDown(pt(300, 300)));
        s.handle(ms(2), Event::LeftUp(pt(250, 280)));
        assert_eq!(s.view().selection, Some(Rect::new(250, 280, 301, 301)));
        s.handle(ms(3), key(Key::Left));
        s.handle(ms(4), key(Key::Down));
        assert_eq!(s.view().selection, Some(Rect::new(249, 281, 301, 301)));
    }

    #[test]
    fn arrows_cannot_shrink_a_region_below_one_pixel_or_push_it_off_the_desktop() {
        let mut s = adjusting();
        for _ in 0..20 {
            s.handle(ms(4), shifted(Key::Left));
        }
        assert_eq!(s.view().selection, Some(Rect::new(100, 100, 101, 151)));
        assert_eq!(s.view().cursor, pt(100, 150), "the pointer stopped with the edge");
        s.handle(ms(5), key(Key::Right));
        assert_eq!(s.view().selection, Some(Rect::new(100, 100, 102, 151)));
        assert_eq!(s.view().cursor, pt(101, 150));
        let mut s = adjusting_at(1900, 1000);
        s.handle(ms(1), key(Key::Space));
        s.handle(ms(2), shifted(Key::Right));
        s.handle(ms(3), key(Key::Space));
        s.handle(ms(4), shifted(Key::Right));
        assert_eq!(s.view().selection, Some(Rect::new(1900, 1000, 1920, 1001)));
    }

    #[test]
    fn dragging_an_edge_or_corner_moves_only_it() {
        let mut s = adjusting();
        // The left edge, grabbed a few pixels outside it.
        assert_eq!(s.handle(ms(4), Event::LeftDown(pt(97, 120))), Step::REDRAW);
        s.handle(ms(5), Event::Moved(pt(80, 400)));
        assert_eq!(s.view().selection, Some(Rect::new(83, 100, 201, 151)), "only sideways");
        s.handle(ms(6), Event::LeftUp(pt(80, 400)));
        // The arrows now move the left edge.
        s.handle(ms(7), key(Key::Right));
        assert_eq!(s.view().selection, Some(Rect::new(84, 100, 201, 151)));
        // The bottom-right corner, grabbed just inside it.
        s.handle(ms(8), Event::LeftDown(pt(199, 149)));
        s.handle(ms(9), Event::Moved(pt(229, 179)));
        s.handle(ms(10), Event::LeftUp(pt(229, 179)));
        assert_eq!(s.view().selection, Some(Rect::new(84, 100, 231, 181)));
        assert_eq!(s.handle(ms(11), key(Key::Enter)), Step::End(End::Take(Rect::new(84, 100, 231, 181))));
    }

    #[test]
    fn dragging_inside_moves_the_region_and_outside_does_nothing() {
        let mut s = adjusting();
        s.handle(ms(4), Event::LeftDown(pt(150, 125)));
        s.handle(ms(5), Event::Moved(pt(160, 115)));
        assert_eq!(s.view().selection, Some(REGION.offset(10, -10)));
        // Kept on the desktop without changing size.
        s.handle(ms(6), Event::Moved(pt(-5000, -5000)));
        assert_eq!(s.view().selection, Some(Rect::new(-1920, -200, -1819, -149)));
        s.handle(ms(7), Event::LeftUp(pt(-5000, -5000)));
        s.handle(ms(8), key(Key::Right));
        assert_eq!(s.view().selection, Some(Rect::new(-1919, -200, -1818, -149)), "the arrows now move it whole");
        let before = s.view().selection;
        assert_eq!(
            s.handle(ms(9), Event::LeftDown(pt(500, 500))),
            Step::Carry { redraw: true, look_up: None, pointer: None }
        );
        s.handle(ms(10), Event::Moved(pt(600, 600)));
        s.handle(ms(11), Event::LeftUp(pt(600, 600)));
        assert_eq!(s.view().selection, before);
    }

    #[test]
    fn an_arrow_while_an_edge_is_held_moves_the_pointer_and_the_edge() {
        let mut s = adjusting();
        s.handle(ms(4), Event::LeftDown(pt(201, 125)));
        assert_eq!(
            s.handle(ms(5), shifted(Key::Right)),
            Step::Carry { redraw: true, look_up: None, pointer: Some(pt(211, 125)) }
        );
        assert_eq!(s.view().selection, Some(Rect::new(100, 100, 211, 151)));
    }

    #[test]
    fn a_thin_region_still_offers_both_edges() {
        let mut s = adjusting_at(100, 100);
        s.handle(ms(1), key(Key::Space));
        s.handle(ms(2), key(Key::Right));
        s.handle(ms(3), key(Key::Right));
        s.handle(ms(4), key(Key::Space));
        assert_eq!(s.view().selection, Some(Rect::new(100, 100, 103, 101)));
        s.handle(ms(5), Event::LeftDown(pt(98, 100)));
        s.handle(ms(6), Event::Moved(pt(95, 100)));
        s.handle(ms(7), Event::LeftUp(pt(95, 100)));
        assert_eq!(s.view().selection, Some(Rect::new(97, 100, 103, 101)), "the left edge");
        s.handle(ms(8), Event::LeftDown(pt(104, 100)));
        s.handle(ms(9), Event::Moved(pt(110, 100)));
        assert_eq!(s.view().selection, Some(Rect::new(97, 100, 109, 101)), "the right edge");
    }

    /// [`on_button`] with adjusting on.
    fn adjusting_on_button() -> Session {
        let mut s = adjusting_at(-850, 120);
        s.handle(ms(10), found(pt(-850, 120), Stage::Final, &[BUTTON, PANE]));
        s
    }

    #[test]
    fn with_adjusting_on_a_click_keeps_the_highlight_to_be_adjusted() {
        let mut s = adjusting_on_button();
        assert_eq!(s.handle(ms(20), Event::LeftDown(pt(-850, 120))), Step::REDRAW);
        assert_eq!(s.view().toolbar, None, "only once the button is released");
        assert_eq!(s.handle(ms(30), Event::LeftUp(pt(-850, 120))), Step::REDRAW);
        assert_eq!(s.view().selection, Some(BUTTON));
        assert_eq!(bar(&s).bounds.top, BUTTON.bottom + 10);
        assert_eq!(s.wanted_keys(), Keys::CAPTURE.with(Keys::TAB));
        // From here on it is like a dragged region.
        assert_eq!(s.handle(ms(40), Event::Wheel(WHEEL_NOTCH)), Step::STAY);
        assert_eq!(s.handle(ms(50), found(pt(-850, 120), Stage::Final, &[PANE])), Step::STAY);
        assert_eq!(s.handle(ms(900), Event::Tick), Step::STAY, "nothing is looked up");
        // The arrows move it whole, as after a press inside a region.
        s.handle(ms(901), key(Key::Right));
        assert_eq!(s.view().selection, Some(BUTTON.offset(1, 0)));
        s.handle(ms(902), Event::LeftDown(pt(-899, 120)));
        s.handle(ms(903), Event::Moved(pt(-909, 120)));
        s.handle(ms(904), Event::LeftUp(pt(-909, 120)));
        let wider = Rect::new(-909, 100, -799, 140);
        assert_eq!(s.view().selection, Some(wider), "the left edge");
        assert_eq!(s.handle(ms(905), key(Key::Enter)), Step::End(End::Take(wider)));
    }

    #[test]
    fn with_adjusting_on_every_level_can_be_selected() {
        for (steps, level) in [BUTTON, PANE, WINDOW, LEFT.work, LEFT.full].into_iter().enumerate() {
            let mut s = adjusting_on_button();
            for _ in 0..steps {
                s.handle(ms(15), Event::Wheel(WHEEL_NOTCH));
            }
            click(&mut s, 20, pt(-850, 120));
            assert_eq!(s.view().selection, Some(level));
            assert!(LEFT.full.encloses(&bar(&s).bounds), "{level:?}");
            assert_eq!(s.handle(ms(900), key(Key::Enter)), Step::End(End::Take(level)));
        }
    }

    #[test]
    fn with_adjusting_on_enter_selects_the_highlight_and_a_second_enter_copies() {
        let mut s = adjusting_on_button();
        assert_eq!(s.handle(ms(20), key(Key::Enter)), Step::REDRAW);
        assert_eq!(s.view().selection, Some(BUTTON));
        assert!(s.view().toolbar.is_some());
        assert_eq!(s.handle(ms(500), repeated(Key::Enter)), Step::STAY, "holding Enter does not copy");
        assert_eq!(s.handle(ms(600), key(Key::Enter)), Step::End(End::Take(BUTTON)));
        // While the mouse button is held: its release then does nothing.
        let mut s = adjusting_on_button();
        s.handle(ms(20), Event::LeftDown(pt(-850, 120)));
        assert_eq!(s.handle(ms(21), key(Key::Enter)), Step::REDRAW);
        assert_eq!(s.handle(ms(22), Event::LeftUp(pt(-850, 120))), Step::STAY);
        assert_eq!(s.view().selection, Some(BUTTON));
    }

    #[test]
    fn with_adjusting_on_a_click_before_any_answer_selects_the_windows_there() {
        for enter in [false, true] {
            let mut s = adjusting_at(-850, 120);
            let step = if enter {
                s.handle(ms(5), key(Key::Enter))
            } else {
                s.handle(ms(5), Event::LeftDown(pt(-850, 120)));
                s.handle(ms(6), Event::LeftUp(pt(-850, 120)))
            };
            assert_eq!(
                step,
                Step::Carry { redraw: true, look_up: Some(LookUp::Windows(pt(-850, 120))), pointer: None }
            );
            assert_eq!(s.handle(ms(7), windows(pt(-850, 120))), Step::REDRAW);
            assert_eq!(s.view().selection, Some(WINDOW));
            assert!(s.view().toolbar.is_some());
        }
    }

    #[test]
    fn a_double_click_on_a_highlight_copies_it() {
        let at = pt(-850, 120);
        let mut s = adjusting_on_button();
        assert_eq!(click(&mut s, 100, at), Step::REDRAW);
        assert_eq!(s.handle(ms(600), Event::LeftDown(pt(-848, 122))), Step::End(End::Take(BUTTON)));
        // Too slow or too far: an ordinary click inside the region, which
        // copies it on the release.
        for (t, p) in [(601, at), (300, pt(-847, 120))] {
            let mut s = adjusting_on_button();
            click(&mut s, 100, at);
            assert_eq!(s.handle(ms(t), Event::LeftDown(p)), Step::REDRAW);
            assert_eq!(s.handle(ms(t + 1), Event::LeftUp(p)), Step::End(End::Take(BUTTON)));
        }
        // Before anything was found.
        let mut s = adjusting_at(-850, 120);
        click(&mut s, 100, at);
        s.handle(ms(102), windows(at));
        assert_eq!(s.handle(ms(200), Event::LeftDown(at)), Step::End(End::Take(WINDOW)));
    }

    #[test]
    fn a_double_click_copies_even_where_an_edge_or_the_toolbar_appeared() {
        // On the button's left edge, which a lone press would grab.
        let edge = pt(-899, 120);
        let mut s = adjusting_at(-899, 120);
        s.handle(ms(10), found(edge, Stage::Final, &[BUTTON]));
        click(&mut s, 100, edge);
        assert_eq!(s.handle(ms(200), Event::LeftDown(edge)), Step::End(End::Take(BUTTON)));
        // On the whole screen, the toolbar goes inside: aim where its cancel
        // and select-again buttons will be.
        let inside = Layout::place(LEFT.full, &SCREENS, DESKTOP);
        for p in [centre(inside.cancel), centre(inside.again)] {
            let on_screen = || {
                let mut s = adjusting_at(p.x, p.y);
                s.handle(ms(10), found(p, Stage::Final, &[]));
                while s.handle(ms(20), Event::Wheel(WHEEL_NOTCH)) == Step::REDRAW {}
                click(&mut s, 100, p);
                assert_eq!(s.view().selection, Some(LEFT.full));
                assert_eq!(bar(&s), inside);
                s
            };
            assert_eq!(on_screen().handle(ms(200), Event::LeftDown(p)), Step::End(End::Take(LEFT.full)));
            // A later press is one on the button.
            assert_ne!(on_screen().handle(ms(700), Event::LeftDown(p)), Step::End(End::Take(LEFT.full)));
        }
    }

    #[test]
    fn a_press_elsewhere_between_two_clicks_makes_them_no_double_click() {
        let at = pt(-850, 120);
        let mut s = adjusting_on_button();
        click(&mut s, 100, at);
        let width = centre(bar(&s).width);
        click(&mut s, 200, width);
        assert_eq!(s.handle(ms(300), Event::LeftDown(at)), Step::REDRAW);
    }

    #[test]
    fn the_press_that_started_a_drag_is_no_first_click() {
        let mut s = adjusting_at(100, 100);
        s.handle(ms(1), Event::LeftDown(pt(100, 100)));
        s.handle(ms(2), Event::Moved(pt(200, 150)));
        s.handle(ms(3), Event::LeftUp(pt(200, 150)));
        assert_eq!(s.handle(ms(50), Event::LeftDown(pt(100, 100))), Step::REDRAW, "grabs the corner");
    }

    fn centre(r: Rect) -> Point {
        pt(r.left + r.width() / 2, r.top + r.height() / 2)
    }

    fn bar(s: &Session) -> Layout {
        s.view().toolbar.expect("adjusting").layout
    }

    /// Press and release the left button at `p`.
    fn click(s: &mut Session, t: u64, p: Point) -> Step {
        let down = s.handle(ms(t), Event::LeftDown(p));
        if let Step::End(_) = down {
            return down;
        }
        s.handle(ms(t + 1), Event::LeftUp(p));
        down
    }

    fn entry(s: &Session) -> Option<(Field, String, bool)> {
        s.view().toolbar.and_then(|t| t.entry).map(|e| (e.field, e.text(), e.fresh))
    }

    #[test]
    fn the_toolbar_shows_below_the_region_and_reports_what_is_pointed_at() {
        let mut s = adjusting();
        let t = bar(&s);
        assert_eq!(t.bounds.top, REGION.bottom + 10);
        assert_eq!(s.view().toolbar.and_then(|t| t.hover), None);
        s.handle(ms(4), Event::Moved(centre(t.again)));
        assert_eq!(s.view().toolbar.and_then(|t| t.hover), Some(Control::Again));
        assert_eq!(bar(&s), t, "pointing moves nothing");
    }

    #[test]
    fn the_capture_edit_and_cancel_buttons_act_on_the_press() {
        let mut s = adjusting();
        let t = bar(&s);
        assert_eq!(s.handle(ms(4), Event::LeftDown(centre(t.capture))), Step::End(End::Take(REGION)));
        let mut s = adjusting();
        assert_eq!(s.handle(ms(4), Event::LeftDown(centre(t.edit))), Step::End(End::Edit(REGION)));
        let mut s = adjusting();
        assert_eq!(s.handle(ms(4), Event::LeftDown(centre(t.cancel))), Step::End(End::Cancelled));
    }

    #[test]
    fn select_again_goes_back_to_choosing_without_leaving() {
        let mut s = adjusting();
        let again = centre(bar(&s).again);
        assert_eq!(
            s.handle(ms(4), Event::LeftDown(again)),
            Step::Carry { redraw: true, look_up: Some(LookUp::Element(again)), pointer: None }
        );
        assert_eq!(s.view(), View { cursor: again, selection: None, level: None, toolbar: None });
        assert_eq!(s.wanted_keys(), Keys::CAPTURE);
        assert_eq!(s.handle(ms(5), Event::LeftUp(again)), Step::STAY, "its release does nothing");
        // Highlighting works again, and so does a new drag.
        assert_eq!(s.handle(ms(6), found(again, Stage::Final, &[])), Step::REDRAW);
        assert_eq!(s.view().selection, Some(MAIN.work));
        s.handle(ms(7), Event::LeftDown(pt(300, 300)));
        s.handle(ms(8), Event::Moved(pt(400, 350)));
        assert_eq!(s.handle(ms(9), Event::LeftUp(pt(400, 350))), Step::REDRAW);
        assert_eq!(s.view().selection, Some(Rect::new(300, 300, 401, 351)));
        assert!(s.view().toolbar.is_some());
    }

    #[test]
    fn a_press_on_the_bar_between_controls_does_nothing() {
        let mut s = adjusting();
        let t = bar(&s);
        assert_eq!(click(&mut s, 4, t.times.top_left()), Step::REDRAW);
        assert_eq!(click(&mut s, 10, t.bounds.top_left()), Step::REDRAW);
        s.handle(ms(20), Event::LeftDown(t.bounds.top_left()));
        s.handle(ms(21), Event::Moved(pt(0, 0)));
        assert_eq!(s.view().selection, Some(REGION), "no grab started");
        s.handle(ms(22), Event::LeftUp(pt(0, 0)));
        assert_eq!(s.handle(ms(23), key(Key::Enter)), Step::End(End::Take(REGION)));
    }

    #[test]
    fn typing_a_width_keeps_the_top_left_corner() {
        let mut s = adjusting();
        let width = centre(bar(&s).width);
        click(&mut s, 4, width);
        assert_eq!(entry(&s), Some((Field::Width, "101".into(), true)));
        assert_eq!(s.wanted_keys(), Keys::CAPTURE.with(Keys::TAB).with(Keys::TEXT));
        s.handle(ms(6), key(Key::Digit(5)));
        s.handle(ms(7), key(Key::Digit(7)));
        s.handle(ms(8), repeated(Key::Digit(7)));
        s.handle(ms(9), key(Key::Backspace));
        assert_eq!(entry(&s), Some((Field::Width, "57".into(), false)));
        assert_eq!(s.view().selection, Some(REGION), "nothing applied yet");
        assert_eq!(s.handle(ms(10), key(Key::Enter)), Step::REDRAW);
        assert_eq!(entry(&s), None);
        assert_eq!(s.view().selection, Some(Rect::new(100, 100, 157, 151)));
        assert_eq!(s.wanted_keys(), Keys::CAPTURE.with(Keys::TAB));
        assert_eq!(s.handle(ms(11), key(Key::Enter)), Step::End(End::Take(Rect::new(100, 100, 157, 151))));
    }

    #[test]
    fn tab_moves_between_the_fields_applying_each() {
        let mut s = adjusting();
        assert_eq!(s.handle(ms(4), key(Key::Tab)), Step::REDRAW);
        assert_eq!(entry(&s), Some((Field::Width, "101".into(), true)));
        for d in [3, 0, 0] {
            s.handle(ms(5), key(Key::Digit(d)));
        }
        s.handle(ms(6), shifted(Key::Tab));
        assert_eq!(s.view().selection, Some(Rect::new(100, 100, 400, 151)));
        assert_eq!(entry(&s), Some((Field::Height, "51".into(), true)));
        assert_eq!(s.handle(ms(7), repeated(Key::Tab)), Step::STAY, "auto-repeat does not move on");
        s.handle(ms(8), key(Key::Digit(9)));
        s.handle(ms(9), key(Key::Tab));
        assert_eq!(s.view().selection, Some(Rect::new(100, 100, 400, 109)));
        assert_eq!(entry(&s), Some((Field::Width, "300".into(), true)), "back to the width");
    }

    #[test]
    fn tab_while_an_edge_is_held_does_not_edit() {
        let mut s = adjusting();
        s.handle(ms(4), Event::LeftDown(pt(201, 125)));
        assert_eq!(s.handle(ms(5), key(Key::Tab)), Step::STAY);
        s.handle(ms(6), Event::Moved(pt(301, 125)));
        s.handle(ms(7), Event::LeftUp(pt(301, 125)));
        assert_eq!(entry(&s), None);
        assert_eq!(s.handle(ms(8), key(Key::Enter)), Step::End(End::Take(Rect::new(100, 100, 301, 151))));
    }

    #[test]
    fn a_field_left_untouched_changes_nothing() {
        let mut s = adjusting();
        s.handle(ms(4), key(Key::Tab));
        s.handle(ms(5), key(Key::Tab));
        s.handle(ms(6), key(Key::Enter));
        assert_eq!(s.view().selection, Some(REGION));
    }

    #[test]
    fn esc_leaves_the_field_unchanged_and_a_second_esc_cancels() {
        let mut s = adjusting();
        s.handle(ms(4), key(Key::Tab));
        s.handle(ms(5), key(Key::Digit(2)));
        assert_eq!(s.handle(ms(6), key(Key::Escape)), Step::REDRAW);
        assert_eq!(entry(&s), None);
        assert_eq!(s.view().selection, Some(REGION));
        assert_eq!(s.handle(ms(7), repeated(Key::Escape)), Step::STAY, "holding Esc does not cancel");
        assert_eq!(s.handle(ms(8), key(Key::Escape)), Step::End(End::Cancelled));
    }

    #[test]
    fn capture_keys_act_on_the_field_while_it_is_edited() {
        let mut s = adjusting();
        let cursor = s.view().cursor;
        s.handle(ms(4), key(Key::Tab));
        for k in [Key::Left, Key::Right, Key::Up, Key::Down, Key::Space, Key::Delay] {
            assert_eq!(s.handle(ms(5), key(k)), Step::STAY, "{k:?}");
            assert_eq!(s.handle(ms(5), shifted(k)), Step::STAY, "{k:?}");
        }
        assert_eq!(s.handle(ms(6), repeated(Key::Enter)), Step::STAY);
        assert_eq!(s.view().cursor, cursor);
        assert_eq!(s.view().selection, Some(REGION));
        assert_eq!(entry(&s), Some((Field::Width, "101".into(), true)));
        // Digits and Backspace mean nothing outside a field.
        s.handle(ms(7), key(Key::Escape));
        assert_eq!(s.handle(ms(8), key(Key::Digit(1))), Step::STAY);
        assert_eq!(s.handle(ms(8), key(Key::Backspace)), Step::STAY);
    }

    #[test]
    fn an_empty_or_zero_size_changes_nothing_and_a_large_one_stops_at_the_desktop() {
        let mut s = adjusting();
        s.handle(ms(4), key(Key::Tab));
        s.handle(ms(5), key(Key::Backspace));
        s.handle(ms(6), key(Key::Enter));
        assert_eq!(s.view().selection, Some(REGION));
        s.handle(ms(7), key(Key::Tab));
        s.handle(ms(8), key(Key::Digit(0)));
        s.handle(ms(9), key(Key::Enter));
        assert_eq!(s.view().selection, Some(REGION));
        s.handle(ms(10), key(Key::Tab));
        for _ in 0..5 {
            s.handle(ms(11), key(Key::Digit(9)));
        }
        s.handle(ms(12), key(Key::Tab));
        for _ in 0..5 {
            s.handle(ms(13), key(Key::Digit(9)));
        }
        s.handle(ms(14), key(Key::Enter));
        assert_eq!(s.view().selection, Some(Rect::new(100, 100, 1920, 1080)));
    }

    #[test]
    fn a_press_elsewhere_applies_the_typed_size_first() {
        // On the capture button, as it was shown before the size moved it.
        let mut s = adjusting();
        let capture = centre(bar(&s).capture);
        s.handle(ms(4), key(Key::Tab));
        s.handle(ms(5), key(Key::Digit(6)));
        s.handle(ms(6), key(Key::Digit(0)));
        assert_eq!(s.handle(ms(7), Event::LeftDown(capture)), Step::End(End::Take(Rect::new(100, 100, 160, 151))));
        // On the other field: applied, and that one is edited.
        let mut s = adjusting();
        let height = centre(bar(&s).height);
        s.handle(ms(4), key(Key::Tab));
        s.handle(ms(5), key(Key::Digit(6)));
        s.handle(ms(5), key(Key::Digit(0)));
        click(&mut s, 6, height);
        assert_eq!(s.view().selection, Some(Rect::new(100, 100, 160, 151)));
        assert_eq!(entry(&s), Some((Field::Height, "51".into(), true)));
        // On the same field: still editing what was typed.
        let height = centre(bar(&s).height);
        click(&mut s, 8, height);
        s.handle(ms(10), key(Key::Digit(7)));
        s.handle(ms(10), key(Key::Digit(0)));
        click(&mut s, 11, height);
        assert_eq!(entry(&s), Some((Field::Height, "70".into(), false)));
        // Inside the region: applied, and the press moves the region.
        s.handle(ms(12), Event::LeftDown(pt(130, 130)));
        assert_eq!(s.view().selection, Some(Rect::new(100, 100, 160, 170)));
        s.handle(ms(13), Event::Moved(pt(140, 130)));
        assert_eq!(s.view().selection, Some(Rect::new(110, 100, 170, 170)));
        assert_eq!(entry(&s), None);
        // A click there copies the typed size.
        let mut s = adjusting();
        s.handle(ms(4), key(Key::Tab));
        s.handle(ms(5), key(Key::Digit(6)));
        s.handle(ms(6), key(Key::Digit(0)));
        s.handle(ms(7), Event::LeftDown(pt(130, 125)));
        assert_eq!(s.handle(ms(8), Event::LeftUp(pt(130, 125))), Step::End(End::Take(Rect::new(100, 100, 160, 151))));
    }

    #[test]
    fn a_click_inside_copies_the_region() {
        let at = pt(150, 125);
        let mut s = adjusting();
        assert_eq!(s.handle(ms(100), Event::LeftDown(at)), Step::REDRAW, "only on the release");
        assert_eq!(s.handle(ms(2000), Event::LeftUp(at)), Step::End(End::Take(REGION)));
        // A shaky hand neither moves the region nor spoils the click.
        let mut s = adjusting();
        s.handle(ms(100), Event::LeftDown(at));
        s.handle(ms(101), Event::Moved(pt(153, 122)));
        assert_eq!(s.view().selection, Some(REGION));
        assert_eq!(s.handle(ms(102), Event::LeftUp(pt(152, 123))), Step::End(End::Take(REGION)));
    }

    #[test]
    fn a_drag_inside_is_no_click() {
        let at = pt(150, 125);
        // Even when it ends where it began.
        let mut s = adjusting();
        s.handle(ms(100), Event::LeftDown(at));
        s.handle(ms(101), Event::Moved(pt(154, 125)));
        assert_eq!(s.view().selection, Some(REGION.offset(4, 0)));
        assert_eq!(s.handle(ms(102), Event::LeftUp(at)), Step::REDRAW);
        assert_eq!(s.view().selection, Some(REGION));
        // Or when an arrow moved it by less than the threshold.
        let mut s = adjusting();
        s.handle(ms(100), Event::LeftDown(at));
        s.handle(ms(101), key(Key::Right));
        assert_eq!(s.handle(ms(102), Event::LeftUp(pt(151, 125))), Step::STAY);
        assert_eq!(s.view().selection, Some(REGION.offset(1, 0)));
    }

    #[test]
    fn a_click_on_an_edge_or_outside_copies_nothing() {
        for p in [pt(102, 125), pt(199, 149), pt(500, 500)] {
            let mut s = adjusting();
            s.handle(ms(100), Event::LeftDown(p));
            assert_eq!(s.handle(ms(101), Event::LeftUp(p)), Step::STAY, "{p:?}");
            assert_eq!(s.view().selection, Some(REGION));
        }
        // Nor does pressing outside and releasing inside.
        let mut s = adjusting();
        s.handle(ms(100), Event::LeftDown(pt(500, 500)));
        assert_eq!(s.handle(ms(101), Event::LeftUp(pt(150, 125))), Step::REDRAW);
        assert_eq!(s.view().selection, Some(REGION));
    }

    #[test]
    fn the_toolbar_inside_a_tall_region_takes_presses_before_the_region() {
        let mut s = adjusting_at(500, 0);
        s.handle(ms(1), Event::LeftDown(pt(500, 0)));
        s.handle(ms(2), Event::LeftUp(pt(900, 1079)));
        let region = Rect::new(500, 0, 901, 1080);
        let t = bar(&s);
        assert!(region.encloses(&t.bounds), "{t:?}");
        assert_eq!(s.handle(ms(3), Event::LeftDown(centre(t.capture))), Step::End(End::Take(region)));
    }

    #[test]
    fn every_pixel_of_a_handle_grabs_its_edges() {
        use crate::marks::Marks;
        // Expected edges, in the handles' order: corners clockwise from the
        // top left, then the middle of the top, right, bottom and left.
        let e = |left, top, right, bottom| Some(Edges { left, top, right, bottom });
        let expected = [
            e(true, true, false, false),
            e(false, true, true, false),
            e(false, false, true, true),
            e(true, false, false, true),
            e(false, true, false, false),
            e(false, false, true, false),
            e(false, false, false, true),
            e(true, false, false, false),
        ];
        for dpi in [96, 120, 144, 192, 288] {
            let screens = [Screen { rect: MAIN.full, dpi }];
            let options = Options { adjust: true, ..OPTIONS };
            let mut s = Session::start(MAIN.full, &screens, pt(100, 100), options, Duration::ZERO).0;
            s.handle(ms(1), Event::LeftDown(pt(100, 100)));
            s.handle(ms(2), Event::LeftUp(pt(300, 250)));
            let view = s.view();
            let region = view.selection.expect("a region");
            let style = Style::for_dpi(dpi);
            let handles = Marks::layout(&view, MAIN.full, &style, (100, 16)).handles.expect("handles");
            for (h, want) in handles.iter().zip(expected) {
                for x in h.left..h.right {
                    for y in h.top..h.bottom {
                        assert_eq!(edges_at(region, pt(x, y), style.grip), want, "{x}, {y} at {dpi} dpi");
                    }
                }
            }
        }
    }

    #[test]
    fn without_adjusting_there_is_no_toolbar_and_tab_is_not_wanted() {
        let mut s = start_at(100, 100);
        assert_eq!(s.wanted_keys(), Keys::CAPTURE);
        assert_eq!(s.handle(ms(1), key(Key::Tab)), Step::STAY);
        s.handle(ms(2), Event::LeftDown(pt(100, 100)));
        s.handle(ms(3), Event::Moved(pt(200, 150)));
        assert_eq!(s.view().toolbar, None);
        assert_eq!(s.wanted_keys(), Keys::CAPTURE);
        assert_eq!(s.handle(ms(4), Event::LeftUp(pt(200, 150))), Step::End(End::Take(REGION)));
    }

    #[test]
    fn a_forgotten_capture_ends_after_a_minute_without_input() {
        let mut s = on_button();
        assert_eq!(s.handle(IDLE_LIMIT.saturating_sub(ms(1)), Event::Tick), Step::STAY);
        assert_eq!(s.handle(IDLE_LIMIT, found(pt(-850, 120), Stage::Final, &[BUTTON])), Step::End(End::TimedOut));
    }

    #[test]
    fn input_keeps_the_capture_going_until_the_hard_limit() {
        let mut s = adjusting();
        let mut now = Duration::ZERO;
        while now + ms(30_000) < CAPTURE_LIMIT {
            now += ms(30_000);
            assert_eq!(
                s.handle(now, key(Key::Right)).clone(),
                Step::Carry { redraw: true, look_up: None, pointer: Some(s.view().cursor) },
                "at {now:?}"
            );
            assert_eq!(s.handle(now + ms(29_000), Event::Tick), Step::STAY);
        }
        assert_eq!(s.handle(CAPTURE_LIMIT, key(Key::Right)), Step::End(End::TimedOut));
        let mut s = start_at(0, 0);
        s.handle(ms(59_000), Event::Moved(pt(1, 1)));
        assert!(matches!(s.handle(ms(118_999), Event::Tick), Step::Carry { .. }), "a move counts as input");
        assert_eq!(s.handle(ms(119_000), Event::Tick), Step::End(End::TimedOut));
    }

    #[test]
    fn the_last_region_repeats_while_it_is_still_on_the_monitors() {
        let monitors = [MAIN.full, LEFT.full];
        assert_eq!(repeat(None, &monitors), Err(NoRepeat::NothingYet));
        let across = Rect::new(-100, 100, 100, 200);
        assert_eq!(repeat(Some(across), &monitors), Ok(across), "across two monitors");
        assert_eq!(repeat(Some(across), &[MAIN.full]), Err(NoRepeat::OffScreen), "the left monitor is gone");
        // In the bounding box of the monitors but below the left one.
        assert_eq!(repeat(Some(Rect::new(-500, 870, -400, 890)), &monitors), Err(NoRepeat::OffScreen));
        assert_eq!(repeat(Some(Rect::new(5, 5, 5, 9)), &monitors), Err(NoRepeat::OffScreen), "empty");
    }

    #[test]
    fn the_countdown_shows_whole_seconds_rounded_up() {
        let three = Duration::from_secs(3);
        assert_eq!(seconds_left(three, Duration::ZERO), Some(3));
        assert_eq!(seconds_left(three, ms(1)), Some(3));
        assert_eq!(seconds_left(three, ms(1000)), Some(2));
        assert_eq!(seconds_left(three, ms(2999)), Some(1));
        assert_eq!(seconds_left(three, ms(3000)), None);
        assert_eq!(seconds_left(three, ms(9000)), None);
    }
}
