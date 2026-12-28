//! The strip of recent captures.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use capta_core::image::Image;
use eframe::egui::{
    self, Align2, Color32, ColorImage, Context, FontId, Pos2, Rect, Role, Sense, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Ui, Vec2, WidgetInfo, pos2, vec2,
};

use crate::bars::Act;
use crate::icons::{Icon, Icons};
use crate::language::tr;
use crate::library::{CaptureId, Listing};
use crate::storage::Page;
use crate::theme::{self, ACCENT, BAR, EDGE, HOVER, QUIET, RADIUS, TEXT};
use crate::tr_format;

pub const HEIGHT: f32 = 118.0;
const TILE: Vec2 = vec2(128.0, 80.0);

#[derive(Default)]
pub struct Strip {
    pub listing: Listing,
    selected: Vec<CaptureId>,
    anchor: Option<CaptureId>,
    loaded: bool,
    more: bool,
    captures: Vec<(CaptureId, Option<TextureHandle>)>,
}

impl Strip {
    pub fn new(listing: Listing) -> Self {
        Self { listing, ..Self::default() }
    }

    pub fn fill(&mut self, ctx: &Context, page: Page) {
        self.loaded = true;
        self.more = page.more;
        let load = |image: Image| {
            let count = |v: i32| usize::try_from(v).unwrap_or(0);
            let size = [count(image.width()), count(image.height())];
            let color = |p: &u32| {
                let [b, g, r, a] = p.to_le_bytes();
                Color32::from_rgba_premultiplied(r, g, b, a)
            };
            let picture = ColorImage::new(size, image.pixels().iter().map(color).collect());
            ctx.load_texture("recent", picture, TextureOptions::LINEAR)
        };
        self.captures = page.captures.into_iter().map(|(id, img)| (id, img.map(load))).collect();
        let visible = |id: &CaptureId| self.captures.iter().any(|(item, _)| item == id);
        self.selected.retain(visible);
        self.anchor = self.anchor.filter(visible).or_else(|| self.selected.first().copied());
    }

    pub fn clear_selection(&mut self) -> bool {
        self.selected.clear();
        self.anchor.take().is_some()
    }

    pub fn targets(&self, id: CaptureId) -> Vec<CaptureId> {
        if self.selected.contains(&id) { self.selected.clone() } else { vec![id] }
    }

    fn select(&mut self, id: CaptureId, current: Option<CaptureId>, toggle: bool, range: bool) {
        let index = |target| self.captures.iter().position(|(item, _)| *item == target);
        let current = current.filter(|&item| index(item).is_some());
        if self.anchor.is_none() {
            self.selected.extend(current);
        }
        if range {
            let anchor = *self.anchor.get_or_insert(current.unwrap_or(id));
            let end = index(id).expect("clicked thumbnail");
            let start = index(anchor).unwrap_or(end);
            if !toggle {
                self.selected.clear();
            }
            for &(item, _) in &self.captures[start.min(end)..=start.max(end)] {
                if !self.selected.contains(&item) {
                    self.selected.push(item);
                }
            }
        } else {
            self.anchor = Some(id);
            if let Some(at) = self.selected.iter().position(|&item| item == id) {
                self.selected.remove(at);
            } else {
                self.selected.push(id);
            }
        }
    }

    pub const fn is_empty(&self) -> bool {
        self.captures.is_empty()
    }

    /// `current` is the capture that is open, and `add` whether another can be
    /// added to it.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        icons: &mut Icons,
        current: Option<CaptureId>,
        add: bool,
        act: &mut Option<Act>,
    ) {
        let listing = self.listing;
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
            let (icon, name, tip) = if listing.trash {
                (Icon::Recent, tr("Back to Recent", "최근 캡처로"), tr("Show recent captures", "최근 캡처 보기"))
            } else {
                (Icon::Delete, tr("Trash", "휴지통"), tr("Restore deleted captures", "삭제한 캡처 복원"))
            };
            if shortcut(ui, icons, icon, name, tip) {
                *act = Some(Act::Listing(Listing { trash: !listing.trash, page: 0 }));
            }
            egui::ScrollArea::horizontal().id_salt(listing).auto_shrink([false, false]).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                    if listing.page > 0 {
                        if shortcut(
                            ui,
                            icons,
                            Icon::Undo,
                            tr("Newer", "최근 캡처"),
                            tr("Show newer captures", "더 최근 캡처 보기"),
                        ) {
                            *act = Some(Act::Listing(Listing { page: listing.page - 1, ..listing }));
                        }
                    } else if !listing.trash
                        && shortcut(
                            ui,
                            icons,
                            Icon::New,
                            tr("New image", "새 이미지"),
                            tr("Start with an empty image (Ctrl+N)", "빈 화면에서 시작 (Ctrl+N)"),
                        )
                    {
                        *act = Some(Act::New);
                    }
                    if listing.trash && self.loaded && self.is_empty() {
                        ui.label(tr("Trash is empty", "휴지통이 비어 있습니다"));
                    }
                    let mut clicked = None;
                    for (id, picture) in &self.captures {
                        ui.push_id(id, |ui| {
                            if self.capture(ui, icons, (*id, picture.as_ref()), current == Some(*id), add, act) {
                                clicked = Some(*id);
                            }
                        });
                    }
                    if let Some(id) = clicked {
                        let held = ui.input(|i| i.modifiers);
                        let toggle = held.ctrl || held.command;
                        if toggle || held.shift {
                            self.select(id, current, toggle, held.shift);
                        } else {
                            self.clear_selection();
                            if listing.trash {
                                *act = Some(Act::Trash(id, false));
                            } else if current != Some(id) {
                                *act = Some(Act::OpenCapture(id));
                            }
                        }
                    }
                    if self.more
                        && shortcut(
                            ui,
                            icons,
                            Icon::Redo,
                            tr("Older", "이전 캡처"),
                            tr("Show older captures", "이전 캡처 보기"),
                        )
                    {
                        *act = Some(Act::Listing(Listing { page: listing.page + 1, ..listing }));
                    }
                });
            });
        });
    }
}

fn shortcut(ui: &mut Ui, icons: &mut Icons, icon: Icon, name: &str, tip: &str) -> bool {
    let (rect, response) = tile(ui, vec2(88.0, TILE.y), name, false);
    icons.paint(ui.painter(), icon, rect.center(), 22.0, TEXT);
    caption(ui, rect, name, TEXT);
    response.on_hover_text(tip).clicked()
}

impl Strip {
    fn capture(
        &self,
        ui: &mut Ui,
        icons: &mut Icons,
        (id, picture): (CaptureId, Option<&TextureHandle>),
        current: bool,
        add: bool,
        act: &mut Option<Act>,
    ) -> bool {
        let trash = self.listing.trash;
        let selected = self.selected.contains(&id);
        let count = if selected { self.selected.len() } else { 1 };
        let age = age(id, SystemTime::now());
        let label = if trash { tr("Restore", "복원") } else { tr("Capture", "캡처") };
        let (rect, response) =
            tile(ui, TILE, &format!("{label}, {age}"), selected || (current && self.anchor.is_none()));
        if let Some(picture) = picture {
            let room = rect.shrink(4.0);
            let size = picture.resolution_vec2();
            let size = size * (room.width() / size.x).min(room.height() / size.y).min(1.0);
            let all = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            ui.painter().image(picture.id(), Rect::from_center_size(rect.center(), size), all, Color32::WHITE);
        } else {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                tr("No preview", "미리 보기 없음"),
                FontId::proportional(12.0),
                QUIET,
            );
        }
        if selected {
            let at = rect.left_top() + vec2(13.0, 13.0);
            ui.painter().circle_filled(at, 9.0, ACCENT);
            icons.paint(ui.painter(), Icon::Check, at, 15.0, theme::ON_ACCENT);
        }
        if trash {
            caption(ui, rect, &format!("{label}  ·  {age}"), TEXT);
        } else {
            caption(ui, rect, &age, if current || selected { TEXT } else { QUIET });
        }
        response.container_context_menu(|ui| {
            ui.set_min_width(148.0);
            ui.spacing_mut().button_padding = vec2(8.0, 6.0);
            if !trash && !current && count == 1 {
                if ui.button(tr("Open", "열기")).clicked() {
                    *act = Some(Act::OpenCapture(id));
                    ui.close();
                }
                if add && ui.button(tr("Add to this image", "현재 이미지에 추가")).clicked() {
                    *act = Some(Act::AddCapture(id));
                    ui.close();
                }
                ui.separator();
            }
            let action = match (trash, count) {
                (true, 1) => label.to_owned(),
                (true, _) => tr_format!("Restore {count} captures", "캡처 {count}개 복원"),
                (false, 1) => tr("Move to Trash", "휴지통으로 이동").to_owned(),
                (false, _) => tr_format!("Move {count} captures to Trash", "캡처 {count}개 휴지통으로 이동"),
            };
            if ui.button(action).clicked() {
                *act = Some(Act::Trash(id, !trash));
                ui.close();
            }
        });
        // The small button belongs to the tile: it shows while the pointer is
        // anywhere on it.
        let small = Rect::from_min_size(rect.right_top() + vec2(-28.0, 4.0), vec2(24.0, 24.0));
        let modified = ui.input(|i| i.modifiers.ctrl || i.modifiers.command || i.modifiers.shift);
        if !trash && add && !current && !modified && self.anchor.is_none() && ui.rect_contains_pointer(rect) {
            let plus = ui.interact(small, response.id.with("add"), Sense::click());
            plus.widget_info(|| WidgetInfo::labeled(Role::Button, true, tr("Add to this image", "현재 이미지에 추가")));
            ui.painter().rect_filled(small, RADIUS, if plus.hovered() { ACCENT } else { BAR });
            let color = if plus.hovered() { theme::ON_ACCENT } else { TEXT };
            icons.paint(ui.painter(), Icon::Plus, small.center(), 16.0, color);
            if plus.on_hover_text(tr("Add to this image", "현재 이미지에 추가")).clicked() {
                *act = Some(Act::AddCapture(id));
            }
        }
        response
            .on_hover_text(tr(
                "Ctrl+click to toggle • Shift+click for a range • Right-click for options",
                "Ctrl+클릭으로 개별 선택 · Shift+클릭으로 범위 선택 · 오른쪽 클릭으로 메뉴 열기",
            ))
            .clicked()
    }
}

/// A picture to choose, `size` large, with room for a caption below it. The
/// outer 4 points of the picture are for its rings.
pub fn tile(ui: &mut Ui, size: Vec2, name: &str, current: bool) -> (Rect, egui::Response) {
    let (all, response) = ui.allocate_exact_size(size + vec2(0.0, 18.0), Sense::click());
    let rect = Rect::from_min_size(all.min, size);
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, current, name));
    ui.painter().rect_filled(rect, RADIUS, if response.hovered() { HOVER } else { theme::STAGE });
    let line = if current { Stroke::new(2.0, ACCENT) } else { Stroke::new(1.0, EDGE) };
    ui.painter().rect_stroke(rect, RADIUS, line, StrokeKind::Inside);
    if response.has_focus() {
        let inner = if current { rect.shrink(2.0) } else { rect };
        ui.painter().rect_stroke(inner, RADIUS, Stroke::new(2.0, TEXT), StrokeKind::Inside);
    }
    (rect, response)
}

pub fn caption(ui: &Ui, rect: Rect, text: &str, color: Color32) {
    let at = pos2(rect.center().x, rect.bottom() + 10.0);
    ui.painter().text(at, Align2::CENTER_CENTER, text, FontId::proportional(11.0), color);
}

/// How long ago a capture was taken, in words.
fn age(id: CaptureId, now: SystemTime) -> String {
    let taken = UNIX_EPOCH + Duration::from_millis(u64::try_from(id.0).unwrap_or(0));
    let minutes = now.duration_since(taken).unwrap_or_default().as_secs() / 60;
    match minutes {
        0 => tr("Just now", "방금").into(),
        1..60 => {
            tr_format!("{minutes} min ago", "{minutes}분 전")
        }
        60..1440 => format!("{}{}", minutes / 60, tr(" h ago", "시간 전")),
        1440..2880 => tr("1 day ago", "1일 전").into(),
        _ => format!("{}{}", minutes / 1440, tr(" days ago", "일 전")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_uses_display_order_and_keeps_its_anchor() {
        let [first, second, third, fourth, last] = [90, 55, 44, 22, 1].map(CaptureId);
        let mut strip = Strip {
            captures: [first, second, third, fourth, last].into_iter().map(|id| (id, None)).collect(),
            ..Strip::default()
        };
        strip.select(first, Some(fourth), false, true);
        assert_eq!(strip.selected, [first, second, third, fourth]);
        strip.select(third, Some(fourth), false, true);
        assert_eq!(strip.selected, [third, fourth]);
        strip.select(first, Some(fourth), true, false);
        strip.select(second, Some(fourth), true, true);
        assert_eq!(strip.selected, [third, fourth, first, second]);
        assert_eq!(strip.targets(last), [last]);
        strip.select(fourth, Some(fourth), true, false);
        assert_eq!(strip.selected, [third, first, second]);
        assert!(strip.clear_selection());
        assert_eq!(strip.targets(third), [third]);
    }

    #[test]
    fn ages_read_as_people_say_them() {
        let id = CaptureId(1_000_000_000_000);
        let after = |s: u64| age(id, UNIX_EPOCH + Duration::from_secs(1_000_000_000 + s));
        assert_eq!(after(20), "Just now");
        assert_eq!(after(5 * 60), "5 min ago");
        assert_eq!(after(3 * 3600), "3 h ago");
        assert_eq!(after(47 * 3600), "1 day ago", "which can be the day before yesterday");
        assert_eq!(after(9 * 86400), "9 days ago");
    }
}
