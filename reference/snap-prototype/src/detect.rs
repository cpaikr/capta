//! Element detection under a screen point: UI Automation first, then child HWND,
//! then the top-level window.
//!
//! [`hwnd_hit`] uses only window-manager calls that do not send messages to the
//! target app (WindowFromPoint only sends WM_NCHITTEST to windows of the calling
//! thread), so it is safe on any thread even if the target app is hung.
//! [`Detector`] owns the COM UIA client and must stay on the MTA worker thread that
//! created it.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, PWSTR};

use crate::geom::{Level, Monitor, Rect, Source, build_chain};

/// UIA gives up connecting to an unresponsive provider after this long.
const UIA_CONNECTION_TIMEOUT_MS: u32 = 400;
/// ...and on any single cross-process call after this long.
const UIA_TRANSACTION_TIMEOUT_MS: u32 = 800;
/// Stop walking up the UIA tree after this much time; the chain is then completed
/// with the top-level window.
const ANCESTOR_WALK_BUDGET: Duration = Duration::from_millis(250);
const MAX_ANCESTORS: usize = 40;

pub fn rect_from(r: RECT) -> Rect {
    Rect::new(r.left, r.top, r.right, r.bottom)
}

pub fn virtual_desktop() -> Rect {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        Rect::new(x, y, x + GetSystemMetrics(SM_CXVIRTUALSCREEN), y + GetSystemMetrics(SM_CYVIRTUALSCREEN))
    }
}

/// The monitor under a point, with and without its taskbar.
pub fn monitor_at(x: i32, y: i32) -> Monitor {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let ok = unsafe { GetMonitorInfoW(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), &mut info) };
    if ok.as_bool() {
        Monitor { full: rect_from(info.rcMonitor), work: rect_from(info.rcWork) }
    } else {
        let all = virtual_desktop();
        Monitor { full: all, work: all }
    }
}

fn window_rect(h: HWND) -> Rect {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    rect_from(r)
}

/// Visible frame of a top-level window (excludes the invisible resize borders and
/// shadow that GetWindowRect includes on Windows 10/11).
pub fn frame_rect(h: HWND) -> Rect {
    let mut r = RECT::default();
    let ok = unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut _,
            size_of::<RECT>() as u32,
        )
    };
    if ok.is_ok() && !rect_from(r).is_empty() { rect_from(r) } else { window_rect(h) }
}

pub struct HwndHit {
    pub top: HWND,
    pub window: Rect,
    /// Child windows from the hit window outwards, then the top-level window.
    pub chain: Vec<Level>,
    /// WindowFromPoint returned one of our own windows (the overlay).
    pub hit_own: bool,
    pub pid: u32,
}

pub fn hwnd_hit(x: i32, y: i32) -> Option<HwndHit> {
    unsafe {
        let hit = WindowFromPoint(POINT { x, y });
        if hit.is_invalid() {
            return None;
        }
        let top = GetAncestor(hit, GA_ROOT);
        let top = if top.is_invalid() { hit } else { top };
        let mut pid = 0u32;
        GetWindowThreadProcessId(top, Some(&mut pid));
        let mut chain = Vec::new();
        let mut h = hit;
        while !h.is_invalid() && h != top {
            if IsWindowVisible(h).as_bool() {
                chain.push(Level { rect: window_rect(h), source: Source::ChildWindow, kind: "Window" });
            }
            h = GetAncestor(h, GA_PARENT);
        }
        let window = frame_rect(top);
        chain.push(Level { rect: window, source: Source::TopWindow, kind: "Window" });
        Some(HwndHit { top, window, chain, hit_own: pid == GetCurrentProcessId(), pid })
    }
}

/// Detection without UIA, for when the UIA worker is slow or stuck.
pub fn detect_hwnd_only(x: i32, y: i32) -> Vec<Level> {
    match hwnd_hit(x, y) {
        Some(h) if !h.hit_own => build_chain(h.chain, x, y, h.window, virtual_desktop(), monitor_at(x, y)),
        _ => Vec::new(),
    }
}

#[derive(Debug, Clone)]
pub struct Detection {
    pub x: i32,
    pub y: i32,
    pub levels: Vec<Level>,
    /// Latency of the ElementFromPoint call alone.
    pub uia_ms: f64,
    /// Time until the innermost element was known (HWND work + ElementFromPoint).
    pub leaf_ms: f64,
    /// Time including the ancestor walk.
    pub total_ms: f64,
    /// False for the early leaf-only result; true once ancestors were walked.
    pub is_final: bool,
    pub uia_failed: bool,
    /// UIA or WindowFromPoint resolved to one of our own windows (the overlay).
    pub hit_overlay: bool,
    /// Executable name of the top-level window's process ("?" if unknown).
    pub process: String,
}

pub struct Detector {
    uia: IUIAutomation,
    cache: IUIAutomationCacheRequest,
    walker: IUIAutomationTreeWalker,
    own_pid: u32,
    desktop_hwnd: HWND,
    names: HashMap<u32, String>,
    warmed: HashSet<isize>,
}

impl Detector {
    /// The calling thread must already be in the COM MTA.
    pub fn new() -> windows::core::Result<Detector> {
        unsafe {
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            if let Ok(u2) = uia.cast::<IUIAutomation2>() {
                u2.SetConnectionTimeout(UIA_CONNECTION_TIMEOUT_MS)?;
                u2.SetTransactionTimeout(UIA_TRANSACTION_TIMEOUT_MS)?;
            }
            let cache = uia.CreateCacheRequest()?;
            for p in [
                UIA_BoundingRectanglePropertyId,
                UIA_ControlTypePropertyId,
                UIA_ProcessIdPropertyId,
                UIA_NativeWindowHandlePropertyId,
                UIA_IsOffscreenPropertyId,
            ] {
                cache.AddProperty(p)?;
            }
            let walker = uia.ControlViewWalker()?;
            Ok(Detector {
                uia,
                cache,
                walker,
                own_pid: GetCurrentProcessId(),
                desktop_hwnd: GetDesktopWindow(),
                names: HashMap::new(),
                warmed: HashSet::new(),
            })
        }
    }

    /// Resolve the chain under (x, y). The innermost element is reported through
    /// `on_leaf` as soon as it is known, so the highlight does not wait for the
    /// ancestor walk. The walk polls `stale` between UIA calls and gives up (returns
    /// None) once a newer cursor point is waiting.
    pub fn detect(
        &mut self,
        x: i32,
        y: i32,
        on_leaf: &mut dyn FnMut(&Detection),
        stale: &dyn Fn() -> bool,
    ) -> Option<Detection> {
        let t0 = Instant::now();
        let desktop = virtual_desktop();
        let hw = hwnd_hit(x, y);
        let mut hit_overlay = hw.as_ref().is_some_and(|h| h.hit_own);
        let process = hw.as_ref().map(|h| self.process_name(h.pid)).unwrap_or_else(|| "?".into());
        let top = hw.as_ref().map(|h| h.top);

        let t1 = Instant::now();
        let leaf = unsafe { self.uia.ElementFromPointBuildCache(POINT { x, y }, &self.cache) };
        let uia_ms = ms(t1.elapsed());
        let uia_failed = leaf.is_err();
        let mut uia_levels = Vec::new();
        let mut walk_from = None;
        if let Ok(leaf) = leaf {
            if unsafe { leaf.CachedProcessId() }.is_ok_and(|p| p as u32 == self.own_pid) {
                hit_overlay = true;
            } else {
                uia_levels.extend(level_of(&leaf));
                if !self.is_window_or_root(&leaf, top) {
                    walk_from = Some(leaf);
                }
            }
        }
        let leaf_ms = ms(t0.elapsed());
        let mut d = Detection {
            x,
            y,
            levels: assemble(&hw, uia_levels.clone(), x, y, desktop),
            uia_ms,
            leaf_ms,
            total_ms: leaf_ms,
            is_final: walk_from.is_none(),
            uia_failed,
            hit_overlay,
            process,
        };
        let Some(mut cur) = walk_from else { return Some(d) };
        on_leaf(&d);
        // The walk gets its own budget: a slow leaf query must not starve it.
        let walk_start = Instant::now();

        for _ in 0..MAX_ANCESTORS {
            if stale() {
                return None;
            }
            if walk_start.elapsed() > ANCESTOR_WALK_BUDGET {
                break; // chain is completed with the top-level window below
            }
            let Ok(parent) = (unsafe { self.walker.GetParentElementBuildCache(&cur, &self.cache) }) else { break };
            let hwnd = unsafe { parent.CachedNativeWindowHandle() }.unwrap_or_default();
            if !hwnd.is_invalid() && hwnd == self.desktop_hwnd {
                break; // UIA root: the whole desktop is not a useful target
            }
            uia_levels.extend(level_of(&parent));
            if self.is_window_or_root(&parent, top) {
                break;
            }
            cur = parent;
        }
        d.levels = assemble(&hw, uia_levels, x, y, desktop);
        d.total_ms = ms(t0.elapsed());
        d.is_final = true;
        Some(d)
    }

    fn is_window_or_root(&self, e: &IUIAutomationElement, top: Option<HWND>) -> bool {
        let hwnd = unsafe { e.CachedNativeWindowHandle() }.unwrap_or_default();
        !hwnd.is_invalid() && (hwnd == self.desktop_hwnd || top == Some(hwnd))
    }

    fn process_name(&mut self, pid: u32) -> String {
        self.names.entry(pid).or_insert_with(|| process_name(pid)).clone()
    }

    /// Touch every visible top-level window once through UIA. Chromium/Electron only
    /// build their accessibility tree after the first UIA client query, so without
    /// this the first point lookups in those apps return one big pane. `stop` is
    /// polled between windows so a pending cursor query is never delayed by more than
    /// one window. Returns how many windows were newly warmed.
    pub fn prewarm(&mut self, stop: impl Fn() -> bool) -> usize {
        let mut n = 0;
        for h in visible_top_windows() {
            if stop() {
                break;
            }
            if !self.warmed.insert(h.0 as isize) {
                continue;
            }
            unsafe {
                if let Ok(e) = self.uia.ElementFromHandle(h) {
                    let _ = self.walker.GetFirstChildElement(&e);
                }
            }
            n += 1;
        }
        n
    }
}

fn level_of(e: &IUIAutomationElement) -> Option<Level> {
    unsafe {
        if e.CachedIsOffscreen().is_ok_and(|b| b.as_bool()) {
            return None;
        }
        let r = e.CachedBoundingRectangle().ok()?;
        let kind = e.CachedControlType().map(|c| control_type_name(c.0)).unwrap_or("?");
        Some(Level { rect: rect_from(r), source: Source::Uia, kind })
    }
}

/// UIA levels, then the top-level window, then the screen levels. Child HWNDs only when UIA gave nothing:
/// mixing both trees would interleave unrelated rects.
fn assemble(hw: &Option<HwndHit>, mut cands: Vec<Level>, x: i32, y: i32, desktop: Rect) -> Vec<Level> {
    let monitor = monitor_at(x, y);
    match hw {
        Some(h) if !h.hit_own => {
            if cands.is_empty() {
                cands.extend(h.chain.iter().cloned());
            } else {
                cands.extend(h.chain.last().cloned());
            }
            build_chain(cands, x, y, h.window, desktop, monitor)
        }
        // No usable HWND: clip UIA rects to the desktop only.
        _ => build_chain(cands, x, y, desktop, desktop, monitor),
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

pub fn process_name(pid: u32) -> String {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return "?".into() };
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(h);
        if ok.is_err() {
            return "?".into();
        }
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        path.rsplit('\\').next().unwrap_or("?").to_string()
    }
}

/// Visible, non-minimized, non-cloaked top-level windows of other processes.
pub fn visible_top_windows() -> Vec<HWND> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let out = unsafe { &mut *(l.0 as *mut Vec<HWND>) };
        unsafe {
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                return true.into();
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let r = frame_rect(h);
            if cloaked == 0 && pid != GetCurrentProcessId() && r.width() >= 50 && r.height() >= 50 {
                out.push(h);
            }
        }
        true.into()
    }
    let mut out: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut out as *mut Vec<HWND> as isize));
    }
    out
}

pub fn control_type_name(id: i32) -> &'static str {
    const NAMES: [&str; 41] = [
        "Button", "Calendar", "CheckBox", "ComboBox", "Edit", "Hyperlink", "Image", "ListItem", "List", "Menu",
        "MenuBar", "MenuItem", "ProgressBar", "RadioButton", "ScrollBar", "Slider", "Spinner", "StatusBar", "Tab",
        "TabItem", "Text", "ToolBar", "ToolTip", "Tree", "TreeItem", "Custom", "Group", "Thumb", "DataGrid",
        "DataItem", "Document", "SplitButton", "Window", "Pane", "Header", "HeaderItem", "Table", "TitleBar",
        "Separator", "SemanticZoom", "AppBar",
    ];
    usize::try_from(id - 50000).ok().and_then(|i| NAMES.get(i)).copied().unwrap_or("Unknown")
}

#[cfg(test)]
mod tests {
    use super::control_type_name;

    #[test]
    fn control_type_names_match_uia_ids() {
        assert_eq!(control_type_name(50000), "Button");
        assert_eq!(control_type_name(50033), "Pane");
        assert_eq!(control_type_name(50040), "AppBar");
        assert_eq!(control_type_name(49999), "Unknown");
        assert_eq!(control_type_name(50041), "Unknown");
    }
}
