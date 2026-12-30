//! Cross-platform capture backend contract.
//!
//! Platform implementations are intentionally thin adapters around [`FrameSource`].  A backend
//! must advertise what it can do before a caller starts a capture transaction.  Unsupported or
//! permission-blocked platforms return an explicit error and never manufacture a frame.

use crate::{CaptureError, DisplayTopology, FrameSource};

/// The native capture technology selected for the host platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BackendKind {
    Dxgi,
    ScreenCaptureKit,
    PipeWire,
    X11,
    Wayland,
    Unsupported,
}

/// Capabilities exposed by a backend probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BackendCapabilities {
    pub frame_capture: bool,
    pub multi_monitor: bool,
    pub topology: bool,
    pub protected_content_reporting: bool,
    pub permission_required: bool,
}

impl BackendCapabilities {
    pub const fn unavailable() -> Self {
        Self {
            frame_capture: false,
            multi_monitor: false,
            topology: false,
            protected_content_reporting: true,
            permission_required: false,
        }
    }
}

/// Failure while probing or using a platform backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendError {
    UnsupportedPlatform,
    PermissionDenied,
    ProtectedContent,
    TopologyChanged,
    AccessLost,
    DeviceUnavailable,
}

impl BackendError {
    pub const fn is_retryable(self) -> bool {
        matches!(self, Self::TopologyChanged | Self::AccessLost)
    }
}

/// Public seam implemented by native capture adapters.
pub trait CaptureBackend: FrameSource {
    fn kind(&self) -> BackendKind;
    fn capabilities(&self) -> BackendCapabilities;
    fn topology(&self, generation: u64) -> Result<DisplayTopology, BackendError>;
    fn probe(&self) -> Result<(), BackendError>;
}

/// The platform backend selected at compile time.  This value is a capability probe only.  The
/// Windows implementation lives in `fb-win`, where it can adapt the DXGI frame source without a
/// dependency cycle.  Other platforms expose explicit unavailable adapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlatformBackend {
    kind: BackendKind,
    capabilities: BackendCapabilities,
}

impl PlatformBackend {
    pub const fn new() -> Self {
        #[cfg(windows)]
        {
            Self {
                kind: BackendKind::Dxgi,
                capabilities: BackendCapabilities {
                    frame_capture: true,
                    multi_monitor: true,
                    topology: true,
                    protected_content_reporting: true,
                    permission_required: false,
                },
            }
        }
        #[cfg(target_os = "macos")]
        {
            Self {
                kind: BackendKind::ScreenCaptureKit,
                capabilities: BackendCapabilities {
                    frame_capture: false,
                    multi_monitor: true,
                    topology: true,
                    protected_content_reporting: true,
                    permission_required: true,
                },
            }
        }
        #[cfg(target_os = "linux")]
        {
            Self {
                kind: BackendKind::PipeWire,
                capabilities: BackendCapabilities {
                    frame_capture: false,
                    multi_monitor: true,
                    topology: true,
                    protected_content_reporting: true,
                    permission_required: true,
                },
            }
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            Self {
                kind: BackendKind::Unsupported,
                capabilities: BackendCapabilities::unavailable(),
            }
        }
    }

    pub const fn kind(self) -> BackendKind {
        self.kind
    }

    pub const fn capabilities(self) -> BackendCapabilities {
        self.capabilities
    }
}

impl Default for PlatformBackend {
    fn default() -> Self {
        Self::new()
    }
}

/// Explicit unavailable frame source used by macOS, Linux, and unsupported hosts until their
/// native permission and transport adapters are connected.  It never reports a successful frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnavailableBackend {
    platform: PlatformBackend,
}

impl UnavailableBackend {
    pub const fn new() -> Self {
        Self {
            platform: PlatformBackend::new(),
        }
    }
}

impl FrameSource for UnavailableBackend {
    fn acquire(
        &mut self,
        _capture: fb_core::CaptureId,
        _target: crate::PhysicalTarget,
        _started_at: fb_core::MonoTime,
        _topology_generation: u64,
    ) -> Result<crate::DesktopFrame, CaptureError> {
        Err(CaptureError::CaptureUnavailable)
    }
}

impl CaptureBackend for UnavailableBackend {
    fn kind(&self) -> BackendKind {
        self.platform.kind()
    }

    fn capabilities(&self) -> BackendCapabilities {
        self.platform.capabilities()
    }

    fn topology(&self, _generation: u64) -> Result<DisplayTopology, BackendError> {
        Err(match self.kind() {
            BackendKind::ScreenCaptureKit | BackendKind::PipeWire | BackendKind::Wayland => {
                BackendError::PermissionDenied
            }
            _ => BackendError::UnsupportedPlatform,
        })
    }

    fn probe(&self) -> Result<(), BackendError> {
        Err(match self.kind() {
            BackendKind::ScreenCaptureKit | BackendKind::PipeWire | BackendKind::Wayland => {
                BackendError::PermissionDenied
            }
            _ => BackendError::UnsupportedPlatform,
        })
    }
}

macro_rules! declare_unavailable_backend {
    ($name:ident, $kind:expr, $permission:expr) => {
        #[derive(Debug, Clone, Copy, Default)]
        pub struct $name;

        impl $name {
            pub const fn new() -> Self {
                Self
            }
        }

        impl FrameSource for $name {
            fn acquire(
                &mut self,
                _capture: fb_core::CaptureId,
                _target: crate::PhysicalTarget,
                _started_at: fb_core::MonoTime,
                _topology_generation: u64,
            ) -> Result<crate::DesktopFrame, CaptureError> {
                Err(CaptureError::CaptureUnavailable)
            }
        }

        impl CaptureBackend for $name {
            fn kind(&self) -> BackendKind {
                $kind
            }

            fn capabilities(&self) -> BackendCapabilities {
                BackendCapabilities {
                    frame_capture: false,
                    multi_monitor: true,
                    topology: true,
                    protected_content_reporting: true,
                    permission_required: $permission,
                }
            }

            fn topology(&self, _generation: u64) -> Result<DisplayTopology, BackendError> {
                Err(if $permission {
                    BackendError::PermissionDenied
                } else {
                    BackendError::UnsupportedPlatform
                })
            }

            fn probe(&self) -> Result<(), BackendError> {
                Err(if $permission {
                    BackendError::PermissionDenied
                } else {
                    BackendError::UnsupportedPlatform
                })
            }
        }
    };
}

// macOS ScreenCaptureKit adapter. Permission is intentionally surfaced until the native stream is
// connected, and no synthetic frame is returned.
declare_unavailable_backend!(ScreenCaptureKitBackend, BackendKind::ScreenCaptureKit, true);
// Linux PipeWire portal adapter.
declare_unavailable_backend!(PipeWireBackend, BackendKind::PipeWire, true);
// Linux X11 adapter. X11 can be unavailable when the display connection is absent.
declare_unavailable_backend!(X11Backend, BackendKind::X11, false);
// Linux Wayland portal adapter.
declare_unavailable_backend!(WaylandBackend, BackendKind::Wayland, true);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_selection_reports_an_explicit_backend() {
        let backend = PlatformBackend::new();
        #[cfg(windows)]
        assert_eq!(backend.kind(), BackendKind::Dxgi);
        #[cfg(target_os = "macos")]
        assert_eq!(backend.kind(), BackendKind::ScreenCaptureKit);
        #[cfg(target_os = "linux")]
        assert_eq!(backend.kind(), BackendKind::PipeWire);
        assert_ne!(backend.kind(), BackendKind::Unsupported);
    }

    #[test]
    fn unavailable_adapter_rejects_frames_and_reports_permission() {
        let mut backend = UnavailableBackend::new();
        let target = crate::PhysicalTarget {
            output: 1,
            rect_px: fb_core::RectPx::new(0, 0, 1, 1),
            rotation: crate::Rotation::Degrees0,
        };
        assert_eq!(
            backend.acquire(
                fb_core::CaptureId::default(),
                target,
                fb_core::MonoTime::from_millis(0),
                1
            ),
            Err(CaptureError::CaptureUnavailable)
        );
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        assert_eq!(backend.probe(), Err(BackendError::PermissionDenied));
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        assert_eq!(backend.probe(), Err(BackendError::UnsupportedPlatform));
    }
}
