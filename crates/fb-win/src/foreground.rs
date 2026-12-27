//! One-shot return of keyboard focus after an explicitly activated Rune overlay.
//! Only numeric window identity is retained. There are no input hooks or forced activation.
use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
    System::Threading::GetCurrentProcessId,
    UI::{
        Input::KeyboardAndMouse::IsWindowEnabled,
        WindowsAndMessaging::{
            GA_ROOT, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetDesktopWindow,
            GetForegroundWindow, GetShellWindow, GetWindowLongW, GetWindowThreadProcessId,
            IsIconic, IsWindowVisible, SetForegroundWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            WS_EX_TOPMOST,
        },
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Window {
    // Non-owning identifier. Revalidate the original root, process and thread before use.
    handle: usize,
    pid: u32,
    tid: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    External(Window),
    Overlay(Window),
    Main(Window),
    Other,
}

/// Records a single external foreground window for one overlay interaction.
/// Calling remember while an overlay has the keys preserves the earlier target.
#[derive(Default)]
pub struct ForegroundReturn(Option<Window>);

impl ForegroundReturn {
    pub fn remember(&mut self) {
        // MenuOpened cached the real owner before TrackPopupMenu activated
        // Rune's hidden tray HWND. That intermediate window is not a target.
        let hwnd = unsafe { GetForegroundWindow() };
        let mut pid = 0;
        let mut name = [0u16; 32];
        if !hwnd.is_invalid()
            && unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                pid == GetCurrentProcessId() && {
                    let n = GetClassNameW(hwnd, &mut name) as usize;
                    name[..n].iter().copied().eq("RuneTray".encode_utf16())
                }
            }
        {
            return;
        }
        self.observe(foreground());
    }

    fn observe(&mut self, focus: Focus) {
        match focus {
            Focus::External(target) => self.0 = Some(target),
            Focus::Overlay(_) => {}
            Focus::Main(_) | Focus::Other => self.clear(),
        }
    }

    pub fn clear(&mut self) {
        self.0 = None;
    }

    /// Call before hiding the overlay. A rejected request is never retried later.
    pub fn restore(&mut self) -> bool {
        self.restore_from(false)
    }

    /// An explicit dialog close can hand back focus from the main Rune
    /// window. An island timeout is never allowed to take it from that window.
    pub fn restore_main(&mut self) -> bool {
        self.restore_from(true)
    }

    fn restore_from(&mut self, main: bool) -> bool {
        self.restore_with(
            || match (main, foreground()) {
                (true, Focus::Main(id)) | (false, Focus::Overlay(id)) => Focus::Overlay(id),
                _ => Focus::Other,
            },
            inspect,
            |handle| unsafe { SetForegroundWindow(HWND(handle as _)) }.as_bool(),
        )
    }

    fn restore_with(
        &mut self,
        mut current: impl FnMut() -> Focus,
        inspect_target: impl FnOnce(usize) -> Focus,
        activate: impl FnOnce(usize) -> bool,
    ) -> bool {
        let Some(target) = self.0.take() else {
            return false;
        };
        let Focus::Overlay(source) = current() else {
            return false;
        };
        // Recheck the foreground after the cross-process queries. If the user
        // changed windows in the meantime, leave their new focus alone.
        inspect_target(target.handle) == Focus::External(target)
            && current() == Focus::Overlay(source)
            && activate(target.handle)
    }
}

fn foreground() -> Focus {
    let front = unsafe { GetForegroundWindow() };
    if front.is_invalid() {
        return Focus::Other;
    }
    let root = unsafe { GetAncestor(front, GA_ROOT) };
    let focus = inspect(root.0 as usize);
    if unsafe { GetForegroundWindow() } == front {
        focus
    } else {
        Focus::Other
    }
}

fn inspect(handle: usize) -> Focus {
    let window = HWND(handle as _);
    let mut pid = 0;
    let mut class = [0u16; 64];
    let mut cloaked = 0u32;
    // Each operation is read-only. Reject unknown or stale windows, including
    // those on another virtual desktop that still have the WS_VISIBLE bit.
    unsafe {
        if window.is_invalid()
            || GetAncestor(window, GA_ROOT) != window
            || window == GetDesktopWindow()
            || window == GetShellWindow()
            || !IsWindowVisible(window).as_bool()
            || IsIconic(window).as_bool()
            || !IsWindowEnabled(window).as_bool()
            || DwmGetWindowAttribute(
                window,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            )
            .is_err()
            || cloaked != 0
        {
            return Focus::Other;
        }
        let n = GetClassNameW(window, &mut class);
        if n <= 0 {
            return Focus::Other;
        }
        let style = GetWindowLongW(window, GWL_EXSTYLE) as u32;
        let tid = GetWindowThreadProcessId(window, Some(&mut pid));
        if pid == 0 || tid == 0 || (pid != GetCurrentProcessId() && style & WS_EX_NOACTIVATE.0 != 0)
        {
            return Focus::Other;
        }
        let id = Window { handle, pid, tid };
        classify(
            id,
            GetCurrentProcessId(),
            &String::from_utf16_lossy(&class[..n as usize]),
            style,
        )
    }
}

fn classify(id: Window, own: u32, class: &str, style: u32) -> Focus {
    if matches!(
        class,
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    ) {
        return Focus::Other;
    }
    if id.pid != own {
        return Focus::External(id);
    }
    // Keep the main window distinct from overlays and reject native dialogs.
    let overlay = WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0;
    if class == "RuneWindow" && style & overlay == overlay {
        Focus::Overlay(id)
    } else if class == "RuneWindow" && style & WS_EX_TOOLWINDOW.0 == 0 {
        Focus::Main(id)
    } else {
        Focus::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDITOR: Window = Window {
        handle: 1,
        pid: 10,
        tid: 11,
    };
    const TOOL: Window = Window {
        handle: 2,
        pid: 20,
        tid: 21,
    };

    #[test]
    fn only_our_rune_tool_windows_may_hand_back_keys() {
        fn assert_send<T: Send>() {}
        assert_send::<ForegroundReturn>();
        let flags = WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0;
        assert!(classify(TOOL, TOOL.pid, "RuneWindow", flags) == Focus::Overlay(TOOL));
        assert!(classify(TOOL, TOOL.pid, "RuneWindow", 0) == Focus::Main(TOOL));
        assert!(classify(TOOL, TOOL.pid, "#32770", flags) == Focus::Other);
        assert!(classify(EDITOR, TOOL.pid, "WorkerW", 0) == Focus::Other);
        assert!(classify(EDITOR, TOOL.pid, "RuneWindow", flags) == Focus::External(EDITOR));
    }

    #[test]
    fn hovering_before_activation_preserves_a_single_return() {
        let mut saved = ForegroundReturn::default();
        saved.observe(Focus::External(EDITOR));
        saved.observe(Focus::Overlay(TOOL));
        assert!(saved.restore_with(
            || Focus::Overlay(TOOL),
            |_| Focus::External(EDITOR),
            |h| h == EDITOR.handle
        ));
        assert!(!saved.restore_with(|| unreachable!(), |_| unreachable!(), |_| unreachable!()));
    }

    #[test]
    fn missing_disabled_minimized_or_reused_window_never_gets_focus() {
        for now in [
            Focus::Other,
            Focus::External(Window { pid: 99, ..EDITOR }),
            Focus::External(Window { tid: 99, ..EDITOR }),
            Focus::External(Window {
                handle: 99,
                ..EDITOR
            }),
        ] {
            let mut saved = ForegroundReturn(Some(EDITOR));
            assert!(!saved.restore_with(|| Focus::Overlay(TOOL), |_| now, |_| unreachable!()));
            assert!(saved.0.is_none());
        }
    }

    #[test]
    fn user_switch_main_window_lock_and_rejected_request_consume_the_target() {
        let mut saved = ForegroundReturn(Some(EDITOR));
        let mut race = [Focus::Overlay(TOOL), Focus::External(EDITOR)].into_iter();
        assert!(!saved.restore_with(
            || race.next().unwrap(),
            |_| Focus::External(EDITOR),
            |_| unreachable!()
        ));
        saved.observe(Focus::External(EDITOR));
        assert!(!saved.restore_with(
            || Focus::External(EDITOR),
            |_| unreachable!(),
            |_| unreachable!()
        ));
        saved.observe(Focus::External(EDITOR));
        saved.observe(Focus::Other);
        assert!(saved.0.is_none());
        saved.observe(Focus::External(EDITOR));
        saved.clear();
        assert!(saved.0.is_none());
        saved.observe(Focus::External(EDITOR));
        assert!(!saved.restore_with(
            || Focus::Overlay(TOOL),
            |_| Focus::External(EDITOR),
            |_| false
        ));
        assert!(saved.0.is_none());
    }
}
