//! Bitmaps as the Windows clipboard holds them (`CF_DIB` and `CF_DIBV5`).

use crate::image::{Image, OPAQUE};

/// `BITMAPINFOHEADER`, the shortest header still in use.
const SHORT: usize = 40;
/// The first header with colour masks in it, and with one for alpha.
const WITH_MASKS: usize = 52;
const WITH_ALPHA: usize = 56;
/// `BITMAPV4HEADER` and longer, which `CF_DIBV5` uses.
const LONG: usize = 108;
const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;
const BI_ALPHABITFIELDS: u32 = 6;

/// The image as a `CF_DIB` clipboard payload: a `BITMAPINFOHEADER` followed by
/// bottom-up 32-bit rows. Use white behind transparent pictures for legacy readers.
pub fn write(image: &Image) -> Vec<u8> {
    let size = image.pixels().len() * 4;
    let mut out = Vec::with_capacity(SHORT + size);
    out.extend_from_slice(&u32::try_from(SHORT).unwrap_or(0).to_le_bytes());
    out.extend_from_slice(&image.width().to_le_bytes());
    // A positive height means bottom-up rows, which every reader accepts.
    out.extend_from_slice(&image.height().to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
    out.extend_from_slice(&BI_RGB.to_le_bytes());
    out.extend_from_slice(&u32::try_from(size).unwrap_or(u32::MAX).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]); // resolution and palette: unused
    for row in image.pixels().chunks_exact(usize::try_from(image.width()).unwrap_or(1)).rev() {
        for p in row {
            out.extend_from_slice(&crate::image::on_white(*p).to_le_bytes());
        }
    }
    out
}

/// One colour's bits in a pixel.
#[derive(Clone, Copy)]
struct Mask(u32);

impl Mask {
    /// The colour in `pixel`, from 0 to 255.
    fn of(self, pixel: u32) -> u32 {
        if self.0 == 0 {
            return 0;
        }
        let shift = self.0.trailing_zeros();
        let (value, most) = (u64::from((pixel & self.0) >> shift), u64::from(self.0 >> shift));
        u32::try_from((value * 255 + most / 2) / most).unwrap_or(255)
    }
}

/// Read a `CF_DIB` or `CF_DIBV5` payload. `None` for anything damaged or in a
/// form screenshots never have, such as run-length encoding.
pub fn read(bytes: &[u8]) -> Option<Image> {
    let u32_at = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let u16_at = |at: usize| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    let header = usize::try_from(u32_at(0)?).ok()?;
    if !(SHORT..=1024).contains(&header) {
        return None;
    }
    let (width, height) = (u32_at(4)?.cast_signed(), u32_at(8)?.cast_signed());
    let (bits, compression, used) = (u16_at(14)?, u32_at(16)?, u32_at(32)?);
    let top_down = height < 0;
    let (columns, rows) = (usize::try_from(width).ok()?, usize::try_from(height.unsigned_abs()).ok()?);
    let side = 1..=usize::from(u16::MAX);
    if !side.contains(&columns) || !side.contains(&rows) || !matches!(bits, 1 | 4 | 8 | 16 | 24 | 32) {
        return None;
    }

    // Masks in the header or after a short one, then the palette.
    let mut start = header;
    let mut masks = if bits == 16 { [0x7C00, 0x03E0, 0x001F, 0] } else { [0x00FF_0000, 0xFF00, 0xFF, 0] };
    match compression {
        BI_RGB => {}
        BI_BITFIELDS | BI_ALPHABITFIELDS if matches!(bits, 16 | 32) => {
            for (i, mask) in masks[..3].iter_mut().enumerate() {
                *mask = u32_at(SHORT + 4 * i)?;
            }
            if header < WITH_MASKS {
                start += if compression == BI_ALPHABITFIELDS { 16 } else { 12 };
            }
        }
        _ => return None,
    }
    if bits == 32 && header >= WITH_ALPHA {
        masks[3] = u32_at(WITH_MASKS)?;
    }
    let palette = match (bits, usize::try_from(used).ok()?) {
        (1..=8, 0) => 1 << bits,
        (_, n) if n <= 256 => n,
        _ => return None,
    };
    let colors = bytes.get(start..start + palette * 4)?;
    start += palette * 4;
    let stride = (columns * usize::from(bits)).div_ceil(32) * 4;
    // Some programs repeat the masks after a long header, where they do not
    // belong.
    let repeated = header >= LONG && compression == BI_BITFIELDS && bytes.len() >= start + 12 + stride * rows;
    if repeated && bytes.get(start..start + 12) == bytes.get(SHORT..SHORT + 12) {
        start += 12;
    }
    let data = bytes.get(start..start + stride * rows)?;

    let [red, green, blue, alpha] = masks.map(Mask);
    let little_endian = |bytes: &[u8]| bytes.iter().rev().fold(0, |v, b| v << 8 | u32::from(*b));
    let pixel = |row: &[u8], x: usize| -> u32 {
        let whole = |n: usize| little_endian(&row[x * n..(x + 1) * n]);
        match bits {
            32 => whole(4),
            24 => whole(3),
            16 => whole(2),
            _ => {
                let per = 8 / usize::from(bits);
                let shift = 8 - usize::from(bits) * (x % per + 1);
                let index = usize::from(row[x / per] >> shift) & ((1 << bits) - 1);
                // An index past the palette is black.
                colors.get(index * 4..index * 4 + 3).map_or(0, little_endian)
            }
        }
    };
    let mut raw = Vec::with_capacity(columns * rows);
    for y in 0..rows {
        let y = if top_down { y } else { rows - 1 - y };
        let row = &data[y * stride..(y + 1) * stride];
        raw.extend((0..columns).map(|x| pixel(row, x)));
    }
    // Many programs promise alpha and leave it at zero.
    let see_through = alpha.0 != 0 && raw.iter().any(|p| p & alpha.0 != 0);
    let finish = |p: u32| {
        let a = if see_through { alpha.of(p) } else { 255 };
        let of = |m: Mask| (m.of(p) * a + 127) / 255;
        a << 24 | of(red) << 16 | of(green) << 8 | of(blue)
    };
    let plain = masks == [0x00FF_0000, 0xFF00, 0xFF, 0] || (masks[..3] == [0x00FF_0000, 0xFF00, 0xFF] && !see_through);
    let px = raw.into_iter().map(|p| if plain { p | OPAQUE } else { finish(p) }).collect();
    Image::from_pixels(width, height.checked_abs()?, px)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::tests::image;

    /// A header of `size` bytes with the given fields, and what follows it.
    fn dib(size: u32, (w, h): (i32, i32), bits: u16, compression: u32, masks: &[u32], rest: &[u8]) -> Vec<u8> {
        let mut d = Vec::new();
        for v in [size, w.cast_unsigned(), h.cast_unsigned(), u32::from(bits) << 16 | 1, compression, 0, 0, 0, 0, 0] {
            d.extend(v.to_le_bytes());
        }
        d.extend(masks.iter().flat_map(|m| m.to_le_bytes()));
        d.resize(usize::try_from(size).expect("small").max(d.len()), 0);
        d.extend(rest);
        d
    }

    #[test]
    fn opaque_fallback_composites_on_white() {
        let bytes = write(&image(2, 1, &[0, 0x8080_0000]));
        assert_eq!(read(&bytes), Some(image(2, 1, &[0xFFFF_FFFF, 0xFFFF_7F7F])));
    }

    #[test]
    fn written_bitmaps_are_bottom_up_with_opaque_alpha() {
        let d = write(&image(2, 2, &[0xFF00_0001, 0xFF00_0002, 0xFF00_0003, 0xFF00_0004]));
        assert_eq!(d.len(), 40 + 16);
        assert_eq!(&d[0..4], &40u32.to_le_bytes());
        assert_eq!(&d[4..8], &2i32.to_le_bytes());
        assert_eq!(&d[8..12], &2i32.to_le_bytes(), "positive height: bottom-up");
        assert_eq!(&d[14..16], &32u16.to_le_bytes());
        assert_eq!(&d[20..24], &16u32.to_le_bytes());
        let px: Vec<u32> =
            d[40..].chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().expect("4 bytes"))).collect();
        assert_eq!(px, vec![0xFF00_0003, 0xFF00_0004, 0xFF00_0001, 0xFF00_0002]);
        assert_eq!(read(&d), Some(image(2, 2, &[0xFF00_0001, 0xFF00_0002, 0xFF00_0003, 0xFF00_0004])));
    }

    #[test]
    fn rows_of_24_bits_are_padded_and_may_run_top_down() {
        // One pixel of 3 bytes and one of padding in each row.
        let rows = [0x56, 0x34, 0x12, 0, 0x03, 0x02, 0x01, 0];
        assert_eq!(read(&dib(40, (1, 2), 24, 0, &[], &rows)), Some(image(1, 2, &[0xFF01_0203, 0xFF12_3456])));
        assert_eq!(read(&dib(40, (1, -2), 24, 0, &[], &rows)), Some(image(1, 2, &[0xFF12_3456, 0xFF01_0203])));
    }

    #[test]
    fn masks_stand_after_a_short_header_and_inside_a_long_one() {
        let rgb = [0xFF, 0xFF00, 0x00FF_0000];
        let pixel = [0x12, 0x34, 0x56, 0];
        let want = Some(image(1, 1, &[0xFF12_3456]));
        assert_eq!(read(&dib(40, (1, 1), 32, 3, &rgb, &pixel)), want);
        assert_eq!(read(&dib(124, (1, 1), 32, 3, &rgb, &pixel)), want);
        // Repeated after the long header by some programs.
        let repeated: Vec<u8> = rgb.iter().flat_map(|m| m.to_le_bytes()).chain(pixel).collect();
        assert_eq!(read(&dib(124, (1, 1), 32, 3, &rgb, &repeated)), want);
        // Five bits of red at their most are full red.
        assert_eq!(
            read(&dib(40, (1, 1), 16, 3, &[0xF800, 0x07E0, 0x001F], &[0x00, 0xF8, 0, 0])),
            Some(image(1, 1, &[0xFFFF_0000]))
        );
    }

    #[test]
    fn alpha_counts_only_when_some_pixel_has_it() {
        let masks = [0x00FF_0000, 0xFF00, 0xFF, 0xFF00_0000];
        let clear = [0x56, 0x34, 0x12, 0];
        assert_eq!(read(&dib(124, (1, 1), 32, 3, &masks, &clear)), Some(image(1, 1, &[0xFF12_3456])));
        let half = [0, 0, 0xFF, 0x80, 0, 0, 0xFF, 0];
        assert_eq!(read(&dib(124, (2, 1), 32, 3, &masks, &half)), Some(image(2, 1, &[0x8080_0000, 0])));
        // A short header promises none, whatever the fourth byte holds.
        assert_eq!(read(&dib(40, (2, 1), 32, 0, &[], &half)), Some(image(2, 1, &[0xFFFF_0000, 0xFFFF_0000])));
    }

    #[test]
    fn palettes_are_followed() {
        let mut rest: Vec<u8> = vec![0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0];
        rest.extend([0b0100_0000, 0, 0, 0]);
        assert_eq!(
            read(&dib(40, (3, 1), 1, 0, &[], &rest)),
            Some(image(3, 1, &[0xFF00_0000, 0xFFFF_FFFF, 0xFF00_0000]))
        );
    }

    #[test]
    fn damaged_bitmaps_are_refused() {
        let good = write(&image(2, 2, &[1, 2, 3, 4]));
        for cut in [0, 3, 39, 40, good.len() - 1] {
            assert_eq!(read(&good[..cut]), None, "{cut} bytes");
        }
        assert_eq!(read(&dib(40, (0, 1), 32, 0, &[], &[0; 4])), None);
        assert_eq!(read(&dib(40, (1, i32::MIN), 32, 0, &[], &[0; 4])), None);
        assert_eq!(read(&dib(40, (i32::MAX, i32::MAX), 32, 0, &[], &[0; 4])), None);
        assert_eq!(read(&dib(40, (8, 1), 8, 1, &[], &[0; 2000])), None, "run-length encoded");
        assert_eq!(read(&[0xFF; 60]), None);
    }
}
