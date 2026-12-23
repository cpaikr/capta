//! The small toolbar shown with a region that is being adjusted: where it
//! goes, what is under a point on it, and typing a size into its fields.
//!
//! From left to right it holds a capture button, a button to edit the capture,
//! the width and height fields with a "×" between them, a button to select
//! again and a cancel button. It
//! sits just below the region, above it when there is no room below, and
//! inside it when there is no room above either, always on the monitor that
//! holds most of the region and sized for that monitor's scale.

use crate::geom::{Point, Rect};
use crate::marks::scale;

/// A monitor and its effective DPI; 96 is 100 % scaling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    pub rect: Rect,
    pub dpi: u32,
}

/// Sizes at 100 % scaling, in pixels.
const PADDING: i32 = 4;
const BUTTON: i32 = 28;
const FIELD_WIDTH: i32 = 52;
const FIELD_HEIGHT: i32 = 24;
/// Room for the "×" between the fields.
const TIMES: i32 = 14;
/// Space between groups: capture, the fields, the other buttons.
const SEPARATOR: i32 = 8;
/// Space between the region and the toolbar. More than the grip on the
/// region's edges, so a press on the toolbar is never meant for an edge.
const GAP: i32 = 10;

/// Something on the toolbar that reacts to a click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// Copies the region, like Enter.
    Capture,
    /// Copies the region and opens it in the editor.
    Edit,
    Width,
    Height,
    /// Drops the region and goes back to choosing one.
    Again,
    /// Ends the capture, like Esc.
    Cancel,
}

impl Control {
    pub const ALL: [Control; 6] =
        [Control::Capture, Control::Edit, Control::Width, Control::Height, Control::Again, Control::Cancel];

    pub const fn field(self) -> Option<Field> {
        match self {
            Control::Width => Some(Field::Width),
            Control::Height => Some(Field::Height),
            Control::Capture | Control::Edit | Control::Again | Control::Cancel => None,
        }
    }
}

/// A size field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Width,
    Height,
}

impl Field {
    /// Where Tab goes from here.
    #[must_use]
    pub const fn other(self) -> Field {
        match self {
            Field::Width => Field::Height,
            Field::Height => Field::Width,
        }
    }

    pub const fn control(self) -> Control {
        match self {
            Field::Width => Control::Width,
            Field::Height => Control::Height,
        }
    }

    /// The region's size along this field.
    pub const fn of(self, region: Rect) -> i32 {
        match self {
            Field::Width => region.width(),
            Field::Height => region.height(),
        }
    }
}

/// Where the toolbar and its parts are, in physical pixels on the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub bounds: Rect,
    pub capture: Rect,
    pub edit: Rect,
    pub width: Rect,
    /// The "×" between the fields; not a control.
    pub times: Rect,
    pub height: Rect,
    pub again: Rect,
    pub cancel: Rect,
    /// The scale it was laid out for, which its text and icons follow.
    pub dpi: u32,
}

impl Layout {
    /// Lay the toolbar out for `region` on the monitor among `screens` that
    /// holds most of it. With no such monitor, `desktop` at 100 % stands in.
    pub fn place(region: Rect, screens: &[Screen], desktop: Rect) -> Layout {
        let screen = screen_of(region, screens).unwrap_or(Screen { rect: desktop, dpi: 96 });
        let (monitor, dpi) = (screen.rect, screen.dpi);
        let s = |px: i32| scale(px, dpi);
        let (pad, button, sep) = (s(PADDING), s(BUTTON), s(SEPARATOR));
        let (field_w, field_h, times_w) = (s(FIELD_WIDTH), s(FIELD_HEIGHT), s(TIMES));
        let w = pad + button + pad + button + sep + field_w + times_w + field_w + sep + button + pad + button + pad;
        let h = button + 2 * pad;
        let gap = s(GAP);

        // Centred under the region, then kept on its monitor.
        let centre = region.left + region.width() / 2;
        let left = (centre - w / 2).max(monitor.left).min((monitor.right - w).max(monitor.left));
        let top = if region.bottom + gap + h <= monitor.bottom {
            region.bottom + gap
        } else if region.top - gap - h >= monitor.top {
            region.top - gap - h
        } else {
            // Inside, along the bottom of the part of the region on screen.
            (region.bottom.min(monitor.bottom) - gap - h).max(monitor.top)
        };
        let bounds = Rect::at(Point::new(left, top), w, h);

        let row = |x: i32, width: i32, height: i32| Rect::at(Point::new(x, top + (h - height) / 2), width, height);
        let capture = row(left + pad, button, button);
        let edit = row(capture.right + pad, button, button);
        let width = row(edit.right + sep, field_w, field_h);
        let times = row(width.right, times_w, field_h);
        let height = row(times.right, field_w, field_h);
        let again = row(height.right + sep, button, button);
        let cancel = row(again.right + pad, button, button);
        Layout { bounds, capture, edit, width, times, height, again, cancel, dpi }
    }

    pub const fn rect(&self, control: Control) -> Rect {
        match control {
            Control::Capture => self.capture,
            Control::Edit => self.edit,
            Control::Width => self.width,
            Control::Height => self.height,
            Control::Again => self.again,
            Control::Cancel => self.cancel,
        }
    }

    pub fn contains(&self, p: Point) -> bool {
        self.bounds.contains(p)
    }

    /// The control under `p`, if any. The bar between controls is part of
    /// the toolbar but does nothing.
    pub fn control_at(&self, p: Point) -> Option<Control> {
        Control::ALL.into_iter().find(|c| self.rect(*c).contains(p))
    }
}

/// The monitor holding most of `region`; of two holding as much, the first.
pub fn screen_of(region: Rect, screens: &[Screen]) -> Option<Screen> {
    let area = |r: Rect| i64::from(r.width()) * i64::from(r.height());
    let mut best: Option<(i64, Screen)> = None;
    for s in screens {
        let shared = s.rect.intersect(&region).map_or(0, area);
        if shared > 0 && best.is_none_or(|(most, _)| shared > most) {
            best = Some((shared, *s));
        }
    }
    best.map(|(_, s)| s)
}

/// The most digits a size field holds: enough for any desktop.
pub const MAX_DIGITS: usize = 5;

/// A size field being edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub field: Field,
    digits: [u8; MAX_DIGITS],
    len: u8,
    /// The text is still the size the field started with, shown selected:
    /// the next digit replaces it, and Backspace clears it.
    pub fresh: bool,
}

impl Entry {
    /// Start editing `field`, which shows `value`.
    pub fn new(field: Field, value: i32) -> Entry {
        let mut entry = Entry { field, digits: [0; MAX_DIGITS], len: 0, fresh: true };
        for c in value.clamp(0, 99_999).to_string().bytes() {
            entry.push(c - b'0');
        }
        entry
    }

    fn push(&mut self, digit: u8) {
        let len = usize::from(self.len);
        if len < MAX_DIGITS {
            self.digits[len] = digit % 10;
            self.len += 1;
        }
    }

    /// Type a digit. A leading zero is replaced, and digits past
    /// [`MAX_DIGITS`] are ignored.
    pub fn type_digit(&mut self, digit: u8) {
        if self.fresh || (self.len == 1 && self.digits[0] == 0) {
            self.len = 0;
        }
        self.fresh = false;
        self.push(digit);
    }

    pub fn backspace(&mut self) {
        if self.fresh {
            self.len = 0;
        }
        self.fresh = false;
        self.len = self.len.saturating_sub(1);
    }

    pub fn text(&self) -> String {
        self.digits[..usize::from(self.len)].iter().map(|d| char::from(b'0' + d)).collect()
    }

    /// The size typed, or `None` when nothing was typed, or the field is
    /// empty or zero, which leaves the size as it was.
    pub fn value(&self) -> Option<i32> {
        if self.fresh {
            return None;
        }
        let v = self.digits[..usize::from(self.len)].iter().fold(0, |v, d| v * 10 + i32::from(*d));
        (v > 0).then_some(v)
    }
}

/// `region` with `field` set to `value` pixels, keeping its top-left corner,
/// at least one pixel and no further than the edge of `desktop`.
pub fn resize(region: Rect, field: Field, value: i32, desktop: Rect) -> Rect {
    let mut r = region;
    match field {
        Field::Width => r.right = r.left.saturating_add(value.max(1)).min(desktop.right).max(r.left + 1),
        Field::Height => r.bottom = r.top.saturating_add(value.max(1)).min(desktop.bottom).max(r.top + 1),
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sub screen above and left of the main one, at 150 %.
    const LEFT: Screen = Screen { rect: Rect::new(-1920, -200, 0, 880), dpi: 144 };
    const MAIN: Screen = Screen { rect: Rect::new(0, 0, 1920, 1080), dpi: 96 };
    const SCREENS: [Screen; 2] = [LEFT, MAIN];
    const DESKTOP: Rect = Rect::new(-1920, -200, 1920, 1080);

    fn place(region: Rect) -> Layout {
        Layout::place(region, &SCREENS, DESKTOP)
    }

    #[test]
    fn the_toolbar_sits_centred_below_the_region() {
        let region = Rect::new(400, 300, 801, 501);
        let t = place(region);
        assert_eq!(t.dpi, 96);
        assert_eq!(t.bounds.top, 511, "10 px below");
        assert_eq!(t.bounds.height(), 36);
        assert_eq!(t.bounds.width(), 262);
        assert_eq!(t.bounds.left + t.bounds.width() / 2, 600, "centred");
    }

    #[test]
    fn its_parts_are_in_order_inside_it_and_apart() {
        for t in [place(Rect::new(400, 300, 801, 501)), place(Rect::new(-900, 100, -500, 300))] {
            let parts = [t.capture, t.edit, t.width, t.times, t.height, t.again, t.cancel];
            for pair in parts.windows(2) {
                assert!(pair[0].right <= pair[1].left, "{pair:?}");
            }
            for p in parts {
                assert!(t.bounds.encloses(&p), "{p:?}");
                assert!(p.top > t.bounds.top && p.bottom < t.bounds.bottom);
            }
        }
    }

    #[test]
    fn it_goes_above_at_the_bottom_of_the_monitor_and_inside_when_neither_fits() {
        // Ends 30 px above the main monitor's bottom.
        let t = place(Rect::new(400, 600, 801, 1050));
        assert_eq!(t.bounds.bottom, 590, "10 px above");
        // As tall as the monitor: inside, along the bottom.
        let t = place(Rect::new(400, 0, 801, 1080));
        assert_eq!(t.bounds.bottom, 1070);
        assert!(Rect::new(400, 0, 801, 1080).encloses(&t.bounds));
        // Taller than the room above, and nothing below.
        let t = place(Rect::new(400, 20, 801, 1075));
        assert_eq!(t.bounds.bottom, 1065);
    }

    #[test]
    fn it_stays_on_the_monitor_at_its_sides_and_corners() {
        let t = place(Rect::new(1900, 1060, 1920, 1080));
        assert_eq!(t.bounds.right, 1920);
        assert_eq!(t.bounds.bottom, 1050, "above the bottom-right corner");
        let t = place(Rect::new(0, 0, 10, 10));
        assert_eq!(t.bounds.top_left(), Point::new(0, 20));
        // The top-left corner of the whole desktop, at 150 %.
        let t = place(Rect::new(-1920, -200, -1900, -190));
        assert_eq!(t.bounds.top_left(), Point::new(-1920, -175));
    }

    #[test]
    fn it_follows_the_monitor_holding_most_of_the_region() {
        // Mostly on the left monitor, which is at 150 %.
        let region = Rect::new(-600, 100, 100, 300);
        let t = place(region);
        assert_eq!(t.dpi, 144);
        assert_eq!(t.bounds.height(), 54);
        assert_eq!(t.bounds.width(), 393);
        assert!(LEFT.rect.encloses(&t.bounds), "kept on that monitor: {t:?}");
        // Mostly on the main one.
        let t = place(Rect::new(-100, 100, 600, 300));
        assert_eq!(t.dpi, 96);
        assert!(MAIN.rect.encloses(&t.bounds));
        assert_eq!(screen_of(Rect::new(-100, 900, -50, 950), &SCREENS), None, "below the left monitor");
        assert_eq!(Layout::place(Rect::new(-100, 900, -50, 950), &SCREENS, DESKTOP).dpi, 96);
    }

    #[test]
    fn a_point_finds_its_control() {
        let t = place(Rect::new(400, 300, 801, 501));
        for c in Control::ALL {
            let r = t.rect(c);
            assert_eq!(t.control_at(r.top_left()), Some(c));
            assert_eq!(t.control_at(Point::new(r.right - 1, r.bottom - 1)), Some(c));
        }
        assert!(t.contains(t.bounds.top_left()));
        assert_eq!(t.control_at(t.bounds.top_left()), None, "the bar itself");
        assert_eq!(t.control_at(t.times.top_left()), None, "the ×");
        assert!(!t.contains(Point::new(t.bounds.right, t.bounds.top)));
    }

    fn typed(start: i32, keys: &str) -> Entry {
        let mut e = Entry::new(Field::Width, start);
        for k in keys.bytes() {
            if k == b'<' { e.backspace() } else { e.type_digit(k - b'0') }
        }
        e
    }

    #[test]
    fn typing_replaces_the_size_then_adds_digits() {
        let e = Entry::new(Field::Height, 401);
        assert_eq!((e.text(), e.fresh, e.value()), ("401".into(), true, None), "nothing typed yet");
        assert_eq!(typed(401, "25").text(), "25");
        assert_eq!(typed(401, "25").value(), Some(25));
        assert_eq!(typed(401, "123456").text(), "12345", "five digits at most");
        assert_eq!(typed(401, "007").text(), "7", "no leading zeros");
    }

    #[test]
    fn backspace_clears_the_size_then_deletes_digits() {
        assert_eq!(typed(401, "<").text(), "");
        assert_eq!(typed(401, "<").value(), None, "empty keeps the size");
        assert_eq!(typed(401, "12<").text(), "1");
        assert_eq!(typed(401, "1<<<").text(), "");
        assert_eq!(typed(401, "0").value(), None, "zero keeps the size");
        assert_eq!(Entry::new(Field::Width, 250_000).text(), "99999");
    }

    #[test]
    fn resizing_keeps_the_top_left_corner_and_stays_on_the_desktop() {
        let r = Rect::new(-300, 100, -100, 200);
        assert_eq!(resize(r, Field::Width, 50, DESKTOP), Rect::new(-300, 100, -250, 200));
        assert_eq!(resize(r, Field::Height, 1000, DESKTOP), Rect::new(-300, 100, -100, 1080));
        assert_eq!(resize(r, Field::Width, 99_999, DESKTOP), Rect::new(-300, 100, 1920, 200));
        assert_eq!(resize(r, Field::Width, 0, DESKTOP), Rect::new(-300, 100, -299, 200));
        assert_eq!(Field::Width.of(r), 200);
        assert_eq!(Field::Height.of(r), 100);
    }
}
