//! Fonts and line breaking, the same for typing, for the screen and for the
//! exported image.

use parley::{
    Alignment, FontContext, FontFamily, FontWeight, Layout, LayoutContext, LineHeight, OverflowWrap, PlainEditor,
    StyleProperty, WordBreak,
};

/// Colours are chosen when the text is drawn, not while it is laid out.
pub type Brush = ();

/// Segoe UI has no Korean, which Malgun Gothic adds. The others stand in on
/// systems without those two.
const FAMILIES: &str = "'Segoe UI', 'Malgun Gothic', 'Helvetica Neue', 'Apple SD Gothic Neo', sans-serif";
pub const BALLOON_WEIGHT: f32 = 500.0;
pub const STICKER_WEIGHT: f32 = 700.0;
const LINE_HEIGHT: f32 = 1.35;

/// Lays out text. Making one looks up the system's fonts, which takes about
/// 0.1 s.
pub struct Fonts {
    pub fonts: FontContext,
    pub layouts: LayoutContext<Brush>,
}

impl Default for Fonts {
    fn default() -> Fonts {
        Fonts::new()
    }
}

impl Fonts {
    pub fn new() -> Fonts {
        Fonts { fonts: FontContext::new(), layouts: LayoutContext::new() }
    }

    /// Lay `text` out at `size` pixels, wrapped at `line` pixels if given.
    pub fn lay_out(&mut self, text: &str, size: f32, weight: f32, line: Option<f32>) -> Layout<Brush> {
        let mut builder = self.layouts.ranged_builder(&mut self.fonts, text, 1.0, true);
        builder.push_default(StyleProperty::FontSize(size));
        for style in styles(weight) {
            builder.push_default(style);
        }
        let mut layout = builder.build(text);
        layout.set_alignment(Alignment::Start, parley::AlignmentOptions::default());
        layout.break_all_lines(line);
        layout
    }

    /// Width and height of a balloon's text in whole pixels.
    pub fn measure(&mut self, text: &str, size: i32, line: i32) -> (i32, i32) {
        let layout = self.lay_out(text, to_f32(size), BALLOON_WEIGHT, Some(to_f32(line)));
        (up(layout.width()), up(layout.height()))
    }

    /// An editor holding `text`, laid out exactly as [`Fonts::lay_out`] does.
    pub fn editor(&mut self, text: &str, size: i32, line: i32) -> PlainEditor<Brush> {
        let mut editor = PlainEditor::new(to_f32(size));
        for style in styles(BALLOON_WEIGHT) {
            editor.edit_styles().insert(style);
        }
        editor.set_width(Some(to_f32(line)));
        editor.set_text(text);
        editor.refresh_layout(&mut self.fonts, &mut self.layouts);
        editor
    }

    /// The bytes of the first of `families` that is installed, at the weight
    /// nearest to `weight`, and its index in a collection file.
    pub fn file(&mut self, families: &[&str], weight: f32) -> Option<(Vec<u8>, u32)> {
        let collection = &mut self.fonts.collection;
        let family = families.iter().find_map(|name| collection.family_by_name(name))?;
        let far = |w: FontWeight| (w.value() - weight).abs();
        let font = family.fonts().iter().min_by(|a, b| far(a.weight()).total_cmp(&far(b.weight())))?;
        let blob = font.load(None)?;
        Some((blob.data().to_vec(), font.index()))
    }
}

fn styles(weight: f32) -> [StyleProperty<'static, Brush>; 5] {
    [
        StyleProperty::FontFamily(FontFamily::Source(FAMILIES.into())),
        StyleProperty::FontWeight(FontWeight::new(weight)),
        StyleProperty::LineHeight(LineHeight::FontSizeRelative(LINE_HEIGHT)),
        // Korean wraps at spaces, but a word wider than the balloon still
        // wraps inside.
        StyleProperty::WordBreak(WordBreak::KeepAll),
        StyleProperty::OverflowWrap(OverflowWrap::Anywhere),
    ]
}

/// Sizes in pixels are far below where `f32` loses whole numbers.
#[expect(clippy::cast_precision_loss, reason = "see above")]
pub const fn to_f32(v: i32) -> f32 {
    v as f32
}

fn up(v: f32) -> i32 {
    capta_core::edit::round(f64::from(v.ceil()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(fonts: &mut Fonts, text: &str, line: f32) -> Vec<String> {
        let layout = fonts.lay_out(text, 16.0, BALLOON_WEIGHT, Some(line));
        layout.lines().map(|l| text[l.text_range()].trim_end().to_owned()).collect()
    }

    #[test]
    fn korean_wraps_at_spaces_and_long_words_still_fit() {
        let mut fonts = Fonts::new();
        let text = "전기 대비 증가한 매출채권의 회수 가능성을 확인해 주세요";
        let wrapped = lines(&mut fonts, text, 160.0);
        assert!(wrapped.len() > 2, "{wrapped:?}");
        assert_eq!(wrapped.join(" "), text, "broken only at spaces");
        let long = "가나다라마바사아자차카타파하가나다라마바사아자차카타파하";
        let layout = fonts.lay_out(long, 16.0, BALLOON_WEIGHT, Some(100.0));
        assert!(layout.lines().count() > 2 && layout.width() <= 100.0);
    }

    #[test]
    fn typing_is_laid_out_like_the_finished_text() {
        let mut fonts = Fonts::new();
        let text = "첫 줄 first line\n둘째 줄은 더 길어서 여러 줄로 나뉩니다. It wraps.";
        for (size, line) in [(16, 320), (26, 150)] {
            let done = fonts.lay_out(text, to_f32(size), BALLOON_WEIGHT, Some(to_f32(line)));
            let editor = fonts.editor(text, size, line);
            let typed = editor.try_layout().expect("laid out");
            let shape = |l: &Layout<Brush>| {
                l.lines().map(|x| (x.text_range(), x.metrics().advance.to_bits())).collect::<Vec<_>>()
            };
            assert_eq!(shape(&done), shape(typed));
            assert!(done.lines().count() >= 3);
        }
    }
}
