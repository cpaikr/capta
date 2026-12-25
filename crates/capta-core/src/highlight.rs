//! What a capture highlights under the cursor: the levels the wheel steps
//! through, from the innermost element out to the whole monitor.
//!
//! The app reports what it found at a point as a [`Lookup`]: element and
//! window rectangles straight from Windows. [`chain`] cleans them up into
//! levels, and [`Highlight`] keeps the person's place in them as new answers
//! arrive.

use crate::geom::{Point, Rect};

/// Targets narrower or shorter than this, after clipping, are dropped:
/// separators, focus rings and the like, which nobody aims at.
pub const MIN_SIDE: i32 = 6;
/// Rectangles whose edges all lie within this many pixels of each other count
/// as the same, so one wheel step always changes the highlight visibly.
pub const SAME_EDGES: i32 = 2;

/// What a level is. The overlay words it; nothing here is display text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LevelKind {
    /// A UI Automation element or one of its parents.
    Element,
    /// A child window, used only when UI Automation found nothing.
    ChildWindow,
    /// The top-level window.
    Window,
    /// The monitor under the cursor without the taskbar.
    WorkArea,
    /// The whole monitor under the cursor. Always the outermost level.
    Screen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level {
    pub rect: Rect,
    pub kind: LevelKind,
}

/// The monitor under a point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Monitor {
    pub full: Rect,
    /// `full` without the taskbar and other docked bars. Equal to `full` when
    /// the taskbar hides itself.
    pub work: Rect,
}

/// How complete a lookup is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// The innermost element only. Its parents follow in a `Final` lookup.
    Leaf,
    /// The element and its parents.
    Final,
    /// Windows only, without UI Automation: the fallback when an answer is
    /// late. An element answer for the same point may still replace it.
    Windows,
}

/// What the app found at one point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lookup {
    pub at: Point,
    pub stage: Stage,
    /// UI Automation elements, innermost first, without offscreen ones.
    pub elements: Vec<Rect>,
    /// Child windows under the point, innermost first.
    pub children: Vec<Rect>,
    /// The visible frame of the top-level window under the point, or `None`
    /// when there is no window of another program there.
    pub window: Option<Rect>,
    pub monitor: Monitor,
}

/// Turn a lookup into the levels the wheel steps through, innermost first.
///
/// - Clip each rectangle to its window and the desktop; drop it when that
///   leaves it empty or under [`MIN_SIDE`], or when it misses the point.
/// - Drop a level that is the same as the one below it, or does not enclose
///   it, so each step out grows the highlight.
/// - Child windows only when there are no elements, or inside the innermost
///   element when it is coarser than them: a program that is slow, has hung
///   or exposes little can answer with one element for the whole window.
///   Otherwise the two trees do not nest.
/// - Drop levels covering the whole monitor; the screen level replaces them,
///   so a window larger than the monitor is never taken across monitors.
/// - Offer the monitor without the taskbar, unless a level already is that
///   area or the point is on the taskbar, and end with the whole monitor.
pub fn chain(lookup: &Lookup, desktop: Rect) -> Vec<Level> {
    let at = lookup.at;
    let bounds = lookup.window.and_then(|w| w.intersect(&desktop)).unwrap_or(desktop);
    let finer_children = lookup
        .children
        .iter()
        .take_while(|c| lookup.elements.first().is_none_or(|e| e.encloses(c) && !same(e, c)))
        .map(|&rect| Level { rect, kind: LevelKind::ChildWindow });
    let elements = lookup.elements.iter().map(|&rect| Level { rect, kind: LevelKind::Element });
    let candidates =
        finer_children.chain(elements).chain(lookup.window.map(|rect| Level { rect, kind: LevelKind::Window }));

    let mut out: Vec<Level> = Vec::new();
    for candidate in candidates {
        let Some(rect) = candidate.rect.intersect(&bounds) else { continue };
        if rect.width() < MIN_SIDE || rect.height() < MIN_SIDE || !rect.contains(at) {
            continue;
        }
        if let Some(below) = out.last()
            && (same(&rect, &below.rect) || !roughly_encloses(&rect, &below.rect))
        {
            continue;
        }
        out.push(Level { rect, kind: candidate.kind });
    }

    let Monitor { full, work } = lookup.monitor;
    out.retain(|l| !roughly_encloses(&l.rect, &full));
    if work.contains(at) && !same(&work, &full) && !out.iter().any(|l| same(&l.rect, &work)) {
        // Usually just before the screen, but before a window that also
        // covers the taskbar, so the levels still grow.
        let i = out.iter().position(|l| l.rect.encloses(&work)).unwrap_or(out.len());
        out.insert(i, Level { rect: work, kind: LevelKind::WorkArea });
    }
    out.push(Level { rect: full, kind: LevelKind::Screen });
    out
}

fn same(a: &Rect, b: &Rect) -> bool {
    (a.left - b.left).abs() <= SAME_EDGES
        && (a.top - b.top).abs() <= SAME_EDGES
        && (a.right - b.right).abs() <= SAME_EDGES
        && (a.bottom - b.bottom).abs() <= SAME_EDGES
}

fn roughly_encloses(outer: &Rect, inner: &Rect) -> bool {
    outer.inflate(SAME_EDGES).encloses(inner)
}

/// The levels under the cursor and which one the wheel has picked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Highlight {
    levels: Vec<Level>,
    /// 0 is the innermost level.
    index: usize,
    /// The levels came from a leaf lookup, so the element's parents are still
    /// missing. Wheel steps wait in `queued` until they arrive.
    partial: bool,
    queued: i32,
}

impl Highlight {
    /// The highlighted level, if anything has been found yet.
    pub fn current(&self) -> Option<Level> {
        self.levels.get(self.index).copied()
    }

    /// Step out (positive) or back in (negative). Returns whether the
    /// highlighted level changed.
    pub fn step(&mut self, steps: i32) -> bool {
        if self.partial {
            self.queued = self.queued.saturating_add(steps);
            return false;
        }
        let last = i64::try_from(self.levels.len()).unwrap_or(i64::MAX).saturating_sub(1).max(0);
        let target = (i64::try_from(self.index).unwrap_or(0) + i64::from(steps)).clamp(0, last);
        let target = usize::try_from(target).unwrap_or(0);
        let changed = target != self.index;
        self.index = target;
        changed
    }

    /// Take the levels from a new lookup.
    ///
    /// After a step out, the same rectangle stays highlighted while the new
    /// levels still contain it, so moving within a pane keeps the pane. A
    /// leaf or windows lookup lacks the element's parents, so one that lies
    /// inside the picked level is ignored until the final lookup can confirm
    /// it. Otherwise the highlight goes back to the innermost level, and steps
    /// made on a leaf lookup are replayed once its parents arrive.
    pub fn replace(&mut self, levels: Vec<Level>, stage: Stage) {
        let mut index = 0;
        if self.index > 0
            && let Some(picked) = self.current()
        {
            if let Some(i) = levels.iter().position(|l| l.rect == picked.rect) {
                index = i;
            } else if stage != Stage::Final && levels.first().is_some_and(|l| picked.rect.encloses(&l.rect)) {
                return;
            }
        }
        // Steps go on waiting while the pointer moves within the level they
        // were made on.
        if stage == Stage::Leaf && self.current().map(|l| l.rect) != levels.get(index).map(|l| l.rect) {
            self.queued = 0;
        }
        self.levels = levels;
        self.index = index;
        self.partial = stage == Stage::Leaf;
        if !self.partial {
            let queued = std::mem::take(&mut self.queued);
            self.step(queued);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use LevelKind::{ChildWindow, Element, Screen, Window, WorkArea};

    /// Two monitors, the left one above the main one's top edge.
    const DESKTOP: Rect = Rect::new(-1920, -200, 1920, 1080);
    const SCREEN: Rect = Rect::new(-1920, -200, 0, 880);
    const WORK: Rect = Rect::new(-1920, -200, 0, 832);
    const MONITOR: Monitor = Monitor { full: SCREEN, work: WORK };

    fn r(l: i32, t: i32, rt: i32, b: i32) -> Rect {
        Rect::new(l, t, rt, b)
    }

    fn lookup(at: (i32, i32), elements: &[Rect], window: Option<Rect>) -> Lookup {
        Lookup {
            at: Point::new(at.0, at.1),
            stage: Stage::Final,
            elements: elements.to_vec(),
            children: Vec::new(),
            window,
            monitor: MONITOR,
        }
    }

    fn rects(levels: &[Level]) -> Vec<Rect> {
        levels.iter().map(|l| l.rect).collect()
    }

    fn kinds(levels: &[Level]) -> Vec<LevelKind> {
        levels.iter().map(|l| l.kind).collect()
    }

    fn level(rect: Rect, kind: LevelKind) -> Level {
        Level { rect, kind }
    }

    #[test]
    fn chain_clips_drops_repeats_and_only_grows() {
        let window = r(-1000, 0, 0, 600);
        let found = lookup(
            (-850, 110),
            &[
                r(-900, 100, -800, 120),  // the cell under the cursor
                r(-901, 99, -799, 121),   // the same within two pixels: dropped
                r(-950, 150, -940, 160),  // misses the cursor: dropped
                r(-1200, 50, -500, 400),  // the grid, clipped to the window
                r(-990, 60, -700, 300),   // smaller than the grid: dropped
                r(-1100, -50, 100, 2000), // larger than the window: clipped to it
            ],
            Some(window),
        );
        let levels = chain(&found, DESKTOP);
        assert_eq!(rects(&levels), [r(-900, 100, -800, 120), r(-1000, 50, -500, 400), window, WORK, SCREEN]);
        assert_eq!(kinds(&levels), [Element, Element, Element, WorkArea, Screen]);
    }

    #[test]
    fn tiny_or_empty_targets_give_way_to_their_parent() {
        let found =
            lookup((11, 12), &[r(10, 10, 13, 30), r(14, 14, 14, 20), r(0, 0, 200, 40)], Some(r(0, 0, 800, 600)));
        let monitor = Monitor { full: r(0, -200, 1920, 880), work: r(0, -200, 1920, 832) };
        let levels = chain(&Lookup { monitor, ..found }, DESKTOP);
        assert_eq!(rects(&levels)[..2], [r(0, 0, 200, 40), r(0, 0, 800, 600)]);
    }

    #[test]
    fn child_windows_only_when_there_are_no_elements() {
        let window = r(-1500, 0, -500, 800);
        let mut found = lookup((-1400, 100), &[], Some(window));
        found.children = vec![r(-1450, 50, -1350, 150), r(-1500, 0, -1000, 400)];
        assert_eq!(kinds(&chain(&found, DESKTOP)), [ChildWindow, ChildWindow, Window, WorkArea, Screen]);
        found.elements = vec![r(-1410, 90, -1390, 110)];
        assert_eq!(kinds(&chain(&found, DESKTOP)), [Element, Window, WorkArea, Screen]);
        // An element the same size as the child window: the element is kept.
        found.elements = vec![r(-1451, 49, -1349, 151), r(-1500, 0, -1000, 400)];
        assert_eq!(kinds(&chain(&found, DESKTOP)), [Element, Element, Window, WorkArea, Screen]);
    }

    #[test]
    fn child_windows_inside_a_coarse_element_come_first() {
        // A program that is slow to answer gives one element for its client
        // area, while the button under the cursor has its own child window.
        let window = r(-1500, 0, -500, 800);
        let mut found = lookup((-1400, 100), &[r(-1500, 30, -500, 800)], Some(window));
        found.children = vec![r(-1450, 50, -1350, 150), r(-1480, 40, -1000, 400), r(-1500, 30, -500, 800)];
        let levels = chain(&found, DESKTOP);
        assert_eq!(kinds(&levels), [ChildWindow, ChildWindow, Element, Window, WorkArea, Screen]);
        assert_eq!(levels[0].rect, r(-1450, 50, -1350, 150));
    }

    #[test]
    fn chain_always_ends_with_exactly_one_screen() {
        // Nothing found, for example over capta's own window.
        assert_eq!(kinds(&chain(&lookup((-850, 110), &[], None), DESKTOP)), [WorkArea, Screen]);
        // A full-screen window, or the desktop window across both monitors.
        let icon = r(-900, 100, -800, 120);
        for big in [SCREEN, DESKTOP, r(-1930, -210, 10, 890)] {
            let levels = chain(&lookup((-850, 110), &[icon], Some(big)), DESKTOP);
            assert_eq!(kinds(&levels), [Element, WorkArea, Screen], "{big:?}");
            assert_eq!(levels[2].rect, SCREEN);
        }
        // A window across two monitors is kept whole; the screen still follows.
        let wide = r(-1000, 0, 500, 600);
        assert_eq!(rects(&chain(&lookup((-850, 110), &[], Some(wide)), DESKTOP)), [wide, WORK, SCREEN]);
    }

    #[test]
    fn work_area_level_is_unique_ordered_and_optional() {
        let with_window = |w: Rect, y: i32, monitor: Monitor| {
            kinds(&chain(&Lookup { monitor, ..lookup((-850, y), &[], Some(w)) }, DESKTOP))
        };
        // A maximised window already is the work area.
        assert_eq!(with_window(WORK, 110, MONITOR), [Window, Screen]);
        // A window over part of the taskbar: the levels still grow.
        assert_eq!(with_window(r(-1920, -200, 0, 860), 110, MONITOR), [WorkArea, Window, Screen]);
        // The cursor on the taskbar is outside the work area.
        assert_eq!(with_window(r(-1920, 832, 0, 880), 850, MONITOR), [Window, Screen]);
        // A taskbar that hides itself leaves nothing to take away.
        let auto_hide = Monitor { full: SCREEN, work: SCREEN };
        assert_eq!(with_window(r(-1000, 0, 0, 600), 110, auto_hide), [Window, Screen]);
    }

    #[test]
    fn elements_are_clipped_to_the_desktop_without_a_window() {
        let found = lookup((-1915, 10), &[r(-1990, 0, -1900, 50)], None);
        assert_eq!(chain(&found, DESKTOP)[0].rect, r(-1920, 0, -1900, 50));
    }

    fn final_levels() -> Vec<Level> {
        vec![
            level(r(0, 0, 10, 10), LevelKind::Element),
            level(r(0, 0, 50, 50), LevelKind::Element),
            level(r(0, 0, 99, 99), LevelKind::Window),
        ]
    }

    #[test]
    fn steps_stay_within_the_levels() {
        let mut h = Highlight::default();
        assert!(!h.step(1) && !h.step(-1) && h.current().is_none());
        h.replace(final_levels(), Stage::Final);
        assert!(!h.step(-1));
        assert!(h.step(1) && h.step(1));
        assert!(!h.step(1), "nothing beyond the last level");
        assert!(h.step(-5), "several notches at once stop at the innermost level");
        assert_eq!(h.current(), Some(final_levels()[0]));
        assert!(h.step(7));
        assert_eq!(h.current(), Some(final_levels()[2]));
    }

    #[test]
    fn a_picked_level_stays_while_the_cursor_is_inside_it() {
        let [leaf, parent, window] = final_levels()[..] else { unreachable!() };
        let mut h = Highlight::default();
        h.replace(vec![leaf, parent, window], Stage::Final);
        h.step(1);
        // A sibling inside the same parent: its leaf lookup is ignored, the
        // final one confirms the parent.
        let sibling = level(r(20, 20, 30, 30), LevelKind::Element);
        h.replace(vec![sibling, window], Stage::Leaf);
        assert_eq!(h.current(), Some(parent));
        h.replace(vec![sibling, parent, window], Stage::Final);
        assert_eq!(h.current(), Some(parent));
        // Out of the parent: the leaf applies at once.
        let away = level(r(60, 60, 70, 70), LevelKind::Element);
        h.replace(vec![away, window], Stage::Leaf);
        assert_eq!(h.current(), Some(away));
        // Not stepped out: a new lookup starts at its innermost level.
        h.replace(vec![leaf, parent, window], Stage::Final);
        assert_eq!(h.current(), Some(leaf));
        // Stepped out to the window, which every lookup in it contains.
        h.step(2);
        h.replace(vec![away, window], Stage::Leaf);
        assert_eq!(h.current(), Some(window));
        h.replace(vec![away, level(r(55, 55, 90, 90), LevelKind::Element), window], Stage::Final);
        assert_eq!(h.current(), Some(window));
        assert!(h.step(-1), "the leaf lookup's level is steppable");
        // A final lookup without the picked rectangle starts over.
        h.replace(vec![level(r(10, 10, 20, 20), LevelKind::Element), window], Stage::Final);
        assert_eq!(h.current().map(|l| l.rect), Some(r(10, 10, 20, 20)));
    }

    #[test]
    fn steps_on_a_leaf_wait_for_its_parents() {
        let [leaf, parent, window] = final_levels()[..] else { unreachable!() };
        let mut h = Highlight::default();
        h.replace(vec![leaf, window], Stage::Leaf);
        assert!(!h.step(1), "waits, so one step reaches the parent rather than the window");
        h.replace(vec![leaf, parent, window], Stage::Final);
        assert_eq!(h.current(), Some(parent));
        // A new leaf drops steps queued for the previous one.
        let other = level(r(60, 60, 70, 70), LevelKind::Element);
        h.step(-1);
        h.replace(vec![other, window], Stage::Leaf);
        h.step(1);
        h.replace(vec![level(r(80, 80, 90, 90), LevelKind::Element), window], Stage::Leaf);
        h.replace(vec![level(r(80, 80, 90, 90), LevelKind::Element), window], Stage::Final);
        assert_eq!(h.current().map(|l| l.kind), Some(LevelKind::Element));
        // The pointer moved on within the leaf: its steps still wait.
        h.replace(vec![leaf, window], Stage::Leaf);
        h.step(1);
        h.replace(vec![leaf, window], Stage::Leaf);
        h.replace(vec![leaf, parent, window], Stage::Final);
        assert_eq!(h.current(), Some(parent));
        // And back in from the window, which a leaf lookup has too.
        h.step(1);
        h.replace(vec![leaf, window], Stage::Leaf);
        assert!(!h.step(-1), "waits, so one step reaches the parent rather than the leaf");
        h.replace(vec![other, window], Stage::Leaf);
        assert_eq!(h.current(), Some(window));
        h.replace(vec![other, parent, window], Stage::Final);
        assert_eq!(h.current(), Some(parent));
        h.step(-1);
        // A windows lookup can be stepped at once: an element may never come.
        h.replace(vec![level(r(1, 1, 9, 9), LevelKind::ChildWindow), window], Stage::Windows);
        assert!(h.step(1));
        assert_eq!(h.current(), Some(window));
    }
}
