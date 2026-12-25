//! Whatever is done in whatever order, the editor goes on and nothing gets
//! lost. The input is random, but the same in every run.

use capta_core::edit::{Axis, Cover, Document, Editor, ImageId, Item, Label, Looks, Pointer, Shape, Style, Tool};
use capta_core::geom::Point;

const TOOLS: [Tool; 10] = [
    Tool::Select,
    Tool::Crop,
    Tool::Area,
    Tool::CutOut,
    Tool::Box,
    Tool::Arrow,
    Tool::Balloon,
    Tool::Sticker,
    Tool::Highlight,
    Tool::Redact,
];
/// About two seconds. After a change to the rules, try 20,000 once: some mistakes
/// need a coincidence, such as a crop exactly where the other style ends.
const SESSIONS: u64 = 400;
const TEXTS: [&str; 5] = ["", " ", "a", "a longer text that goes on past the edge", "글"];

struct Dice(u64);

impl Dice {
    /// A number from 0 up to, but not, `end`.
    fn below(&mut self, end: i32) -> i32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        // The upper bits, the lower ones repeat soon.
        i32::try_from(self.0 >> 33).expect("31 bits") % end
    }

    fn one_of<T: Copy>(&mut self, all: &[T]) -> T {
        let count = i32::try_from(all.len()).expect("few");
        all[usize::try_from(self.below(count)).expect("not negative")]
    }
}

/// Text of 8 by 20 a letter.
fn measure(text: &str, _size: i32, line: i32) -> (i32, i32) {
    let full = i32::try_from(text.chars().count()).expect("short") * 8;
    (full.min(line), (full.max(1) + line - 1) / line * 20)
}

/// Anything the window can ask for, dragging most of all.
fn act(e: &mut Editor, dice: &mut Dice, at: Point) {
    let p = Pointer { at, reach: dice.one_of(&[1, 6, 20]), shift: dice.below(6) == 0 };
    let on = dice.below(2) == 0;
    // Every pasted image has a number of its own.
    let next = e.doc().pictures.iter().map(|p| p.image.0 + 1).max().unwrap_or(0);
    match dice.below(45) {
        0..=9 => {
            e.press(p);
            let at = Point::new(at.x + dice.below(301) - 150, at.y + dice.below(301) - 150);
            e.moved(Pointer { at, ..p });
            e.release(Pointer { at, ..p });
            if on {
                e.apply_area();
                e.write(dice.one_of(&TEXTS));
            }
        }
        // Also one after the other, with anything else in between.
        10..=12 => e.press(p),
        13..=16 => e.moved(p),
        17..=20 => e.release(p),
        21..=23 => e.set_tool(dice.one_of(&TOOLS)),
        24 => e.cancel(),
        25 => e.apply_area(),
        26 => e.delete(),
        27 => e.duplicate(),
        28 => e.raise(on),
        29 => e.nudge(dice.below(21) - 10, dice.below(21) - 10),
        30 => e.undo(),
        31 => e.redo(),
        32 if e.doc().pictures.len() < 5 => e.paste(ImageId(next), 20 + dice.below(300), 20 + dice.below(200)),
        33 => e.set_style(dice.one_of(&[Style::Pen, Style::Solid])),
        34 => {
            if let Some(sizes) = e.subject().sizes() {
                e.set_size(dice.one_of(&sizes));
            }
        }
        35 => e.set_label(dice.one_of(&[Label::Number, Label::Letter, Label::Check])),
        36 => e.set_cover(dice.one_of(&[Cover::Black, Cover::Pixelate, Cover::Blur])),
        37 => e.set_axis(dice.one_of(&[Axis::Rows, Axis::Columns])),
        38 => e.set_tear(on),
        39 => e.set_pointer(on),
        40 => e.set_border(on),
        41 => e.set_first_number(dice.below(9)),
        42 if !e.tool().takes_area() => e.start_writing(dice.one_of(&[0, 1, 2, 3, 4])),
        _ => e.write(dice.one_of(&TEXTS)),
    }
    e.fit_balloons(measure);
}

/// What the window counts on after every action.
fn check(e: &Editor, seed: u64) {
    let doc = e.doc();
    assert!(!doc.canvas.is_empty(), "seed {seed}");
    let there = match e.selected() {
        Some(Item::Mark(i)) => i < doc.marks.len(),
        Some(Item::Picture(i)) => i < doc.pictures.len(),
        None => true,
    };
    assert!(there, "seed {seed}: {:?} is not in {doc:?}", e.selected());
    assert!(e.selected().is_none() || !e.tool().takes_area(), "seed {seed}: selected with {:?}", e.tool());
    if let Some(area) = e.area() {
        assert!(!area.is_empty() && doc.canvas.encloses(&area), "seed {seed}: {area:?} is not on {:?}", doc.canvas);
    }
    if let Some(i) = e.writing() {
        assert!(matches!(doc.marks[i].shape, Shape::Balloon { .. }), "seed {seed}: no text in {doc:?}");
    }
}

#[test]
fn nothing_ends_the_editor_and_both_ways_lead_back() {
    for seed in 0..SESSIONS {
        let mut dice = Dice(seed);
        let mut doc = Document::new();
        doc.add_picture(ImageId(0), 400, 300);
        let mut e = Editor::new(doc.clone(), Looks::default());
        let mut at = Point::new(200, 150);
        for step in 0..120 {
            // Mostly near the last place, or it would seldom hit a mark.
            at = match dice.below(3) {
                0 => Point::new(dice.below(560) - 80, dice.below(460) - 80),
                _ => Point::new(at.x + dice.below(61) - 30, at.y + dice.below(61) - 30),
            };
            act(&mut e, &mut dice, at);
            check(&e, seed);
            if step % 8 == 0 {
                there_and_back(e.clone(), seed);
            }
        }
        // Undo leads to the start, and redo to the end.
        e.set_style(Style::Pen);
        redo_all(&mut e);
        let end = e.doc().clone();
        while e.can_undo() {
            e.undo();
        }
        assert_eq!(*e.doc(), doc, "seed {seed}");
        redo_all(&mut e);
        assert_eq!(*e.doc(), end, "seed {seed}");
    }
}

fn redo_all(e: &mut Editor) {
    while e.can_redo() {
        e.redo();
    }
}

fn there_and_back(mut e: Editor, seed: u64) {
    e.finish();
    let before = e.doc().clone();
    let other = if before.style == Style::Pen { Style::Solid } else { Style::Pen };
    e.set_style(other);
    e.set_style(before.style);
    assert_eq!(*e.doc(), before, "seed {seed}");
}
