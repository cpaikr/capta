//! Typing into a balloon: the caret, the selection and Korean composition.
//!
//! The balloon is drawn with the rest of the image; the window only adds the
//! caret and the selection. This turns key and input-method events into text.

#![expect(clippy::redundant_closure_for_method_calls, reason = "`drive` needs any lifetime, which a method path lacks")]

use eframe::egui::{Event, ImeEvent, Key, Modifiers};
use parley::{BoundingBox, PlainEditor, PlainEditorDriver};

use crate::text::{Brush, Fonts};

/// What a key press asks for beyond changing the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Not for the text.
    Ignored,
    Done,
    /// Put this on the clipboard.
    Copy(String),
    /// Insert what is on the clipboard, with [`Writing::insert`].
    Paste,
    /// Leave the balloon.
    Leave,
}

pub struct Writing {
    /// The balloon's place among the marks.
    pub mark: usize,
    editor: PlainEditor<Brush>,
    /// The text size and line length it is laid out for.
    size: i32,
    line: i32,
}

impl Writing {
    /// Start with the caret after `text`.
    pub fn new(fonts: &mut Fonts, mark: usize, text: &str, size: i32, line: i32) -> Writing {
        let mut writing = Writing { mark, editor: fonts.editor(text, size, line), size, line };
        writing.drive(fonts, |d| d.move_to_text_end());
        writing
    }

    fn drive<R>(&mut self, fonts: &mut Fonts, act: impl FnOnce(&mut PlainEditorDriver<'_, Brush>) -> R) -> R {
        act(&mut self.editor.driver(&mut fonts.fonts, &mut fonts.layouts))
    }

    /// The text as it shows, with the syllable being composed.
    pub fn text(&self) -> &str {
        self.editor.raw_text()
    }

    /// Follow the balloon's text size and line length.
    pub fn follow(&mut self, fonts: &mut Fonts, size: i32, line: i32) {
        if (size, line) == (self.size, self.line) {
            return;
        }
        // The editor cannot change its text size, so a new one takes over.
        self.settle(fonts);
        let selection = self.editor.raw_selection().text_range();
        self.editor = fonts.editor(self.text(), size, line);
        (self.size, self.line) = (size, line);
        self.drive(fonts, |d| d.select_byte_range(selection.start, selection.end));
    }

    /// Keep the syllable being composed as it is. Do this before anything
    /// that moves the caret or leaves the balloon, or the syllable is lost.
    pub fn settle(&mut self, fonts: &mut Fonts) {
        if self.editor.is_composing() {
            self.drive(fonts, |d| d.finish_compose());
        }
    }

    pub fn insert(&mut self, fonts: &mut Fonts, text: &str) {
        self.settle(fonts);
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.drive(fonts, |d| d.insert_or_replace_selection(&text));
    }

    /// A press at a point of the text. `clicks` counts quick ones in a row.
    pub fn press(&mut self, fonts: &mut Fonts, (x, y): (f32, f32), clicks: u32, extend: bool) {
        self.settle(fonts);
        self.drive(fonts, |d| match clicks {
            2 => d.select_word_at_point(x, y),
            3.. => d.select_hard_line_at_point(x, y),
            _ if extend => d.shift_click_extension(x, y),
            _ => d.move_to_point(x, y),
        });
    }

    pub fn drag(&mut self, fonts: &mut Fonts, (x, y): (f32, f32)) {
        self.drive(fonts, |d| d.extend_selection_to_point(x, y));
    }

    pub fn event(&mut self, fonts: &mut Fonts, event: &Event) -> Reply {
        match event {
            Event::Text(text) if text.chars().all(|c| !c.is_control()) => {
                self.settle(fonts);
                self.drive(fonts, |d| d.insert_or_replace_selection(text));
                Reply::Done
            }
            Event::Ime(ime) => {
                self.compose(fonts, ime);
                Reply::Done
            }
            Event::Key { key, pressed: true, modifiers, .. } => self.key(fonts, *key, *modifiers),
            _ => Reply::Ignored,
        }
    }

    fn compose(&mut self, fonts: &mut Fonts, ime: &ImeEvent) {
        let composing = self.editor.is_composing();
        match ime {
            // An empty one also arrives when nothing is being composed, and
            // must not clear the selection then.
            ImeEvent::Preedit { text, .. } if text.is_empty() && !composing => {}
            ImeEvent::Preedit { text, .. } if text.is_empty() => self.drive(fonts, |d| d.clear_compose()),
            ImeEvent::Preedit { text, .. } => {
                // The caret goes after the syllable. Microsoft's Korean input
                // method always reports it before (winit issue 4919).
                self.drive(fonts, |d| d.set_compose(text, Some((text.len(), text.len()))));
            }
            ImeEvent::Commit(text) => self.drive(fonts, |d| {
                if composing {
                    d.clear_compose();
                }
                if !text.is_empty() && text != "\n" && text != "\r" {
                    d.insert_or_replace_selection(text);
                }
            }),
            _ => {}
        }
    }

    fn key(&mut self, fonts: &mut Fonts, key: Key, held: Modifiers) -> Reply {
        let (word, extend) = (held.command, held.shift);
        if held.command {
            match key {
                Key::C | Key::X | Key::Insert => {
                    self.settle(fonts);
                    let Some(text) = self.editor.selected_text().map(str::to_owned) else { return Reply::Done };
                    if key == Key::X {
                        self.drive(fonts, |d| d.delete_selection());
                    }
                    return Reply::Copy(text);
                }
                Key::V => return Reply::Paste,
                Key::Enter => return Reply::Leave,
                Key::A => {
                    self.settle(fonts);
                    self.drive(fonts, |d| d.select_all());
                    return Reply::Done;
                }
                Key::ArrowLeft
                | Key::ArrowRight
                | Key::ArrowUp
                | Key::ArrowDown
                | Key::Home
                | Key::End
                | Key::Backspace
                | Key::Delete => {}
                _ => return Reply::Ignored,
            }
        }
        if key == Key::Escape {
            return Reply::Leave;
        }
        if key == Key::Insert && extend {
            return Reply::Paste;
        }
        // Shift alone arrives here too, in the middle of a syllable such as 있.
        // Only keys that do something to the text may end it.
        let moves = matches!(key, Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown);
        if !moves && !matches!(key, Key::Enter | Key::Backspace | Key::Delete | Key::Home | Key::End) {
            return Reply::Ignored;
        }
        self.settle(fonts);
        self.drive(fonts, |d| {
            match (key, word, extend) {
                (Key::Enter, ..) => d.insert_or_replace_selection("\n"),
                (Key::Backspace, false, _) => d.backdelete(),
                (Key::Backspace, true, _) => d.backdelete_word(),
                (Key::Delete, false, _) => d.delete(),
                (Key::Delete, true, _) => d.delete_word(),
                (Key::ArrowLeft, false, false) => d.move_left(),
                (Key::ArrowLeft, false, true) => d.select_left(),
                (Key::ArrowLeft, true, false) => d.move_word_left(),
                (Key::ArrowLeft, true, true) => d.select_word_left(),
                (Key::ArrowRight, false, false) => d.move_right(),
                (Key::ArrowRight, false, true) => d.select_right(),
                (Key::ArrowRight, true, false) => d.move_word_right(),
                (Key::ArrowRight, true, true) => d.select_word_right(),
                (Key::ArrowUp, _, false) => d.move_up(),
                (Key::ArrowUp, _, true) => d.select_up(),
                (Key::ArrowDown, _, false) => d.move_down(),
                (Key::ArrowDown, _, true) => d.select_down(),
                (Key::Home, false, false) => d.move_to_line_start(),
                (Key::Home, false, true) => d.select_to_line_start(),
                (Key::Home, true, false) => d.move_to_text_start(),
                (Key::Home, true, true) => d.select_to_text_start(),
                (Key::End, false, false) => d.move_to_line_end(),
                (Key::End, false, true) => d.select_to_line_end(),
                (Key::End, true, false) => d.move_to_text_end(),
                (Key::End, true, true) => d.select_to_text_end(),
                _ => return Reply::Ignored,
            }
            Reply::Done
        })
    }

    /// Where the caret is, relative to the start of the text.
    pub fn caret(&self) -> Option<BoundingBox> {
        self.editor.cursor_geometry(1.0)
    }

    pub fn selection(&self) -> Vec<BoundingBox> {
        self.editor.selection_geometry().into_iter().map(|(area, _)| area).collect()
    }

    /// The syllable being composed, to be underlined.
    pub fn composing(&self) -> Vec<BoundingBox> {
        let (Some(range), Some(layout)) = (self.editor.raw_compose().clone(), self.editor.try_layout()) else {
            return Vec::new();
        };
        let at = |index| parley::Cursor::from_byte_index(layout, index, parley::Affinity::Downstream);
        let selection = parley::Selection::new(at(range.start), at(range.end));
        selection.geometry(layout).into_iter().map(|(area, _)| area).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(text: &str) -> (Fonts, Writing) {
        let mut fonts = Fonts::default();
        let writing = Writing::new(&mut fonts, 0, text, 16, 320);
        (fonts, writing)
    }

    fn pre(text: &str) -> Event {
        Event::Ime(ImeEvent::Preedit { text: text.into(), active_range_chars: None })
    }

    fn commit(text: &str) -> Event {
        Event::Ime(ImeEvent::Commit(text.into()))
    }

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    fn feed(fonts: &mut Fonts, writing: &mut Writing, events: &[Event]) {
        for event in events {
            assert_eq!(writing.event(fonts, event), Reply::Done, "{event:?}");
        }
    }

    #[test]
    fn shift_and_ctrl_do_not_break_up_a_syllable() {
        for key in [Key::ShiftLeft, Key::ShiftRight, Key::ControlLeft, Key::AltLeft] {
            let (mut fonts, mut writing) = start("");
            feed(&mut fonts, &mut writing, &[pre("ㅇ"), pre("이")]);
            let held = if key == Key::ControlLeft { Modifiers::COMMAND } else { Modifiers::SHIFT };
            assert_eq!(writing.event(&mut fonts, &press(key, held)), Reply::Ignored);
            feed(
                &mut fonts,
                &mut writing,
                &[pre("있"), pre(""), commit("있"), pre("ㄷ"), pre("다"), pre(""), commit("다")],
            );
            assert_eq!(writing.text(), "있다", "{key:?}");
        }
    }

    #[test]
    fn hangul_is_composed_as_windows_reports_it() {
        let cases: [(&str, &[Event], &str); 5] = [
            (
                "two syllables",
                &[pre("ㅎ"), pre("하"), pre("한"), pre(""), commit("한"), pre("ㄱ"), pre("글"), pre(""), commit("글")],
                "한글",
            ),
            (
                "a final consonant moving on: 각 and ㅏ make 가가",
                &[pre("ㄱ"), pre("가"), pre("각"), pre(""), commit("가"), pre("가"), pre(""), commit("가")],
                "가가",
            ),
            ("a commit without the empty preedit before it", &[pre("ㅎ"), pre("하"), commit("하")], "하"),
            ("a syllable deleted while composing", &[pre("ㅎ"), pre("하"), pre("ㅎ"), pre("")], ""),
            (
                "then a Latin letter and Enter",
                &[pre("가"), pre(""), commit("가"), Event::Text("A".into()), press(Key::Enter, Modifiers::NONE)],
                "가A\n",
            ),
        ];
        for (name, events, want) in cases {
            let (mut fonts, mut w) = start("");
            feed(&mut fonts, &mut w, events);
            assert_eq!(w.text(), want, "{name}");
        }
    }

    #[test]
    fn a_syllable_half_typed_is_shown_and_kept_when_leaving() {
        let (mut fonts, mut w) = start("금액 ");
        feed(&mut fonts, &mut w, &[pre("ㅎ"), pre("화"), pre("확")]);
        assert_eq!(w.text(), "금액 확");
        assert_eq!(w.composing().len(), 1);
        let (caret, syllable) = (w.caret().expect("a caret"), w.composing()[0]);
        assert!((caret.x0 - syllable.x1).abs() < 1.5, "the caret is after it: {caret:?} {syllable:?}");
        w.settle(&mut fonts);
        assert_eq!(w.text(), "금액 확");
        assert!(w.composing().is_empty());
        // The input method then reports that nothing is being composed.
        feed(&mut fonts, &mut w, &[pre("")]);
        assert_eq!(w.text(), "금액 확");
    }

    #[test]
    fn clicking_elsewhere_in_the_text_keeps_the_syllable_and_moves_on_from_there() {
        let (mut fonts, mut w) = start("뒤");
        feed(&mut fonts, &mut w, &[pre("앞")]);
        w.press(&mut fonts, (0.0, 8.0), 1, false);
        feed(&mut fonts, &mut w, &[pre(""), pre("새"), pre(""), commit("새")]);
        assert_eq!(w.text(), "새뒤앞");
    }

    #[test]
    fn composing_replaces_the_selection() {
        let (mut fonts, mut w) = start("old text");
        feed(&mut fonts, &mut w, &[press(Key::A, Modifiers::COMMAND), pre("ㅅ"), pre("새"), pre(""), commit("새")]);
        assert_eq!(w.text(), "새");
    }

    #[test]
    fn keys_move_select_copy_and_delete() {
        let (mut fonts, mut w) = start("one two three");
        let word_back = press(Key::ArrowLeft, Modifiers::COMMAND | Modifiers::SHIFT);
        feed(&mut fonts, &mut w, &[word_back]);
        assert_eq!(w.event(&mut fonts, &press(Key::C, Modifiers::COMMAND)), Reply::Copy("three".into()));
        assert_eq!(w.event(&mut fonts, &press(Key::X, Modifiers::COMMAND)), Reply::Copy("three".into()));
        assert_eq!(w.text(), "one two ");
        assert_eq!(w.event(&mut fonts, &press(Key::V, Modifiers::COMMAND)), Reply::Paste);
        w.insert(&mut fonts, "3\r\n4");
        assert_eq!(w.text(), "one two 3\n4");
        feed(&mut fonts, &mut w, &[press(Key::Home, Modifiers::COMMAND), press(Key::Delete, Modifiers::COMMAND)]);
        assert_eq!(w.text().trim_start(), "two 3\n4");
        assert_eq!(w.event(&mut fonts, &press(Key::Escape, Modifiers::NONE)), Reply::Leave);
        assert_eq!(w.event(&mut fonts, &press(Key::S, Modifiers::COMMAND)), Reply::Ignored, "left to the window");
    }

    #[test]
    fn changing_the_text_size_keeps_the_text_and_the_caret() {
        let (mut fonts, mut w) = start("abc");
        feed(&mut fonts, &mut w, &[press(Key::ArrowLeft, Modifiers::NONE), pre("가")]);
        w.follow(&mut fonts, 36, 200);
        assert_eq!(w.text(), "ab가c");
        feed(&mut fonts, &mut w, &[Event::Text("!".into())]);
        assert_eq!(w.text(), "ab가!c");
    }
}
