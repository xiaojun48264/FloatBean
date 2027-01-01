//! Physical placement inputs for the non-activating island. No screen capture.
use fb_core::{DisplayInfo, RectPx};
use windows::Win32::{
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::{
        EnumThreadWindows, GWL_EXSTYLE, GetWindowLongW, GetWindowTextW, SetWindowLongW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    },
};
use windows::{
    Win32::{
        Foundation::{ERROR_SUCCESS, GetLastError, HWND, LPARAM, POINT, RECT, SetLastError},
        Graphics::Gdi::{
            EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONULL,
            MONITORINFO, MapWindowPoints, MonitorFromPoint, MonitorFromWindow,
        },
        System::Threading::GetCurrentProcessId,
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
            WindowsAndMessaging::{
                GetClassNameW, GetClientRect, GetCursorPos, GetDesktopWindow, GetForegroundWindow,
                GetShellWindow, GetSystemMetrics, GetWindowThreadProcessId, IsIconic,
                IsWindowVisible, MONITORINFOF_PRIMARY, SM_CMONITORS, SPI_GETCLIENTAREAANIMATION,
                SystemParametersInfoW, WindowFromPoint,
            },
        },
    },
    core::BOOL,
};

pub fn system_preferences_path() -> Option<std::path::PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .filter(|base| base.is_absolute())
        .map(|base| base.join("FloatBean").join("settings.json"))
}

fn own_island(window: HWND) -> bool {
    let mut name = [0u16; 64];
    let mut pid = 0;
    // Only inspect the title of a window on our own UI thread. The editor
    // and pinned tools have separate titles and different focus contracts.
    unsafe {
        if window.is_invalid()
            || GetWindowThreadProcessId(window, Some(&mut pid)) != GetCurrentThreadId()
            || pid != GetCurrentProcessId()
        {
            return false;
        }
        let len = GetWindowTextW(window, &mut name);
        len > 0
            && name[..len as usize]
                .iter()
                .copied()
                .eq("floatbean-island".encode_utf16())
    }
}

/// OnDemand allows an explicit request for keys but also activates on button
/// down by default. Keep a cancelled press from changing keyboard ownership.
pub fn prevent_island_click_activation() {
    unsafe extern "system" fn configure(window: HWND, _: LPARAM) -> BOOL {
        if own_island(window) {
            unsafe {
                let style = GetWindowLongW(window, GWL_EXSTYLE) as u32;
                let tool = WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0;
                if style & tool == tool && style & WS_EX_NOACTIVATE.0 == 0 {
                    SetWindowLongW(window, GWL_EXSTYLE, (style | WS_EX_NOACTIVATE.0) as i32);
                }
            }
        }
        BOOL(1)
    }
    // Synchronous enumeration, on the Rune thread after native presentation.
    unsafe {
        let _ = EnumThreadWindows(GetCurrentThreadId(), Some(configure), LPARAM(0));
    }
}

/// Validate a pending hover at its deadline. Cursor warps and delayed native
/// leave messages must not expand a window the pointer already left.
pub fn island_pointer_hit(display: u64) -> bool {
    let mut point = POINT::default();
    unsafe {
        if GetCursorPos(&mut point).is_err()
            || MonitorFromPoint(point, MONITOR_DEFAULTTONULL).0 as usize as u64 != display
        {
            return false;
        }
        own_island(WindowFromPoint(point))
    }
}

/// Read the physical desktop cursor position under Per-Monitor DPI Awareness v2.
pub fn island_cursor_position() -> Option<(i32, i32)> {
    let previous =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if previous.0.is_null() {
        return None;
    }
    let mut point = POINT::default();
    let result = unsafe { GetCursorPos(&mut point) }
        .ok()
        .map(|_| (point.x, point.y));
    unsafe {
        let _ = SetThreadDpiAwarenessContext(previous);
    }
    result
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IslandEnvironment {
    /// Work areas in physical pixels. The IDs match WindowsCapture for this topology;
    /// never persist them across topology changes.
    pub displays: Vec<DisplayInfo>,
    /// Physical offset `(work_left - monitor_left, work_top - monitor_top)` per display id.
    pub work_offsets: Vec<(u64, i32, i32)>,
    pub pointer: Option<u64>,
    pub foreground: Option<u64>,
    pub fullscreen: Option<u64>,
    pub reduced_motion: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Monitor {
    display: DisplayInfo,
    full: RECT,
}

fn bounds(area: RECT) -> Option<RectPx> {
    if area.left >= area.right || area.top >= area.bottom {
        return None;
    }
    Some(RectPx::new(
        area.left,
        area.top,
        area.left.abs_diff(area.right),
        area.top.abs_diff(area.bottom),
    ))
}

fn covers(outer: RECT, inner: RECT) -> bool {
    outer.left <= inner.left
        && outer.top <= inner.top
        && outer.right >= inner.right
        && outer.bottom >= inner.bottom
}

unsafe extern "system" fn collect_monitor(
    handle: HMONITOR,
    _: HDC,
    _: *mut RECT,
    context: LPARAM,
) -> BOOL {
    // EnumDisplayMonitors calls synchronously on this thread with the vector's address.
    let handles = unsafe { &mut *(context.0 as *mut Vec<HMONITOR>) };
    handles.push(handle);
    BOOL(1)
}

fn read_monitor(handle: HMONITOR) -> Option<Monitor> {
    if handle.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(handle, &mut info) }.as_bool()
        || !covers(info.rcMonitor, info.rcWork)
    {
        return None;
    }
    let work = bounds(info.rcWork)?;
    let dpi = crate::capture::query_monitor_dpi(handle)?;
    // EnumDisplayMonitors can include invisible mirror-driver pseudo-monitors.
    // A selectable screen must own the point in the middle of its work area.
    let middle = POINT {
        x: info.rcWork.left.midpoint(info.rcWork.right),
        y: info.rcWork.top.midpoint(info.rcWork.bottom),
    };
    if unsafe { MonitorFromPoint(middle, MONITOR_DEFAULTTONULL) } != handle {
        return None;
    }
    Some(Monitor {
        display: DisplayInfo::new(
            handle.0 as usize as u64,
            work,
            u32::from(dpi),
            info.dwFlags & MONITORINFOF_PRIMARY != 0,
        ),
        full: info.rcMonitor,
    })
}

fn checked_topology(mut monitors: Vec<Monitor>, visible: i32) -> Option<Vec<Monitor>> {
    if visible <= 0
        || monitors.len() != visible as usize
        || monitors.iter().filter(|m| m.display.primary).count() != 1
    {
        return None;
    }
    monitors.sort_by_key(|m| (!m.display.primary, m.display.id));
    if monitors
        .iter()
        .enumerate()
        .any(|(i, m)| monitors[..i].iter().any(|p| p.display.id == m.display.id))
    {
        return None;
    }
    Some(monitors)
}

fn topology() -> Option<Vec<Monitor>> {
    let mut handles = Vec::<HMONITOR>::new();
    if !unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM((&raw mut handles) as isize),
        )
    }
    .as_bool()
    {
        return None;
    }
    // A failed work-area or DPI query must not turn a partial list into a valid
    // topology. SM_CMONITORS counts visible monitors only.
    let monitors = handles.into_iter().filter_map(read_monitor).collect();
    checked_topology(monitors, unsafe { GetSystemMetrics(SM_CMONITORS) })
}

fn index_of(monitors: &[Monitor], handle: HMONITOR) -> Option<&Monitor> {
    monitors
        .iter()
        .find(|m| m.display.id == handle.0 as usize as u64)
}

fn client_bounds(window: HWND) -> Option<RECT> {
    // Exclude our own windows, the desktop and desktop wallpaper hosts. A maximized
    // application's frame can cover a screen while its actual client stops at the taskbar.
    let mut pid = 0;
    let mut class = [0u16; 32];
    let mut area = RECT::default();
    unsafe {
        if window.is_invalid()
            || window == GetDesktopWindow()
            || window == GetShellWindow()
            || GetWindowThreadProcessId(window, Some(&mut pid)) == 0
            || pid == GetCurrentProcessId()
            || !IsWindowVisible(window).as_bool()
            || IsIconic(window).as_bool()
        {
            return None;
        }
        let n = GetClassNameW(window, &mut class);
        if n <= 0
            || matches!(
                String::from_utf16_lossy(&class[..n as usize]).as_str(),
                "WorkerW" | "Progman" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            )
        {
            return None;
        }
        GetClientRect(window, &mut area).ok()?;
        // Mapping both corners also handles mirrored (RTL) client rectangles.
        // Zero displacement is a successful result on the primary display.
        let mut corners = [
            POINT {
                x: area.left,
                y: area.top,
            },
            POINT {
                x: area.right,
                y: area.bottom,
            },
        ];
        SetLastError(ERROR_SUCCESS);
        if MapWindowPoints(Some(window), None, &mut corners) == 0 && GetLastError() != ERROR_SUCCESS
        {
            return None;
        }
        Some(RECT {
            left: corners[0].x,
            top: corners[0].y,
            right: corners[1].x,
            bottom: corners[1].y,
        })
    }
}

fn snapshot() -> Option<IslandEnvironment> {
    let monitors = topology()?;
    let mut point = POINT::default();
    let pointer = unsafe { GetCursorPos(&mut point) }
        .ok()
        .and_then(|_| {
            index_of(&monitors, unsafe {
                MonitorFromPoint(point, MONITOR_DEFAULTTONULL)
            })
        })
        .map(|m| m.display.id);
    let window = unsafe { GetForegroundWindow() };
    let active = (!window.is_invalid())
        .then(|| unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONULL) })
        .and_then(|handle| index_of(&monitors, handle));
    let foreground = active.map(|m| m.display.id);
    let fullscreen = active
        .filter(|m| client_bounds(window).is_some_and(|r| covers(r, m.full)))
        .map(|m| m.display.id);
    let mut animations = BOOL(1);
    let reduced_motion = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut animations).cast()),
            Default::default(),
        )
    }
    .is_ok()
        && !animations.as_bool();
    // A hot unplug, DPI change or work-area change while sampling the pointer
    // and foreground invalidates the entire observation. Never reuse old handles.
    if monitors != topology()? {
        return None;
    }
    let work_offsets = monitors
        .iter()
        .map(|m| {
            (
                m.display.id,
                m.display.bounds.x - m.full.left,
                m.display.bounds.y - m.full.top,
            )
        })
        .collect();
    Some(IslandEnvironment {
        displays: monitors.into_iter().map(|m| m.display).collect(),
        work_offsets,
        pointer,
        foreground,
        fullscreen,
        reduced_motion,
    })
}

/// Returns None while Windows cannot confirm a coherent screen list. Callers should
/// wait for another observation instead of restoring to a stale screen.
pub fn island_environment() -> Option<IslandEnvironment> {
    let previous =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if previous.0.is_null() {
        return None;
    }
    let result = snapshot();
    unsafe {
        let _ = SetThreadDpiAwarenessContext(previous);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an interactive Windows display"]
    fn windows_reports_coherent_live_work_areas_and_restores_thread_dpi() {
        use windows::Win32::UI::HiDpi::{
            AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext,
        };
        let initial = unsafe { GetThreadDpiAwarenessContext() };
        let env = island_environment().expect("live display list");
        let started = std::time::Instant::now();
        for _ in 0..20 {
            assert_eq!(
                island_environment().expect("consistent topology").displays,
                env.displays
            );
        }
        eprintln!("20 topology checks took {:?}", started.elapsed());
        assert!(
            unsafe { AreDpiAwarenessContextsEqual(initial, GetThreadDpiAwarenessContext()) }
                .as_bool()
        );
        assert_eq!(env.displays.iter().filter(|d| d.primary).count(), 1);
        assert!(env.displays.iter().all(|d| d.id != 0
            && d.bounds.width > 0
            && d.bounds.height > 0
            && d.scale_percent > 0));
        for id in [env.pointer, env.foreground, env.fullscreen]
            .into_iter()
            .flatten()
        {
            assert!(env.displays.iter().any(|d| d.id == id));
        }
        use fb_core::{IslandPlacementMode, PlacementResolver};
        for mode in [
            IslandPlacementMode::PrimaryDisplay,
            IslandPlacementMode::PointerDisplay,
            IslandPlacementMode::EveryDisplay,
        ] {
            let placements = PlacementResolver::resolve(mode, &env.displays, env.pointer);
            let expected = if mode == IslandPlacementMode::EveryDisplay {
                env.displays.len()
            } else {
                1
            };
            assert_eq!(placements.len(), expected);
            for p in placements {
                let display = env
                    .displays
                    .iter()
                    .find(|d| d.id == p.display_id())
                    .unwrap();
                if mode == IslandPlacementMode::PrimaryDisplay {
                    assert!(display.primary);
                }
                if mode == IslandPlacementMode::PointerDisplay
                    && let Some(pointer) = env.pointer
                {
                    assert_eq!(display.id, pointer);
                }
                let work = display.bounds;
                let rect = p.rect();
                assert!(rect.width <= work.width && rect.height <= work.height);
                assert_eq!(rect.y, work.y);
                assert_eq!(rect.x, work.x + ((work.width - rect.width) / 2) as i32);
                eprintln!(
                    "{mode:?} resolved ({}, {}) {}x{}",
                    rect.x, rect.y, rect.width, rect.height
                );
            }
        }
        eprintln!("confirmed {} live work area(s)", env.displays.len());
        for d in env.displays {
            eprintln!(
                "primary={} work=({}, {}) {}x{} physical pixels, scale={}%",
                d.primary, d.bounds.x, d.bounds.y, d.bounds.width, d.bounds.height, d.scale_percent
            );
        }
    }

    #[test]
    fn negative_monitor_work_area_excludes_taskbar_and_maximized_is_not_fullscreen() {
        let full = RECT {
            left: -1920,
            top: -180,
            right: 0,
            bottom: 900,
        };
        let work = RECT { top: -140, ..full };
        assert_eq!(bounds(work), Some(RectPx::new(-1920, -140, 1920, 1040)));
        assert!(covers(full, work));
        assert!(!covers(work, full));
        assert!(covers(full, full));
        for incomplete in [
            RECT {
                left: full.left + 1,
                ..full
            },
            RECT {
                top: full.top + 1,
                ..full
            },
            RECT {
                right: full.right - 1,
                ..full
            },
            RECT {
                bottom: full.bottom - 1,
                ..full
            },
        ] {
            assert!(!covers(incomplete, full));
        }
        assert!(covers(
            RECT {
                left: -1921,
                top: -181,
                right: 1,
                bottom: 901
            },
            full
        ));
        assert!(bounds(RECT::default()).is_none());
    }

    #[test]
    fn incomplete_or_ambiguous_topology_rejects_recovery_until_confirmed() {
        let primary = Monitor {
            display: DisplayInfo::new(4, RectPx::new(0, 0, 1920, 1040), 100, true),
            full: RECT {
                right: 1920,
                bottom: 1080,
                ..Default::default()
            },
        };
        let secondary = Monitor {
            display: DisplayInfo::new(9, RectPx::new(-2560, 0, 2560, 1400), 150, false),
            full: RECT {
                left: -2560,
                bottom: 1440,
                ..Default::default()
            },
        };
        assert!(checked_topology(vec![primary.clone()], 2).is_none());
        assert!(checked_topology(vec![secondary.clone()], 1).is_none());
        assert!(checked_topology(vec![], 0).is_none());
        let mut duplicate = secondary.clone();
        duplicate.display.id = primary.display.id;
        assert!(checked_topology(vec![primary.clone(), duplicate], 2).is_none());
        let both = checked_topology(vec![secondary, primary.clone()], 2).unwrap();
        let after_unplug = checked_topology(vec![primary], 1).unwrap();
        assert_ne!(both, after_unplug);
        assert!(index_of(&after_unplug, HMONITOR(9usize as _)).is_none());
        let mut after_dpi_change = both.clone();
        after_dpi_change[1].display.scale_percent = 125;
        assert_ne!(both, after_dpi_change);
        let mut after_taskbar_move = both.clone();
        after_taskbar_move[0].display.bounds.y = 40;
        assert_ne!(both, after_taskbar_move);
    }

    #[test]
    fn removed_display_does_not_survive_as_a_pointer_target() {
        let display = Monitor {
            display: DisplayInfo::new(12, RectPx::new(0, 0, 1600, 900), 125, true),
            full: RECT::default(),
        };
        assert!(index_of(&[display], HMONITOR(9usize as _)).is_none());
    }
}
