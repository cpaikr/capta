//! Pure geometry and selection logic. No Win32 calls, so it is unit-tested directly.
//!
//! All rects are in physical virtual-desktop pixels (the process is per-monitor DPI
//! aware v2), half-open: `left <= x < right`. Coordinates may be negative on
//! multi-monitor setups.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }

    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn intersect(&self, o: &Rect) -> Option<Rect> {
        let r = Rect::new(
            self.left.max(o.left),
            self.top.max(o.top),
            self.right.min(o.right),
            self.bottom.min(o.bottom),
        );
        (!r.is_empty()).then_some(r)
    }

    pub fn union(&self, o: &Rect) -> Rect {
        Rect::new(
            self.left.min(o.left),
            self.top.min(o.top),
            self.right.max(o.right),
            self.bottom.max(o.bottom),
        )
    }

    pub fn inflate(&self, d: i32) -> Rect {
        Rect::new(self.left - d, self.top - d, self.right + d, self.bottom + d)
    }

    pub fn offset(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(self.left + dx, self.top + dy, self.right + dx, self.bottom + dy)
    }

    /// Every edge within `tol` pixels.
    pub fn approx_eq(&self, o: &Rect, tol: i32) -> bool {
        (self.left - o.left).abs() <= tol
            && (self.top - o.top).abs() <= tol
            && (self.right - o.right).abs() <= tol
            && (self.bottom - o.bottom).abs() <= tol
    }

    /// `inner` lies inside `self`, allowing each edge to stick out by `tol`.
    pub fn contains_approx(&self, inner: &Rect, tol: i32) -> bool {
        inner.left >= self.left - tol
            && inner.top >= self.top - tol
            && inner.right <= self.right + tol
            && inner.bottom <= self.bottom + tol
    }
}

/// Targets thinner than this (after clipping) are ignored: they are separators,
/// focus rings or degenerate rects that the user could not meaningfully aim at.
pub const MIN_SIDE: i32 = 6;
/// Ancestors whose edges are all within this many pixels count as the same rect.
pub const SAME_RECT_TOLERANCE: i32 = 2;

/// Clip a candidate to its top-level window and to the virtual desktop. Returns
/// `None` for empty, tiny or entirely offscreen rects.
pub fn clip_target(r: Rect, window: Rect, desktop: Rect) -> Option<Rect> {
    let r = r.intersect(&window)?.intersect(&desktop)?;
    (r.width() >= MIN_SIDE && r.height() >= MIN_SIDE).then_some(r)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    /// UI Automation element (or one of its ancestors).
    Uia,
    /// A child HWND under the cursor (used when UIA gave nothing usable).
    ChildWindow,
    /// The top-level window.
    TopWindow,
    /// The monitor under the cursor without the taskbar.
    WorkArea,
    /// The whole monitor under the cursor, always the outermost level.
    Screen,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Uia => "UIA",
            Source::ChildWindow => "child HWND",
            Source::TopWindow => "window",
            Source::WorkArea => "work area",
            Source::Screen => "screen",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Level {
    pub rect: Rect,
    pub source: Source,
    /// UIA control type name, or "Window" for HWND levels.
    pub kind: &'static str,
}

/// The monitor under the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Monitor {
    pub full: Rect,
    /// `full` minus the taskbar (and other docked bars). Equal to `full` when the
    /// taskbar auto-hides.
    pub work: Rect,
}

/// Turn raw candidates (innermost first: element, its ancestors, then windows) into
/// the selectable chain:
/// - clip each rect to the window and desktop, dropping empty/tiny/offscreen ones;
/// - drop rects that do not contain the cursor (bogus provider rects);
/// - drop ancestors with effectively the same rect as the level below (the inner
///   one is kept, so one wheel step always visibly changes the selection);
/// - drop "ancestors" that do not enclose the level below, so the chain only grows;
/// - end with the whole monitor under the cursor, whatever the app's bounds are.
///   Levels that cover the whole monitor (full-screen windows, the desktop across
///   all monitors) are replaced by it;
/// - offer the monitor without its taskbar just before that, unless a level already
///   has that rect (maximized window) or the cursor is on the taskbar itself.
pub fn build_chain(
    candidates: impl IntoIterator<Item = Level>,
    x: i32,
    y: i32,
    window: Rect,
    desktop: Rect,
    monitor: Monitor,
) -> Vec<Level> {
    let mut out: Vec<Level> = Vec::new();
    for mut c in candidates {
        let Some(r) = clip_target(c.rect, window, desktop) else { continue };
        if !r.contains(x, y) {
            continue;
        }
        if let Some(last) = out.last()
            && (r.approx_eq(&last.rect, SAME_RECT_TOLERANCE)
                || !r.contains_approx(&last.rect, SAME_RECT_TOLERANCE))
            {
                continue;
            }
        c.rect = r;
        out.push(c);
    }
    out.retain(|l| !l.rect.contains_approx(&monitor.full, SAME_RECT_TOLERANCE));
    let work = monitor.work;
    if work.contains(x, y)
        && !work.approx_eq(&monitor.full, SAME_RECT_TOLERANCE)
        && !out.iter().any(|l| l.rect.approx_eq(&work, SAME_RECT_TOLERANCE))
    {
        // Normally last; before a window that also reaches over the taskbar.
        let at = out.iter().position(|l| l.rect.contains_approx(&work, 0)).unwrap_or(out.len());
        out.insert(at, Level { rect: work, source: Source::WorkArea, kind: "Screen without taskbar" });
    }
    out.push(Level { rect: monitor.full, source: Source::Screen, kind: "Screen" });
    out
}

/// How complete a chain handed to [`Selection::update`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Innermost element + window + screen levels only; the full UIA chain follows.
    Leaf,
    /// Full UIA chain.
    Final,
    /// HWND-only chain shown because UIA is slow; a UIA chain may still follow.
    Fallback,
}

/// The detected chain plus the user's wheel position in it (0 = innermost).
#[derive(Debug)]
pub struct Selection {
    levels: Vec<Level>,
    index: usize,
    /// Whether wheel steps apply now; false while only a leaf-stage chain is known.
    steppable: bool,
    /// Wheel steps made while the chain was leaf-only, applied when it completes.
    pending: i32,
}

impl Default for Selection {
    fn default() -> Self {
        Selection { levels: Vec::new(), index: 0, steppable: true, pending: 0 }
    }
}

impl Selection {
    pub fn current(&self) -> Option<&Level> {
        self.levels.get(self.index)
    }

    /// (1-based position, chain length), for the label.
    pub fn position(&self) -> (usize, usize) {
        (self.index + 1, self.levels.len())
    }

    /// Wheel up: select the next larger ancestor. Returns whether the visible
    /// selection changed (steps on a leaf-only chain are queued instead).
    pub fn step_out(&mut self) -> bool {
        if !self.steppable {
            self.pending += 1;
            false
        } else if self.index + 1 < self.levels.len() {
            self.index += 1;
            true
        } else {
            false
        }
    }

    /// Wheel down: go back towards the innermost element.
    pub fn step_in(&mut self) -> bool {
        if !self.steppable {
            self.pending -= 1;
            false
        } else if self.index > 0 {
            self.index -= 1;
            true
        } else {
            false
        }
    }

    /// Replace the chain after a new detection. If the user had stepped out and the
    /// cursor is still inside that ancestor (same rect present in the new chain),
    /// keep it selected; otherwise snap back to the innermost element.
    ///
    /// Leaf and fallback chains lack the UIA ancestors, so one that still lies
    /// inside the stepped-out ancestor is ignored rather than losing the ancestor
    /// before the full chain can confirm it. Wheel steps made on a leaf chain are
    /// replayed on the full chain.
    pub fn update(&mut self, levels: Vec<Level>, stage: Stage) {
        let pinned = (self.index > 0).then(|| self.current().map(|l| l.rect)).flatten();
        if let Some(p) = pinned {
            if let Some(i) = levels.iter().position(|l| l.rect == p) {
                self.levels = levels;
                self.index = i;
                self.steppable = true;
                self.pending = 0;
                return;
            }
            if stage != Stage::Final && levels.first().is_some_and(|l| p.contains_approx(&l.rect, 0)) {
                return;
            }
        }
        self.levels = levels;
        self.index = 0;
        match stage {
            Stage::Leaf => {
                self.steppable = false;
                self.pending = 0;
            }
            Stage::Final | Stage::Fallback => {
                self.steppable = true;
                let pending = std::mem::take(&mut self.pending);
                for _ in 0..pending.max(0) {
                    self.step_out();
                }
                for _ in pending.min(0)..0 {
                    self.step_in();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESK: Rect = Rect::new(-1920, -200, 1920, 1080);
    /// Left monitor of `DESK`.
    const SCREEN: Rect = Rect::new(-1920, -200, 0, 880);
    const WORK: Rect = Rect::new(-1920, -200, 0, 832);
    const MON: Monitor = Monitor { full: SCREEN, work: WORK };

    fn lvl(l: i32, t: i32, r: i32, b: i32, source: Source) -> Level {
        Level { rect: Rect::new(l, t, r, b), source, kind: "X" }
    }

    #[test]
    fn intersect_and_negative_coordinates() {
        let a = Rect::new(-1900, -100, -1000, 500);
        let b = Rect::new(-1200, 0, 0, 1000);
        assert_eq!(a.intersect(&b), Some(Rect::new(-1200, 0, -1000, 500)));
        assert_eq!(a.intersect(&Rect::new(0, 0, 10, 10)), None);
        assert!(a.contains(-1900, -100));
        assert!(!a.contains(-1000, 0), "right edge is exclusive");
    }

    #[test]
    fn clip_rejects_empty_tiny_and_offscreen() {
        let win = Rect::new(-1500, 0, -500, 800);
        assert_eq!(clip_target(Rect::new(-1600, 10, -1400, 100), win, DESK), Some(Rect::new(-1500, 10, -1400, 100)));
        assert_eq!(clip_target(Rect::new(-1400, 10, -1400, 100), win, DESK), None, "empty");
        assert_eq!(clip_target(Rect::new(-1400, 10, -1396, 100), win, DESK), None, "4px wide");
        assert_eq!(clip_target(Rect::new(3000, 10, 3100, 100), Rect::new(2900, 0, 3500, 800), DESK), None, "offscreen");
        assert_eq!(clip_target(Rect::new(-400, 10, -300, 100), win, DESK), None, "outside its window");
    }

    #[test]
    fn chain_clips_dedupes_and_only_grows() {
        let win = Rect::new(-1000, 0, 0, 600);
        let chain = build_chain(
            [
                lvl(-900, 100, -800, 120, Source::Uia),  // leaf cell
                lvl(-901, 99, -799, 121, Source::Uia),   // same rect within tolerance -> skipped
                lvl(-950, 150, -940, 160, Source::Uia),  // does not contain cursor -> skipped
                lvl(-1200, 50, -500, 400, Source::Uia),  // grid, clipped to window
                lvl(-990, 60, -700, 300, Source::Uia),   // smaller than previous kept -> skipped
                lvl(-1008, -8, 8, 608, Source::TopWindow), // window, clipped
            ],
            -850,
            110,
            win,
            DESK,
            MON,
        );
        let rects: Vec<Rect> = chain.iter().map(|l| l.rect).collect();
        assert_eq!(
            rects,
            vec![Rect::new(-900, 100, -800, 120), Rect::new(-1000, 50, -500, 400), win, WORK, SCREEN]
        );
        assert_eq!(chain[2].source, Source::TopWindow);
        assert_eq!(chain[3].source, Source::WorkArea);
        assert_eq!(chain[4].source, Source::Screen);
    }

    #[test]
    fn chain_always_ends_with_the_screen() {
        let chain = |cands: Vec<Level>, win| build_chain(cands, -850, 110, win, DESK, MON);
        let sources = |c: &[Level]| c.iter().map(|l| l.source).collect::<Vec<_>>();
        // Nothing detected: the screen is still selectable.
        assert_eq!(sources(&chain(vec![], DESK)), [Source::WorkArea, Source::Screen]);
        // Full-screen window, and the desktop spanning both monitors: no duplicate or
        // larger level, so the last step out is always exactly one screen.
        let icon = lvl(-900, 100, -800, 120, Source::Uia);
        for r in [SCREEN, DESK] {
            let c = chain(vec![icon.clone(), Level { rect: r, source: Source::TopWindow, kind: "X" }], r);
            assert_eq!(sources(&c), [Source::Uia, Source::WorkArea, Source::Screen]);
            assert_eq!(c[2].rect, SCREEN);
        }
        // Window straddling two monitors: not enclosed by the screen, which still follows.
        let wide = Rect::new(-1000, 0, 500, 600);
        let c = chain(vec![Level { rect: wide, source: Source::TopWindow, kind: "X" }], wide);
        assert_eq!(c.iter().map(|l| l.rect).collect::<Vec<_>>(), [wide, WORK, SCREEN]);
    }

    #[test]
    fn work_area_step_is_unique_ordered_and_optional() {
        let chain = |r: Rect, y, mon| {
            let c = build_chain([Level { rect: r, source: Source::TopWindow, kind: "X" }], -850, y, r, DESK, mon);
            c.iter().map(|l| l.source).collect::<Vec<_>>()
        };
        // Maximized window already is the work area: no step that changes nothing.
        assert_eq!(chain(WORK, 110, MON), [Source::TopWindow, Source::Screen]);
        // Window reaching over part of the taskbar: the chain still only grows.
        let over = Rect::new(-1920, -200, 0, 860);
        assert_eq!(chain(over, 110, MON), [Source::WorkArea, Source::TopWindow, Source::Screen]);
        // Cursor on the taskbar: the area without it is not under the cursor.
        assert_eq!(chain(Rect::new(-1920, 832, 0, 880), 850, MON), [Source::TopWindow, Source::Screen]);
        // Auto-hidden taskbar: the work area is the whole screen.
        let auto_hide = Monitor { full: SCREEN, work: SCREEN };
        assert_eq!(chain(Rect::new(-1000, 0, 0, 600), 110, auto_hide), [Source::TopWindow, Source::Screen]);
    }

    #[test]
    fn chain_skips_tiny_leaf_and_keeps_parent() {
        let win = Rect::new(0, 0, 800, 600);
        let chain = build_chain(
            [lvl(10, 10, 13, 30, Source::Uia), lvl(0, 0, 200, 40, Source::Uia), lvl(0, 0, 800, 600, Source::TopWindow)],
            11,
            12,
            win,
            DESK,
            Monitor { full: Rect::new(0, -200, 1920, 880), work: Rect::new(0, -200, 1920, 832) },
        );
        assert_eq!(chain.len(), 4);
        assert_eq!(chain[0].rect, Rect::new(0, 0, 200, 40));
    }

    #[test]
    fn stepping_is_bounded() {
        let mut s = Selection::default();
        assert!(!s.step_out() && !s.step_in() && s.current().is_none());
        s.update(vec![lvl(0, 0, 10, 10, Source::Uia), lvl(0, 0, 50, 50, Source::Uia), lvl(0, 0, 99, 99, Source::TopWindow)], Stage::Final);
        assert!(!s.step_in());
        assert!(s.step_out() && s.step_out());
        assert!(!s.step_out(), "cannot step past the window");
        assert_eq!(s.position(), (3, 3));
        assert!(s.step_in());
        assert_eq!(s.current().unwrap().rect, Rect::new(0, 0, 50, 50));
    }

    #[test]
    fn update_keeps_stepped_out_ancestor_while_cursor_stays_inside() {
        let parent = lvl(0, 0, 50, 50, Source::Uia);
        let win = lvl(0, 0, 99, 99, Source::TopWindow);
        let mut s = Selection::default();
        s.update(vec![lvl(0, 0, 10, 10, Source::Uia), parent.clone(), win.clone()], Stage::Final);
        s.step_out();
        // Cursor moved to a sibling leaf inside the same parent: the leaf-only stage is
        // ignored, the full chain confirms the parent.
        s.update(vec![lvl(20, 20, 30, 30, Source::Uia), win.clone()], Stage::Leaf);
        assert_eq!(s.current(), Some(&parent));
        s.update(vec![lvl(20, 20, 30, 30, Source::Uia), parent.clone(), win.clone()], Stage::Final);
        assert_eq!(s.current(), Some(&parent));
        assert_eq!(s.position(), (2, 3));
        // Cursor left the parent: the leaf-only stage applies at once.
        s.update(vec![lvl(60, 60, 70, 70, Source::Uia), win.clone()], Stage::Leaf);
        assert_eq!(s.position(), (1, 2));
        // Not stepped out: a new chain always starts at the leaf, even if rects repeat.
        s.update(vec![lvl(0, 0, 10, 10, Source::Uia), parent.clone(), win.clone()], Stage::Final);
        assert_eq!(s.position(), (1, 3));
        // Stepped out to the window, which every chain contains: stays on the window.
        s.step_out();
        s.step_out();
        s.update(vec![lvl(70, 70, 80, 80, Source::Uia), win.clone()], Stage::Leaf);
        assert_eq!(s.current(), Some(&win));
        s.update(vec![lvl(70, 70, 80, 80, Source::Uia), lvl(60, 60, 90, 90, Source::Uia), win.clone()], Stage::Final);
        assert_eq!(s.current(), Some(&win));
        s.step_in();
        assert_eq!(s.position(), (2, 3));
        // Full chain no longer contains the pinned rect: back to the leaf.
        s.update(vec![lvl(10, 10, 20, 20, Source::Uia), lvl(5, 5, 40, 40, Source::Uia), win], Stage::Final);
        assert_eq!(s.position(), (1, 3));
    }

    #[test]
    fn wheel_on_leaf_chain_is_replayed_on_full_chain() {
        let win = lvl(0, 0, 99, 99, Source::TopWindow);
        let leaf = lvl(0, 0, 10, 10, Source::Uia);
        let parent = lvl(0, 0, 50, 50, Source::Uia);
        let mut s = Selection::default();
        s.update(vec![leaf.clone(), win.clone()], Stage::Leaf);
        assert!(!s.step_out(), "queued, not applied to the leaf-only chain");
        s.update(vec![leaf.clone(), parent.clone(), win.clone()], Stage::Final);
        assert_eq!(s.current(), Some(&parent), "one step out = parent, not the window");
        // A new leaf drops steps queued for the previous element.
        let other = lvl(60, 60, 70, 70, Source::Uia);
        s.step_in();
        s.update(vec![other.clone(), win.clone()], Stage::Leaf);
        s.update(vec![other.clone(), win.clone()], Stage::Leaf);
        s.update(vec![other, win.clone()], Stage::Final);
        assert_eq!(s.position(), (1, 2));
        // Fallback chains are steppable at once (UIA may never answer).
        s.update(vec![lvl(1, 1, 9, 9, Source::ChildWindow), win.clone()], Stage::Fallback);
        assert!(s.step_out());
        assert_eq!(s.current(), Some(&win));
    }
}
