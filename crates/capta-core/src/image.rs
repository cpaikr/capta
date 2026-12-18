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

/// An owned picture of part of the desktop.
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
        (width > 0 && height > 0 && usize::try_from(width).ok()? * usize::try_from(height).ok()? == px.len())
            .then_some(Image { width, height, px })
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
        let mut out = vec![BLACK; len(area.width(), area.height())];
        let own = Rect::at(origin, self.width, self.height);
        if let Some(shared) = own.intersect(&area) {
            let w = to_usize(shared.width());
            for y in shared.top..shared.bottom {
                let src = self.index(shared.left - origin.x, y - origin.y);
                let dst = to_usize(y - area.top) * to_usize(area.width()) + to_usize(shared.left - area.left);
                out[dst..dst + w].copy_from_slice(&self.px[src..src + w]);
            }
        }
        Image::from_pixels(area.width(), area.height(), out)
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

    /// Fill `r` with dashes of `a` and `b` in turn, each `dash` pixels long
    /// along any row or column. The pattern is fixed to the canvas, so
    /// repainting part of a dashed line continues it seamlessly.
    pub fn fill_dashed(&mut self, r: Rect, dash: i32, a: u32, b: u32) {
        let Some(r) = r.intersect(&self.bounds()) else { return };
        let dash = dash.max(1);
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
        if let Backdrop::Frozen(picture) = backdrop
            && (picture.width != self.width || picture.height != self.height)
        {
            // A wrong-sized picture would show the wrong pixels. Show none.
            self.fill(r, LIVE_DIM);
            return;
        }
        let clear = selection.and_then(|s| s.intersect(&r));
        for y in r.top..r.bottom {
            let row = self.row(r, y);
            match backdrop {
                Backdrop::Live => self.px[row].fill(LIVE_DIM),
                Backdrop::Frozen(picture) => {
                    for (dst, src) in self.px[row.clone()].iter_mut().zip(&picture.px[row]) {
                        *dst = dim(*src);
                    }
                }
            }
            if let Some(c) = clear.filter(|c| (c.top..c.bottom).contains(&y)) {
                let row = self.row(c, y);
                match backdrop {
                    Backdrop::Live => self.px[row].fill(TRANSPARENT),
                    Backdrop::Frozen(picture) => self.px[row.clone()].copy_from_slice(&picture.px[row]),
                }
            }
        }
    }

    /// Draw `source` enlarged `zoom` times with its top-left corner at `at`.
    pub fn magnify(&mut self, source: &Image, at: Point, zoom: i32) {
        let zoom = zoom.max(1);
        for sy in 0..source.height {
            for sx in 0..source.width {
                let cell = Rect::at(Point::new(at.x + sx * zoom, at.y + sy * zoom), zoom, zoom);
                self.fill(cell, source.px[source.index(sx, sy)] | OPAQUE);
            }
        }
    }

    /// A rectangle outline `thickness` pixels wide, drawn inside `r`.
    pub fn outline(&mut self, r: Rect, thickness: i32, color: u32) {
        let t = thickness.max(1);
        self.fill(Rect::new(r.left, r.top, r.right, r.top + t), color);
        self.fill(Rect::new(r.left, r.bottom - t, r.right, r.bottom), color);
        self.fill(Rect::new(r.left, r.top + t, r.left + t, r.bottom - t), color);
        self.fill(Rect::new(r.right - t, r.top + t, r.right, r.bottom - t), color);
    }

    /// The pixels of row `y` within the horizontal span of `r`, which must
    /// already be clipped to the canvas.
    fn row(&self, r: Rect, y: i32) -> std::ops::Range<usize> {
        let start = to_usize(y) * to_usize(self.width);
        start + to_usize(r.left)..start + to_usize(r.right)
    }
}

/// The image as a `CF_DIB` clipboard payload: a `BITMAPINFOHEADER` followed by
/// bottom-up 32-bit rows. Alpha is forced opaque, because some programs treat
/// zero alpha as transparent.
pub fn dib_bytes(image: &Image) -> Vec<u8> {
    const HEADER: u32 = 40;
    let size = u32::try_from(image.px.len() * 4).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(HEADER as usize + image.px.len() * 4);
    out.extend_from_slice(&HEADER.to_le_bytes());
    out.extend_from_slice(&image.width.to_le_bytes());
    // A positive height means bottom-up rows, which every reader accepts.
    out.extend_from_slice(&image.height.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&[0u8; 16]); // resolution and palette: unused
    for row in image.px.chunks_exact(to_usize(image.width)).rev() {
        for p in row {
            out.extend_from_slice(&(p | OPAQUE).to_le_bytes());
        }
    }
    out
}

/// Callers clip to the image first, so a negative value is a bug in this file.
fn to_usize(v: i32) -> usize {
    usize::try_from(v).expect("pixel index is never negative after clipping")
}

fn len(width: i32, height: i32) -> usize {
    to_usize(width) * to_usize(height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: i32, height: i32, px: &[u32]) -> Image {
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
    fn a_wrong_sized_frozen_picture_is_never_shown() {
        let pic = image(1, 1, &[0xFFFF_FFFF]);
        let mut px = vec![0; 4];
        let mut c = Canvas::new(&mut px, 2, 2).expect("sizes match");
        c.paint_backdrop(c.bounds(), Backdrop::Frozen(&pic), None);
        assert_eq!(px, vec![LIVE_DIM; 4]);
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
    fn dib_is_bottom_up_with_opaque_alpha() {
        let d = dib_bytes(&image(2, 2, &[1, 2, 3, 4]));
        assert_eq!(d.len(), 40 + 16);
        assert_eq!(&d[0..4], &40u32.to_le_bytes());
        assert_eq!(&d[4..8], &2i32.to_le_bytes());
        assert_eq!(&d[8..12], &2i32.to_le_bytes(), "positive height: bottom-up");
        assert_eq!(&d[14..16], &32u16.to_le_bytes());
        assert_eq!(&d[20..24], &16u32.to_le_bytes());
        let px: Vec<u32> =
            d[40..].chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().expect("4 bytes"))).collect();
        assert_eq!(px, vec![0xFF00_0003, 0xFF00_0004, 0xFF00_0001, 0xFF00_0002]);
    }
}
