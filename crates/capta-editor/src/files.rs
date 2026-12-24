//! Images in PNG and JPEG files.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Write};
use std::path::Path;
use std::thread;
use std::time::Duration;

use capta_core::image::Image;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader, Limits};

const JPEG_QUALITY: u8 = 92;

/// Read an image the right way up, whatever its name ends in.
pub fn read(path: &Path) -> Result<Image, String> {
    let name = name(path);
    let unreadable = |e: image::ImageError| match e {
        image::ImageError::Unsupported(_) => format!("{name} is not a PNG or JPEG image."),
        image::ImageError::Limits(_) => format!("{name} is too large to open."),
        _ => format!("{name} could not be read as an image."),
    };
    let missing = |e: std::io::Error| format!("{name} could not be opened: {e}");
    let reader = ImageReader::open(path).map_err(missing)?.with_guessed_format().map_err(missing)?;
    decode(reader).map_err(unreadable)?.ok_or_else(|| format!("{name} is empty."))
}

fn decode(reader: ImageReader<BufReader<File>>) -> Result<Option<Image>, image::ImageError> {
    let mut decoder = reader.into_decoder()?;
    // A damaged file can claim any size, and asking for that much memory
    // would end the process.
    let mut limits = Limits::default();
    limits.reserve(decoder.total_bytes())?;
    decoder.set_limits(limits)?;
    let orientation = decoder.orientation()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(orientation);
    let picture = picture.into_rgba8();
    let (width, height) = (i32::try_from(picture.width()), i32::try_from(picture.height()));
    let px = picture.pixels().map(|p| premultiplied(p.0)).collect();
    Ok(width.ok().zip(height.ok()).and_then(|(w, h)| Image::from_pixels(w, h, px)))
}

/// Read a PNG held in memory, such as one from the clipboard.
pub fn from_png(bytes: &[u8]) -> Option<Image> {
    let picture = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?.into_rgba8();
    let px = picture.pixels().map(|p| premultiplied(p.0)).collect();
    Image::from_pixels(i32::try_from(picture.width()).ok()?, i32::try_from(picture.height()).ok()?, px)
}

fn premultiplied([r, g, b, a]: [u8; 4]) -> u32 {
    let a = u32::from(a);
    let of = |c: u8| (u32::from(c) * a + 127) / 255;
    a << 24 | of(r) << 16 | of(g) << 8 | of(b)
}

/// Write `image` as PNG, or as JPEG when the name says so. The old file, if
/// any, stays until the new one is complete.
pub fn write(path: &Path, image: &Image) -> Result<(), String> {
    let jpeg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"));
    // Beside the target, so that taking its place is a rename.
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = Path::new(&part);
    let written = encode(part, image, jpeg).and_then(|()| Ok(replace(part, path)?));
    written.map_err(|e| {
        let _ = fs::remove_file(part);
        format!("{} could not be saved: {e}", name(path))
    })
}

/// Put `part` in the place of `path`. A virus scanner or backup may hold a file
/// that was just written for a moment.
fn replace(part: &Path, path: &Path) -> std::io::Result<()> {
    for _ in 0..10 {
        if fs::rename(part, path).is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(25));
    }
    fs::rename(part, path)
}

/// Whether the name is one of an image that can be opened.
pub fn is_image(path: &Path) -> bool {
    path.extension().is_some_and(|e| ["png", "jpg", "jpeg"].iter().any(|known| e.eq_ignore_ascii_case(known)))
}

fn encode(path: &Path, image: &Image, jpeg: bool) -> Result<(), image::ImageError> {
    let mut out = BufWriter::new(File::create(path)?);
    let size = (image.width().unsigned_abs(), image.height().unsigned_abs());
    if jpeg {
        let px: Vec<u8> = image.pixels().iter().flat_map(|p| straight(*p, true).into_iter().take(3)).collect();
        JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY).write_image(
            &px,
            size.0,
            size.1,
            ExtendedColorType::Rgb8,
        )?;
    } else {
        let opaque = image.pixels().iter().all(|p| p >> 24 == 255);
        let (take, kind) = if opaque { (3, ExtendedColorType::Rgb8) } else { (4, ExtendedColorType::Rgba8) };
        let px: Vec<u8> = image.pixels().iter().flat_map(|p| straight(*p, false).into_iter().take(take)).collect();
        PngEncoder::new(&mut out).write_image(&px, size.0, size.1, kind)?;
    }
    out.flush()?;
    out.get_ref().sync_all()?;
    Ok(())
}

/// Red, green, blue and alpha of a premultiplied pixel, over white if asked.
fn straight(pixel: u32, over_white: bool) -> [u8; 4] {
    let [b, g, r, a] = pixel.to_le_bytes();
    if over_white {
        let on = |c: u8| c.saturating_add(255 - a);
        return [on(r), on(g), on(b), 255];
    }
    let of = |c: u8| match a {
        0 => 0,
        _ => u8::try_from((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).unwrap_or(255),
    };
    [of(r), of(g), of(b), a]
}

/// The file's own name, for messages.
fn name(path: &Path) -> String {
    path.file_name().map_or_else(|| "The file".into(), |n| n.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;

    fn scratch(name: &str) -> Scratch {
        let dir = Scratch::new(&format!("files-{name}"));
        fs::create_dir(&*dir).expect("a scratch folder");
        dir
    }

    fn sample() -> Image {
        // A half-transparent red among opaque colours.
        Image::from_pixels(2, 2, vec![0xFF12_3456, 0x8080_0000, 0xFFFF_FFFF, 0xFF00_0000]).expect("the sizes agree")
    }

    #[test]
    fn a_png_comes_back_exactly_and_replaces_what_was_there() {
        let dir = scratch("exact");
        let path = dir.join("exact.png");
        fs::write(&path, "something else").expect("write");
        write(&path, &sample()).expect("save");
        assert_eq!(read(&path).expect("open"), sample());
        assert_eq!(from_png(&fs::read(&path).expect("read")), Some(sample()));
        assert_eq!(dir.read_dir().expect("a list").count(), 1, "no part of it is left");
    }

    #[test]
    fn a_jpeg_is_close_and_has_white_behind_it() {
        let dir = scratch("close");
        let path = dir.join("close.JPG");
        let half = Image::from_pixels(16, 16, vec![0x8080_0000; 256]).expect("the sizes agree");
        write(&path, &half).expect("save");
        assert_eq!(&fs::read(&path).expect("read")[..3], &[0xFF, 0xD8, 0xFF], "a JPEG file");
        let [b, g, r, a] = read(&path).expect("open").pixels()[0].to_le_bytes();
        assert!(r > 250 && (120..136).contains(&g) && (120..136).contains(&b) && a == 255, "{r} {g} {b} {a}");
    }

    #[test]
    fn a_damaged_file_that_claims_to_be_huge_is_refused() {
        // A PNG header for 20,000,000 pixels a side, and nothing after it.
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend(20_000_000_u32.to_be_bytes().repeat(2));
        png.extend([8, 6, 0, 0, 0]);
        let sum = png[12..].iter().fold(u32::MAX, |sum, byte| {
            (0..8).fold(sum ^ u32::from(*byte), |s, _| if s & 1 == 1 { s >> 1 ^ 0xEDB8_8320 } else { s >> 1 })
        });
        png.extend((!sum).to_be_bytes());
        png.extend(b"\0\0\0\0IDAT\x35\xaf\x06\x1e");
        let dir = scratch("huge");
        let path = dir.join("huge.png");
        fs::write(&path, &png).expect("write");
        assert_eq!(read(&path).expect_err("too large"), "huge.png is too large to open.");
        assert_eq!(from_png(&png), None);
    }

    #[test]
    fn what_cannot_be_opened_is_named() {
        let dir = scratch("named");
        let path = dir.join("notes.txt");
        fs::write(&path, "not an image").expect("write");
        assert!(read(&path).expect_err("no image").starts_with("notes.txt "));
        assert!(read(&dir.join("missing.png")).expect_err("no file").starts_with("missing.png "));
    }
}
