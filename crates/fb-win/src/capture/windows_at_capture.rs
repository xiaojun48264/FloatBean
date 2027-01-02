//! Snapshot z-order before the editor covers the desktop. Keep geometry only.
use super::PhysicalCoordinates;
use fb_core::{ControlBounds, RectPx};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT},
    Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
    System::Com::*,
    UI::{Accessibility::*, WindowsAndMessaging::*},
};
use windows::core::BOOL;

#[derive(Debug, Clone, Copy)]
pub struct CaptureWindow {
    handle: usize,
    process: u32,
    pub(super) frame: RECT,
    pub(super) screen: RectPx,
    pub bounds: RectPx,
}

fn visible_frame(hwnd: HWND) -> Option<RECT> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        if cloaked != 0 {
            return None;
        }
        let mut r = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut r).cast(),
            size_of::<RECT>() as u32,
        )
        .is_err()
        {
            GetWindowRect(hwnd, &mut r).ok()?;
        }
        Some(r)
    }
}

fn clipped(r: RECT, screen: RectPx, bounds: RectPx) -> Option<RectPx> {
    let x = r.left.saturating_sub(screen.x).max(bounds.x);
    let y = r.top.saturating_sub(screen.y).max(bounds.y);
    let right = r
        .right
        .saturating_sub(screen.x)
        .min(bounds.x + bounds.width as i32);
    let bottom = r
        .bottom
        .saturating_sub(screen.y)
        .min(bounds.y + bounds.height as i32);
    (right > x && bottom > y).then(|| RectPx::new(x, y, (right - x) as u32, (bottom - y) as u32))
}

impl CaptureWindow {
    pub fn belongs_to(&self, process: u32) -> bool {
        self.process == process
    }

    pub fn visible(screen: RectPx) -> Vec<Self> {
        let Some(_dpi) = PhysicalCoordinates::enter() else {
            return vec![];
        };
        unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
            // EnumWindows calls this synchronously on the enumerating thread.
            let (screen, list) = unsafe { &mut *(data.0 as *mut (RectPx, Vec<CaptureWindow>)) };
            let mut process = 0;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process)) };
            if process != 0
                && let Some(frame) = visible_frame(hwnd)
                && let Some(bounds) = clipped(
                    frame,
                    *screen,
                    RectPx::new(0, 0, screen.width, screen.height),
                )
                && bounds.width >= 4
                && bounds.height >= 4
            {
                list.push(CaptureWindow {
                    handle: hwnd.0 as usize,
                    process,
                    frame,
                    screen: *screen,
                    bounds,
                });
            }
            BOOL(1)
        }
        let mut data = (screen, Vec::<CaptureWindow>::new());
        unsafe {
            let _ = EnumWindows(Some(visit), LPARAM((&raw mut data) as isize));
        }
        data.1
    }

    pub(super) fn checked_handle(&self) -> Option<HWND> {
        let hwnd = HWND(self.handle as *mut _);
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        (pid == self.process && visible_frame(hwnd)? == self.frame).then_some(hwnd)
    }

    /// Runs on a dedicated MTA, never the Rune thread. Do not request names,
    /// values, text patterns or other content from accessibility providers.
    pub fn controls(&self) -> Vec<ControlBounds> {
        let Some(_dpi) = PhysicalCoordinates::enter() else {
            return vec![];
        };
        let Some(hwnd) = self.checked_handle() else {
            return vec![];
        };
        let mut rects = Vec::new();
        unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                return rects;
            }
            let _ = (|| -> windows::core::Result<()> {
                let automation = automation()?;
                let cache = automation.CreateCacheRequest()?;
                cache.AddProperty(UIA_BoundingRectanglePropertyId)?;
                cache.AddProperty(UIA_IsOffscreenPropertyId)?;
                cache.SetTreeScope(TreeScope_Subtree)?;
                cache.SetTreeFilter(&automation.RawViewCondition()?)?;
                cache.SetAutomationElementMode(AutomationElementMode_None)?;
                let root = automation.ElementFromHandleBuildCache(hwnd, &cache)?;
                // Consume a single cached snapshot. Layout-only or invisible
                // nodes must not break a visible descendant's parent chain.
                let mut pending = vec![(root, None::<usize>)];
                let mut budget = 4096;
                while let Some((node, parent)) = pending.pop() {
                    let Ok(children) = node.GetCachedChildren() else {
                        continue;
                    };
                    let count = children.Length()?.min(budget);
                    budget -= count;
                    for i in 0..count {
                        let Ok(item) = children.GetElement(i) else {
                            continue;
                        };
                        let mut next = parent;
                        if !item.CachedIsOffscreen().is_ok_and(|v| v.as_bool())
                            && let Ok(r) = item.CachedBoundingRectangle()
                            && let Some(rect) = clipped(r, self.screen, self.bounds)
                            && rect != self.bounds
                            && rect.width >= 4
                            && rect.height >= 4
                        {
                            next = Some(rects.len());
                            rects.push(ControlBounds { rect, parent });
                        }
                        if budget > 0 {
                            pending.push((item, next));
                        }
                    }
                }
                Ok(())
            })();
            CoUninitialize();
        }
        rects
    }

    // Some providers (notably WPF) route synthetic wheel messages using the
    // actual pointer/focus. Bind input to the smallest vertical scroll
    // provider containing the selected center, never to the focused control.
    pub(super) fn scroll_control(
        &self,
        center: windows::Win32::Foundation::POINT,
        upward: bool,
        before_send: impl FnOnce() -> bool,
    ) -> bool {
        let Some(_dpi) = PhysicalCoordinates::enter() else {
            return false;
        };
        let Some(hwnd) = self.checked_handle() else {
            return false;
        };
        unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                return false;
            }
            let result = (|| -> windows::core::Result<bool> {
                let uia = automation()?;
                let root = uia.ElementFromHandle(hwnd)?;
                let cache = uia.CreateCacheRequest()?;
                cache.AddProperty(UIA_BoundingRectanglePropertyId)?;
                cache.AddProperty(UIA_ScrollVerticallyScrollablePropertyId)?;
                cache.AddPattern(UIA_ScrollPatternId)?;
                let list = root.FindAllBuildCache(
                    TreeScope_Subtree,
                    &uia.ControlViewCondition()?,
                    &cache,
                )?;
                let mut best = None;
                let mut area = i64::MAX;
                for i in 0..list.Length()?.min(4096) {
                    let item = list.GetElement(i)?;
                    let Ok(r) = item.CachedBoundingRectangle() else {
                        continue;
                    };
                    if center.x < r.left
                        || center.y < r.top
                        || center.x >= r.right
                        || center.y >= r.bottom
                    {
                        continue;
                    }
                    let size = i64::from(r.right.saturating_sub(r.left))
                        * i64::from(r.bottom.saturating_sub(r.top));
                    if size < area
                        && let Ok(pattern) = item
                            .GetCachedPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)
                        && pattern
                            .CachedVerticallyScrollable()
                            .is_ok_and(|v| v.as_bool())
                    {
                        area = size;
                        best = Some(pattern);
                    }
                }
                let Some(pattern) = best else {
                    return Ok(false);
                };
                if self.checked_handle().is_none() || !crate::interactive_session() {
                    return Ok(false);
                }
                let direction = if upward {
                    ScrollAmount_SmallDecrement
                } else {
                    ScrollAmount_SmallIncrement
                };
                if !before_send() {
                    return Ok(false);
                }
                pattern.Scroll(ScrollAmount_NoAmount, direction)?;
                Ok(true)
            })();
            CoUninitialize();
            result.unwrap_or(false)
        }
    }
}

fn automation() -> windows::core::Result<IUIAutomation2> {
    unsafe {
        let uia: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        uia.SetConnectionTimeout(300)?;
        uia.SetTransactionTimeout(500)?;
        uia.SetAutoSetFocus(false)?;
        Ok(uia)
    }
}
