//! Pure pixel operations on a premultiplied-BGRA buffer (0xAARRGGBB per u32), used
//! for the overlay surface and for clipboard DIB serialisation. Unit-tested.

use crate::geom::Rect;

/// Black at ~35% opacity, premultiplied.
pub const DIM: u32 = 0x5A00_0000;
/// Fully transparent: the undimmed hole over the selected element.
pub const CLEAR: u32 = 0x0000_0000;
/// Opaque orange border.
pub const BORDER: u32 = 0xFFFF_8C00;
/// Opaque near-black label background.
pub const LABEL_BG: u32 = 0xFF20_2020;

pub struct Canvas<'a> {
    pub px: &'a mut [u32],
    pub w: i32,
    pub h: i32,
}

impl Canvas<'_> {
    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }

    /// Fill `r` (canvas coordinates, clipped to the canvas) with `color`.
    pub fn fill(&mut self, r: Rect, color: u32) {
        let Some(r) = r.intersect(&self.bounds()) else { return };
        for y in r.top..r.bottom {
            let row = (y * self.w) as usize;
            self.px[row + r.left as usize..row + r.right as usize].fill(color);
        }
    }

    /// Force alpha to opaque inside `r` (GDI text leaves alpha at 0).
    pub fn make_opaque(&mut self, r: Rect) {
        let Some(r) = r.intersect(&self.bounds()) else { return };
        for y in r.top..r.bottom {
            let row = (y * self.w) as usize;
            for p in &mut self.px[row + r.left as usize..row + r.right as usize] {
                *p |= 0xFF00_0000;
            }
        }
    }
}

/// Place a `w`x`h` label just below `target` (or above it, or inside its top edge
/// when there is no room), kept inside `bounds`.
pub fn place_label(target: Rect, w: i32, h: i32, gap: i32, bounds: Rect) -> Rect {
    let top = if target.bottom + gap + h <= bounds.bottom {
        target.bottom + gap
    } else if target.top - gap - h >= bounds.top {
        target.top - gap - h
    } else {
        (target.top + gap).max(bounds.top)
    };
    let left = target.left.clamp(bounds.left, (bounds.right - w).max(bounds.left));
    Rect::new(left, top, left + w, top + h)
}

/// Serialise top-down BGRA pixels as a CF_DIB payload: BITMAPINFOHEADER followed by
/// bottom-up 32bpp BI_RGB rows with alpha forced opaque (most consumers ignore it,
/// some treat 0 as transparent).
pub fn dib_bytes(w: i32, h: i32, px: &[u32]) -> Vec<u8> {
    assert!(w > 0 && h > 0 && px.len() == (w * h) as usize);
    let mut out = Vec::with_capacity(40 + px.len() * 4);
    out.extend_from_slice(&40u32.to_le_bytes()); // biSize
    out.extend_from_slice(&w.to_le_bytes()); // biWidth
    out.extend_from_slice(&h.to_le_bytes()); // biHeight > 0: bottom-up
    out.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    out.extend_from_slice(&((w * h * 4) as u32).to_le_bytes()); // biSizeImage
    out.extend_from_slice(&[0u8; 16]); // ppm x/y, clrUsed, clrImportant
    for row in px.chunks_exact(w as usize).rev() {
        for p in row {
            out.extend_from_slice(&(p | 0xFF00_0000).to_le_bytes());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_clips_to_canvas() {
        let mut buf = vec![DIM; 4 * 3];
        let mut c = Canvas { px: &mut buf, w: 4, h: 3 };
        c.fill(Rect::new(-5, 1, 2, 10), CLEAR);
        #[rustfmt::skip]
        assert_eq!(buf, vec![
            DIM, DIM, DIM, DIM,
            CLEAR, CLEAR, DIM, DIM,
            CLEAR, CLEAR, DIM, DIM,
        ]);
    }

    #[test]
    fn make_opaque_sets_only_alpha() {
        let mut buf = vec![0x0012_3456; 2];
        Canvas { px: &mut buf, w: 2, h: 1 }.make_opaque(Rect::new(1, 0, 2, 1));
        assert_eq!(buf, vec![0x0012_3456, 0xFF12_3456]);
    }

    #[test]
    fn label_goes_below_then_above_then_inside() {
        let b = Rect::new(0, 0, 1000, 500);
        assert_eq!(place_label(Rect::new(10, 10, 100, 100), 50, 20, 4, b), Rect::new(10, 104, 60, 124));
        assert_eq!(place_label(Rect::new(10, 400, 100, 490), 50, 20, 4, b), Rect::new(10, 376, 60, 396));
        assert_eq!(place_label(Rect::new(0, 0, 1000, 500), 50, 20, 4, b), Rect::new(0, 4, 50, 24));
        // Clamped horizontally on the right edge.
        assert_eq!(place_label(Rect::new(980, 10, 1000, 30), 50, 20, 4, b).right, 1000);
    }

    #[test]
    fn dib_is_bottom_up_with_opaque_alpha() {
        // 2x2 top-down: row0 = [1, 2], row1 = [3, 4] (alpha 0).
        let d = dib_bytes(2, 2, &[1, 2, 3, 4]);
        assert_eq!(d.len(), 40 + 16);
        assert_eq!(&d[0..4], &40u32.to_le_bytes());
        assert_eq!(&d[8..12], &2i32.to_le_bytes(), "positive height = bottom-up");
        assert_eq!(&d[14..16], &32u16.to_le_bytes());
        let px: Vec<u32> = d[40..].chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        assert_eq!(px, vec![0xFF00_0003, 0xFF00_0004, 0xFF00_0001, 0xFF00_0002]);
    }
}
