//! Scrolling capture. Only commit a frame when its overlap is unambiguous.
use crate::geom::{Point, Rect};
use crate::image::{Backdrop, Canvas, Image};
use crate::marks::{ACCENT, DASH_LIGHT, scale};

/// Place the frame outside the pixels being copied. At a screen edge it
/// moves just far enough inside to stay visible. Never change the viewport.
pub fn frame_bounds(area: Rect, monitor: Rect, desktop: Rect, thickness: i32) -> Rect {
    let limit = if monitor.encloses(&area) { monitor } else { desktop };
    area.inflate(thickness).intersect(&limit).unwrap_or(area)
}

/// Paint once for the entire live session. Both rectangles are in desktop
/// coordinates, including when the leftmost monitor has a negative origin.
pub fn paint_frame(canvas: &mut Canvas<'_>, origin: Point, area: Rect, frame: Rect, dpi: u32) {
    let local = |r: Rect| r.offset(-origin.x, -origin.y);
    canvas.paint_backdrop(canvas.bounds(), Backdrop::Live, Some(local(area)));
    let border = local(frame);
    for edge in border.subtract(&border.inflate(-scale(2, dpi))) {
        canvas.fill_dashed(edge, scale(6, dpi), ACCENT, DASH_LIGHT);
    }
}

pub struct PanelLayout {
    pub bounds: Rect,
    pub picture: Rect,
    pub size: Rect,
    pub hint: Rect,
    pub done: Rect,
    pub cancel: Rect,
}
impl PanelLayout {
    pub fn place(area: Rect, work: Rect, dpi: u32) -> Self {
        let s = |n| scale(n, dpi);
        let (w, h, g) = (s(264), s(288), s(12));
        let left = work.left + g;
        let right = work.right - g - w;
        let top = work.top + g;
        let bottom = work.bottom - g - h;
        let bounds = [(left, bottom), (right, bottom), (left, top), (right, top)]
            .into_iter()
            .map(|(x, y)| Rect::at(Point::new(x, y), w, h))
            .min_by_key(|r| r.intersect(&area).map_or(0, |i| i.width() * i.height()))
            .expect("four corners");
        let row = |t, b| Rect::new(g, s(t), w - g, s(b));
        Self {
            bounds,
            picture: row(12, 182),
            size: row(184, 208),
            hint: row(208, 236),
            done: Rect::new(g, s(244), w / 2 - s(4), h - g),
            cancel: Rect::new(w / 2 + s(4), s(244), w - g, h - g),
        }
    }
    pub fn action(&self, p: Point) -> Option<bool> {
        if self.done.contains(p) {
            Some(true)
        } else if self.cancel.contains(p) {
            Some(false)
        } else {
            None
        }
    }
    /// Sample only the displayed pixels, even for a very long capture.
    pub fn thumbnail(&self, image: &Image) -> Image {
        let (w, h) = (image.width(), image.height());
        let (pw, ph) = (self.picture.width(), self.picture.height());
        let (tw, th) = if w * ph > h * pw { (pw, (h * pw / w).max(1)) } else { ((w * ph / h).max(1), ph) };
        let mut px = Vec::new();
        for y in 0..th {
            for x in 0..tw {
                let i = (y * h / th) * w + x * w / tw;
                px.push(image.pixels()[usize::try_from(i).expect("inside image")]);
            }
        }
        Image::from_pixels(tw, th, px).expect("sampled rows")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Manual,
    Down,
    Right,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pane {
    pub area: Rect,
    pub vertical: bool,
    pub horizontal: bool,
}

impl Pane {
    pub fn buttons(self, dpi: u32) -> impl Iterator<Item = (Mode, Rect)> {
        let side = scale(32, dpi);
        let gap = scale(6, dpi);
        let r = self.area;
        let x = r.right - gap - side;
        let y = r.bottom - gap - side;
        let button = move |x, y| Rect::at(Point::new(x, y), side, side);
        [
            (self.vertical, Mode::Down, button(r.center().x - side / 2, y)),
            (self.horizontal, Mode::Right, button(x, r.center().y - side / 2)),
            (self.horizontal && self.vertical, Mode::Both, button(x, y)),
        ]
        .into_iter()
        .filter(move |(enabled, _, _)| *enabled && r.width() >= 3 * side && r.height() >= 3 * side)
        .map(|(_, m, b)| (m, b))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Down,
    Right,
    Left,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Same,
    Joined,
    Lost,
    Limit,
}

/// UI Automation reports the viewport as a fraction of the document and
/// the position as a fraction of the *remaining* travel. Move by 45% of
/// the visible page so adjacent frames share more than half their pixels.
pub fn next_percent(dir: Direction, pos: f64, view: f64, start: f64) -> Option<f64> {
    if !(0.0..=100.0).contains(&pos) || !(0.0..100.0).contains(&view) || view == 0.0 {
        return None;
    }
    let step = 45.0 * view / (100.0 - view);
    Some(if dir == Direction::Left { (pos - step).max(start) } else { (pos + step).min(100.0) })
}

/// Both axes use a serpentine path. The first sweep fixes the width.
/// Until the next sweep reaches the opposite edge, only the previous
/// complete rows may be exported.
pub struct Stitch {
    image: Image,
    last: Image,
    x: i32,
    complete: i32,
    mode: Mode,
    direction: Direction,
    next_row: Direction,
}

pub fn fits(w: i32, h: i32) -> bool {
    (1..=65535).contains(&w) && (1..=65535).contains(&h) && i64::from(w) * i64::from(h) <= 32_000_000
}

impl Stitch {
    pub fn new(first: Image, mode: Mode) -> Option<Self> {
        fits(first.width(), first.height()).then(|| Self {
            complete: first.height(),
            image: first.clone(),
            last: first,
            x: 0,
            mode,
            direction: if matches!(mode, Mode::Right | Mode::Both) { Direction::Right } else { Direction::Down },
            next_row: Direction::Left,
        })
    }
    pub fn image(&self) -> &Image {
        &self.image
    }
    pub fn finish(self) -> Image {
        if self.complete == self.image.height() {
            return self.image;
        }
        self.image.crop(Point::new(0, 0), Rect::new(0, 0, self.image.width(), self.complete)).expect("complete rows")
    }
    pub fn direction(&self) -> Direction {
        self.direction
    }
    /// Called at a horizontal boundary. A vertical boundary ends the scan.
    pub fn turn(&mut self) -> bool {
        if self.mode != Mode::Both || self.direction == Direction::Down || self.complete != self.image.height() {
            return false;
        }
        self.next_row = if self.direction == Direction::Right { Direction::Left } else { Direction::Right };
        self.direction = Direction::Down;
        true
    }
    pub fn push(&mut self, frame: Image) -> Progress {
        if frame.width() != self.last.width() || frame.height() != self.last.height() {
            return Progress::Lost;
        }
        if frame == self.last {
            return Progress::Same;
        }
        let mut dir = self.direction;
        let mut distance = overlap(&self.last, &frame, dir);
        if self.mode == Mode::Manual && distance.is_none() {
            dir = Direction::Right;
            distance = overlap(&self.last, &frame, dir);
        }
        let Some(shift) = distance else { return Progress::Lost };
        let (w, h) = (self.image.width(), self.image.height());
        let (fw, fh) = (frame.width(), frame.height());
        let x = match dir {
            Direction::Down => self.x,
            Direction::Right => self.x + shift,
            Direction::Left => self.x - shift,
        };
        let height = if dir == Direction::Down { h + shift } else { h };
        let width = w.max(x + fw);
        // Manual capture follows one axis. Reject a turn that would leave a hole.
        if x < 0 || (width > w && h > fh) || (height > h && w > fw && self.mode != Mode::Both) {
            return Progress::Lost;
        }
        if !fits(width, height) {
            return Progress::Limit;
        }
        if dir == Direction::Down && width == fw {
            self.image.append_rows(&frame, shift);
            self.complete = height;
            self.last = frame;
            return Progress::Joined;
        }
        if (width, height) != (w, h) {
            let mut pixels = vec![0; usize::try_from(width * height).expect("bounded")];
            Canvas::new(&mut pixels, width, height).expect("bounded").draw(&self.image, Point::new(0, 0));
            self.image = Image::from_pixels(width, height, pixels).expect("bounded");
        }
        let y = height - fh;
        // Split the overlap away from fixed sidebars. On later sweeps
        // keep the earlier row intact above the horizontal seam.
        let mut source = Rect::new(0, 0, fw, fh);
        if dir == Direction::Right {
            source.left = (fw - shift) / 2;
        }
        if dir == Direction::Left {
            source.right = fw - (fw - shift) / 2;
        }
        if height > fh {
            source.top = (self.complete - y).max(0) / 2;
        }
        let piece = frame.crop(Point::new(0, 0), source).expect("nonempty overlap");
        Canvas::new(self.image.pixels_mut(), width, height)
            .expect("bounded")
            .draw(&piece, Point::new(x + source.left, y + source.top));
        if dir == Direction::Down && self.mode == Mode::Both && w > fw {
            self.direction = self.next_row;
        } else if dir == Direction::Down || h == fh || x == 0 || x + fw == w {
            self.complete = height;
        }
        self.x = x;
        self.last = frame;
        Progress::Joined
    }
}

/// Compare at points that changed, so a mostly white page cannot win on
/// background alone. Check both sides of each change (ink leaving and
/// arriving). Ignore a small gutter for scroll bars and focus outlines.
fn overlap(old: &Image, new: &Image, dir: Direction) -> Option<i32> {
    let (w, h) = (old.width(), old.height());
    let (length, stride) = if dir == Direction::Down { (h, w) } else { (w, 1) };
    let mut samples = Vec::new();
    for y in (h / 20..h - h / 20).step_by(usize::try_from((h / 90).max(1)).ok()?) {
        for x in (w / 20..w - w / 20).step_by(usize::try_from((w / 90).max(1)).ok()?) {
            let i = usize::try_from(y * w + x).ok()?;
            if old.pixels()[i] != new.pixels()[i] {
                let pos = match dir {
                    Direction::Down => y,
                    Direction::Right => x,
                    Direction::Left => w - 1 - x,
                };
                samples.push((pos, i));
            }
        }
    }
    if samples.len() < 8 {
        return None;
    }
    let (mut best, mut second, mut shift) = (0, 0, 0);
    let step = (samples.len() / 160).max(1);
    for d in 1..=length * 3 / 4 {
        let offset = usize::try_from(d * stride).ok()?;
        let mut hits = 0;
        let mut total = 0;
        for &(pos, i) in samples.iter().step_by(step) {
            if pos + d < length {
                let j = if dir == Direction::Left { i - offset } else { i + offset };
                hits += i32::from(old.pixels()[j] == new.pixels()[i]);
                total += 1;
            }
            if pos >= d {
                let j = if dir == Direction::Left { i + offset } else { i - offset };
                hits += i32::from(new.pixels()[j] == old.pixels()[i]);
                total += 1;
            }
        }
        if total < 8 {
            continue;
        }
        let score = hits * 1000 / total;
        if score > best {
            second = best;
            best = score;
            shift = d;
        } else {
            second = second.max(score);
        }
    }
    (best >= 850 && best - second >= 25).then_some(shift)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_dims_only_the_surroundings_on_a_negative_desktop() {
        use crate::image::{LIVE_DIM, TRANSPARENT};
        let mut pixels = vec![0xffff_ffff; 100 * 60];
        let area = Rect::new(-30, -10, 10, 20);
        let origin = Point::new(-50, -20);
        let mut canvas = Canvas::new(&mut pixels, 100, 60).unwrap();
        paint_frame(&mut canvas, origin, area, area.inflate(2), 96);
        for (i, pixel) in pixels.into_iter().enumerate() {
            let i = i32::try_from(i).unwrap();
            let point = Point::new(origin.x + i % 100, origin.y + i / 100);
            if area.contains(point) {
                assert_eq!(pixel, TRANSPARENT);
            } else if area.inflate(2).contains(point) {
                assert!(matches!(pixel, ACCENT | DASH_LIGHT));
            } else {
                assert_eq!(pixel, LIVE_DIM);
            }
        }
    }

    #[test]
    fn frame_stays_visible_without_dividing_a_spanning_region() {
        let left = Rect::new(-1920, -200, 0, 880);
        let desktop = Rect::new(-1920, -200, 1920, 1080);
        let inner = Rect::new(-500, 20, -100, 300);
        assert_eq!(frame_bounds(inner, left, desktop, 3), inner.inflate(3));
        assert_eq!(frame_bounds(left, left, desktop, 3), left);
        let corner = Rect::new(-500, -199, 0, 300);
        assert_eq!(frame_bounds(corner, left, desktop, 3), Rect::new(-503, -200, 0, 303));
        let spanning = Rect::new(-500, 20, 250, 300);
        assert_eq!(frame_bounds(spanning, left, desktop, 3), spanning.inflate(3));
    }

    fn tile(x: i32, y: i32, w: i32, h: i32) -> Image {
        let px = (y..y + h)
            .flat_map(|row| (x..x + w).map(move |col| 0xff00_0000 | u32::try_from(row * 512 + col).unwrap()))
            .collect();
        Image::from_pixels(w, h, px).unwrap()
    }
    fn viewport(x: i32, y: i32) -> Image {
        tile(x, y, 100, 80)
    }

    #[test]
    fn two_axes_cover_every_pixel_without_unfinished_rows() {
        let first_row = || {
            let mut s = Stitch::new(viewport(0, 0), Mode::Both).unwrap();
            for x in [40, 90, 110] {
                assert_eq!(s.push(viewport(x, 0)), Progress::Joined);
            }
            assert!(s.turn());
            assert_eq!(s.direction(), Direction::Down);
            assert_eq!(s.push(viewport(110, 40)), Progress::Joined);
            assert_eq!(s.direction(), Direction::Left);
            s
        };
        assert_eq!(first_row().finish(), tile(0, 0, 210, 80));
        let mut s = first_row();
        for x in [60, 10, 0] {
            assert_eq!(s.push(viewport(x, 40)), Progress::Joined);
        }
        assert!(s.turn());
        assert_eq!(s.push(viewport(0, 60)), Progress::Joined);
        assert_eq!(s.direction(), Direction::Right);
        for x in [45, 100, 110] {
            assert_eq!(s.push(viewport(x, 60)), Progress::Joined);
        }
        assert!(s.turn());
        assert!(!s.turn());
        assert_eq!(s.finish(), tile(0, 0, 210, 140));
    }

    #[test]
    fn automatic_steps_preserve_overlap_and_stop_at_the_starting_column() {
        assert_eq!(next_percent(Direction::Down, 0.0, 25.0, 0.0), Some(15.0));
        assert_eq!(next_percent(Direction::Right, 90.0, 25.0, 0.0), Some(100.0));
        assert_eq!(next_percent(Direction::Left, 30.0, 25.0, 25.0), Some(25.0));
        assert_eq!(next_percent(Direction::Left, 25.0, 25.0, 25.0), Some(25.0));
        assert_eq!(next_percent(Direction::Down, -1.0, 100.0, 0.0), None);
    }

    #[test]
    fn horizontal_and_skipped_frames() {
        for mode in [Mode::Right, Mode::Manual] {
            let mut s = Stitch::new(viewport(0, 0), mode).unwrap();
            assert_eq!(s.push(viewport(150, 0)), Progress::Lost);
            assert_eq!(s.push(viewport(55, 0)), Progress::Joined);
            assert_eq!(s.push(viewport(55, 0)), Progress::Same);
            assert_eq!(s.push(viewport(55, 20)), Progress::Lost);
            assert_eq!(s.finish(), tile(0, 0, 155, 80));
        }
    }

    #[test]
    fn sparse_document_and_a_small_change_near_the_edge() {
        let mut page = Image::from_pixels(720, 1200, vec![0xffff_ffff; 720 * 1200]).unwrap();
        let mut canvas = Canvas::new(page.pixels_mut(), 720, 1200).unwrap();
        // Varied word lengths and spacing, with mostly blank margins.
        for row in 0..48 {
            let y = row * 25;
            for col in 0..7 {
                let x = 90 + col * 70;
                let width = 12 + (row * 13 + col * row * 7) % 50;
                canvas.fill(Rect::new(x, y, x + width, y + 11), 0xff22_2222);
            }
        }
        let viewport = |y| page.crop(Point::new(0, 0), Rect::new(0, y, 720, y + 500)).unwrap();
        let mut s = Stitch::new(viewport(0), Mode::Manual).unwrap();
        for y in [90, 240, 460, 700] {
            let mut frame = viewport(y);
            if y == 240 {
                frame.pixels_mut()[719] = 0xff11_1111;
            }
            assert_eq!(s.push(frame), Progress::Joined);
        }
        assert_eq!(s.finish(), page);
    }

    #[test]
    fn pinned_header_and_footer_appear_once() {
        let pinned = |y| {
            let mut frame = viewport(0, y);
            frame.pixels_mut()[..400].fill(0xff11_1111);
            frame.pixels_mut()[7600..].fill(0xff22_2222);
            frame
        };
        let mut s = Stitch::new(pinned(0), Mode::Manual).unwrap();
        assert_eq!(s.push(pinned(30)), Progress::Joined);
        let mut expected = tile(0, 0, 100, 110);
        expected.pixels_mut()[..400].fill(0xff11_1111);
        expected.pixels_mut()[10600..].fill(0xff22_2222);
        assert_eq!(s.finish(), expected);
    }

    #[test]
    fn repeated_stripes_are_ambiguous() {
        let stripes = |y: u32| Image::from_pixels(100, 80, (0..8000).map(|i| (i / 100 + y) % 8).collect()).unwrap();
        let mut s = Stitch::new(stripes(0), Mode::Manual).unwrap();
        assert_eq!(s.push(stripes(3)), Progress::Lost);
        assert_eq!(s.finish(), stripes(0));
    }

    #[test]
    fn limits_and_panel_on_a_negative_monitor() {
        assert!(!fits(65536, 2));
        assert!(!fits(6000, 6000));
        assert!(fits(8000, 4000));
        let work = Rect::new(-1920, -300, 0, 780);
        let area = Rect::new(-1300, -300, 0, 780);
        let panel = PanelLayout::place(area, work, 144);
        assert!(work.encloses(&panel.bounds));
        assert!(panel.bounds.intersect(&area).is_none());
        assert_eq!(panel.action(panel.done.center()), Some(true));
        assert_eq!(panel.action(panel.cancel.center()), Some(false));
        assert_eq!(panel.action(panel.picture.center()), None);
    }
}
