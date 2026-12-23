//! Layout of the small preview shown in the corner after a capture.

use crate::geom::{Point, Rect};
use crate::marks::scale;

/// Sizes at 100 % scaling, in pixels.
const ROOM: (i32, i32) = (240, 150);
const PADDING: i32 = 8;
const CAPTION: i32 = 28;
const CLOSE: i32 = 28;
/// Between the preview and the edges of the screen.
const MARGIN: i32 = 16;

/// Where the preview and its parts are. The parts count from its corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// On the desktop, in physical pixels.
    pub bounds: Rect,
    pub picture: Rect,
    pub caption: Rect,
    pub close: Rect,
}

impl Layout {
    /// The bottom-right corner of `work`, a screen without its taskbar.
    pub fn place(work: Rect, dpi: u32, width: i32, height: i32) -> Layout {
        let s = |px: i32| scale(px, dpi);
        let (pad, caption) = (s(PADDING), s(CAPTION));
        let (room_w, room_h) = (s(ROOM.0), s(ROOM.1));
        let (w, h) = (room_w + 2 * pad, room_h + pad + caption);
        let corner = Point::new(work.right - s(MARGIN) - w, work.bottom - s(MARGIN) - h);
        // Never enlarged, so a small capture looks as small as it is.
        let (width, height) = (i64::from(width.max(1)), i64::from(height.max(1)));
        let (rw, rh) = (i64::from(room_w), i64::from(room_h));
        let (pw, ph) = if width <= rw && height <= rh {
            (width, height)
        } else if width * rh > height * rw {
            (rw, (height * rw / width).max(1))
        } else {
            ((width * rh / height).max(1), rh)
        };
        let (pw, ph) = (i32::try_from(pw).unwrap_or(room_w), i32::try_from(ph).unwrap_or(room_h));
        let picture = Rect::at(Point::new(pad + (room_w - pw) / 2, pad + (room_h - ph) / 2), pw, ph);
        let close = Rect::at(Point::new(w - s(CLOSE), h - caption), s(CLOSE), caption);
        let caption = Rect::new(pad, h - caption, close.left, h);
        Layout { bounds: Rect::at(corner, w, h), picture, caption, close }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect::new(-1920, 0, 0, 1040);

    #[test]
    fn it_sits_in_the_corner_of_the_screen_at_its_scale() {
        let plain = Layout::place(WORK, 96, 1920, 1080);
        assert_eq!((plain.bounds.right, plain.bounds.bottom), (-16, 1024));
        assert_eq!((plain.bounds.width(), plain.bounds.height()), (256, 186));
        let large = Layout::place(WORK, 144, 1920, 1080);
        assert_eq!((large.bounds.right, large.bounds.width()), (-24, 384));
    }

    #[test]
    fn the_picture_keeps_its_shape_and_the_parts_stay_apart() {
        for (w, h) in [(1920, 1080), (300, 4000), (5000, 20), (30, 20), (0, 0)] {
            let l = Layout::place(WORK, 120, w, h);
            let all = Rect::new(0, 0, l.bounds.width(), l.bounds.height());
            for part in [l.picture, l.caption, l.close] {
                assert!(all.encloses(&part) && !part.is_empty(), "{w} x {h}: {part:?}");
            }
            assert!(l.picture.bottom <= l.caption.top && l.caption.right <= l.close.left);
        }
        let l = Layout::place(WORK, 96, 1920, 1080);
        assert_eq!((l.picture.width(), l.picture.height()), (240, 135));
        let l = Layout::place(WORK, 96, 30, 20);
        assert_eq!((l.picture.width(), l.picture.height()), (30, 20), "not enlarged");
    }
}
