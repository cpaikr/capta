//! How the window looks: the capture toolbar's colours, and Segoe UI.

use std::sync::Arc;

use capta_core::edit::Color;
use eframe::egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Shadow, Stroke, Theme,
};

use crate::text::Fonts;

/// The bars, as the capture toolbar.
pub const BAR: Color32 = Color32::from_rgb(0x20, 0x20, 0x20);
/// Behind the image.
pub const STAGE: Color32 = Color32::from_rgb(0x2E, 0x2E, 0x2E);
pub const EDGE: Color32 = Color32::from_rgb(0x50, 0x50, 0x50);
/// Lines between parts of the window, quieter than the edge of a control.
pub const LINE: Color32 = Color32::from_rgb(0x3A, 0x3A, 0x3A);
pub const HOVER: Color32 = Color32::from_rgb(0x38, 0x38, 0x38);
pub const PRESSED: Color32 = Color32::from_rgb(0x48, 0x48, 0x48);
pub const TEXT: Color32 = Color32::from_rgb(0xF2, 0xF2, 0xF2);
pub const QUIET: Color32 = Color32::from_rgb(0xB8, 0xB8, 0xB8);
pub const DISABLED: Color32 = Color32::from_rgb(0x70, 0x70, 0x70);
pub const ACCENT: Color32 = Color32::from_rgb(0xFF, 0x8C, 0x00);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0xFF, 0xA0, 0x2B);
/// Around the colours to choose from.
pub const SWATCH_EDGE: Color32 = Color32::from_rgb(0x80, 0x80, 0x80);
/// Text and icons on the accent.
pub const ON_ACCENT: Color32 = Color32::from_rgb(0x20, 0x14, 0x00);
/// Behind the chosen one of several.
pub const CHOSEN: Color32 = Color32::from_rgb(0x4A, 0x32, 0x10);
pub const ON_CHOSEN: Color32 = Color32::from_rgb(0xFF, 0xB0, 0x4D);
pub const ERROR: Color32 = Color32::from_rgb(0xFF, 0x9C, 0x8F);
/// Over what a crop or cut-out takes away.
pub const DIM: Color32 = Color32::from_black_alpha(150);
pub const RADIUS: CornerRadius = CornerRadius::same(4);
/// Of a bar that lies over the image.
pub const BAR_RADIUS: CornerRadius = CornerRadius::same(10);
/// Under everything that lies over something else.
pub const SHADOW: Shadow = Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(110) };

pub const INK: [Color; 8] = [
    Color(0xE5_3935),
    Color(0xF5_7C00),
    Color(0xFD_D835),
    Color(0x43_A047),
    Color(0x1E_88E5),
    Color(0x8E_24AA),
    Color(0x20_2020),
    Color(0x75_7575),
];
pub const INK_NAMES: [&str; 8] = ["Red", "Orange", "Yellow", "Green", "Blue", "Purple", "Black", "Grey"];
pub const MARKER: [Color; 5] =
    [Color(0xFF_EB3B), Color(0xA5_F2A0), Color(0x90_E0FF), Color(0xFF_B3D1), Color(0xFF_CC80)];
pub const MARKER_NAMES: [&str; 5] = ["Yellow", "Green", "Blue", "Pink", "Orange"];

pub fn screen(color: Color) -> Color32 {
    let [b, g, r, _] = color.0.to_le_bytes();
    Color32::from_rgb(r, g, b)
}

pub const fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn apply(ctx: &Context, fonts: &mut Fonts) {
    ctx.set_theme(Theme::Dark);
    ctx.set_fonts(definitions(fonts));
    // Ctrl with plus, minus and 0 zoom the image, not the window.
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    ctx.global_style_mut(|style| {
        style.interaction.tooltip_delay = 0.45;
        style.interaction.selectable_labels = false;
        // An ordinary mouse wheel moves the strip of captures sideways.
        style.always_scroll_the_only_direction = true;
        let v = &mut style.visuals;
        v.panel_fill = BAR;
        v.window_fill = Color32::from_rgb(0x2B, 0x2B, 0x2B);
        v.window_stroke = Stroke::new(1.0, EDGE);
        v.menu_corner_radius = RADIUS;
        v.popup_shadow = SHADOW;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = CHOSEN;
        v.selection.stroke = Stroke::new(1.0, ACCENT);
    });
}

/// Windows' own fonts where they are installed. egui's stand in elsewhere, and
/// for the few characters those lack.
fn definitions(fonts: &mut Fonts) -> FontDefinitions {
    let mut all = FontDefinitions::default();
    let wanted: [(&str, &[&str]); 2] =
        [("text", &["Segoe UI", "Helvetica Neue"]), ("korean", &["Malgun Gothic", "Apple SD Gothic Neo"])];
    let mut order = Vec::new();
    for (name, families) in wanted {
        if let Some((bytes, index)) = fonts.file(families, 400.0) {
            let mut data = FontData::from_owned(bytes);
            data.index = index;
            data.tweak = FontTweak::default();
            all.font_data.insert(name.into(), Arc::new(data));
            order.push(name.to_owned());
        }
    }
    let list = all.families.entry(FontFamily::Proportional).or_default();
    order.append(list);
    *list = order;
    all
}
