//! Pixel buffers and the drawing the overlay needs, done in plain memory.
//!
//! A pixel is a `u32` holding premultiplied `0xAARRGGBB`, which in memory is
//! the BGRA byte order of a 32-bit Windows DIB. Rows run top to bottom.

use crate::geom::{Point, Rect};

pub const OPAQUE: u32 = 0xFF00_0000;
pub const BLACK: u32 = OPAQUE;
pub const TRANSPARENT: u32 = 0;

/// How much of the screen shows through the dimmed area: 60 %, the same in
/// both modes.
const DIM_KEEP: u32 = 153;
/// Black at 40 %, premultiplied: the dimmed area in live mode, where the
/// overlay is drawn over the moving screen.
pub const LIVE_DIM: u32 = (255 - DIM_KEEP) << 24;

/// Composite a premultiplied pixel for formats without transparency.
pub fn on_white(pixel: u32) -> u32 {
    let [b, g, r, a] = pixel.to_le_bytes();
    let add = |v: u8| v.saturating_add(255 - a);
    u32::from_le_bytes([add(b), add(g), add(r), 255])
}

/// An owned picture: a screen copy, a pasted or opened image, or a drawn one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    width: i32,
    height: i32,
    px: Vec<u32>,
}

impl Image {
    /// An image from top-down pixels. Returns `None` when the sizes disagree or
    /// either side is not positive.
    pub fn from_pixels(width: i32, height: i32, px: Vec<u32>) -> Option<Image> {
        (width > 0 && height > 0 && len(width, height) == px.len()).then_some(Image { width, height, px })
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn pixels(&self) -> &[u32] {
        &self.px
    }

    pub fn pixels_mut(&mut self) -> &mut [u32] {
        &mut self.px
    }

    /// Extend a scrolling picture at its lower edge. Replace the lower
    /// half of the overlap to leave fixed headers and footers at the ends.
    pub(crate) fn append_rows(&mut self, frame: &Image, distance: i32) {
        debug_assert_eq!(self.width, frame.width);
        let skip = (frame.height - distance) / 2;
        self.height += distance;
        self.px.truncate(len(self.width, self.height - frame.height + skip));
        self.px.extend_from_slice(&frame.px[len(frame.width, skip)..]);
    }

    /// Make every pixel opaque. Screen copies leave alpha undefined.
    pub fn make_opaque(&mut self) {
        for p in &mut self.px {
            *p |= OPAQUE;
        }
    }

    /// Cut out `area`, given in the coordinates where this image's top-left
    /// pixel is `origin`. Pixels outside the image come out opaque black.
    /// Returns `None` for an empty area.
    pub fn crop(&self, origin: Point, area: Rect) -> Option<Image> {
        if area.is_empty() {
            return None;
        }
        let (width, height) = (area.width(), area.height());
        let mut out = vec![BLACK; len(width, height)];
        Canvas::new(&mut out, width, height)?.draw(self, Point::new(origin.x - area.left, origin.y - area.top));
        Image::from_pixels(width, height, out)
    }

    fn index(&self, x: i32, y: i32) -> usize {
        to_usize(y) * to_usize(self.width) + to_usize(x)
    }
}

/// The opaque screen colour dimmed by the same amount as [`LIVE_DIM`].
pub fn dim(p: u32) -> u32 {
    let channel = |shift: u32| ((((p >> shift) & 0xFF) * DIM_KEEP + 127) / 255) << shift;
    OPAQUE | channel(16) | channel(8) | channel(0)
}

/// What the overlay shows under its marks.
#[derive(Clone, Copy, Debug)]
pub enum Backdrop<'a> {
    /// The moving screen shows through: dimmed outside the selection, clear
    /// inside it.
    Live,
    /// A picture taken when the capture started, the same size as the canvas:
    /// dimmed outside the selection, as it was inside it.
    Frozen(&'a Image),
}

/// A borrowed pixel buffer to draw on, such as the overlay's surface. All
/// rectangles are in canvas coordinates, with `(0, 0)` the top-left pixel, and
/// are clipped to the canvas.
pub struct Canvas<'a> {
    px: &'a mut [u32],
    width: i32,
    height: i32,
}

impl<'a> Canvas<'a> {
    /// Returns `None` when `px` does not hold exactly `width * height` pixels.
    pub fn new(px: &'a mut [u32], width: i32, height: i32) -> Option<Canvas<'a>> {
        (width > 0 && height > 0 && px.len() == len(width, height)).then_some(Canvas { px, width, height })
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    pub fn fill(&mut self, r: Rect, color: u32) {
        let Some(r) = r.intersect(&self.bounds()) else { return };
        for y in r.top..r.bottom {
            let row = self.row(r, y);
            self.px[row].fill(color);
        }
    }

    /// Fill a rounded rectangle, leaving the backdrop outside its corners intact.
    pub fn fill_rounded(&mut self, r: Rect, radius: i32, color: u32) {
        let radius = radius.min(r.width() / 2).min(r.height() / 2).max(0);
        self.fill(Rect::new(r.left, r.top + radius, r.right, r.bottom - radius), color);
        for i in 0..radius {
            // Sample the arc at the centre of each pixel row in half-pixel units.
            let dy = 2 * (radius - i) - 1;
            let inset = radius - ((4 * radius * radius - dy * dy).isqrt() + 1) / 2;
            for y in [r.top + i, r.bottom - i - 1] {
                self.fill(Rect::new(r.left + inset, y, r.right - inset, y + 1), color);
            }
        }
    }

    /// Fill `r` with dashes of `a` and `b` in turn, each `dash` pixels long
    /// along any row or column. The pattern is fixed to the canvas, so
    /// repainting part of a dashed line continues it seamlessly.
    pub fn fill_dashed(&mut self, r: Rect, dash: i32, a: u32, b: u32) {
        let Some(r) = r.intersect(&self.bounds()) else { return };
        for y in r.top..r.bottom {
            let row = self.row(r, y);
            for (x, p) in (r.left..).zip(&mut self.px[row]) {
                *p = if ((x + y) / dash) % 2 == 0 { a } else { b };
            }
        }
    }

    /// Force alpha to opaque inside `r`. GDI text leaves alpha at zero.
    pub fn make_opaque(&mut self, r: Rect) {
        let Some(r) = r.intersect(&self.bounds()) else { return };
        for y in r.top..r.bottom {
            let row = self.row(r, y);
            for p in &mut self.px[row] {
                *p |= OPAQUE;
            }
        }
    }

    /// Repaint `r` with the backdrop alone: dimmed, except inside `selection`.
    pub fn paint_backdrop(&mut self, r: Rect, backdrop: Backdrop<'_>, selection: Option<Rect>) {
        let Some(r) = r.intersect(&self.bounds()) else { return };
        let clear = selection.and_then(|s| s.intersect(&r)).unwrap_or_default();
        let Backdrop::Frozen(picture) = backdrop else {
            self.fill(r, LIVE_DIM);
            self.fill(clear, TRANSPARENT);
            return;
        };
        for y in r.top..r.bottom {
            let row = self.row(r, y);
            for (dst, src) in self.px[row.clone()].iter_mut().zip(&picture.px[row]) {
                *dst = dim(*src);
            }
        }
        for y in clear.top..clear.bottom {
            let row = self.row(clear, y);
            self.px[row.clone()].copy_from_slice(&picture.px[row]);
        }
    }

    /// Draw `source` enlarged `zoom` times with its top-left corner at `at`.
    pub fn magnify(&mut self, source: &Image, at: Point, zoom: i32) {
        for sy in 0..source.height {
            for sx in 0..source.width {
                let cell = Rect::at(Point::new(at.x + sx * zoom, at.y + sy * zoom), zoom, zoom);
                self.fill(cell, source.px[source.index(sx, sy)] | OPAQUE);
            }
        }
    }

    /// Copy `image` with its top-left corner at `at`, as far as it fits.
    pub fn draw(&mut self, image: &Image, at: Point) {
        let place = Rect::at(at, image.width, image.height);
        let Some(shared) = place.intersect(&self.bounds()) else { return };
        for y in shared.top..shared.bottom {
            let src = image.index(shared.left - at.x, y - at.y);
            let row = self.row(shared, y);
            self.px[row.clone()].copy_from_slice(&image.px[src..src + row.len()]);
        }
    }

    /// A rectangle outline `thickness` pixels wide, drawn inside `r`.
    pub fn outline(&mut self, r: Rect, thickness: i32, color: u32) {
        for side in r.subtract(&r.inflate(-thickness)) {
            self.fill(side, color);
        }
    }

    /// The pixels of row `y` within the horizontal span of `r`, which must
    /// already be clipped to the canvas.
    fn row(&self, r: Rect, y: i32) -> std::ops::Range<usize> {
        let start = to_usize(y) * to_usize(self.width);
        start + to_usize(r.left)..start + to_usize(r.right)
    }
}

/// Callers clip to the image first, so a negative value is a bug in this file.
fn to_usize(v: i32) -> usize {
    usize::try_from(v).expect("pixel index is never negative after clipping")
}

fn len(width: i32, height: i32) -> usize {
    to_usize(width) * to_usize(height)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn image(width: i32, height: i32, px: &[u32]) -> Image {
        Image::from_pixels(width, height, px.to_vec()).expect("test sizes match")
    }

    #[test]
    fn from_pixels_rejects_mismatched_sizes() {
        assert!(Image::from_pixels(2, 2, vec![0; 3]).is_none());
        assert!(Image::from_pixels(0, 0, Vec::new()).is_none());
        assert!(Image::from_pixels(-1, -4, vec![0; 4]).is_none());
    }

    #[test]
    fn crop_uses_desktop_coordinates_and_pads_outside_with_black() {
        // A 3 x 2 picture of a desktop whose top-left pixel is (-2, -1).
        let pic = image(3, 2, &[1, 2, 3, 4, 5, 6]);
        let origin = Point::new(-2, -1);
        assert_eq!(pic.crop(origin, Rect::new(-1, -1, 1, 1)), Some(image(2, 2, &[2, 3, 5, 6])));
        assert_eq!(pic.crop(origin, Rect::new(0, 0, 2, 2)), Some(image(2, 2, &[6, BLACK, BLACK, BLACK])));
        assert_eq!(pic.crop(origin, Rect::new(10, 10, 11, 11)), Some(image(1, 1, &[BLACK])));
        assert_eq!(pic.crop(origin, Rect::new(0, 0, 0, 5)), None);
    }

    #[test]
    fn dim_matches_the_live_overlay() {
        assert_eq!(dim(0x00FF_FFFF), 0xFF99_9999);
        assert_eq!(dim(0xFF00_0000), 0xFF00_0000);
        assert_eq!(dim(0x1280_4020), 0xFF4D_2613);
        // Live: 40 % black over white leaves 60 % of 255, which is 153 (0x99).
        assert_eq!(LIVE_DIM >> 24, 102);
    }

    #[test]
    fn fill_clips_to_the_canvas() {
        let mut px = vec![0; 4 * 3];
        let mut c = Canvas::new(&mut px, 4, 3).expect("sizes match");
        c.fill(Rect::new(-5, 1, 2, 10), 7);
        assert_eq!(px, vec![0, 0, 0, 0, 7, 7, 0, 0, 7, 7, 0, 0]);
    }

    #[test]
    fn rounded_fill_leaves_the_corners_and_clips_at_the_canvas_edge() {
        let mut px = [0; 20];
        let mut canvas = Canvas::new(&mut px, 4, 5).expect("sizes match");
        canvas.fill_rounded(Rect::new(-1, 0, 4, 5), 2, 1);
        assert_eq!(px, [1, 1, 1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0]);
    }

    #[test]
    fn live_backdrop_is_dim_with_a_clear_selection() {
        let mut px = vec![9; 4 * 2];
        let mut c = Canvas::new(&mut px, 4, 2).expect("sizes match");
        c.paint_backdrop(Rect::new(0, 0, 3, 2), Backdrop::Live, Some(Rect::new(1, 1, 9, 9)));
        assert_eq!(px, vec![LIVE_DIM, LIVE_DIM, LIVE_DIM, 9, LIVE_DIM, TRANSPARENT, TRANSPARENT, 9]);
    }

    #[test]
    fn frozen_backdrop_dims_outside_and_keeps_the_selection() {
        let pic = image(2, 2, &[0xFF64_6464, 0x00FF_FFFF, 0xFF00_0000, 0xFF0A_0A0A]);
        let mut px = vec![0; 4];
        let mut c = Canvas::new(&mut px, 2, 2).expect("sizes match");
        c.paint_backdrop(c.bounds(), Backdrop::Frozen(&pic), Some(Rect::new(1, 0, 2, 1)));
        assert_eq!(px, vec![dim(0xFF64_6464), 0x00FF_FFFF, 0xFF00_0000, dim(0xFF0A_0A0A)]);
    }

    #[test]
    fn magnify_enlarges_each_pixel_into_an_opaque_square() {
        let src = image(2, 1, &[0x0000_0001, 0xFF00_0002]);
        let mut px = vec![0; 5 * 2];
        let mut c = Canvas::new(&mut px, 5, 2).expect("sizes match");
        c.magnify(&src, Point::new(1, 0), 2);
        let a = 0xFF00_0001;
        let b = 0xFF00_0002;
        assert_eq!(px, vec![0, a, a, b, b, 0, a, a, b, b]);
    }

    #[test]
    fn outline_draws_only_the_edges() {
        let mut px = vec![0; 3 * 3];
        let mut c = Canvas::new(&mut px, 3, 3).expect("sizes match");
        c.outline(c.bounds(), 1, 1);
        assert_eq!(px, vec![1, 1, 1, 1, 0, 1, 1, 1, 1]);
    }

    #[test]
    fn dashes_alternate_along_rows_and_columns_and_continue_when_repainted() {
        let mut px = vec![0; 6 * 2];
        let mut c = Canvas::new(&mut px, 6, 2).expect("sizes match");
        c.fill_dashed(c.bounds(), 2, 1, 2);
        let whole = px.clone();
        assert_eq!(whole, vec![1, 1, 2, 2, 1, 1, 1, 2, 2, 1, 1, 2]);
        let mut c = Canvas::new(&mut px, 6, 2).expect("sizes match");
        c.fill(c.bounds(), 0);
        c.fill_dashed(Rect::new(0, 0, 3, 2), 2, 1, 2);
        c.fill_dashed(Rect::new(3, 0, 9, 2), 2, 1, 2);
        assert_eq!(px, whole, "in two parts, clipped to the canvas");
    }

    #[test]
    fn an_image_is_drawn_as_far_as_it_fits() {
        let mut px = vec![0; 9];
        let mut c = Canvas::new(&mut px, 3, 3).expect("sizes match");
        c.draw(&image(2, 2, &[1, 2, 3, 4]), Point::new(2, -1));
        c.draw(&image(2, 2, &[5, 6, 7, 8]), Point::new(0, 1));
        c.draw(&image(2, 2, &[9; 4]), Point::new(3, 3));
        assert_eq!(px, vec![0, 0, 3, 5, 6, 0, 7, 8, 0]);
    }
}
