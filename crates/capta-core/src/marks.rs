//! Where the overlay draws its marks: the selection frame, the handles and
//! toolbar of a region being adjusted, the crosshair and the loupe (the
//! magnifier with the coordinates and size below it), and what has to be
//! repainted when they move.

use crate::capture::{ToolbarView, View};
use crate::geom::{Point, Rect};
use crate::highlight::LevelKind;
use crate::image::{Canvas, Image};

/// Opaque, because in frozen mode anything see-through would show the live
/// screen behind the overlay instead of the frozen picture.
pub const ACCENT: u32 = 0xFFFF_8C00;
pub const LOUPE_FRAME: u32 = 0xFF20_2020;
pub const CENTER_DARK: u32 = 0xFF00_0000;
pub const CENTER_LIGHT: u32 = 0xFFFF_FFFF;
/// The frame of a region being adjusted alternates these, and its handles
/// are light with a dark edge, so both show on light and dark pictures.
pub const DASH_LIGHT: u32 = 0xFFFF_FFFF;
pub const HANDLE_FILL: u32 = 0xFFFF_FFFF;
pub const HANDLE_EDGE: u32 = 0xFF20_2020;
/// The toolbar.
pub const TOOLBAR_BACKGROUND: u32 = 0xFF20_2020;
pub const TOOLBAR_EDGE: u32 = 0xFF50_5050;
pub const TOOLBAR_HOVER: u32 = 0xFF3C_3C3C;
pub const TOOLBAR_PRESSED: u32 = 0xFF55_5555;
pub const FIELD_BACKGROUND: u32 = 0xFF33_3333;
pub const FIELD_EDITING: u32 = 0xFF00_0000;
/// Behind a size that the next digit replaces.
pub const FIELD_SELECTED: u32 = 0xFF0A_5FB4;

/// Pixels on each side of the cursor shown in the magnifier.
pub const MAGNIFIER_REACH: i32 = 7;

/// Sizes in physical pixels for one monitor's scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub frame: i32,
    pub crosshair: i32,
    pub zoom: i32,
    pub gap: i32,
    pub padding: i32,
    /// Side of a handle on an adjustable region.
    pub handle: i32,
    /// How far from an edge of an adjustable region, on either side, a press
    /// still grabs it. Every pixel of a handle lies within it.
    pub grip: i32,
    /// Length of each dash in the frame of an adjustable region.
    pub dash: i32,
}

/// `px` at 100 % scaling, for a monitor of `dpi`, rounded and at least one.
pub fn scale(px: i32, dpi: u32) -> i32 {
    let dpi = i32::try_from(dpi.clamp(48, 960)).expect("clamped DPI fits in i32");
    ((px * dpi + 48) / 96).max(1)
}

impl Style {
    /// `dpi` is the monitor's effective DPI; 96 is 100 % scaling.
    pub fn for_dpi(dpi: u32) -> Style {
        let s = |px: i32| scale(px, dpi);
        Style { frame: s(1), crosshair: 1, zoom: s(8), gap: s(20), padding: s(4), handle: s(8), grip: s(6), dash: s(4) }
    }

    /// Side length of the magnified square, without its frame.
    pub fn magnifier_side(&self) -> i32 {
        (2 * MAGNIFIER_REACH + 1) * self.zoom
    }
}

/// The desktop pixels the magnifier enlarges, centred on the cursor.
pub fn magnifier_source(cursor: Point) -> Rect {
    let side = 2 * MAGNIFIER_REACH + 1;
    Rect::at(Point::new(cursor.x - MAGNIFIER_REACH, cursor.y - MAGNIFIER_REACH), side, side)
}

/// The text under the magnifier: the cursor position, the size once a drag has
/// started, and then which level is highlighted or that Enter copies. An
/// element needs no word: the highlight shows what it is.
pub fn label_text(view: &View) -> String {
    let size = view.selection.map_or_else(String::new, |s| format!("    {} \u{d7} {}", s.width(), s.height()));
    let last = match (view.level, view.toolbar) {
        (Some(LevelKind::Window), _) => "    Window",
        (Some(LevelKind::WorkArea), _) => "    Screen without taskbar",
        (Some(LevelKind::Screen), _) => "    Screen",
        // While a size is typed, Enter only ends that.
        (_, Some(ToolbarView { entry: None, .. })) => "    Enter: copy",
        _ => "",
    };
    format!("{}, {}{size}{last}", view.cursor.x, view.cursor.y)
}

/// Everything drawn over the backdrop for one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Marks {
    pub selection: Option<Rect>,
    /// Squares on the corners and the middle of each side of a region that is
    /// being adjusted.
    pub handles: Option<[Rect; 8]>,
    pub toolbar: Option<ToolbarView>,
    /// Horizontal, then vertical. The crosshair and the loupe are left out
    /// while the pointer is on the toolbar.
    pub crosshair: Option<[Rect; 2]>,
    pub loupe: Option<Loupe>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Loupe {
    /// The whole box, frame included.
    pub bounds: Rect,
    /// Where the enlarged pixels go.
    pub magnifier: Rect,
    /// The cell showing the pixel under the cursor.
    pub center: Rect,
    pub label: Rect,
}

impl Marks {
    /// Lay out the marks for `view`. `monitor` is the monitor under the cursor
    /// and `style` its scale, and `label_size` the measured size of
    /// [`label_text`]. The handles follow the toolbar's scale, which is that of
    /// the monitor holding the region.
    pub fn layout(view: &View, monitor: Rect, style: &Style, label_size: (i32, i32)) -> Marks {
        let handles = view.selection.zip(view.toolbar).map(|(s, t)| handles(s, &Style::for_dpi(t.layout.dpi)));
        if view.toolbar.is_some_and(|t| t.layout.contains(view.cursor)) {
            return Marks { selection: view.selection, handles, toolbar: view.toolbar, crosshair: None, loupe: None };
        }
        let c = view.cursor;
        let crosshair = [
            Rect::new(monitor.left, c.y, monitor.right, c.y + style.crosshair),
            Rect::new(c.x, monitor.top, c.x + style.crosshair, monitor.bottom),
        ];
        let side = style.magnifier_side();
        let label_h = label_size.1 + 2 * style.padding;
        let width = (side + 2 * style.frame).max(label_size.0 + 2 * style.padding);
        let height = side + 2 * style.frame + label_h;
        let bounds = place_beside(c, (width, height), style.gap, monitor);
        let magnifier = Rect::at(Point::new(bounds.left + (width - side) / 2, bounds.top + style.frame), side, side);
        let center = Rect::at(
            Point::new(magnifier.left + MAGNIFIER_REACH * style.zoom, magnifier.top + MAGNIFIER_REACH * style.zoom),
            style.zoom,
            style.zoom,
        );
        let label = Rect::new(bounds.left, bounds.bottom - label_h, bounds.right, bounds.bottom);
        Marks {
            selection: view.selection,
            handles,
            toolbar: view.toolbar,
            crosshair: Some(crosshair),
            loupe: Some(Loupe { bounds, magnifier, center, label }),
        }
    }

    /// The frame drawn just outside the selection.
    pub fn frame(&self, style: &Style) -> Option<Rect> {
        self.selection.map(|s| s.inflate(style.frame))
    }

    /// Rectangles that cover every pixel that differs between `self` and
    /// `next`. They may overlap.
    pub fn changed(&self, next: &Marks, style: &Style) -> Vec<Rect> {
        let mut out = selection_change(self.selection, next.selection, style.frame);
        if self.handles.is_some() != next.handles.is_some() {
            // The frame turns dashed or solid.
            out.extend(self.frame(style).into_iter().chain(next.frame(style)));
        }
        if self.handles != next.handles {
            out.extend(self.handles.iter().chain(&next.handles).flatten());
        }
        if self.toolbar != next.toolbar {
            out.extend(self.toolbar.iter().chain(&next.toolbar).map(|t| t.layout.bounds));
        }
        match (self.crosshair, next.crosshair) {
            (Some(a), Some(b)) => {
                for (a, b) in a.iter().zip(&b) {
                    if a != b {
                        out.extend([*a, *b]);
                    }
                }
            }
            (a, b) => out.extend(a.iter().chain(&b).flatten()),
        }
        match (self.loupe, next.loupe) {
            // The label text or magnified pixels may change in place.
            (Some(a), Some(b)) if a == b => out.push(b.bounds),
            (a, b) => out.extend(a.iter().chain(&b).map(|l| l.bounds)),
        }
        out
    }
}

/// Handles centred on the frame around `s`: the corners clockwise from the
/// top left, then the middle of the top, right, bottom and left sides.
fn handles(s: Rect, style: &Style) -> [Rect; 8] {
    // The frame's middle line on each side.
    let left = s.left - (style.frame + 1) / 2;
    let top = s.top - (style.frame + 1) / 2;
    let right = s.right + style.frame / 2;
    let bottom = s.bottom + style.frame / 2;
    let (mid_x, mid_y) = (s.left + s.width() / 2, s.top + s.height() / 2);
    let at =
        |x: i32, y: i32| Rect::at(Point::new(x - style.handle / 2, y - style.handle / 2), style.handle, style.handle);
    [
        at(left, top),
        at(right, top),
        at(right, bottom),
        at(left, bottom),
        at(mid_x, top),
        at(right, mid_y),
        at(mid_x, bottom),
        at(left, mid_y),
    ]
}

/// Put a box of `size` below and right of `cursor`, `gap` away from it, and
/// flip it to the other side of the cursor when it would leave `monitor`.
pub fn place_beside(cursor: Point, size: (i32, i32), gap: i32, monitor: Rect) -> Rect {
    let (w, h) = size;
    let left = if cursor.x + gap + w <= monitor.right { cursor.x + gap } else { cursor.x - gap - w };
    let top = if cursor.y + gap + h <= monitor.bottom { cursor.y + gap } else { cursor.y - gap - h };
    // A monitor smaller than the box: keep its top-left corner visible.
    let left = left.clamp(monitor.left, (monitor.right - w).max(monitor.left));
    let top = top.clamp(monitor.top, (monitor.bottom - h).max(monitor.top));
    Rect::at(Point::new(left, top), w, h)
}

/// Pixels that change when the selection moves from `old` to `new`, with a
/// frame `frame` pixels wide outside each. Pixels inside both selections stay
/// the same, so only thin strips are repainted while dragging.
fn selection_change(old: Option<Rect>, new: Option<Rect>, frame: i32) -> Vec<Rect> {
    match (old, new) {
        (Some(a), Some(b)) if a == b => Vec::new(),
        (Some(a), Some(b)) => match a.intersect(&b) {
            Some(both) => {
                let mut out = a.inflate(frame).subtract(&both);
                out.extend(b.inflate(frame).subtract(&both));
                out
            }
            None => vec![a.inflate(frame), b.inflate(frame)],
        },
        (Some(a), None) | (None, Some(a)) => vec![a.inflate(frame)],
        (None, None) => Vec::new(),
    }
}

/// The icon of the tray and of the editor's window: a crosshair in a frame.
pub fn icon(size: i32) -> Image {
    let mut px = vec![0; usize::try_from(size * size).unwrap_or(0)];
    let line = (size / 16).max(1);
    if let Some(mut c) = Canvas::new(&mut px, size, size) {
        let all = c.bounds();
        c.fill(all.inflate(-line), LOUPE_FRAME);
        c.outline(all, line * 2, ACCENT);
        let mid = size / 2;
        c.fill(
            Rect::new(mid - line / 2 - size / 5, mid - line / 2, mid + (line + 1) / 2 + size / 5, mid + (line + 1) / 2),
            ACCENT,
        );
        c.fill(
            Rect::new(mid - line / 2, mid - line / 2 - size / 5, mid + (line + 1) / 2, mid + (line + 1) / 2 + size / 5),
            ACCENT,
        );
    }
    Image::from_pixels(size, size, px)
        .unwrap_or_else(|| Image::from_pixels(1, 1, vec![ACCENT]).expect("a 1 x 1 image is valid"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolbar::{Entry, Field, Layout, Screen};

    const MONITOR: Rect = Rect::new(-1920, 0, 0, 1080);

    fn view(x: i32, y: i32, selection: Option<Rect>) -> View {
        View { cursor: Point::new(x, y), selection, level: None, toolbar: None }
    }

    #[test]
    fn style_scales_with_dpi() {
        assert_eq!(
            Style::for_dpi(144),
            Style { frame: 2, crosshair: 1, zoom: 12, gap: 30, padding: 6, handle: 12, grip: 9, dash: 6 }
        );
        assert_eq!(Style::for_dpi(0).frame, 1, "nonsense DPI still draws");
    }

    #[test]
    fn magnifier_source_is_centred_on_the_cursor() {
        let r = magnifier_source(Point::new(-5, 3));
        assert_eq!(r, Rect::new(-12, -4, 3, 11));
    }

    #[test]
    fn label_shows_position_then_size() {
        assert_eq!(label_text(&view(-1920, 5, None)), "-1920, 5");
        assert_eq!(label_text(&view(-10, 5, Some(Rect::new(-30, 0, 10, 20)))), "-10, 5    40 \u{d7} 20");
    }

    #[test]
    fn loupe_sits_below_right_and_flips_at_monitor_edges() {
        let size = (100, 50);
        assert_eq!(place_beside(Point::new(-1000, 500), size, 20, MONITOR), Rect::new(-980, 520, -880, 570));
        // Near the right and bottom edges it moves to the left and above.
        assert_eq!(place_beside(Point::new(-50, 1060), size, 20, MONITOR), Rect::new(-170, 990, -70, 1040));
        // A box larger than the monitor keeps its top-left corner on it.
        assert_eq!(place_beside(Point::new(-1900, 10), (3000, 2000), 20, MONITOR).top_left(), Point::new(-1920, 0));
    }

    #[test]
    fn layout_keeps_the_loupe_parts_inside_its_bounds() {
        let s = Style::for_dpi(96);
        let m = Marks::layout(&view(-500, 300, None), MONITOR, &s, (200, 16));
        let l = m.loupe.expect("a loupe");
        assert_eq!(l.bounds.width(), 208, "the label is wider than the magnifier");
        assert!(l.bounds.encloses(&l.magnifier) && l.bounds.encloses(&l.label) && l.magnifier.encloses(&l.center));
        assert_eq!(l.magnifier.width(), 15 * 8);
        assert!(l.label.top >= l.magnifier.bottom);
        assert_eq!(m.crosshair, Some([Rect::new(-1920, 300, 0, 301), Rect::new(-500, 0, -499, 1080)]));
    }

    #[test]
    fn changed_area_while_dragging_is_thin_strips() {
        let s = Style::for_dpi(96);
        let a = Marks::layout(&view(-500, 300, Some(Rect::new(-900, 100, -499, 301))), MONITOR, &s, (100, 16));
        let b = Marks::layout(&view(-498, 300, Some(Rect::new(-900, 100, -497, 301))), MONITOR, &s, (100, 16));
        let dirty = a.changed(&b, &s);
        // Every pixel whose selection state differs is covered.
        for x in -902..-494 {
            for y in 98..304 {
                let p = Point::new(x, y);
                let class = |m: &Marks| {
                    let sel = m.selection.expect("dragging");
                    (sel.contains(p), sel.inflate(1).contains(p))
                };
                if class(&a) != class(&b) {
                    assert!(dirty.iter().any(|r| r.contains(p)), "{p:?} changed but is not repainted");
                }
            }
        }
        // And only the frames and the new strip are repainted, a small share
        // of the 400 x 200 selection.
        let selection_dirty: i32 =
            selection_change(a.selection, b.selection, 1).iter().map(|r| r.width() * r.height()).sum();
        assert!(selection_dirty < 400 * 200 / 20, "{selection_dirty}");
    }

    #[test]
    fn selection_change_cases() {
        let r = Rect::new(0, 0, 10, 10);
        assert!(selection_change(Some(r), Some(r), 1).is_empty());
        assert_eq!(selection_change(None, Some(r), 1), vec![r.inflate(1)]);
        assert_eq!(selection_change(Some(r), None, 2), vec![r.inflate(2)]);
        let far = Rect::new(50, 50, 60, 60);
        assert_eq!(selection_change(Some(r), Some(far), 1), vec![r.inflate(1), far.inflate(1)]);
    }

    #[test]
    fn handles_show_only_while_adjusting_and_are_repainted_when_they_move() {
        let s = Style::for_dpi(96);
        let region = Rect::new(-900, 100, -500, 301);
        let plain = Marks::layout(&view(-500, 300, Some(region)), MONITOR, &s, (100, 16));
        assert_eq!(plain.handles, None);
        let adjusting = |r: Rect| Marks::layout(&adjusting_view(-500, 300, r), MONITOR, &s, (100, 16));
        let a = adjusting(region);
        let corners = a.handles.expect("adjusting");
        // The top-left handle is centred on the frame's corner pixel.
        assert_eq!(corners[0], Rect::new(-905, 95, -897, 103));
        assert!(corners[2].contains(Point::new(-500, 301)), "the bottom-right frame pixel");
        let b = adjusting(region.offset(5, 0));
        let dirty = a.changed(&b, &s);
        for h in a.handles.iter().chain(&b.handles).flatten() {
            assert!(dirty.contains(h), "{h:?}");
        }
        for t in [a.toolbar, b.toolbar] {
            assert!(dirty.contains(&t.expect("a toolbar").layout.bounds), "the toolbar moved with the region");
        }
        // Turning from a dashed frame back to a plain one repaints the frame.
        let dirty = a.changed(&plain, &s);
        let frame = a.frame(&s).expect("a frame");
        assert!(dirty.iter().any(|r| r.encloses(&frame)));
    }

    fn adjusting_view(x: i32, y: i32, region: Rect) -> View {
        let layout = Layout::place(region, &[Screen { rect: MONITOR, dpi: 96 }], MONITOR);
        let toolbar = ToolbarView { layout, region, hover: layout.control_at(Point::new(x, y)), entry: None };
        View { toolbar: Some(toolbar), ..view(x, y, Some(region)) }
    }

    #[test]
    fn the_label_says_what_enter_does_only_where_it_does() {
        let mut v = adjusting_view(-500, 90, Rect::new(-900, 90, -500, 301));
        assert_eq!(label_text(&v), "-500, 90    400 \u{d7} 211    Enter: copy");
        v.toolbar.as_mut().expect("a toolbar").entry = Some(Entry::new(Field::Width, 400));
        assert_eq!(label_text(&v), "-500, 90    400 \u{d7} 211", "Enter ends the typing");
        let window = View { level: Some(LevelKind::Window), ..view(1, 2, None) };
        assert_eq!(label_text(&window), "1, 2    Window");
    }

    #[test]
    fn a_new_size_repaints_the_toolbar_even_where_it_stays() {
        let s = Style::for_dpi(96);
        // The top edge moves up: the toolbar below keeps its place.
        let a = Marks::layout(&adjusting_view(-500, 100, Rect::new(-900, 100, -500, 301)), MONITOR, &s, (100, 16));
        let b = Marks::layout(&adjusting_view(-500, 90, Rect::new(-900, 90, -500, 301)), MONITOR, &s, (100, 16));
        let bar = a.toolbar.expect("a toolbar").layout;
        assert_eq!(Some(bar), b.toolbar.map(|t| t.layout));
        assert!(a.changed(&b, &s).contains(&bar.bounds));
    }

    #[test]
    fn the_crosshair_and_loupe_hide_on_the_toolbar() {
        let s = Style::for_dpi(96);
        let region = Rect::new(-900, 100, -500, 301);
        let off = Marks::layout(&adjusting_view(-500, 300, region), MONITOR, &s, (100, 16));
        let bar = off.toolbar.expect("a toolbar").layout;
        let on = Marks::layout(&adjusting_view(bar.capture.left, bar.capture.top, region), MONITOR, &s, (100, 16));
        assert_eq!((on.crosshair, on.loupe), (None, None));
        assert_eq!(on.handles, off.handles);
        let dirty = off.changed(&on, &s);
        let gone = off.crosshair.into_iter().flatten().chain(off.loupe.map(|l| l.bounds));
        for r in gone {
            assert!(dirty.contains(&r), "{r:?}");
        }
        assert!(dirty.contains(&bar.bounds), "the hovered button changes");
    }

    #[test]
    fn unchanged_marks_still_repaint_the_loupe() {
        let s = Style::for_dpi(96);
        let m = Marks::layout(&view(-500, 300, None), MONITOR, &s, (100, 16));
        assert_eq!(m.changed(&m, &s), vec![m.loupe.expect("a loupe").bounds]);
    }

    #[test]
    fn icon_is_opaque_at_the_edge_and_centre() {
        let image = icon(16);
        let at = |x: i32, y: i32| image.pixels()[usize::try_from(y * 16 + x).expect("in range")];
        assert_eq!(at(0, 0), ACCENT);
        assert_eq!(at(8, 8), ACCENT);
        assert_eq!(at(4, 4), LOUPE_FRAME);
    }
}
