//! The UI Automation client: the element under a point and its parents.
//!
//! The detection and automatic scrolling workers each own a client. Every call can wait for the program
//! under the cursor, up to the timeouts set here, so it must never run on the
//! UI thread or the hook thread. Only scroll properties, rectangles, process ids and window
//! handles are read; never names or text.

use std::collections::HashSet;

use capta_core::geom::{Point, Rect};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationElement, IUIAutomationScrollPattern,
    IUIAutomationTreeWalker, UIA_BoundingRectanglePropertyId, UIA_IsOffscreenPropertyId,
    UIA_NativeWindowHandlePropertyId, UIA_ProcessIdPropertyId, UIA_ScrollHorizontallyScrollablePropertyId,
    UIA_ScrollPatternId, UIA_ScrollVerticallyScrollablePropertyId,
};
use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;
use windows::core::Result;

use crate::window;

/// UI Automation gives up connecting to a program that does not answer after
/// this long...
const CONNECTION_TIMEOUT_MS: u32 = 400;
/// ...and on any one call to it after this long.
const TRANSACTION_TIMEOUT_MS: u32 = 800;

pub struct Uia {
    client: IUIAutomation2,
    cache: IUIAutomationCacheRequest,
    walker: IUIAutomationTreeWalker,
    root: HWND,
    /// Windows already woken, so each is asked once.
    warmed: HashSet<isize>,
}

/// An element with its rectangle and window already fetched.
pub struct Element(IUIAutomationElement);

impl Element {
    pub fn pattern(&self) -> Option<IUIAutomationScrollPattern> {
        // SAFETY: reading the pattern cached with this element, on its COM thread.
        unsafe { self.0.GetCachedPatternAs(UIA_ScrollPatternId) }.ok()
    }
    pub fn pane(&self) -> Option<capta_core::scroll::Pane> {
        let pattern = self.pattern()?;
        // SAFETY: both properties are part of the cache request.
        let (vertical, horizontal) = unsafe {
            (
                pattern.CachedVerticallyScrollable().ok()?.as_bool(),
                pattern.CachedHorizontallyScrollable().ok()?.as_bool(),
            )
        };
        let area = self.rect()?;
        (vertical || horizontal).then_some(capta_core::scroll::Pane { area, vertical, horizontal })
    }

    /// Where it is on screen, or `None` when it says it is offscreen.
    pub fn rect(&self) -> Option<Rect> {
        // SAFETY: cached properties read from a live COM object.
        unsafe {
            if self.0.CachedIsOffscreen().is_ok_and(|b| b.0 != 0) {
                return None;
            }
            let r = self.0.CachedBoundingRectangle().ok()?;
            Some(Rect::new(r.left, r.top, r.right, r.bottom))
        }
    }

    fn window(&self) -> HWND {
        // SAFETY: as above.
        unsafe { self.0.CachedNativeWindowHandle() }.unwrap_or_default()
    }
}

impl Uia {
    /// Create the client. The calling thread must already be in the COM
    /// multithreaded apartment.
    pub fn new() -> Result<Uia> {
        // SAFETY: COM calls on an initialised thread; the objects are released
        // when `Uia` is dropped on the same thread.
        unsafe {
            let client: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            client.SetConnectionTimeout(CONNECTION_TIMEOUT_MS)?;
            client.SetTransactionTimeout(TRANSACTION_TIMEOUT_MS)?;
            let cache = client.CreateCacheRequest()?;
            cache.AddPattern(UIA_ScrollPatternId)?;
            cache.AddProperty(UIA_ScrollVerticallyScrollablePropertyId)?;
            cache.AddProperty(UIA_ScrollHorizontallyScrollablePropertyId)?;
            for property in [
                UIA_BoundingRectanglePropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_NativeWindowHandlePropertyId,
                UIA_ProcessIdPropertyId,
            ] {
                cache.AddProperty(property)?;
            }
            let walker = client.ControlViewWalker()?;
            Ok(Uia { client, cache, walker, root: GetDesktopWindow(), warmed: HashSet::new() })
        }
    }

    /// The innermost element at `p`, or `None` when it belongs to capta.
    pub fn element_at(&self, p: Point) -> Result<Option<Element>> {
        // SAFETY: a COM call with a valid cache request.
        let element = unsafe { self.client.ElementFromPointBuildCache(POINT { x: p.x, y: p.y }, &self.cache)? };
        // SAFETY: a cached property of the element just returned.
        let own = unsafe { element.CachedProcessId().is_ok_and(|pid| pid.cast_unsigned() == GetCurrentProcessId()) };
        Ok((!own).then_some(Element(element)))
    }

    /// The element's parent, or `None` if it has none or on failure.
    pub fn parent(&self, e: &Element) -> Option<Element> {
        // SAFETY: a COM call with a valid element and cache request.
        unsafe { self.walker.GetParentElementBuildCache(&e.0, &self.cache) }.ok().map(Element)
    }

    /// Whether the element is the top-level window `top` or the desktop, where
    /// walking up stops: the window level comes from the window manager.
    pub fn is_window(&self, e: &Element, top: Option<HWND>) -> bool {
        let h = e.window();
        !h.is_invalid() && (h == self.root || Some(h) == top)
    }

    /// Ask every visible window once for its first element. Chromium and
    /// Electron build their element tree only when first asked, so without
    /// this their first lookups find one large pane. `stop` is checked between
    /// windows, so a waiting point is delayed by one window at most. Returns
    /// how many windows were newly woken.
    pub fn warm_up(&mut self, stop: impl Fn() -> bool) -> usize {
        let visible = window::visible_top_windows();
        // Forget closed windows, so a handle reused by a new one is asked too.
        self.warmed.retain(|h| visible.iter().any(|v| v.0 as isize == *h));
        let mut woken = 0;
        for h in visible {
            if stop() {
                break;
            }
            if !self.warmed.insert(h.0 as isize) {
                continue;
            }
            // SAFETY: COM calls with a window handle; failures are ignored,
            // and a window that fails is not asked again.
            unsafe {
                if let Ok(e) = self.client.ElementFromHandle(h) {
                    let _ = self.walker.GetFirstChildElement(&e);
                }
            }
            woken += 1;
        }
        woken
    }
}
