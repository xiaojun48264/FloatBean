//! Operating-system adapters live behind this package boundary.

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
            platform: if cfg!(windows) { CapturePlatform::Windows } else { CapturePlatform::Other },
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
        platform: if cfg!(windows) { CapturePlatform::Windows } else { CapturePlatform::Other },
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

#[cfg(test)]
mod tests {
    use super::*;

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
            assert_eq!(capture_backend_candidates()[0].backend, CaptureBackend::Memory);
            assert_eq!(capture_backend_candidates()[0].platform, CapturePlatform::Other);
        }
    }
}
