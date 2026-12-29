//! A draft shared by both settings tabs. Only Apply changes the tray.
use crate::Host;
use crate::language::tr;
use crate::theme::{ACCENT, BAR, BAR_RADIUS, CHOSEN, EDGE, ERROR, ON_ACCENT, ON_CHOSEN, QUIET, SHADOW};
use capta_core::settings::{CaptureMode, MAX_SECONDS, Settings};
use capta_core::shortcuts::{self, KEYS, MODIFIERS, Shortcut};
use eframe::egui::{self, Align, Button, ComboBox, Context, Frame, Id, Layout, Modal, RichText, Ui, vec2};
use std::time::Duration;

pub struct Preferences {
    original: Result<Settings, String>,
    draft: Settings,
    capture_tab: bool,
    problem: Option<String>,
}

impl Preferences {
    pub fn new(original: Result<Settings, String>) -> Self {
        Self { draft: original.as_ref().copied().unwrap_or_default(), original, capture_tab: false, problem: None }
    }

    /// True when dismissed or successfully applied.
    pub fn show(&mut self, ctx: &Context, host: &mut dyn Host) -> bool {
        let frame =
            Frame::new().inner_margin(20).corner_radius(BAR_RADIUS).shadow(SHADOW).fill(BAR).stroke((1.0, EDGE));
        let dialog = Modal::new(Id::unique("capta-preferences")).frame(frame).show(ctx, |ui| self.content(ui, host));
        dialog.inner || dialog.should_close()
    }

    fn content(&mut self, ui: &mut Ui, host: &mut dyn Host) -> bool {
        ui.set_width(460.0);
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        ui.spacing_mut().interact_size.y = 26.0;
        ui.visuals_mut().selection.bg_fill = CHOSEN;
        ui.visuals_mut().selection.stroke.color = ON_CHOSEN;
        ui.visuals_mut().hyperlink_color = ON_CHOSEN;
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("Settings", "설정")).size(19.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (capture, label) in [(true, tr("Capture", "캡처")), (false, tr("Global shortcuts", "전역 단축키"))]
                {
                    let on = capture == self.capture_tab;
                    let text = RichText::new(label).color(if on { ON_CHOSEN } else { QUIET });
                    if ui.selectable_label(on, text).clicked() {
                        self.capture_tab = capture;
                    }
                }
            });
        });
        ui.separator();
        let Ok(original) = self.original else {
            ui.colored_label(
                ERROR,
                tr(
                    "Check settings.toml using Open settings file in the tray, then reopen Settings.",
                    "트레이에서 설정 파일 열기를 선택해 settings.toml을 확인한 후 설정을 다시 여세요.",
                ),
            );
            if let Err(message) = &self.original {
                ui.label(message);
            }
            return ui.button(tr("Close", "닫기")).clicked();
        };
        let before = self.draft;
        ui.allocate_ui(vec2(460.0, 180.0), |ui| {
            ui.set_min_height(180.0);
            if self.capture_tab {
                capture(ui, &mut self.draft);
            } else {
                shortcuts(ui, &mut self.draft);
                ui.add_space(3.0);
                let help = tr(
                    "If Print Screen opens Snipping Tool, turn off the Print Screen shortcut in Accessibility > Keyboard. Then return here and click Apply.",
                    "Print Screen을 누르면 캡처 도구가 열리나요? 접근성 > 키보드에서 Print Screen으로 화면 캡처 열기를 끈 뒤 여기서 적용을 누르세요.",
                );
                ui.colored_label(QUIET, help);
                let link = tr("Open Windows keyboard settings", "Windows 키보드 설정 열기");
                if ui.link(link).clicked() {
                    self.problem = host.keyboard_settings().err();
                }
            }
        });
        if before != self.draft {
            self.problem = None;
        }
        let invalid = validation(&self.draft);
        if let Some(problem) = invalid.or(self.problem.as_deref()) {
            ui.colored_label(ERROR, problem);
        }
        ui.separator();
        let mut close = false;
        ui.horizontal(|ui| {
            if ui.button(tr("Restore defaults", "기본값 복원")).clicked() {
                if self.capture_tab {
                    self.draft = Settings { shortcuts: self.draft.shortcuts, ..Settings::default() };
                } else {
                    self.draft.shortcuts = shortcuts::DEFAULTS;
                }
                self.problem = None;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let apply = Button::new(RichText::new(tr("Apply", "적용")).color(ON_ACCENT))
                    .fill(ACCENT)
                    .min_size(vec2(88.0, 30.0));
                if ui.add_enabled(invalid.is_none(), apply).clicked() {
                    match host.apply_preferences(original, self.draft) {
                        Ok(()) => close = true,
                        Err(message) => self.problem = Some(message),
                    }
                }
                if ui.button(tr("Cancel", "취소")).clicked() {
                    close = true;
                }
            });
        });
        close
    }
}

fn validation(draft: &Settings) -> Option<&'static str> {
    if draft.shortcuts.iter().flatten().any(|k| !k.valid()) {
        Some(tr("Add Ctrl or Alt to a letter or number.", "문자나 숫자를 쓰려면 Ctrl 또는 Alt를 추가하세요."))
    } else if shortcuts::duplicate(draft.shortcuts).is_some() {
        Some(tr("Choose a different shortcut for each action.", "각 동작에 서로 다른 단축키를 지정하세요."))
    } else {
        None
    }
}

fn row_label(ui: &mut Ui, name: &str) -> Id {
    ui.allocate_ui_with_layout(vec2(166.0, 26.0), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_width(166.0);
        ui.label(name).id
    })
    .inner
}

fn shortcuts(ui: &mut Ui, draft: &mut Settings) {
    let names = [
        tr("Capture region", "영역 캡처"),
        tr("Repeat last region", "마지막 영역 다시 캡처"),
        tr("Open editor", "편집기 열기"),
    ];
    let plain = tr("No modifier", "조합 키 없음");
    let off = tr("Off", "사용 안 함");
    egui::Grid::new("global-shortcuts").min_col_width(0.0).spacing(vec2(10.0, 8.0)).show(ui, |ui| {
        for (index, (name, slot)) in names.into_iter().zip(&mut draft.shortcuts).enumerate() {
            let label = row_label(ui, name);
            let mut mods = slot.map_or("", |s| s.modifiers);
            let mut key = slot.map_or("", |s| s.key);
            ui.add_enabled_ui(slot.is_some(), |ui| {
                ComboBox::from_id_salt(("mods", index))
                    .width(135.0)
                    .selected_text(if mods.is_empty() { plain } else { mods })
                    .show_ui(ui, |ui| {
                        for m in MODIFIERS {
                            ui.selectable_value(&mut mods, m, if m.is_empty() { plain } else { m });
                        }
                    })
                    .response
                    .labelled_by(label);
            });
            ComboBox::from_id_salt(("key", index))
                .width(135.0)
                .height(174.0)
                .selected_text(if key.is_empty() { off } else { key })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut key, "", off);
                    for &k in KEYS {
                        ui.selectable_value(&mut key, k, k);
                    }
                })
                .response
                .labelled_by(label);
            *slot = (!key.is_empty()).then_some(Shortcut { modifiers: mods, key });
            ui.end_row();
        }
    });
}

fn capture(ui: &mut Ui, draft: &mut Settings) {
    ui.horizontal(|ui| {
        row_label(ui, tr("Screen during selection", "영역 선택 중 화면"));
        ui.selectable_value(&mut draft.capture, CaptureMode::Frozen, tr("Freeze", "정지"));
        ui.selectable_value(&mut draft.capture, CaptureMode::Live, tr("Keep live", "실시간"));
    });
    ui.checkbox(&mut draft.include_cursor, tr("Include mouse pointer", "마우스 포인터 포함"));
    ui.checkbox(&mut draft.adjust_region, tr("Adjust selection before copying", "복사 전에 영역 조정"));
    for (label, value, min) in [
        (tr("Capture delay", "캡처 지연 시간"), &mut draft.delay, 1),
        (tr("Preview duration", "미리 보기 시간"), &mut draft.preview, 0),
    ] {
        ui.horizontal(|ui| {
            let field = row_label(ui, label);
            let mut seconds = value.as_secs();
            ui.add(egui::DragValue::new(&mut seconds).range(min..=MAX_SECONDS).suffix(tr(" sec", "초")))
                .labelled_by(field);
            *value = Duration::from_secs(seconds);
            if min == 0 {
                ui.colored_label(QUIET, tr("0 hides the preview", "0초로 설정하면 표시하지 않음"));
            }
        });
    }
    ui.checkbox(&mut draft.automatic_updates, tr("Automatically check for updates", "자동으로 업데이트 확인"));
}
