//! Drawing an edited image. The window and the exported image both come from
//! [`Painter::paint`], so they cannot differ.

use std::collections::HashMap;
use std::sync::Arc;

use capta_core::edit::{Axis, Color, Cover, Document, ImageId, Label, MAX_LINE, Mark, PADDING, Picture, Shape, Style};
use capta_core::geom::{Point, Rect};
use capta_core::image::Image;
use parley::Layout;
use vello_cpu::color::{AlphaColor, PremulRgba8, Srgb};
use vello_cpu::kurbo::{self, Affine, BezPath, Cap, Join, Stroke, Vec2};
use vello_cpu::peniko::{BlendMode, Compose, ImageQuality, ImageSampler, Mix};
use vello_cpu::{Glyph, ImageSource, Pixmap, RenderContext, Resources};

use crate::library::Background;
use crate::marks;
use crate::text::{BALLOON_WEIGHT, Brush, Fonts, to_f32};

pub type Rgba = AlphaColor<Srgb>;

pub const WHITE: Rgba = Rgba::from_rgb8(0xFF, 0xFF, 0xFF);
/// Text on white or on a light colour.
pub const INK: Rgba = Rgba::from_rgb8(0x20, 0x20, 0x20);
const BORDER: Rgba = Rgba::from_rgb8(0x8C, 0x8C, 0x8C);
/// Side of the squares of a pixelated area, in pixels of the picture under it.
/// Everything in one becomes a single colour, for the blur too.
pub const BLOCK: i32 = 16;
/// The largest side drawn at once; the drawing library counts in `u16`.
const SHEET: i32 = 4096;
/// Pixelated areas kept from one drawing to the next, or as many as there are
/// marks.
const KEPT_BLOCKS: usize = 8;

/// A picture's pixels, and smaller versions for showing it scaled down.
struct Stored {
    /// Each half the size of the one before.
    levels: Vec<Arc<Pixmap>>,
}

/// A pixelated area, small: one pixel for each square.
struct Blocks {
    /// The document up to the black-out, which decides what is under it.
    under: Document,
    area: Rect,
    small: Squares,
}

/// One pixel for each square, and how large the squares are.
#[derive(Clone)]
struct Squares {
    pixels: Arc<Pixmap>,
    side: i32,
}

/// Draws documents. It holds the pixels their pictures refer to.
#[derive(Default)]
pub struct Painter {
    pub fonts: Fonts,
    background: Background,
    resources: Resources,
    pictures: HashMap<ImageId, Stored>,
    /// Cropped images that are shown scaled, cut to what may be seen of them:
    /// scaling mixes neighbouring pixels, and must not mix in dropped ones.
    parts: Vec<(ImageId, Rect, Stored)>,
    blocks: Vec<Blocks>,
}

impl Painter {
    pub fn background(&self) -> Background {
        self.background
    }

    pub fn set_background(&mut self, background: Background) {
        if self.background != background {
            self.background = background;
            // Pixelated covers average the colours underneath them.
            self.blocks.clear();
        }
    }

    /// Keep `image` for the pictures that show `id`. `None` if it is larger than
    /// can be shown, or read again from the library.
    #[must_use]
    pub fn store(&mut self, id: ImageId, image: &Image) -> Option<()> {
        if u64::try_from(image.pixels().len() * 4).ok() > image::Limits::default().max_alloc {
            return None;
        }
        let mut pixels = Pixmap::new(u16::try_from(image.width()).ok()?, u16::try_from(image.height()).ok()?);
        for (to, from) in pixels.data_mut().iter_mut().zip(image.pixels()) {
            let [b, g, r, a] = from.to_le_bytes();
            *to = PremulRgba8 { r, g, b, a };
        }
        pixels.recompute_may_have_transparency();
        self.pictures.insert(id, Stored { levels: vec![Arc::new(pixels)] });
        Some(())
    }

    /// Forget every picture, for opening another document.
    pub fn clear(&mut self) {
        self.pictures.clear();
        self.parts.clear();
        self.blocks.clear();
    }

    /// The finished pixels of `area`, for copying or saving.
    pub fn flatten(&mut self, doc: &Document, area: Rect) -> Option<Image> {
        let count = |v: i32| usize::try_from(v).unwrap_or(0);
        let mut out = vec![0; count(area.width()) * count(area.height())];
        for sheet in sheets(area, SHEET) {
            let pixels = self.paint(doc, sheet);
            let rows = pixels.data().chunks_exact(count(sheet.width()));
            for (row, y) in rows.zip(count(sheet.top - area.top)..) {
                let start = y * count(area.width()) + count(sheet.left - area.left);
                for (to, p) in out[start..].iter_mut().zip(row) {
                    *to = u32::from_le_bytes([p.b, p.g, p.r, p.a]);
                }
            }
        }
        Image::from_pixels(area.width(), area.height(), out)
    }

    /// Draw the part of the document in `area`, at most `u16` pixels wide and
    /// high.
    pub fn paint(&mut self, doc: &Document, area: Rect) -> Pixmap {
        self.paint_on(doc, area, self.background)
    }

    pub fn paint_on(&mut self, doc: &Document, area: Rect, background: Background) -> Pixmap {
        let side = |v: i32| u16::try_from(v).expect("callers draw in sheets");
        let (width, height) = (side(area.width()), side(area.height()));

        self.parts.retain(|(image, source, _)| doc.pictures.iter().any(|p| p.image == *image && p.source == *source));
        let mut ctx = RenderContext::new(width, height);
        ctx.set_transform(Affine::translate((-f64::from(area.left), -f64::from(area.top))));
        if background != Background::Transparent {
            ctx.set_paint(if background == Background::White { WHITE } else { Rgba::BLACK });
            ctx.fill_rect(&rect(area));
        }
        for picture in &doc.pictures {
            self.picture(&mut ctx, picture, area);
        }
        let labels = doc.labels();
        for (i, mark) in doc.marks.iter().enumerate() {
            if mark.bounds().intersect(&area).is_some() {
                let blocks = self.blocks_under(doc, i);
                self.mark(&mut ctx, doc.style, mark, labels[i].as_deref(), blocks.as_ref());
            }
        }
        if doc.border {
            ctx.set_paint(BORDER);
            for line in doc.canvas.subtract(&doc.canvas.inflate(-1)) {
                ctx.fill_rect(&rect(line));
            }
        }
        ctx.flush();
        let mut out = Pixmap::new(width, height);
        ctx.render(&mut out, &mut self.resources);
        out
    }

    fn picture(&mut self, ctx: &mut RenderContext, picture: &Picture, area: Rect) {
        let Some(seen) = picture.clip.intersect(&area) else { return };
        let Picture { image, source, place, .. } = *picture;
        let origin = |x: i32, y: i32| Affine::translate((f64::from(x), f64::from(y)));
        if place.width() == source.width() && place.height() == source.height() {
            let Some(stored) = self.pictures.get(&image) else { return };
            ctx.set_paint_transform(origin(place.left - source.left, place.top - source.top));
            ctx.set_paint(image_paint(stored.levels[0].clone(), ImageQuality::Low));
        } else {
            let Some(stored) = self.part(image, source) else { return };
            let (w, h) = (f64::from(stored.levels[0].width()), f64::from(stored.levels[0].height()));
            let (sx, sy) = (f64::from(place.width()) / w, f64::from(place.height()) / h);
            // Halve it first until what is left to do is less than another
            // half, or thin lines and small text would fall between the
            // pixels.
            let mut level = 0;
            while sx.min(sy) * f64::from(1 << (level + 1)) <= 1.0 && level < 8 {
                level += 1;
                if stored.levels.len() == level {
                    let half = halved(&stored.levels[level - 1]);
                    stored.levels.push(Arc::new(half));
                }
            }
            let zoom = f64::from(1 << level);
            ctx.set_paint_transform(origin(place.left, place.top) * Affine::scale_non_uniform(sx * zoom, sy * zoom));
            ctx.set_paint(image_paint(stored.levels[level].clone(), ImageQuality::Medium));
        }
        ctx.fill_rect(&rect(seen));
        ctx.reset_paint_transform();
    }

    /// The pixels of `source`, a part of a stored image or all of it.
    fn part(&mut self, image: ImageId, source: Rect) -> Option<&mut Stored> {
        let whole = &self.pictures.get(&image)?.levels[0];
        let all = Rect::new(0, 0, i32::from(whole.width()), i32::from(whole.height()));
        if source == all {
            return self.pictures.get_mut(&image);
        }
        if let Some(i) = self.parts.iter().position(|(id, area, _)| *id == image && *area == source) {
            return Some(&mut self.parts[i].2);
        }
        let count = |v: i32| usize::try_from(v).unwrap_or(0);
        let side = |v: i32| u16::try_from(v).ok();
        let cut = source.intersect(&all).filter(|cut| *cut == source)?;
        let mut pixels = Pixmap::new(side(cut.width())?, side(cut.height())?);
        let rows = whole.data().chunks_exact(count(all.width())).skip(count(cut.top));
        for (to, from) in pixels.data_mut().chunks_exact_mut(count(cut.width())).zip(rows) {
            to.copy_from_slice(&from[count(cut.left)..count(cut.right)]);
        }
        pixels.recompute_may_have_transparency();
        self.parts.push((image, source, Stored { levels: vec![Arc::new(pixels)] }));
        self.parts.last_mut().map(|(.., stored)| stored)
    }

    fn mark(
        &mut self,
        ctx: &mut RenderContext,
        style: Style,
        mark: &Mark,
        label: Option<&str>,
        blocks: Option<&Squares>,
    ) {
        let color = rgba(mark.color);
        let size = f64::from(mark.size);
        match &mark.shape {
            Shape::Box { area } => marks::frame(ctx, style, rect(*area), size, color),
            Shape::Arrow { .. } => {
                if let Some(line) = mark.line(style) {
                    marks::arrow(ctx, style, line, size, color);
                }
            }
            Shape::Sticker { at, label: kind } => {
                let at = point(*at);
                let ink = marks::sticker(ctx, style, at, size, color, *kind == Label::Check);
                if let Some(text) = label {
                    // Two and three digits still fit the same circle.
                    let scale = [0.58, 0.58, 0.5, 0.39][text.len().min(3)];
                    let weight = if style == Style::Pen { 600.0 } else { 700.0 };
                    let layout = self.fonts.lay_out(text, to_f32(mark.size) * scale, weight, None);
                    let middle = Vec2::new(f64::from(layout.width()), f64::from(layout.height())) / 2.0;
                    self.text(ctx, &layout, at - middle, ink, 0.0);
                }
            }
            Shape::Balloon { area, text, line, .. } => {
                let clip = mark.balloon_clip();
                if let Some(clip) = clip {
                    ctx.push_clip_rect(&rect(clip));
                }
                let ink = marks::balloon(ctx, style, rect(*area), mark.line(style), size, color);
                let line = to_f32(line.unwrap_or(MAX_LINE));
                let layout = self.fonts.lay_out(text, to_f32(mark.size), BALLOON_WEIGHT, Some(line));
                let start = point(area.top_left()) + Vec2::new(f64::from(PADDING), f64::from(PADDING));
                // White round the words, where the pen leaves out the box.
                let halo = if style == Style::Pen { (size / 4.0).min(6.0) } else { 0.0 };
                self.text(ctx, &layout, start, ink, halo);
                if clip.is_some() {
                    ctx.pop_clip();
                }
            }
            Shape::Highlight { area } => {
                ctx.set_blend_mode(BlendMode::new(Mix::Multiply, Compose::SrcOver));
                ctx.set_paint(color);
                ctx.fill_rect(&rect(*area));
                ctx.set_blend_mode(BlendMode::default());
            }
            Shape::Redact { area, cover } => {
                // Black under the squares too: if they were ever missing,
                // nothing may show through.
                ctx.set_paint(Rgba::BLACK);
                ctx.fill_rect(&rect(*area));
                if let Some(Squares { pixels, side }) = blocks {
                    let quality = if *cover == Cover::Blur { ImageQuality::Medium } else { ImageQuality::Low };
                    ctx.set_paint_transform(
                        Affine::translate(point(area.top_left()).to_vec2()) * Affine::scale(f64::from(*side)),
                    );
                    ctx.set_paint(image_paint(pixels.clone(), quality));
                    ctx.fill_rect(&rect(*area));
                    ctx.reset_paint_transform();
                }
            }
            Shape::Tear { area, axis } => {
                ctx.set_paint(WHITE);
                ctx.fill_rect(&rect(*area));
                ctx.set_paint(color);
                ctx.set_stroke(Stroke::new(1.25).with_join(Join::Round));
                ctx.push_clip_rect(&rect(*area));
                for path in tear(*area, *axis) {
                    ctx.stroke_path(&path);
                }
                ctx.pop_clip();
            }
        }
    }

    /// Draw a text, with a white line of width `halo` round every letter.
    fn text(&mut self, ctx: &mut RenderContext, layout: &Layout<Brush>, at: kurbo::Point, color: Rgba, halo: f64) {
        let base = *ctx.transform();
        ctx.set_transform(base * Affine::translate(at.to_vec2()));
        if halo > 0.0 {
            // All of it first, so that it covers no letter beside it.
            ctx.set_paint(WHITE);
            ctx.set_stroke(Stroke::new(halo).with_caps(Cap::Round).with_join(Join::Round));
            self.glyphs(ctx, layout, true);
        }
        ctx.set_paint(color);
        self.glyphs(ctx, layout, false);
        ctx.set_transform(base);
    }

    fn glyphs(&mut self, ctx: &mut RenderContext, layout: &Layout<Brush>, outlined: bool) {
        for item in layout.lines().flat_map(|line| line.items()) {
            let parley::PositionedLayoutItem::GlyphRun(glyphs) = item else { continue };
            let run = glyphs.run();
            let coords: Vec<i16> = run.normalized_coords().iter().map(|c| c.to_bits()).collect();
            let placed = glyphs.positioned_glyphs().map(|g| Glyph { id: g.id, x: g.x, y: g.y });
            let letters = ctx
                .glyph_run(&mut self.resources, run.font())
                .font_size(run.font_size())
                .normalized_coords(&coords)
                .hint(false);
            // A glyph that cannot be drawn leaves a gap; the rest still shows.
            let _ = if outlined { letters.stroke_glyphs(placed) } else { letters.fill_glyphs(placed) };
        }
    }

    /// The squares for the black-out at `index`, if it is pixelated or blurred.
    fn blocks_under(&mut self, doc: &Document, index: usize) -> Option<Squares> {
        let Shape::Redact { area: covered, cover: Cover::Pixelate | Cover::Blur } = doc.marks[index].shape else {
            return None;
        };
        let under =
            Document { canvas: Rect::default(), marks: doc.marks[..index].to_vec(), border: false, ..doc.clone() };
        if let Some(kept) = self.blocks.iter().find(|b| b.area == covered && b.under == under) {
            return Some(kept.small.clone());
        }
        let side = square_side(doc, covered);
        let small = Squares { pixels: Arc::new(self.average(&under, covered, side)), side };
        // One that is not kept is drawn again for each one over it, and those
        // for each one over them.
        if self.blocks.len() >= KEPT_BLOCKS.max(doc.marks.len()) {
            self.blocks.remove(0);
        }
        self.blocks.push(Blocks { under, area: covered, small: small.clone() });
        Some(small)
    }

    /// The average colour of each square of `area`.
    fn average(&mut self, doc: &Document, area: Rect, side: i32) -> Pixmap {
        let blocks = |v: i32| u16::try_from((v + side - 1) / side).unwrap_or(u16::MAX);
        let (columns, rows) = (blocks(area.width()), blocks(area.height()));
        let mut small = Pixmap::new(columns, rows);
        // A sheet holds whole squares, so none is split between two.
        for sheet in sheets(area, SHEET / side * side) {
            let pixels = self.paint(doc, sheet);
            for block in sheets(Rect::at(Point::default(), sheet.width(), sheet.height()), side) {
                let mut sum = [0_u32; 3];
                let mut count = 0;
                for y in block.top..block.bottom {
                    for x in block.left..block.right {
                        let p = pixels.sample(u16::try_from(x).unwrap_or(0), u16::try_from(y).unwrap_or(0));
                        for (total, v) in sum.iter_mut().zip([p.r, p.g, p.b]) {
                            *total += u32::from(v);
                        }
                        count += 1;
                    }
                }
                let [r, g, b] = sum.map(|total| u8::try_from(total / count).unwrap_or(u8::MAX));
                let at = |v: i32| u16::try_from(v / side).unwrap_or(0);
                small.set_pixel(
                    at(sheet.left - area.left + block.left),
                    at(sheet.top - area.top + block.top),
                    PremulRgba8 { r, g, b, a: 0xFF },
                );
            }
        }
        small.set_may_have_transparency(false);
        small
    }
}

/// The size of the squares over `area`. An enlarged picture has fewer pixels
/// in the same space, so it needs larger ones to hide as much.
fn square_side(doc: &Document, area: Rect) -> i32 {
    let scale = |(shown, own): (i32, i32)| f64::from(shown) / f64::from(own.max(1));
    let largest = doc
        .pictures
        .iter()
        .filter(|p| p.clip.intersect(&area).is_some())
        .flat_map(|p| [(p.place.width(), p.source.width()), (p.place.height(), p.source.height())])
        .map(scale)
        .fold(1.0, f64::max);
    capta_core::edit::round((f64::from(BLOCK) * largest).ceil()).min(SHEET / 4)
}

/// `area` in pieces of at most `side` by `side` pixels.
pub fn sheets(area: Rect, side: i32) -> impl Iterator<Item = Rect> {
    let step = usize::try_from(side).unwrap_or(1).max(1);
    (area.top..area.bottom).step_by(step).flat_map(move |top| {
        (area.left..area.right)
            .step_by(step)
            .map(move |left| Rect::new(left, top, (left + side).min(area.right), (top + side).min(area.bottom)))
    })
}

/// The areas that look different between two documents.
pub fn changes(old: &Document, new: &Document) -> Vec<Rect> {
    let mut changed = Vec::new();
    let mut compare = |a: Option<Rect>, b: Option<Rect>| changed.extend(a.into_iter().chain(b));
    for i in 0..old.pictures.len().max(new.pictures.len()) {
        let (a, b) = (old.pictures.get(i), new.pictures.get(i));
        if a != b {
            compare(a.map(|p| p.clip), b.map(|p| p.clip));
        }
    }
    let (old_labels, new_labels) = (old.labels(), new.labels());
    for i in 0..old.marks.len().max(new.marks.len()) {
        let (a, b) = (old.marks.get(i), new.marks.get(i));
        if a != b || old_labels.get(i) != new_labels.get(i) || old.style != new.style {
            compare(a.map(Mark::bounds), b.map(Mark::bounds));
        }
    }
    if (old.border || new.border) && (old.border != new.border || old.canvas != new.canvas) {
        for canvas in [old.canvas, new.canvas] {
            changed.extend(canvas.subtract(&canvas.inflate(-1)));
        }
    }
    // A pixelated area changes as a whole when anything under it does.
    for mark in &new.marks {
        if let Shape::Redact { area, cover: Cover::Pixelate | Cover::Blur } = mark.shape
            && changed.iter().any(|c| c.intersect(&area).is_some())
        {
            changed.push(area);
        }
    }
    changed
}

fn image_paint(pixels: Arc<Pixmap>, quality: ImageQuality) -> vello_cpu::Image {
    vello_cpu::Image { image: ImageSource::Pixmap(pixels), sampler: ImageSampler::new().with_quality(quality) }
}

/// Half the size, each pixel the average of four.
fn halved(from: &Pixmap) -> Pixmap {
    let (w, h) = (from.width(), from.height());
    let mut out = Pixmap::new(w.div_ceil(2), h.div_ceil(2));
    for y in 0..out.height() {
        for x in 0..out.width() {
            let (x0, y0) = (x * 2, y * 2);
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            let four = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| from.sample(x, y));
            let mean = |v: fn(&PremulRgba8) -> u8| {
                let sum: u32 = four.iter().map(|p| u32::from(v(p))).sum();
                u8::try_from((sum + 2) / 4).unwrap_or(u8::MAX)
            };
            out.set_pixel(x, y, PremulRgba8 { r: mean(|p| p.r), g: mean(|p| p.g), b: mean(|p| p.b), a: mean(|p| p.a) });
        }
    }
    out.set_may_have_transparency(from.may_have_transparency());
    out
}

pub fn rgba(color: Color) -> Rgba {
    let [b, g, r, _] = color.0.to_le_bytes();
    Rgba::from_rgb8(r, g, b)
}

pub fn point(p: Point) -> kurbo::Point {
    kurbo::Point::new(f64::from(p.x), f64::from(p.y))
}

fn rect(r: Rect) -> kurbo::Rect {
    kurbo::Rect::new(f64::from(r.left), f64::from(r.top), f64::from(r.right), f64::from(r.bottom))
}

/// The two torn edges of a cut-out's seam.
fn tear(area: Rect, axis: Axis) -> [BezPath; 2] {
    const TOOTH: i32 = 7;
    let (from, to, edges) = match axis {
        Axis::Rows => (area.left, area.right, [area.top, area.bottom]),
        Axis::Columns => (area.top, area.bottom, [area.left, area.right]),
    };
    [(edges[0], 1), (edges[1], -5)].map(|(edge, inside)| {
        let teeth = (from - TOOTH..=to + TOOTH).step_by(7).enumerate();
        marks::through(teeth.map(|(i, along)| {
            let out = f64::from(edge + inside) + if i % 2 == 0 { 0.5 } else { 3.5 };
            match axis {
                Axis::Rows => kurbo::Point::new(f64::from(along), out),
                Axis::Columns => kurbo::Point::new(out, f64::from(along)),
            }
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use capta_core::edit::{Bend, Editor, Item, Look, Looks, Pointer, RED, Tool, YELLOW};

    const STYLES: [Style; 2] = [Style::Pen, Style::Solid];

    /// Every pixel different from its neighbours, so a shift would show.
    fn noise(width: i32, height: i32) -> Image {
        let pixel = |i: i32| 0xFF00_0000 | (i.unsigned_abs().wrapping_mul(2_654_435_761) >> 8);
        Image::from_pixels(width, height, (0..width * height).map(pixel).collect()).expect("sizes match")
    }

    fn painter(image: &Image) -> Painter {
        let mut painter = Painter::default();
        painter.store(ImageId(0), image).expect("small enough");
        painter
    }

    fn picture(id: u32, place: Rect) -> Picture {
        Picture { image: ImageId(id), source: Rect::new(0, 0, place.width(), place.height()), place, clip: place }
    }

    /// Whether red is mixed into any pixel of a grey image.
    fn has_red(image: &Image) -> bool {
        image.pixels().iter().any(|p| (p >> 16 & 0xFF) > (p & 0xFF))
    }

    fn document(pictures: Vec<Picture>, marks: Vec<Mark>) -> Document {
        let canvas = pictures[0].clip;
        Document { canvas, pictures, marks, ..Document::new() }
    }

    fn mark(shape: Shape, Look { color, size }: Look) -> Mark {
        Mark::new(shape, color, size)
    }

    fn pixel(image: &Image, x: i32, y: i32) -> u32 {
        image.pixels()[usize::try_from(y * image.width() + x).expect("inside")]
    }

    #[test]
    fn an_unmarked_capture_comes_out_exactly_as_it_was() {
        let image = noise(300, 200);
        let mut p = painter(&image);
        let doc = document(vec![picture(0, Rect::new(-40, -30, 260, 170))], Vec::new());
        assert_eq!(p.flatten(&doc, doc.canvas), Some(image.clone()));
        let part = Rect::new(-10, 5, 60, 45);
        assert_eq!(p.flatten(&doc, part), image.crop(Point::new(-40, -30), part));
    }

    #[test]
    fn pen_balloon_has_a_clean_white_edge() {
        let area = Rect::new(10, 10, 50, 54);
        let note = Shape::Balloon { area, tip: None, text: "d".into(), line: None };
        let doc = document(vec![picture(0, Rect::new(0, 0, 60, 64))], vec![mark(note, Looks::default().balloon)]);
        for background in [0xFF00_0000, 0xFFFF_FFFF, 0xFFFF_0000] {
            let page = Image::from_pixels(60, 64, vec![background; 60 * 64]).unwrap();
            let image = painter(&page).flatten(&doc, doc.canvas).unwrap();
            assert_eq!(pixel(&image, 13, 32), background);
            assert_eq!(pixel(&image, 14, 32), 0xFFFF_FFFF);
            assert_eq!(pixel(&image, 19, 32), 0xFFFF_FFFF);
        }
    }

    #[test]
    fn pasting_after_a_crop_or_edge_cut_keeps_balloon_text_out_of_the_new_space() {
        let mut painter = painter(&noise(400, 300));
        let below = noise(400, 100);
        painter.store(ImageId(1), &below).expect("small enough");
        let at = |x, y| Pointer { at: Point::new(x, y), reach: 3, shift: true };
        for (tool, axis, from, to, hidden) in [
            (Tool::CutOut, Axis::Rows, at(200, 300), at(200, 200), at(100, 240)),
            (Tool::CutOut, Axis::Columns, at(400, 150), at(160, 150), at(190, 135)),
            (Tool::Crop, Axis::Rows, at(200, 300), at(200, 200), at(100, 240)),
        ] {
            let text = "LEFT         RIGHT\n2\n3\n4\n5\nEND";
            let balloon = Shape::Balloon {
                area: Rect::new(60, 110, 260, 270),
                tip: (axis == Axis::Columns).then_some(Point::new(30, 120)),
                text: text.into(),
                line: None,
            };
            let looks = Looks::default();
            let doc = document(vec![picture(0, Rect::new(0, 0, 400, 300))], vec![mark(balloon, looks.balloon)]);
            let mut editor = Editor::new(doc, looks);
            if axis == Axis::Columns {
                editor.set_style(Style::Solid);
            }
            editor.set_tool(tool);
            editor.set_axis(axis);
            editor.press(from);
            editor.release(to);
            editor.apply_area();
            let kept = editor.doc().canvas;
            let cropped = painter.flatten(editor.doc(), kept);
            assert_eq!(editor.hit(at(90, 130)), Some(Item::Mark(0)));
            editor.paste(ImageId(1), 400, 100);
            let doc = editor.doc();
            let out = painter.flatten(doc, doc.canvas).expect("copy or save");
            assert_eq!(out.crop(doc.canvas.top_left(), kept), cropped);
            let pasted = doc.pictures[1].clip;
            assert_eq!(out.crop(doc.canvas.top_left(), pasted).as_ref(), Some(&below));
            for gap in doc.canvas.subtract(&kept).into_iter().flat_map(|r| r.subtract(&pasted)) {
                let part = out.crop(doc.canvas.top_left(), gap).expect("gap");
                assert!(part.pixels().iter().all(|p| *p == 0), "{tool:?} {axis:?}");
            }
            assert_eq!(editor.hit(hidden), None);
            assert_eq!(editor.balloon_at(hidden.at), None);
            editor.undo();
            assert_eq!(editor.doc().canvas, kept);
            editor.redo();
            editor.start_writing(0);
            editor.write(text);
            assert_eq!(painter.flatten(editor.doc(), editor.doc().canvas), Some(out));
            editor.write("new words");
            assert_eq!(editor.doc().marks[0].balloon_clip(), None);
        }
    }

    #[test]
    fn uncovered_pixels_follow_the_background() {
        let image = noise(20, 20);
        let mut p = painter(&image);
        let doc = document(vec![picture(0, Rect::new(0, 0, 20, 20))], Vec::new());
        let out = p.flatten(&doc, Rect::new(10, 10, 40, 40)).expect("an image");
        assert_eq!(pixel(&out, 0, 0), pixel(&image, 10, 10));
        assert_eq!(pixel(&out, 15, 5), 0);
        for (background, expected) in [(Background::White, 0xFFFF_FFFF), (Background::Black, 0xFF00_0000)] {
            p.set_background(background);
            let out = p.flatten(&doc, Rect::new(10, 10, 40, 40)).unwrap();
            assert_eq!(pixel(&out, 0, 0), pixel(&image, 10, 10));
            assert_eq!(pixel(&out, 15, 5), expected);
        }
        assert_eq!(p.flatten(&doc, Rect::new(5, 5, 5, 9)), None);
    }

    /// Replacing every pixel under a black-out must not change the output:
    /// then the output cannot say anything about them.
    #[test]
    fn a_black_out_leaves_no_trace_of_what_it_hides() {
        let area = Rect::new(37, 41, 163, 97);
        let image = noise(200, 150);
        let mut other = image.clone();
        for (i, p) in (0..).zip(other.pixels_mut()) {
            if area.contains(Point::new(i % 200, i / 200)) {
                *p = 0xFF12_3456;
            }
        }
        // Among other marks, some of which let through what is under them.
        let looks = Looks::default();
        let note = Shape::Balloon {
            area: Rect::new(60, 50, 150, 90),
            tip: Some(Point::new(45, 130)),
            text: "확인".into(),
            line: None,
        };
        let marks = vec![
            mark(Shape::Highlight { area: Rect::new(20, 30, 100, 60) }, looks.highlight),
            mark(Shape::Redact { area, cover: Cover::Black }, Look { color: RED, size: 0 }),
            mark(Shape::Sticker { at: Point::new(100, 70), label: Label::Number }, looks.sticker),
            mark(note, looks.balloon),
        ];
        for style in STYLES {
            let doc = Document { style, ..document(vec![picture(0, Rect::new(0, 0, 200, 150))], marks.clone()) };
            let first = painter(&image).flatten(&doc, doc.canvas).expect("an image");
            let second = painter(&other).flatten(&doc, doc.canvas).expect("an image");
            assert_eq!(first, second, "{style:?}");
            assert_eq!(pixel(&first, 155, 45), 0xFF00_0000);
        }
    }

    #[test]
    fn a_pixelated_or_blurred_area_shows_only_the_average_of_each_square() {
        let area = Rect::new(10, 10, 10 + 5 * BLOCK, 10 + 3 * BLOCK);
        let image = noise(120, 80);
        // Turn every square round: the same pixels, so the same averages.
        let mut turned = image.clone();
        for block in sheets(area, BLOCK) {
            for y in block.top..block.bottom {
                for x in block.left..block.right {
                    let from = pixel(&image, block.left + block.right - 1 - x, block.top + block.bottom - 1 - y);
                    turned.pixels_mut()[usize::try_from(y * 120 + x).expect("inside")] = from;
                }
            }
        }
        for cover in [Cover::Pixelate, Cover::Blur] {
            let marks = vec![mark(Shape::Redact { area, cover }, Look { color: RED, size: 0 })];
            let doc = document(vec![picture(0, Rect::new(0, 0, 120, 80))], marks);
            let first = painter(&image).flatten(&doc, area).expect("an image");
            assert_eq!(painter(&turned).flatten(&doc, area), Some(first.clone()), "{cover:?}");
            assert_ne!(pixel(&first, 8, 8), 0xFF00_0000, "it is not simply black");
        }
    }

    /// One that is not would be drawn again for each one over it, which takes
    /// twice as long with every further one.
    #[test]
    fn many_pixelated_areas_on_one_another_are_all_kept_for_the_next_drawing() {
        let mut p = painter(&noise(60, 60));
        let cover = |i| Shape::Redact { area: Rect::new(i, i, 40 + i, 40 + i), cover: Cover::Pixelate };
        let marks: Vec<Mark> = (0..12).map(|i| mark(cover(i), Looks::default().highlight)).collect();
        let doc = document(vec![picture(0, Rect::new(0, 0, 60, 60))], marks);
        let _ = p.paint(&doc, doc.canvas);
        assert_eq!(p.blocks.len(), 12);
    }

    #[test]
    fn screen_pieces_match_the_whole_image() {
        let image = noise(260, 180);
        let mut p = painter(&image);
        let looks = Looks::default();
        let text = Shape::Balloon {
            area: Rect::new(120, 90, 240, 160),
            tip: Some(Point::new(60, 60)),
            text: "회수 가능성 확인".into(),
            line: Some(96),
        };
        let marks = vec![
            mark(Shape::Highlight { area: Rect::new(0, 20, 260, 44) }, looks.highlight),
            mark(Shape::Redact { area: Rect::new(30, 100, 110, 140), cover: Cover::Pixelate }, looks.highlight),
            mark(Shape::Redact { area: Rect::new(95, 10, 165, 80), cover: Cover::Blur }, looks.highlight),
            mark(Shape::Box { area: Rect::new(20, 20, 200, 120) }, looks.outline),
            mark(Shape::Arrow { from: Point::new(10, 170), to: Point::new(190, 50), bend: Bend::Left }, looks.arrow),
            mark(Shape::Sticker { at: Point::new(100, 100), label: Label::Number }, looks.sticker),
            mark(text, looks.balloon),
        ];
        let doc = Document { border: true, ..document(vec![picture(0, Rect::new(0, 0, 260, 180))], marks) };
        for style in STYLES {
            let doc = Document { style, ..doc.clone() };
            let whole = p.flatten(&doc, doc.canvas).expect("an image");
            for piece in sheets(doc.canvas, 100) {
                let near = p.flatten(&doc, piece).expect("an image");
                let same = whole.crop(Point::default(), piece).expect("an image");
                // Curves may round differently by one step in 255.
                let worst = near.pixels().iter().zip(same.pixels()).map(|(a, b)| difference(*a, *b)).max();
                assert!(worst <= Some(1), "{style:?}: {piece:?} differs by {worst:?}");
            }
        }
    }

    fn difference(a: u32, b: u32) -> u8 {
        let (a, b) = (a.to_le_bytes(), b.to_le_bytes());
        a.iter().zip(b).map(|(a, b)| a.abs_diff(b)).max().unwrap_or(0)
    }

    /// The window repaints only `changes`, so a mark must stay inside its
    /// bounds.
    #[test]
    fn marks_draw_only_inside_their_bounds() {
        // Grey, or their white edges would not show.
        let image = Image::from_pixels(400, 400, vec![0xFF80_8080; 160_000]).expect("sizes match");
        let mut p = painter(&image);
        let plain = document(vec![picture(0, Rect::new(0, 0, 400, 400))], Vec::new());
        let blank = p.flatten(&plain, plain.canvas).expect("an image");
        let area = Rect::new(150, 160, 260, 230);
        let mut shapes =
            vec![(Shape::Highlight { area }, vec![0]), (Shape::Redact { area, cover: Cover::Blur }, vec![0])];
        shapes.push((Shape::Box { area }, vec![2, 3, 10, 20]));
        for to in [Point::new(250, 170), Point::new(200, 90), Point::new(155, 205)] {
            for bend in [Bend::Left, Bend::Right] {
                shapes.push((Shape::Arrow { from: Point::new(150, 200), to, bend }, vec![4, 6, 18]));
            }
        }
        for label in [Label::Number, Label::Letter, Label::Check] {
            shapes.push((Shape::Sticker { at: Point::new(200, 200), label }, vec![22, 28, 60]));
        }
        for tip in [None, Some(Point::new(200, 60)), Some(Point::new(330, 200)), Some(Point::new(90, 300))] {
            shapes.push((Shape::Balloon { area, tip, text: "확인".into(), line: None }, vec![16, 36]));
        }
        for axis in [Axis::Rows, Axis::Columns] {
            shapes.push((Shape::Tear { area, axis }, vec![0]));
        }
        let all = shapes.iter().flat_map(|(shape, sizes)| sizes.iter().map(move |size| (shape, *size)));
        for ((shape, size), style) in all.flat_map(|one| STYLES.map(|style| (one, style))) {
            let marks = vec![Mark::new(shape.clone(), RED, size)];
            let doc = Document { marks, style, ..plain.clone() };
            let drawn = p.flatten(&doc, doc.canvas).expect("an image");
            let bounds = doc.marks[0].bounds();
            let line = if matches!(shape, Shape::Box { .. }) { doc.marks[0].extent(style) } else { None };
            let mut inside = 0;
            for (i, (a, b)) in (0..).zip(drawn.pixels().iter().zip(blank.pixels())) {
                if a != b {
                    let at = Point::new(i % 400, i / 400);
                    assert!(
                        bounds.contains(at),
                        "{style:?} {shape:?} of size {size} draws at {at:?}, not in {bounds:?}"
                    );
                    let red = (a >> 16 & 0xFF) > (a & 0xFF) + 8;
                    assert!(!red || line.is_none_or(|l| l.contains(at)), "{style:?}, {size}: {at:?} not in {line:?}");
                    inside += 1;
                }
            }
            assert!(inside > 0 || matches!(shape, Shape::Redact { .. }), "{shape:?} draws nothing");
        }
    }

    #[test]
    fn changes_cover_renumbered_stickers_and_what_is_pixelated() {
        let looks = Looks::default();
        let sticker = |y| mark(Shape::Sticker { at: Point::new(50, y), label: Label::Number }, looks.sticker);
        let old = document(
            vec![picture(0, Rect::new(0, 0, 400, 400))],
            vec![
                sticker(50),
                sticker(150),
                sticker(250),
                mark(Shape::Redact { area: Rect::new(40, 240, 90, 400), cover: Cover::Blur }, looks.highlight),
            ],
        );
        assert!(changes(&old, &old).is_empty());
        let mut new = old.clone();
        new.marks.remove(1);
        let changed = changes(&old, &new);
        let covers = |p: Point| changed.iter().any(|r| r.contains(p));
        assert!(covers(Point::new(50, 150)) && covers(Point::new(50, 250)) && covers(Point::new(80, 390)));
        assert!(!covers(Point::new(50, 50)));
        let changed = changes(&old, &Document { style: Style::Solid, ..old.clone() });
        assert!(old.marks.iter().all(|m| changed.contains(&m.bounds())), "another style changes all of them");
    }

    #[test]
    fn a_picture_shown_smaller_keeps_thin_lines() {
        // Black lines 1 px wide, 8 px apart, at a quarter of the size.
        let lines = |i: i32| if i % 400 % 8 == 0 { 0xFF00_0000 } else { 0xFFFF_FFFF };
        let image = Image::from_pixels(400, 80, (0..32_000).map(lines).collect()).expect("sizes match");
        let mut p = painter(&image);
        let shown = Picture { source: Rect::new(0, 0, 400, 80), ..picture(0, Rect::new(0, 0, 100, 20)) };
        let doc = document(vec![shown], Vec::new());
        let out = p.flatten(&doc, doc.canvas).expect("an image");
        let row: Vec<u32> = (0..100).map(|x| pixel(&out, x, 10) & 0xFF).collect();
        let mean = row.iter().sum::<u32>() / 100;
        assert!((215..=230).contains(&mean), "an eighth is black: {mean}");
        assert!(row.chunks(2).skip(1).take(48).all(|pair| pair.iter().any(|v| *v < 235)), "every line shows: {row:?}");
    }

    #[test]
    fn scaling_never_mixes_in_what_was_cropped_away() {
        // Red all around a white middle, which is all that is left of it.
        let middle = Rect::new(33, 21, 97, 74);
        let color = |i: i32| if middle.contains(Point::new(i % 130, i / 130)) { 0xFFFF_FFFF } else { 0xFFFF_0000 };
        let image = Image::from_pixels(130, 100, (0..130 * 100).map(color).collect()).expect("sizes match");
        let mut painter = painter(&image);
        for (width, height) in [(64, 53), (32, 26), (23, 19), (7, 5), (131, 110), (400, 331)] {
            let place = Rect::at(Point::new(10, 10), width, height);
            let shown = Picture { image: ImageId(0), source: middle, place, clip: place };
            let doc = document(vec![shown], vec![]);
            let flat = painter.flatten(&doc, doc.canvas).expect("pixels");
            assert!(!has_red(&flat), "at {width} x {height}");
        }
    }

    #[test]
    fn a_picture_of_another_size_shows_nothing_beside_its_black_out() {
        let sizes = [37, 61, 133, 250, 600, 1400].map(|to| (Rect::new(20, 10, 60, 30), to));
        // One pixel of a picture this small is mixed from more than four.
        for (secret, to) in sizes.into_iter().chain([(Rect::new(23, 10, 53, 30), 24)]) {
            // The black-out ends exactly where the red does.
            let color = |i: i32| if secret.contains(Point::new(i % 100, i / 100)) { 0xFFFF_0000 } else { 0xFFFF_FFFF };
            let image = Image::from_pixels(100, 80, (0..100 * 80).map(color).collect()).expect("sizes match");
            let mut painter = painter(&image);
            let mut doc = Document::new();
            doc.add_picture(ImageId(0), 100, 80);
            doc.marks.push(mark(Shape::Redact { area: secret, cover: Cover::Black }, Looks::default().outline));
            let mut editor = Editor::new(doc, Looks::default());
            let at = |x, y| Pointer { at: Point::new(x, y), reach: 3, shift: true };
            for (press, release) in [((90, 70), (90, 70)), ((100, 80), (to, to * 4 / 5))] {
                editor.press(at(press.0, press.1));
                editor.release(at(release.0, release.1));
            }
            let doc = editor.doc();
            assert!((doc.canvas.width() - to).abs() <= 1, "scaled to {:?}", doc.canvas);
            let flat = painter.flatten(doc, doc.canvas).expect("pixels");
            assert!(!has_red(&flat), "at {to}");
        }
    }

    #[test]
    fn a_pixelated_area_hides_as_much_when_its_picture_is_enlarged() {
        // Stripes four pixels wide, which 16-pixel squares turn to grey.
        let color = |i: i32| if i % 64 / 4 % 2 == 0 { 0xFF00_0000 } else { 0xFFFF_FFFF };
        let image = Image::from_pixels(64, 64, (0..64 * 64).map(color).collect()).expect("sizes match");
        let mut painter = painter(&image);
        for scale in [1, 2, 5] {
            let place = Rect::new(0, 0, 64 * scale, 64 * scale);
            let shown = Picture { source: Rect::new(0, 0, 64, 64), ..picture(0, place) };
            let cover = Shape::Redact { area: place, cover: Cover::Pixelate };
            let doc = document(vec![shown], vec![mark(cover, Looks::default().outline)]);
            let flat = painter.flatten(&doc, doc.canvas).expect("pixels");
            assert!(flat.pixels().iter().all(|p| (110..146).contains(&(p & 0xFF))), "at {scale} times the size");
        }
    }

    #[test]
    fn a_highlight_tints_the_paper_and_leaves_the_ink() {
        let image = Image::from_pixels(2, 1, vec![0xFFFF_FFFF, 0xFF00_0000]).expect("sizes match");
        let marks = vec![mark(Shape::Highlight { area: Rect::new(0, 0, 2, 1) }, Look { color: YELLOW, size: 0 })];
        let doc = document(vec![picture(0, Rect::new(0, 0, 2, 1))], marks);
        let out = painter(&image).flatten(&doc, doc.canvas).expect("an image");
        assert!(difference(pixel(&out, 0, 0), 0xFFFF_EB3B) <= 1, "{:x}", pixel(&out, 0, 0));
        assert_eq!(pixel(&out, 1, 0), 0xFF00_0000);
    }

    #[test]
    fn a_box_can_be_taken_hold_of_wherever_its_line_shows_and_not_inside() {
        let paper = Image::from_pixels(300, 200, vec![0xFFFF_FFFF; 60_000]).expect("sizes match");
        let whole = Rect::new(0, 0, 300, 200);
        for (style, size) in STYLES.into_iter().flat_map(|style| [2, 3, 6, 10].map(|size| (style, size))) {
            let line = mark(Shape::Box { area: Rect::new(60, 50, 240, 150) }, Look { color: RED, size });
            let doc = Document { style, ..document(vec![picture(0, whole)], vec![line]) };
            let drawn = painter(&paper).flatten(&doc, whole).expect("an image");
            let editor = Editor::new(doc, Looks::default());
            let places = (0..200).flat_map(|y| (0..300).map(move |x| Point::new(x, y)));
            for at in places.filter(|at| difference(pixel(&drawn, at.x, at.y), 0xFFFF_FFFF) > 100) {
                // One pixel is as near as a press has to be at eight times the size.
                let hit = editor.hit(Pointer { at, reach: 1, shift: false });
                assert_eq!(hit, Some(Item::Mark(0)), "{style:?}, {size} wide, at {at:?}");
            }
            let hit = editor.hit(Pointer { at: Point::new(60 + size + 4, 50 + size + 4), reach: 1, shift: false });
            assert_eq!(hit, Some(Item::Picture(0)), "{style:?}, {size} wide");
        }
    }

    #[test]
    fn an_image_too_large_to_draw_is_refused() {
        let wide = Image::from_pixels(70_000, 1, vec![0; 70_000]).expect("sizes match");
        assert_eq!(Painter::default().store(ImageId(0), &wide), None);
        // Not too large to draw, but `files::read` would refuse the picture that
        // the library keeps. The system gives this much without filling it.
        let large = Image::from_pixels(20_000, 9_000, vec![0; 180_000_000]).expect("sizes match");
        assert_eq!(Painter::default().store(ImageId(0), &large), None);
    }
}
