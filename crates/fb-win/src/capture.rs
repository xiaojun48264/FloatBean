//! Windows desktop capture boundary.
//!
//! The native implementation is deliberately kept behind `cfg(windows)`. Other targets expose
//! an explicit unavailable capability and never manufacture pixels. The desktop runtime may use
//! its deterministic `MemoryCaptureFrames` adapter on those targets.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureCapability {
    Available,
    Unavailable,
    AccessDenied,
    ProtectedContent,
    TopologyChanged,
    TimedOut,
    AccessLost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureInitError {
    UnsupportedPlatform,
    DeviceUnavailable,
    AccessDenied,
    NoOutputs,
}

#[cfg(not(windows))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowsCapture;

#[cfg(not(windows))]
impl WindowsCapture {
    pub const fn new() -> Self {
        Self
    }

    pub const fn capability(&self) -> CaptureCapability {
        CaptureCapability::Unavailable
    }

    pub const fn frame_source(&self) -> Result<(), CaptureInitError> {
        Err(CaptureInitError::UnsupportedPlatform)
    }
}

#[cfg(not(windows))]
impl Default for WindowsCapture {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(windows)]
struct PhysicalCoordinates(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT);

#[cfg(windows)]
impl PhysicalCoordinates {
    fn enter() -> Option<Self> {
        use windows::Win32::UI::HiDpi::*;
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        (!previous.0.is_null()).then(|| Self(previous))
    }
}

#[cfg(windows)]
impl Drop for PhysicalCoordinates {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(self.0);
        }
    }
}
#[cfg(windows)]
mod native;
#[cfg(windows)]
mod windows_at_capture;
#[cfg(windows)]
pub use windows_at_capture::CaptureWindow;

#[cfg(windows)]
pub use native::NativeFrameSource;
#[cfg(windows)]
pub use native::WindowStream;

#[cfg(windows)]
pub(crate) use native::query_monitor_dpi;

#[cfg(windows)]
#[derive(Debug)]
pub struct WindowsCapture {
    source: native::NativeFrameSource,
}

#[cfg(windows)]
impl WindowsCapture {
    pub fn new() -> Result<Self, CaptureInitError> {
        Ok(Self {
            source: native::NativeFrameSource::discover()?,
        })
    }

    pub const fn capability(&self) -> CaptureCapability {
        self.source.capability()
    }

    pub fn pointer_output(&self) -> Result<u64, fb_image::CaptureError> {
        use windows::Win32::{
            Foundation::POINT,
            Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint},
            UI::WindowsAndMessaging::GetCursorPos,
        };
        let _dpi =
            PhysicalCoordinates::enter().ok_or(fb_image::CaptureError::CaptureUnavailable)?;
        let mut point = POINT::default();
        unsafe { GetCursorPos(&mut point) }
            .map_err(|_| fb_image::CaptureError::DisplayUnavailable)?;
        let id = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONULL) }.0 as usize as u64;
        if id == 0 {
            Err(fb_image::CaptureError::DisplayUnavailable)
        } else {
            Ok(id)
        }
    }

    pub fn frame_source(&self) -> Result<&native::NativeFrameSource, CaptureInitError> {
        Ok(&self.source)
    }

    pub fn frame_source_mut(&mut self) -> Result<&mut native::NativeFrameSource, CaptureInitError> {
        Ok(&mut self.source)
    }

    pub fn topology(&self, generation: u64) -> fb_image::DisplayTopology {
        self.source.topology(generation)
    }
}

#[cfg(windows)]
impl fb_image::FrameSource for WindowsCapture {
    fn prepare(&mut self, capture: fb_core::CaptureId) -> Result<(), fb_image::CaptureError> {
        self.source.prepare(capture)
    }
    fn acquire(
        &mut self,
        capture: fb_core::CaptureId,
        target: fb_image::PhysicalTarget,
        started_at: fb_core::MonoTime,
        topology_generation: u64,
    ) -> Result<fb_image::DesktopFrame, fb_image::CaptureError> {
        self.source
            .acquire(capture, target, started_at, topology_generation)
    }
}

#[cfg(windows)]
impl fb_image::CaptureBackend for WindowsCapture {
    fn kind(&self) -> fb_image::BackendKind {
        fb_image::BackendKind::Dxgi
    }

    fn capabilities(&self) -> fb_image::BackendCapabilities {
        fb_image::BackendCapabilities {
            frame_capture: true,
            multi_monitor: true,
            topology: true,
            protected_content_reporting: true,
            permission_required: false,
        }
    }

    fn topology(
        &self,
        generation: u64,
    ) -> Result<fb_image::DisplayTopology, fb_image::BackendError> {
        Ok(self.topology(generation))
    }

    fn probe(&self) -> Result<(), fb_image::BackendError> {
        self.source
            .validate_topology()
            .map_err(|error| match error {
                fb_image::CaptureError::TopologyChanged => fb_image::BackendError::TopologyChanged,
                _ => fb_image::BackendError::DeviceUnavailable,
            })
    }
}
