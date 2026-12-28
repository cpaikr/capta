//! Images in PNG and JPEG files.

use std::fs::{self, File};
use std::io::{BufRead, BufWriter, Cursor, Seek, Write};
use std::path::Path;
use std::thread;
use std::time::Duration;

use capta_core::image::Image;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader, Limits};

use crate::language::tr;
use crate::tr_format;

const JPEG_QUALITY: u8 = 92;

/// Read an image the right way up, whatever its name ends in.
pub fn read(path: &Path) -> Result<Image, String> {
    let name = name(path);
    let unreadable = |e: image::ImageError| match e {
        image::ImageError::Unsupported(_) => {
            tr_format!("{name} is not a PNG or JPEG image.", "{name} 파일은 PNG나 JPEG 이미지가 아닙니다.")
        }
        image::ImageError::Limits(_) => {
            tr_format!("{name} is too large to open.", "{name} 파일이 너무 커서 열 수 없습니다.")
        }
        _ => {
            tr_format!("{name} could not be read as an image.", "{name} 파일을 이미지로 읽지 못했습니다.")
        }
    };
    let missing =
        |e: std::io::Error| tr_format!("{name} could not be opened: {e}", "{name} 파일을 열지 못했습니다. {e}");
    let reader = ImageReader::open(path).map_err(missing)?.with_guessed_format().map_err(missing)?;
    decode(reader).map_err(unreadable)?.ok_or_else(|| tr_format!("{name} is empty.", "{name} 파일이 비어 있습니다."))
}

fn decode(reader: ImageReader<impl BufRead + Seek>) -> Result<Option<Image>, image::ImageError> {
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
    decode(ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png)).ok()?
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
        format!("{} {} {e}", name(path), tr("could not be saved:", "파일을 저장하지 못했습니다."))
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
    encode_to(&mut out, image, jpeg)?;
    out.flush()?;
    out.get_ref().sync_all()?;
    Ok(())
}

/// The same PNG bytes used for files and the Windows clipboard.
pub fn png(image: &Image) -> Result<Vec<u8>, image::ImageError> {
    let mut bytes = Vec::new();
    encode_to(&mut bytes, image, false)?;
    Ok(bytes)
}

fn encode_to(out: impl Write, image: &Image, jpeg: bool) -> Result<(), image::ImageError> {
    let (width, height) = (image.width().unsigned_abs(), image.height().unsigned_abs());
    if jpeg {
        let px: Vec<_> = image
            .pixels()
            .iter()
            .flat_map(|p| {
                let [b, g, r, _] = capta_core::image::on_white(*p).to_le_bytes();
                [r, g, b]
            })
            .collect();
        return JpegEncoder::new_with_quality(out, JPEG_QUALITY).write_image(
            &px,
            width,
            height,
            ExtendedColorType::Rgb8,
        );
    }
    let opaque = image.pixels().iter().all(|p| p >> 24 == 255);
    let (take, kind) = if opaque { (3, ExtendedColorType::Rgb8) } else { (4, ExtendedColorType::Rgba8) };
    let px: Vec<u8> = image.pixels().iter().flat_map(|p| straight(*p).into_iter().take(take)).collect();
    PngEncoder::new(out).write_image(&px, width, height, kind)
}

/// Red, green, blue and alpha of a premultiplied pixel.
fn straight(pixel: u32) -> [u8; 4] {
    let [b, g, r, a] = pixel.to_le_bytes();
    let of = |c: u8| match a {
        0 => 0,
        _ => u8::try_from((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).unwrap_or(255),
    };
    [of(r), of(g), of(b), a]
}

/// The file's own name, for messages.
fn name(path: &Path) -> String {
    path.file_name().map_or_else(|| tr("The file", "해당 파일").into(), |n| n.to_string_lossy().into_owned())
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
    fn transparent_pixels_survive_clipboard_png_and_turn_white_in_jpeg() {
        let blank = Image::from_pixels(16, 16, vec![0; 256]).unwrap();
        assert_eq!(from_png(&png(&blank).unwrap()), Some(blank.clone()));
        let dir = scratch("transparent");
        let path = dir.join("blank.jpg");
        write(&path, &blank).unwrap();
        assert_eq!(read(&path).unwrap().pixels()[0], 0xFFFF_FFFF);
    }

    #[test]
    fn a_jpeg_is_close() {
        let dir = scratch("close");
        let path = dir.join("close.JPG");
        let image = Image::from_pixels(16, 16, vec![0xFF80_4020; 256]).expect("the sizes agree");
        write(&path, &image).expect("save");
        assert_eq!(&fs::read(&path).expect("read")[..3], &[0xFF, 0xD8, 0xFF], "a JPEG file");
        let [b, g, r, a] = read(&path).expect("open").pixels()[0].to_le_bytes();
        assert!(r.abs_diff(0x80) < 8 && g.abs_diff(0x40) < 8 && b.abs_diff(0x20) < 8 && a == 255, "{r} {g} {b} {a}");
    }

    #[test]
    fn a_damaged_file_that_claims_to_be_huge_is_refused() {
        // A PNG that claims 20,000,000 pixels a side, with an empty data chunk
        // and no pixels after it. The checksums are right.
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\x01\x31\x2d\0\x01\x31\x2d\0\x08\x06\0\0\0\xd4\xef\x02\xd0\
            \0\0\0\0IDAT\x35\xaf\x06\x1e";
        let dir = scratch("huge");
        let path = dir.join("huge.png");
        fs::write(&path, png).expect("write");
        assert_eq!(read(&path).expect_err("too large"), "huge.png is too large to open.");
        assert_eq!(from_png(png), None);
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
