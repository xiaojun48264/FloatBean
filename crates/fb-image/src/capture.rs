use std::collections::BTreeSet;

use fb_core::{CaptureId, MonoTime, MonotonicClock, RectPx, Snapshot};

/// A stable identity for a surface that must be hidden before a desktop frame is acquired.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SurfaceId(u64);

impl SurfaceId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub const fn value(self) -> u64 {
        self.0
    }
}

/// A display output expressed in physical desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayOutput {
    pub id: u64,
    pub bounds_px: RectPx,
    pub dpi_percent: u16,
    pub rotation: Rotation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rotation {
    #[default]
    Degrees0,
    Degrees90,
    Degrees180,
    Degrees270,
}

impl DisplayOutput {
    pub const fn new(id: u64, bounds_px: RectPx, dpi_percent: u16) -> Self {
        Self {
            id,
            bounds_px,
            dpi_percent,
            rotation: Rotation::Degrees0,
        }
    }

    pub const fn with_rotation(mut self, rotation: Rotation) -> Self {
        self.rotation = rotation;
        self
    }

    /// Convert a rectangle relative to this output from logical units to physical pixels.
    pub fn physical_rect(self, logical: RectPx) -> Option<RectPx> {
        if self.dpi_percent == 0 {
            return None;
        }
        let scale = i64::from(self.dpi_percent);
        let x = i64::from(self.bounds_px.x)
            .checked_add(i64::from(logical.x).checked_mul(scale)?.checked_div(100)?)?;
        let y = i64::from(self.bounds_px.y)
            .checked_add(i64::from(logical.y).checked_mul(scale)?.checked_div(100)?)?;
        let width = u64::from(logical.width)
            .checked_mul(u64::from(self.dpi_percent))?
            .checked_div(100)?;
        let height = u64::from(logical.height)
            .checked_mul(u64::from(self.dpi_percent))?
            .checked_div(100)?;
        let width = u32::try_from(width).ok()?;
        let height = u32::try_from(height).ok()?;
        let (x, y, width, height) = match self.rotation {
            Rotation::Degrees0 => (x, y, width, height),
            Rotation::Degrees90 => (
                i64::from(self.bounds_px.x)
                    .checked_add(i64::from(logical.y).checked_mul(scale)?.checked_div(100)?)?,
                i64::from(self.bounds_px.y)
                    .checked_add(i64::from(self.bounds_px.height))?
                    .checked_sub(i64::from(logical.x).checked_mul(scale)?.checked_div(100)?)?
                    .checked_sub(i64::from(width))?,
                height,
                width,
            ),
            Rotation::Degrees180 => (
                i64::from(self.bounds_px.x)
                    .checked_add(i64::from(self.bounds_px.width))?
                    .checked_sub(i64::from(logical.x).checked_mul(scale)?.checked_div(100)?)?
                    .checked_sub(i64::from(width))?,
                i64::from(self.bounds_px.y)
                    .checked_add(i64::from(self.bounds_px.height))?
                    .checked_sub(i64::from(logical.y).checked_mul(scale)?.checked_div(100)?)?
                    .checked_sub(i64::from(height))?,
                width,
                height,
            ),
            Rotation::Degrees270 => (
                i64::from(self.bounds_px.x)
                    .checked_add(i64::from(self.bounds_px.width))?
                    .checked_sub(i64::from(logical.y).checked_mul(scale)?.checked_div(100)?)?
                    .checked_sub(i64::from(height))?,
                i64::from(self.bounds_px.y)
                    .checked_add(i64::from(logical.x).checked_mul(scale)?.checked_div(100)?)?,
                height,
                width,
            ),
        };
        Some(RectPx::new(
            i32::try_from(x).ok()?,
            i32::try_from(y).ok()?,
            width,
            height,
        ))
    }
}

/// A snapshot of the display arrangement. A generation change invalidates in-flight captures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayTopology {
    pub generation: u64,
    pub outputs: Vec<DisplayOutput>,
}

impl DisplayTopology {
    pub fn new(generation: u64, outputs: Vec<DisplayOutput>) -> Self {
        Self {
            generation,
            outputs,
        }
    }

    pub fn output(&self, id: u64) -> Option<DisplayOutput> {
        self.outputs.iter().copied().find(|output| output.id == id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicalTarget {
    pub output: u64,
    pub rect_px: RectPx,
    pub rotation: Rotation,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CaptureIntent {
    pub capture: CaptureId,
    pub output: u64,
    pub logical_rect: RectPx,
    pub snapshot: Snapshot,
}

impl CaptureIntent {
    pub fn new(capture: CaptureId, output: u64, logical_rect: RectPx, snapshot: Snapshot) -> Self {
        Self {
            capture,
            output,
            logical_rect,
            snapshot,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HideReceipt {
    pub surface: SurfaceId,
    pub confirmed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameStatus {
    Ready,
    CursorOnly,
    ProtectedContent,
    AccessLost,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopFrame {
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
    pub captured_at: MonoTime,
    pub topology_generation: u64,
    pub status: FrameStatus,
}

impl DesktopFrame {
    pub fn new(
        width: u32,
        height: u32,
        rgba8: Vec<u8>,
        captured_at: MonoTime,
        topology_generation: u64,
        status: FrameStatus,
    ) -> Self {
        Self {
            width,
            height,
            rgba8,
            captured_at,
            topology_generation,
            status,
        }
    }

    pub fn zeroize(&mut self) {
        crate::zeroize_vec(&mut self.rgba8);
    }

    fn has_expected_size(&self) -> bool {
        let Some(pixels) = u64::from(self.width)
            .checked_mul(u64::from(self.height))
            .and_then(|area| area.checked_mul(4))
        else {
            return false;
        };
        usize::try_from(pixels).is_ok_and(|size| size == self.rgba8.len())
    }
}

impl Drop for DesktopFrame {
    fn drop(&mut self) {
        self.zeroize();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameRejection {
    CursorOnly,
    ProtectedContent,
    AccessLost,
    Stale,
    InvalidSize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureError {
    DisplayUnavailable,
    InvalidTarget,
    HiddenSurface(SurfaceId),
    FrameRejected(FrameRejection),
    TopologyChanged,
    CaptureUnavailable,
    TimedOut,
    Cancelled,
    RestoreFailed(SurfaceId),
}

pub trait OverlayController {
    fn surfaces(&mut self) -> Vec<SurfaceId>;
    fn hide(&mut self, surface: SurfaceId, capture: CaptureId)
    -> Result<HideReceipt, CaptureError>;
    fn restore(&mut self, surface: SurfaceId, capture: CaptureId) -> Result<(), CaptureError>;
}

pub trait FrameSource {
    /// Anchor platform frame timestamps before issuing any hide requests.
    fn prepare(&mut self, _capture: CaptureId) -> Result<(), CaptureError> {
        Ok(())
    }

    fn acquire(
        &mut self,
        capture: CaptureId,
        target: PhysicalTarget,
        started_at: MonoTime,
        topology_generation: u64,
    ) -> Result<DesktopFrame, CaptureError>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct SecureCapture {
    capture: CaptureId,
    target: PhysicalTarget,
    frame: DesktopFrame,
    snapshot: Snapshot,
    hidden: Vec<SurfaceId>,
    restored: bool,
}

impl SecureCapture {
    pub fn capture_id(&self) -> CaptureId {
        self.capture
    }

    /// Surfaces hidden for this capture.  The desktop runtime keeps the coordinator lifecycle
    /// alive until the editor is accepted or cancelled and restores these ids at that point.
    pub fn hidden(&self) -> &[SurfaceId] {
        &self.hidden
    }

    pub const fn target(&self) -> PhysicalTarget {
        self.target
    }

    pub fn frame(&self) -> &DesktopFrame {
        &self.frame
    }

    pub fn into_frame(self) -> DesktopFrame {
        self.frame
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    /// Returns whether the surfaces hidden for this capture have been restored.
    pub const fn is_restored(&self) -> bool {
        self.restored
    }
}

pub struct CaptureCoordinator<'a, C, O: ?Sized, F: ?Sized> {
    clock: C,
    overlays: &'a mut O,
    frames: &'a mut F,
}

impl<'a, C, O: ?Sized, F: ?Sized> CaptureCoordinator<'a, C, O, F>
where
    C: MonotonicClock,
    O: OverlayController,
    F: FrameSource,
{
    pub fn new(clock: C, overlays: &'a mut O, frames: &'a mut F) -> Self {
        Self {
            clock,
            overlays,
            frames,
        }
    }

    pub fn capture(
        &mut self,
        topology: DisplayTopology,
        intent: CaptureIntent,
    ) -> Result<SecureCapture, CaptureError> {
        let output = topology
            .output(intent.output)
            .ok_or(CaptureError::DisplayUnavailable)?;
        let target = PhysicalTarget {
            output: output.id,
            rect_px: output
                .physical_rect(intent.logical_rect)
                .ok_or(CaptureError::InvalidTarget)?,
            rotation: output.rotation,
        };
        self.capture_target(topology.generation, intent.capture, intent.snapshot, target)
    }

    /// Freeze the chosen monitor without rounding its edges through logical units.
    pub fn capture_output(
        &mut self,
        topology: DisplayTopology,
        id: CaptureId,
        output_id: u64,
        snapshot: Snapshot,
    ) -> Result<SecureCapture, CaptureError> {
        let output = topology
            .output(output_id)
            .ok_or(CaptureError::DisplayUnavailable)?;
        let target = PhysicalTarget {
            output: output_id,
            rect_px: output.bounds_px,
            rotation: output.rotation,
        };
        self.capture_target(topology.generation, id, snapshot, target)
    }

    fn capture_target(
        &mut self,
        generation: u64,
        capture: CaptureId,
        snapshot: Snapshot,
        target: PhysicalTarget,
    ) -> Result<SecureCapture, CaptureError> {
        self.capture_selected(generation, capture, snapshot, |frames, started_at| {
            frames
                .acquire(capture, target, started_at, generation)
                .map(|frame| (target, frame))
        })
    }

    /// For system pickers whose physical stream dimensions become known only
    /// after authorization. Never open the pixel stream until surfaces are hidden.
    pub fn capture_selected(
        &mut self,
        generation: u64,
        capture: CaptureId,
        snapshot: Snapshot,
        acquire: impl FnOnce(&mut F, MonoTime) -> Result<(PhysicalTarget, DesktopFrame), CaptureError>,
    ) -> Result<SecureCapture, CaptureError> {
        let started_at = self.clock.now();
        self.frames.prepare(capture)?;
        let mut hidden = Vec::new();
        let mut seen = BTreeSet::new();
        for surface in self.overlays.surfaces() {
            if !seen.insert(surface) {
                continue;
            }
            let receipt = match self.overlays.hide(surface, capture) {
                Ok(receipt) if receipt.surface == surface && receipt.confirmed => receipt,
                Ok(_) => {
                    self.restore_hidden(capture, &hidden)?;
                    return Err(CaptureError::HiddenSurface(surface));
                }
                Err(error) => {
                    self.restore_hidden(capture, &hidden)?;
                    return Err(error);
                }
            };
            hidden.push(receipt.surface);
        }

        let result = acquire(self.frames, started_at);
        let (target, frame) = match result {
            Ok(frame) => frame,
            Err(error) => {
                self.restore_hidden(capture, &hidden)?;
                return Err(error);
            }
        };
        let validation = match frame.status {
            FrameStatus::CursorOnly => Err(CaptureError::FrameRejected(FrameRejection::CursorOnly)),
            FrameStatus::AccessLost => Err(CaptureError::FrameRejected(FrameRejection::AccessLost)),
            // DXGI can return a valid texture while masking protected regions. Preserve those
            // pixels and status so callers can render an explicit protected-content indicator.
            FrameStatus::Ready | FrameStatus::ProtectedContent
                if frame.topology_generation != generation =>
            {
                Err(CaptureError::TopologyChanged)
            }
            FrameStatus::Ready | FrameStatus::ProtectedContent
                if frame.captured_at <= started_at =>
            {
                Err(CaptureError::FrameRejected(FrameRejection::Stale))
            }
            FrameStatus::Ready | FrameStatus::ProtectedContent
                if !frame.has_expected_size()
                    || frame.width != target.rect_px.width
                    || frame.height != target.rect_px.height =>
            {
                Err(CaptureError::FrameRejected(FrameRejection::InvalidSize))
            }
            FrameStatus::Ready | FrameStatus::ProtectedContent
                if self.clock.now().saturating_duration_since(started_at) > 1_000 =>
            {
                Err(CaptureError::TimedOut)
            }
            FrameStatus::Ready | FrameStatus::ProtectedContent => Ok(frame),
        };
        let frame = match validation {
            Ok(frame) => frame,
            Err(error) => {
                self.restore_hidden(capture, &hidden)?;
                return Err(error);
            }
        };
        Ok(SecureCapture {
            capture,
            target,
            frame,
            snapshot,
            hidden,
            restored: false,
        })
    }

    /// Restore all surfaces hidden for a successful capture. The caller should
    /// invoke this after the frame has been consumed or when selection is
    /// cancelled. Repeated calls are idempotent after a successful restore.
    pub fn restore(&mut self, capture: &mut SecureCapture) -> Result<(), CaptureError> {
        if capture.restored {
            return Ok(());
        }
        self.restore_hidden(capture.capture, &capture.hidden)?;
        capture.restored = true;
        Ok(())
    }

    /// Alias for callers that model the end of a selection explicitly.
    pub fn finalize(&mut self, capture: &mut SecureCapture) -> Result<(), CaptureError> {
        self.restore(capture)
    }

    fn restore_hidden(
        &mut self,
        capture: CaptureId,
        hidden: &[SurfaceId],
    ) -> Result<(), CaptureError> {
        let mut first_error = None;
        for &surface in hidden {
            if self.overlays.restore(surface, capture).is_err() && first_error.is_none() {
                first_error = Some(CaptureError::RestoreFailed(surface));
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}
