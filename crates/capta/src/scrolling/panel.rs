use super::Status;
use crate::messages::{WM_APP_SCROLL, post};
use crate::overlay::{create_font, create_window, draw_text, release_font, show_on_top, update_layered};
use crate::screen::{self, Dib};
use capta_core::geom::{Point, Rect};
use capta_core::image::Image;
use capta_core::marks::{ACCENT, LOUPE_FRAME, TOOLBAR_EDGE, scale};
use capta_core::scroll::PanelLayout;
use capta_editor::language::tr;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, MA_NOACTIVATE, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WM_HOTKEY,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use windows::core::{Result, w};

unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE.cast_signed() as isize),
        WM_HOTKEY => post(WM_APP_SCROLL, WPARAM(hwnd.0 as usize), LPARAM(if w.0 == 1 { -1 } else { -2 })),
        WM_LBUTTONUP => post(WM_APP_SCROLL, WPARAM(hwnd.0 as usize), l),
        // SAFETY: default handling of the original arguments.
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    LRESULT(0)
}

pub(super) struct Panel {
    hwnd: HWND,
    layout: PanelLayout,
    surface: Dib,
    dpi: u32,
}

impl Panel {
    pub fn new(area: Rect) -> Result<Self> {
        let (_, dpi) = screen::monitor_at(area.center());
        let layout = PanelLayout::place(area, screen::monitor(area.center()).work, dpi);
        let r = layout.bounds;
        let surface = Dib::new(r.width(), r.height())?;
        let style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let hwnd = create_window(w!("capta.scroll"), Some(panel_proc), w!("capta"), style, r)?;
        let panel = Self { hwnd, layout, surface, dpi };
        // SAFETY: own window. Fail closed when it would overlap the shot.
        unsafe {
            if let Err(e) = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)
                && r.intersect(&area).is_some()
            {
                return Err(e);
            }
            RegisterHotKey(Some(hwnd), 1, MOD_NOREPEAT, u32::from(VK_RETURN.0))?;
            RegisterHotKey(Some(hwnd), 2, MOD_NOREPEAT, u32::from(VK_ESCAPE.0))?;
        }
        Ok(panel)
    }
    pub fn action(&self, w: WPARAM, l: LPARAM) -> Option<bool> {
        if w.0 != self.hwnd.0 as usize {
            return None;
        }
        match l.0 {
            -1 => Some(true),
            -2 => Some(false),
            n => self.layout.action(Point::new(i32::try_from(n & 65535).ok()?, i32::try_from((n >> 16) & 65535).ok()?)),
        }
    }
    pub fn draw(&mut self, image: &Image, status: Status) -> Result<()> {
        let layout = &self.layout;
        let mut canvas = self.surface.canvas();
        let all = canvas.bounds();
        canvas.fill(all, LOUPE_FRAME);
        canvas.outline(all, scale(1, self.dpi), TOOLBAR_EDGE);
        let small = layout.thumbnail(image);
        let center = layout.picture.center();
        canvas.draw(&small, Point::new(center.x - small.width() / 2, center.y - small.height() / 2));
        canvas.fill(layout.done, ACCENT);
        canvas.fill(layout.cancel, 0xff42_4242);
        let font = create_font(scale(14, self.dpi));
        let mut label = |text: &str, r, color| {
            draw_text(&mut self.surface, font, &text.encode_utf16().collect::<Vec<_>>(), r, color);
        };
        let hint = match status {
            Status::Manual => tr("Scroll slowly down or right", "천천히 아래나 오른쪽으로 스크롤"),
            Status::Auto => tr("Scrolling automatically", "자동 스크롤 중"),
            Status::Lost => tr("Scroll back slightly to reconnect", "조금 뒤로 스크롤해 다시 연결하세요"),
            Status::Limit => tr("Size limit reached", "최대 크기에 도달했습니다"),
            Status::Unsupported => tr("Auto stopped. Scroll manually", "자동 중단. 직접 스크롤하세요"),
            Status::Ready => tr("Capture complete", "캡처 완료"),
        };
        label(hint, layout.hint, 0x00ff_ffff);
        label(&format!("{} × {} px", image.width(), image.height()), layout.size, 0x00cc_cccc);
        label(tr("Done  ↵", "완료  ↵"), layout.done, 0x0015_1515);
        label(tr("Cancel  Esc", "취소  Esc"), layout.cancel, 0x00ff_ffff);
        release_font(self.surface.dc, font);
        update_layered(self.hwnd, self.surface.dc, layout.bounds, None)?;
        show_on_top(self.hwnd)
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        // SAFETY: hotkeys and window belong to this panel on this thread.
        unsafe {
            let _ = UnregisterHotKey(Some(self.hwnd), 1);
            let _ = UnregisterHotKey(Some(self.hwnd), 2);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
