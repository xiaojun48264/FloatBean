//! Operating-system adapters live behind this package boundary.

#[cfg(any(target_os = "linux", target_os = "macos", test))]
pub mod unix_capture;

use fb_core::api_version;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdapterStatus {
    Available,
    Unavailable,
}

/// The capture implementation selected by the desktop runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureBackend {
    /// Windows Desktop Duplication (DXGI). This is the native production path.
    WindowsDxgi,
    /// Deterministic adapter used by tests and environments without capture APIs.
    Memory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapturePlatform {
    Windows,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureBackendCapabilities {
    pub protected_content_detection: bool,
    pub topology_tracking: bool,
    pub multi_monitor: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureBackendStatus {
    pub platform: CapturePlatform,
    pub backend: CaptureBackend,
    pub adapter: AdapterStatus,
    pub capabilities: CaptureBackendCapabilities,
    /// Human-readable diagnostic suitable for startup logs and support reports.
    pub reason: &'static str,
}

impl CaptureBackendStatus {
    pub const fn memory() -> Self {
        Self {
            platform: if cfg!(windows) {
                CapturePlatform::Windows
            } else {
                CapturePlatform::Other
            },
            backend: CaptureBackend::Memory,
            adapter: AdapterStatus::Available,
            capabilities: CaptureBackendCapabilities {
                protected_content_detection: true,
                topology_tracking: true,
                multi_monitor: true,
            },
            reason: "deterministic in-memory capture adapter",
        }
    }

    pub const fn windows_dxgi() -> Self {
        Self {
            platform: CapturePlatform::Windows,
            backend: CaptureBackend::WindowsDxgi,
            adapter: AdapterStatus::Unavailable,
            capabilities: CaptureBackendCapabilities {
                protected_content_detection: true,
                topology_tracking: true,
                multi_monitor: true,
            },
            reason: "DXGI desktop duplication is not initialized",
        }
    }

    pub const fn is_available(self) -> bool {
        matches!(self.adapter, AdapterStatus::Available)
    }
}

/// Ordered backend candidates. The first available candidate is selected by the runtime.
pub const fn capture_backend_candidates() -> &'static [CaptureBackendStatus] {
    if cfg!(windows) {
        static CANDIDATES: [CaptureBackendStatus; 2] = [
            CaptureBackendStatus::windows_dxgi(),
            CaptureBackendStatus::memory(),
        ];
        &CANDIDATES
    } else {
        static CANDIDATES: [CaptureBackendStatus; 1] = [CaptureBackendStatus::memory()];
        &CANDIDATES
    }
}

pub const fn selected_capture_backend() -> CaptureBackendStatus {
    let candidates = capture_backend_candidates();
    let mut index = 0;
    while index < candidates.len() {
        if candidates[index].is_available() {
            return candidates[index];
        }
        index += 1;
    }
    CaptureBackendStatus {
        platform: if cfg!(windows) {
            CapturePlatform::Windows
        } else {
            CapturePlatform::Other
        },
        backend: CaptureBackend::WindowsDxgi,
        adapter: AdapterStatus::Unavailable,
        capabilities: CaptureBackendCapabilities {
            protected_content_detection: false,
            topology_tracking: false,
            multi_monitor: false,
        },
        reason: "no capture backend is available on this platform",
    }
}

pub const fn api_schema() -> u16 {
    api_version()
}

mod selection;
pub use selection::*;

#[cfg(windows)]
mod island;
#[cfg(windows)]
pub use island::*;
#[cfg(windows)]
mod hotkeys;
#[cfg(windows)]
pub use hotkeys::*;
#[cfg(windows)]
mod foreground;
#[cfg(windows)]
pub use foreground::ForegroundReturn;

mod capture;
#[cfg(windows)]
pub mod glyphs;
#[cfg(windows)]
pub mod metrics;
#[cfg(windows)]
mod ocr;
pub use capture::*;

#[cfg(windows)]
mod clipboard;
#[cfg(windows)]
pub use clipboard::WindowsClipboard;

/// Same-directory publication without a check-then-overwrite race on new files.
#[cfg(windows)]
pub fn publish_png(
    temp: &std::path::Path,
    destination: &std::path::Path,
    replace: bool,
) -> std::io::Result<()> {
    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    use windows::core::HSTRING;
    let mut flags = MOVEFILE_WRITE_THROUGH;
    if replace {
        flags |= MOVEFILE_REPLACE_EXISTING;
    }
    unsafe { MoveFileExW(&HSTRING::from(temp), &HSTRING::from(destination), flags) }
        .map_err(std::io::Error::other)
}

/// A disconnected, locked, or unqueryable session cannot display private data.
#[cfg(windows)]
pub fn interactive_session() -> bool {
    use windows::Win32::System::RemoteDesktop::*;
    let mut buffer = windows::core::PWSTR::null();
    let mut size = 0;
    // WTSSessionInfoEx returns a WTSINFOEXW allocation owned by the caller.
    unsafe {
        if WTSQuerySessionInformationW(
            None,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buffer,
            &mut size,
        )
        .is_err()
            || buffer.is_null()
        {
            return false;
        }
        let allowed = if size as usize >= std::mem::size_of::<WTSINFOEXW>() {
            let info = &*buffer.0.cast::<WTSINFOEXW>();
            info.Level == 1
                && info.Data.WTSInfoExLevel1.SessionFlags as u32 == WTS_SESSIONSTATE_UNLOCK
                && info.Data.WTSInfoExLevel1.SessionState == WTSActive
        } else {
            false
        };
        WTSFreeMemory(buffer.0.cast());
        allowed
    }
}

#[cfg(windows)]
pub fn confirm_sticker_exit(count: usize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{HSTRING, w};
    let message = HSTRING::from(format!(
        "退出将关闭 {count} 张贴图，且不会在下次启动时恢复。确定退出并清除吗？"
    ));
    interactive_session()
        && unsafe {
            MessageBoxW(
                None,
                &message,
                w!("浮豆"),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING | MB_TOPMOST,
            ) == IDYES
        }
}

#[cfg(not(windows))]
pub fn confirm_sticker_exit(_: usize) -> bool {
    false
}

#[cfg(windows)]
pub fn confirm_replace(path: &std::path::Path) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{HSTRING, w};
    let message = HSTRING::from(format!(
        "确定替换已有文件？\n{}\n\n选择“否”保留原文件，可再次另存。",
        path.display()
    ));
    interactive_session()
        && unsafe {
            MessageBoxW(
                None,
                &message,
                w!("确认替换 PNG"),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING | MB_TOPMOST,
            ) == IDYES
        }
}

#[cfg(not(windows))]
pub fn confirm_replace(_: &std::path::Path) -> bool {
    false
}

#[cfg(windows)]
pub fn confirm_discard(exit: bool) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::w;
    let text = if exit {
        w!("退出浮豆会清除当前截图和未保存的修改。确定退出吗？")
    } else {
        w!("放弃本次编辑？未保存的修改将丢失。")
    };
    interactive_session()
        && unsafe {
            MessageBoxW(
                None,
                text,
                w!("浮豆"),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING | MB_TOPMOST,
            ) == IDYES
        }
}

#[cfg(not(windows))]
pub fn confirm_discard(_: bool) -> bool {
    false
}

#[cfg(not(windows))]
pub fn interactive_session() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn publish_requires_specific_permission_to_replace_and_consumes_the_temp_file() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("floatbean-输出-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let temp = dir.join("临时.tmp");
        let path = dir.join("已保存.png");
        std::fs::write(&temp, b"first").unwrap();
        publish_png(&temp, &path, false).unwrap();
        assert!(!temp.exists());
        std::fs::write(&temp, b"second").unwrap();
        assert!(publish_png(&temp, &path, false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        publish_png(&temp, &path, true).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        assert!(!temp.exists());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn adapter_status_is_explicit() {
        assert_eq!(AdapterStatus::Available, AdapterStatus::Available);
        assert_eq!(api_schema(), 1);
    }

    #[test]
    fn capture_backend_registry_has_available_fallback() {
        let candidates = capture_backend_candidates();
        assert!(!candidates.is_empty());
        assert!(candidates.iter().any(|candidate| candidate.is_available()));
        assert!(selected_capture_backend().is_available());
    }

    #[test]
    fn non_windows_registry_does_not_require_windows_types() {
        if !cfg!(windows) {
            assert_eq!(
                capture_backend_candidates()[0].backend,
                CaptureBackend::Memory
            );
            assert_eq!(
                capture_backend_candidates()[0].platform,
                CapturePlatform::Other
            );
        }
    }
}
