//! Capture session coordination, overlay hiding, and masked export state.

use std::sync::Arc;

use fb_core::{
    CaptureId, MonoTime, MonotonicClock, RectPx, Revision, SelectionLanguage, Snapshot,
    SystemMonotonicClock, Ticket,
};
use fb_image::{
    CaptureCoordinator, CaptureError, Composite, CompositeRequest, DesktopFrame, DisplayOutput,
    DisplayTopology, EditorSession, FrameSource, FrameStatus, HideReceipt, OverlayController,
    PhysicalTarget, PixelExtent, SurfaceId,
};
use fb_ui::{DesktopSurface, DesktopSurfaceBridge};

use crate::editor::{StickerCopy, save_selected};
#[cfg(windows)]
mod scroll;

/// A deterministic capture adapter used by the desktop runtime until the Windows frame source
/// is installed. It exercises the same capture, editor, and composition contracts without
/// reading a real display or depending on a native window handle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCaptureReceipt {
    pub capture_id: CaptureId,
    pub revision: Revision,
    pub extent: PixelExtent,
}

/// Identifies which capture boundary is active. A memory adapter is explicit so a production
/// startup failure cannot be mistaken for a real DXGI frame source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureBackendStatus {
    OfflineMemory,
    Injected,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    Native(fb_win::unix_capture::Backend),
    WindowsDxgi,
    WindowsFallback(fb_win::CaptureInitError),
}

#[derive(Debug, Clone)]
pub(crate) struct RuntimeClock(Arc<SystemMonotonicClock>);

impl Default for RuntimeClock {
    fn default() -> Self {
        Self(Arc::new(SystemMonotonicClock::default()))
    }
}

impl MonotonicClock for RuntimeClock {
    fn now(&self) -> MonoTime {
        self.0.now()
    }
}

#[derive(Debug)]
pub(crate) struct MemoryCaptureOverlays {
    surfaces: Vec<SurfaceId>,
    hidden: std::collections::BTreeSet<SurfaceId>,
}

impl Default for MemoryCaptureOverlays {
    fn default() -> Self {
        Self {
            // Stable fallback ids cover the desktop shell, island, and editor overlays. A native
            // host should replace this registry through `with_overlay_controller`.
            surfaces: vec![SurfaceId::new(1), SurfaceId::new(2), SurfaceId::new(3)],
            hidden: std::collections::BTreeSet::new(),
        }
    }
}

impl OverlayController for MemoryCaptureOverlays {
    fn surfaces(&mut self) -> Vec<SurfaceId> {
        self.surfaces.clone()
    }

    fn hide(
        &mut self,
        surface: SurfaceId,
        _capture: CaptureId,
    ) -> Result<HideReceipt, CaptureError> {
        if !self.surfaces.contains(&surface) || !self.hidden.insert(surface) {
            return Err(CaptureError::HiddenSurface(surface));
        }
        Ok(HideReceipt {
            surface,
            confirmed: true,
        })
    }

    fn restore(&mut self, surface: SurfaceId, _capture: CaptureId) -> Result<(), CaptureError> {
        if self.hidden.remove(&surface) {
            Ok(())
        } else {
            Err(CaptureError::RestoreFailed(surface))
        }
    }
}

pub(crate) enum RuntimeCaptureOverlays {
    Memory(MemoryCaptureOverlays),
    Injected(Box<dyn OverlayController + Send>),
}

impl std::fmt::Debug for RuntimeCaptureOverlays {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RuntimeCaptureOverlays")
            .field(
                "kind",
                &match self {
                    Self::Memory(_) => "memory",
                    Self::Injected(_) => "injected",
                },
            )
            .finish()
    }
}

impl Default for RuntimeCaptureOverlays {
    fn default() -> Self {
        Self::Memory(MemoryCaptureOverlays::default())
    }
}

impl OverlayController for RuntimeCaptureOverlays {
    fn surfaces(&mut self) -> Vec<SurfaceId> {
        match self {
            Self::Memory(overlays) => overlays.surfaces(),
            Self::Injected(overlays) => overlays.surfaces(),
        }
    }

    fn hide(
        &mut self,
        surface: SurfaceId,
        capture: CaptureId,
    ) -> Result<HideReceipt, CaptureError> {
        match self {
            Self::Memory(overlays) => overlays.hide(surface, capture),
            Self::Injected(overlays) => overlays.hide(surface, capture),
        }
    }

    fn restore(&mut self, surface: SurfaceId, capture: CaptureId) -> Result<(), CaptureError> {
        match self {
            Self::Memory(overlays) => overlays.restore(surface, capture),
            Self::Injected(overlays) => overlays.restore(surface, capture),
        }
    }
}

/// Production overlay controller. The capture worker only enqueues requests through the bridge,
/// and Rune handles are touched by `DesktopAppState` on the UI thread after an acknowledgement.
#[derive(Debug, Clone)]
pub(crate) struct RuneOverlayController {
    bridge: fb_ui::DesktopSurfaceBridge,
}

impl RuneOverlayController {
    pub(crate) fn new(bridge: fb_ui::DesktopSurfaceBridge) -> Self {
        Self { bridge }
    }

    pub(crate) fn map(surface: SurfaceId) -> Option<DesktopSurface> {
        match surface.value() {
            1 => Some(DesktopSurface::MainWindow),
            2 => Some(DesktopSurface::Island),
            3 => Some(DesktopSurface::Editor),
            4 => Some(DesktopSurface::Stickers),
            _ => None,
        }
    }
}

impl OverlayController for RuneOverlayController {
    fn surfaces(&mut self) -> Vec<SurfaceId> {
        (1..=4).map(SurfaceId::new).collect()
    }

    fn hide(
        &mut self,
        surface: SurfaceId,
        capture: CaptureId,
    ) -> Result<HideReceipt, CaptureError> {
        let Some(mapped) = Self::map(surface) else {
            return Err(CaptureError::HiddenSurface(surface));
        };
        if self.bridge.request_for(capture, mapped, false).is_err() {
            let _ = self.bridge.request_for(capture, mapped, true);
            return Err(CaptureError::HiddenSurface(surface));
        }
        Ok(HideReceipt {
            surface,
            confirmed: true,
        })
    }

    fn restore(&mut self, surface: SurfaceId, capture: CaptureId) -> Result<(), CaptureError> {
        let Some(mapped) = Self::map(surface) else {
            return Err(CaptureError::RestoreFailed(surface));
        };
        self.bridge
            .request_for(capture, mapped, true)
            .map_err(|_| CaptureError::RestoreFailed(surface))
    }
}

#[derive(Debug, Default)]
pub(crate) struct MemoryCaptureFrames;

impl FrameSource for MemoryCaptureFrames {
    fn acquire(
        &mut self,
        _capture: CaptureId,
        target: fb_image::PhysicalTarget,
        started_at: MonoTime,
        topology_generation: u64,
    ) -> Result<DesktopFrame, CaptureError> {
        let width = target.rect_px.width;
        let height = target.rect_px.height;
        let area = usize::try_from(width)
            .ok()
            .and_then(|width| {
                usize::try_from(height)
                    .ok()
                    .and_then(|height| width.checked_mul(height))
            })
            .and_then(|area| area.checked_mul(4))
            .ok_or(CaptureError::InvalidTarget)?;
        let mut rgba8 = vec![0_u8; area];
        for y in 0..height as usize {
            for x in 0..width as usize {
                let offset = (y * width as usize + x) * 4;
                rgba8[offset..offset + 4].copy_from_slice(&[
                    (x & 0xff) as u8,
                    (y & 0xff) as u8,
                    0x80,
                    0xff,
                ]);
            }
        }
        Ok(DesktopFrame::new(
            width,
            height,
            rgba8,
            MonoTime::from_millis(started_at.as_millis().saturating_add(1)),
            topology_generation,
            FrameStatus::Ready,
        ))
    }
}

pub(crate) struct InjectedFrames(Box<dyn FrameSource + Send>);

impl std::fmt::Debug for InjectedFrames {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InjectedFrames")
    }
}

#[derive(Debug)]
pub(crate) enum RuntimeCaptureFrames {
    Injected(InjectedFrames),
    Memory(MemoryCaptureFrames),
    #[cfg(windows)]
    Windows(fb_win::WindowsCapture),
}

impl Default for RuntimeCaptureFrames {
    fn default() -> Self {
        Self::Memory(MemoryCaptureFrames)
    }
}

impl FrameSource for RuntimeCaptureFrames {
    fn prepare(&mut self, capture: CaptureId) -> Result<(), CaptureError> {
        match self {
            Self::Injected(frames) => frames.0.prepare(capture),
            Self::Memory(frames) => frames.prepare(capture),
            #[cfg(windows)]
            Self::Windows(frames) => frames.prepare(capture),
        }
    }

    fn acquire(
        &mut self,
        capture: CaptureId,
        target: fb_image::PhysicalTarget,
        started_at: MonoTime,
        topology_generation: u64,
    ) -> Result<DesktopFrame, CaptureError> {
        match self {
            Self::Injected(frames) => {
                frames
                    .0
                    .acquire(capture, target, started_at, topology_generation)
            }
            Self::Memory(frames) => {
                frames.acquire(capture, target, started_at, topology_generation)
            }
            #[cfg(windows)]
            Self::Windows(frames) => {
                frames.acquire(capture, target, started_at, topology_generation)
            }
        }
    }
}

#[derive(Debug)]
pub struct CaptureRuntime {
    pub(crate) processed_request: u64,
    pub(crate) history_completed: u64,
    pub(crate) draft_receipt: Option<fb_ui::DraftReceipt>,
    pub(crate) sticker_bridge: Option<DesktopSurfaceBridge>,
    pub(crate) clock: RuntimeClock,
    pub(crate) topology: DisplayTopology,
    pub(crate) overlays: RuntimeCaptureOverlays,
    pub(crate) frames: RuntimeCaptureFrames,
    pub(crate) backend_status: CaptureBackendStatus,
    pub(crate) last_target: Option<PhysicalTarget>,
    pub(crate) last_snapshot: Option<Snapshot>,
    pub(crate) next_capture: u64,
    pub(crate) last_receipt: Option<RuntimeCaptureReceipt>,
    pub(crate) frozen_frame: Option<DesktopFrame>,
    pub(crate) snap_windows: Arc<[fb_ui::SnapWindow]>,
    #[cfg(windows)]
    pub(crate) windows: Vec<fb_win::CaptureWindow>,
    #[cfg(windows)]
    pub(crate) scrolling: Option<scroll::ScrollSession>,
    pub(crate) long_crop: Option<RectPx>,
    pub(crate) scroll_error: Option<&'static str>,
    pub(crate) capture_intent: fb_ui::CaptureIntent,
    pub(crate) display_id: Option<u64>,
    pub(crate) display_extent: (u32, u32),
    pub(crate) display_scale_percent: u32,
    pub(crate) crop_origin: (i32, i32),
    pub(crate) overlay_blocks: Vec<fb_core::TextBlock>,
    pub(crate) show_translation_overlay: bool,
    pub(crate) pending_block_translations:
        std::collections::VecDeque<(usize, SelectionLanguage, SelectionLanguage)>,
    pub(crate) active_block_index: Option<usize>,
    pub(crate) translate_after_selection: Option<Ticket>,
    pub(crate) last_editor: Option<EditorSession>,
    pub(crate) last_composite: Option<Composite>,
    pub(crate) saved_revision: Option<Revision>,
    pub(crate) active_capture: Option<CaptureId>,
    pub(crate) active_hidden: Vec<SurfaceId>,
    pub(crate) submit: Option<fb_image::SubmissionProtocol>,
    pub(crate) stale_translation_revision: Option<Revision>,
    pub(crate) text_input: String,
    pub(crate) original: Option<(Revision, String)>,
    pub(crate) original_target: SelectionLanguage,
    pub(crate) attach_language: bool,
    pub(crate) annotation_style: fb_core::AnnotationStyle,
    pub(crate) redaction_mode: fb_core::RedactionMode,
    pub(crate) redactions_committed: bool,
}

/// OCR is a runtime port.  Production Windows builds can inject a local engine while tests use
/// the captured composite itself.  Keeping this seam explicit prevents a translation trigger
/// from inventing text unrelated to the selected pixels.
#[cfg(test)]
pub trait OcrProvider {
    fn recognize(&mut self, composite: &fb_image::MaskedCrop) -> Result<String, String>;
}

#[cfg(test)]
#[derive(Debug, Default, Clone, Copy)]
pub struct MemoryOcrProvider;
#[cfg(test)]
impl OcrProvider for MemoryOcrProvider {
    fn recognize(&mut self, composite: &fb_image::MaskedCrop) -> Result<String, String> {
        let pixels = composite.rgba8();
        if pixels.is_empty() || pixels.iter().all(|byte| *byte == 0) {
            return Ok(String::new());
        }
        // The offline frame adapter encodes its sample origin in the first pixel.  This gives
        // tests a deterministic OCR result while still deriving it from the captured content.
        if pixels.get(0..4) == Some(&[0, 0, 0x80, 0xff]) {
            Ok("Hello".to_owned())
        } else {
            Ok(format!(
                "offline-ocr-{}x{}",
                composite.extent().width,
                composite.extent().height
            ))
        }
    }
}

impl Default for CaptureRuntime {
    fn default() -> Self {
        Self {
            sticker_bridge: None,
            clock: RuntimeClock::default(),
            topology: DisplayTopology::new(
                1,
                vec![DisplayOutput::new(1, RectPx::new(0, 0, 160, 96), 100)],
            ),
            overlays: RuntimeCaptureOverlays::default(),
            frames: RuntimeCaptureFrames::default(),
            backend_status: CaptureBackendStatus::OfflineMemory,
            last_target: None,
            last_snapshot: None,
            next_capture: 1,
            last_receipt: None,
            frozen_frame: None,
            snap_windows: Arc::default(),
            #[cfg(windows)]
            windows: Vec::new(),
            #[cfg(windows)]
            scrolling: None,
            long_crop: None,
            scroll_error: None,
            processed_request: 0,
            history_completed: 0,
            draft_receipt: None,
            capture_intent: fb_ui::CaptureIntent::Screenshot,
            display_id: None,
            display_extent: (0, 0),
            display_scale_percent: 100,
            crop_origin: (0, 0),
            overlay_blocks: Vec::new(),
            show_translation_overlay: true,
            pending_block_translations: std::collections::VecDeque::new(),
            active_block_index: None,
            translate_after_selection: None,
            last_editor: None,
            last_composite: None,
            saved_revision: None,
            active_capture: None,
            active_hidden: Vec::new(),
            submit: None,
            stale_translation_revision: None,
            text_input: String::new(),
            original: None,
            original_target: SelectionLanguage::Chinese,
            attach_language: false,
            annotation_style: fb_core::AnnotationStyle::default(),
            redaction_mode: fb_core::RedactionMode::default(),
            redactions_committed: false,
        }
    }
}

pub(crate) fn capture_error_message(error: CaptureError) -> &'static str {
    use fb_image::FrameRejection;
    match error {
        CaptureError::FrameRejected(FrameRejection::ProtectedContent) => {
            "无法获取此区域，请检查权限或选择其他内容"
        }
        CaptureError::TimedOut => "截图超时，请稍后重试",
        CaptureError::DisplayUnavailable
        | CaptureError::TopologyChanged
        | CaptureError::InvalidTarget => "显示器不可用或已变更，请将鼠标移到目标屏幕后重试",
        CaptureError::HiddenSurface(_) => "未能隐藏浮豆窗口，已停止截图，请重试",
        CaptureError::RestoreFailed(_) => "截图窗口恢复失败，请重新启动浮豆",
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        CaptureError::Cancelled => "已取消系统选屏，可重新截图",
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        CaptureError::Cancelled => "截图已取消，请在解锁后重试",
        #[cfg(target_os = "macos")]
        CaptureError::CaptureUnavailable => "请检查屏幕录制权限和截图组件后重试",
        #[cfg(target_os = "linux")]
        CaptureError::CaptureUnavailable => "请检查桌面会话、共享权限及截图组件后重试",
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        CaptureError::CaptureUnavailable => "系统抓屏不可用，请检查显示驱动后重试",
        CaptureError::FrameRejected(_) => "未获取到有效的新画面，请重试",
    }
}

impl CaptureRuntime {
    /// Construct a runtime backed by the Windows Desktop Duplication source. Construction is
    /// explicit so unsupported drivers never masquerade as a successful capture. The ordinary
    /// default remains the deterministic in-memory adapter used by offline tests.
    #[cfg(windows)]
    pub fn with_windows_capture() -> Result<Self, fb_win::CaptureInitError> {
        let native = fb_win::WindowsCapture::new()?;
        let mut runtime = Self::default();
        runtime.topology = native.topology(1);
        runtime.frames = RuntimeCaptureFrames::Windows(native);
        runtime.backend_status = CaptureBackendStatus::WindowsDxgi;
        Ok(runtime)
    }

    /// Build a single-output adapter runtime without replacing an active editor.
    pub fn with_adapters(
        overlays: impl OverlayController + Send + 'static,
        frames: impl FrameSource + Send + 'static,
        output: DisplayOutput,
    ) -> Self {
        let mut runtime = Self::default().with_overlay_controller(overlays);
        runtime.topology = DisplayTopology::new(1, vec![output]);
        runtime.frames = RuntimeCaptureFrames::Injected(InjectedFrames(Box::new(frames)));
        runtime.backend_status = CaptureBackendStatus::Injected;
        runtime
    }

    pub fn last_receipt(&self) -> Option<&RuntimeCaptureReceipt> {
        self.last_receipt.as_ref()
    }

    /// Replace the in-memory surface list with a host-owned controller. The controller is
    /// called synchronously by the capture worker, so a Rune host can implement it as a
    /// thread-safe command queue and return only after each hide receipt is confirmed.
    pub fn with_overlay_controller<O>(mut self, overlays: O) -> Self
    where
        O: OverlayController + Send + 'static,
    {
        self.overlays = RuntimeCaptureOverlays::Injected(Box::new(overlays));
        self
    }

    pub fn last_composite(&self) -> Option<&Composite> {
        self.last_composite.as_ref()
    }

    pub fn capture_active(&self) -> bool {
        self.active_capture.is_some()
    }
    pub const fn backend_status(&self) -> CaptureBackendStatus {
        self.backend_status
    }
    pub const fn last_target(&self) -> Option<PhysicalTarget> {
        self.last_target
    }
    pub fn last_snapshot(&self) -> Option<&Snapshot> {
        self.last_snapshot.as_ref()
    }
    pub fn stale_translation_revision(&self) -> Option<Revision> {
        self.stale_translation_revision
    }
    pub fn editor(&self) -> Option<&EditorSession> {
        self.last_editor.as_ref()
    }
    pub fn editor_mut(&mut self) -> Option<&mut EditorSession> {
        self.last_editor.as_mut()
    }

    pub fn cancel_editor(&mut self) {
        if let Some(editor) = self.last_editor.as_mut() {
            editor.cancel(fb_image::InvalidationReason::UserCancelled);
        }
        self.complete_editor();
    }

    pub(crate) fn purge_language_caches(&mut self) {
        if let Some((_, mut text)) = self.original.take() {
            fb_image::zeroize_string(&mut text);
        }
        for block in &mut self.overlay_blocks {
            fb_image::zeroize_string(&mut block.source);
            if let Some(mut translated) = block.translation.take() {
                fb_image::zeroize_string(&mut translated);
            }
        }
        self.overlay_blocks.clear();
        self.pending_block_translations.clear();
        self.active_block_index = None;
        self.attach_language = false;
    }

    fn zeroize_all_buffers(&mut self) {
        #[cfg(windows)]
        {
            if let Some(s) = self.scrolling.take() {
                s.permit.store(false, std::sync::atomic::Ordering::Release);
            }
        }
        self.long_crop = None;
        self.scroll_error = None;
        self.clear_windows();
        self.purge_language_caches();
        if let Some(mut frame) = self.frozen_frame.take() {
            frame.zeroize();
        }
        if let Some(mut editor) = self.last_editor.take() {
            editor.cancel(fb_image::InvalidationReason::UserCancelled);
        }
        if let Some(mut composite) = self.last_composite.take() {
            composite.zeroize();
        }
        fb_image::zeroize_string(&mut self.text_input);
    }

    pub fn complete_editor(&mut self) {
        self.draft_receipt = None;
        self.processed_request = 0;
        self.history_completed = 0;
        self.restore_capture_surfaces();
        self.active_capture = None;
        self.last_receipt = None;
        self.last_snapshot = None;
        self.last_target = None;
        self.capture_intent = fb_ui::CaptureIntent::Screenshot;
        self.display_id = None;
        self.display_extent = (0, 0);
        self.display_scale_percent = 100;
        self.crop_origin = (0, 0);
        self.show_translation_overlay = true;
        self.translate_after_selection = None;
        self.saved_revision = None;
        self.submit = None;
        self.stale_translation_revision = None;
        self.redactions_committed = false;
        self.zeroize_all_buffers();
    }

    pub(crate) fn clear_windows(&mut self) {
        self.snap_windows = Arc::default();
        #[cfg(windows)]
        self.windows.clear();
    }

    pub(crate) fn restore_capture_surfaces(&mut self) {
        if let Some(capture) = self.active_capture {
            for surface in std::mem::take(&mut self.active_hidden) {
                let _ = self.overlays.restore(surface, capture);
            }
        }
    }

    pub(crate) fn rebuild_composite(
        &mut self,
        revision: Revision,
    ) -> Result<(), fb_image::EditError> {
        let (crop, language_revision, mut language_text) = {
            let editor = self
                .last_editor
                .as_ref()
                .ok_or(fb_image::EditError::Cancelled)?;
            if editor.revision() != revision {
                return Err(fb_image::EditError::StaleRevision {
                    expected: editor.revision(),
                    actual: revision,
                });
            }
            let crop = editor
                .masked_crop()
                .map_err(|_| fb_image::EditError::Cancelled)?;
            let language_revision = editor.language_revision();
            let language_text = editor.language_result().map(|r| r.text().to_owned());
            (crop, language_revision, language_text)
        };
        let mut request = match CompositeRequest::new(crop, revision) {
            Ok(req) => req.with_annotation_scale(self.display_scale_percent),
            Err(_) => {
                if let Some(mut owned) = language_text.take() {
                    fb_image::zeroize_string(&mut owned);
                }
                return Err(fb_image::EditError::Cancelled);
            }
        };
        if self
            .original
            .as_ref()
            .is_some_and(|(r, _)| *r != language_revision)
        {
            self.purge_language_caches();
        }
        if self.show_translation_overlay
            && self.overlay_blocks.iter().any(|b| b.translation.is_some())
        {
            request = request.with_overlay_blocks(self.overlay_blocks.clone());
        }
        if self.attach_language {
            let text = language_text
                .as_deref()
                .or_else(|| self.original.as_ref().map(|(_, s)| s.as_str()));
            if let Some(text) = text {
                let attached = request.with_translation(text);
                if let Some(mut owned) = language_text.take() {
                    fb_image::zeroize_string(&mut owned);
                }
                request = attached.map_err(|_| fb_image::EditError::Cancelled)?;
            } else {
                self.attach_language = false;
            }
        }
        if let Some(mut owned) = language_text.take() {
            fb_image::zeroize_string(&mut owned);
        }
        let composite = request
            .render()
            .map_err(|_| fb_image::EditError::Cancelled)?;
        self.last_composite = Some(composite);
        Ok(())
    }

    fn apply_occlusion_edit(
        &mut self,
        revision: Revision,
        apply: impl FnOnce(&mut EditorSession) -> Result<(), fb_image::EditError>,
    ) -> Result<(), fb_image::EditError> {
        let editor = self
            .last_editor
            .as_mut()
            .ok_or(fb_image::EditError::Cancelled)?;
        if editor.revision() != revision {
            return Err(fb_image::EditError::StaleRevision {
                expected: editor.revision(),
                actual: revision,
            });
        }
        apply(editor)?;
        let next_revision = editor.revision();
        self.purge_language_caches();
        self.rebuild_composite(next_revision)?;
        self.submit = Some(fb_image::SubmissionProtocol::new(next_revision));
        Ok(())
    }

    pub fn add_occlusion(
        &mut self,
        revision: Revision,
        rect: RectPx,
        color: fb_image::MaskColor,
    ) -> Result<(), fb_image::EditError> {
        self.apply_occlusion_edit(revision, |editor| editor.add_occlusion(rect, color))
    }

    pub fn add_redaction(
        &mut self,
        revision: Revision,
        rect: RectPx,
        mode: fb_core::RedactionMode,
    ) -> Result<(), fb_image::EditError> {
        self.apply_occlusion_edit(revision, |editor| editor.add_redaction(rect, mode))
    }

    pub(crate) fn current_revision(&self) -> Option<Revision> {
        self.editor()
            .map(EditorSession::revision)
            .or_else(|| self.last_receipt().map(|r| r.revision))
    }

    pub(crate) fn frozen_display_changed(&self) -> bool {
        #[cfg(windows)]
        if self.frozen_frame.is_some()
            && let RuntimeCaptureFrames::Windows(native) = &self.frames
        {
            return native
                .frame_source()
                .map_or(true, |s| s.validate_topology().is_err());
        }
        false
    }

    pub fn select(&mut self, revision: Revision, rect: RectPx) -> Result<(), fb_image::EditError> {
        #[cfg(windows)]
        if self.scrolling.is_some() {
            return Err(fb_image::EditError::Cancelled);
        }
        if let Some(frame) = self.frozen_frame.as_ref() {
            let expected = self
                .current_revision()
                .ok_or(fb_image::EditError::Cancelled)?;
            if expected != revision {
                return Err(fb_image::EditError::StaleRevision {
                    expected,
                    actual: revision,
                });
            }
            if rect.width == 0
                || rect.height == 0
                || rect.x < 0
                || rect.y < 0
                || rect.x as u64 + rect.width as u64 > u64::from(frame.width)
                || rect.y as u64 + rect.height as u64 > u64::from(frame.height)
            {
                return Err(fb_image::EditError::OutOfBounds);
            }
            let mut frame = self.frozen_frame.take().unwrap();
            self.clear_windows();
            let rgba8 = std::mem::take(&mut frame.rgba8);
            self.crop_origin = (rect.x, rect.y);
            self.purge_language_caches();
            self.show_translation_overlay = true;
            self.last_editor = Some(EditorSession::new(
                PixelExtent::new(frame.width, frame.height),
                rgba8,
                rect,
                revision.next(),
            )?);
            self.rebuild_composite(revision.next())?;
            self.submit = Some(fb_image::SubmissionProtocol::new(revision.next()));
            self.restore_capture_surfaces();
            return Ok(());
        }
        let editor = self
            .last_editor
            .as_mut()
            .ok_or(fb_image::EditError::Cancelled)?;
        if editor.revision() != revision {
            return Err(fb_image::EditError::StaleRevision {
                expected: editor.revision(),
                actual: revision,
            });
        }
        editor.select_crop(rect)?;
        let next_revision = editor.revision();
        self.crop_origin = (
            self.crop_origin.0.saturating_add(rect.x),
            self.crop_origin.1.saturating_add(rect.y),
        );
        self.purge_language_caches();
        self.rebuild_composite(next_revision)?;
        self.submit = Some(fb_image::SubmissionProtocol::new(next_revision));
        Ok(())
    }

    pub fn set_text(
        &mut self,
        revision: Revision,
        text: impl Into<String>,
    ) -> Result<(), fb_image::EditError> {
        let editor = self
            .last_editor
            .as_ref()
            .ok_or(fb_image::EditError::Cancelled)?;
        if editor.revision() != revision {
            return Err(fb_image::EditError::StaleRevision {
                expected: editor.revision(),
                actual: revision,
            });
        }
        self.text_input = text.into();
        Ok(())
    }

    pub fn text_input(&self) -> &str {
        &self.text_input
    }
    pub fn undo(&mut self, revision: Revision) -> Result<(), fb_image::EditError> {
        let editor = self
            .last_editor
            .as_mut()
            .ok_or(fb_image::EditError::Cancelled)?;
        if editor.revision() != revision {
            return Err(fb_image::EditError::StaleRevision {
                expected: editor.revision(),
                actual: revision,
            });
        }
        editor.undo()?;
        let next_revision = editor.revision();
        self.rebuild_composite(next_revision)?;
        self.submit = Some(fb_image::SubmissionProtocol::new(next_revision));
        Ok(())
    }
    pub fn redo(&mut self, revision: Revision) -> Result<(), fb_image::EditError> {
        let editor = self
            .last_editor
            .as_mut()
            .ok_or(fb_image::EditError::Cancelled)?;
        if editor.revision() != revision {
            return Err(fb_image::EditError::StaleRevision {
                expected: editor.revision(),
                actual: revision,
            });
        }
        editor.redo()?;
        let next_revision = editor.revision();
        self.rebuild_composite(next_revision)?;
        self.submit = Some(fb_image::SubmissionProtocol::new(next_revision));
        Ok(())
    }
    pub(crate) fn confirmed_output(
        &self,
        revision: Revision,
    ) -> Result<fb_image::MaskedCrop, fb_image::SubmitError> {
        let editor = self.editor().ok_or(fb_image::SubmitError::Cancelled)?;
        let preview = self
            .last_composite()
            .ok_or(fb_image::SubmitError::Cancelled)?;
        for actual in [revision, preview.revision()] {
            if actual != editor.revision() {
                return Err(fb_image::SubmitError::StaleRevision {
                    expected: editor.revision(),
                    actual,
                });
            }
        }
        Ok(preview.as_masked_crop())
    }

    pub fn submit_png(&mut self, revision: Revision) -> Result<Vec<u8>, fb_image::SubmitError> {
        let crop = self.confirmed_output(revision)?;
        let protocol = self
            .submit
            .get_or_insert_with(|| fb_image::SubmissionProtocol::new(revision));
        protocol.set_current_revision(revision);
        let token = protocol.begin(&crop)?;
        let png = protocol.encode(&crop, token)?;
        self.finalize_exported_redactions(revision);
        Ok(png)
    }

    fn finalize_exported_redactions(&mut self, revision: Revision) {
        let committed = self
            .last_editor
            .as_mut()
            .is_some_and(EditorSession::commit_redactions_destructively);
        if let Some(mut frame) = self.frozen_frame.take() {
            frame.zeroize();
        }
        if committed {
            self.redactions_committed = true;
            self.purge_language_caches();
            let _ = self.rebuild_composite(revision);
        }
    }

    pub fn export_file(
        &mut self,
        revision: Revision,
        requested: impl AsRef<std::path::Path>,
    ) -> Result<std::path::PathBuf, fb_image::SubmitError> {
        self.export_file_with_replace(revision, requested, false)
    }

    pub fn export_file_with_replace(
        &mut self,
        revision: Revision,
        requested: impl AsRef<std::path::Path>,
        allow_replace: bool,
    ) -> Result<std::path::PathBuf, fb_image::SubmitError> {
        let crop = self.confirmed_output(revision)?;
        let protocol = self
            .submit
            .get_or_insert_with(|| fb_image::SubmissionProtocol::new(revision));
        protocol.set_current_revision(revision);
        let saved = save_selected(protocol, &crop, requested.as_ref(), allow_replace)?;
        self.saved_revision = Some(revision);
        // Once exported, destructively bake redactions into the backing pixels and wipe
        // undo history / frozen buffers / stale language caches so erased content cannot be recovered.
        self.finalize_exported_redactions(revision);
        Ok(saved)
    }

    pub fn copy_to_clipboard(&mut self, revision: Revision) -> Result<(), fb_image::SubmitError> {
        let crop = self.confirmed_output(revision)?;
        let protocol = self
            .submit
            .get_or_insert_with(|| fb_image::SubmissionProtocol::new(revision));
        protocol.set_current_revision(revision);
        #[cfg(windows)]
        {
            if self.backend_status != CaptureBackendStatus::WindowsDxgi {
                return Err(fb_image::SubmitError::ClipboardFailed);
            }
            let mut sink = fb_win::WindowsClipboard {
                image: &crop,
                authorization: protocol.clone(),
            };
            protocol.copy_to_clipboard(&crop, &mut sink)?;
            if let Some(editor) = self.last_editor.as_mut() {
                editor.commit_redactions_destructively();
            }
            self.complete_editor();
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = crop;
            Err(fb_image::SubmitError::ClipboardFailed)
        }
    }

    pub fn create_sticker(&mut self, revision: Revision) -> Result<u64, fb_image::SubmitError> {
        let crop = self.confirmed_output(revision)?;
        let bridge = self
            .sticker_bridge
            .as_ref()
            .ok_or(fb_image::SubmitError::Cancelled)?;
        let protocol = self
            .submit
            .as_mut()
            .ok_or(fb_image::SubmitError::Cancelled)?;
        protocol.set_current_revision(revision);
        let valid = protocol.preview_authorization(&crop)?;
        let id = bridge
            .present_sticker(Arc::new(StickerCopy(crop)), valid)
            .ok_or(fb_image::SubmitError::Cancelled)?;
        if let Some(editor) = self.last_editor.as_mut() {
            editor.commit_redactions_destructively();
        }
        self.complete_editor();
        Ok(id)
    }

    pub fn capture(&mut self, revision: Revision) -> Result<RuntimeCaptureReceipt, CaptureError> {
        self.begin_capture(revision, false)
    }

    pub(crate) fn begin_capture(
        &mut self,
        revision: Revision,
        require_selection: bool,
    ) -> Result<RuntimeCaptureReceipt, CaptureError> {
        if self.capture_active() {
            return self
                .last_receipt
                .clone()
                .ok_or(CaptureError::CaptureUnavailable);
        }
        if matches!(
            self.backend_status,
            CaptureBackendStatus::WindowsFallback(_)
        ) {
            return Err(CaptureError::CaptureUnavailable);
        }
        #[cfg(windows)]
        if let RuntimeCaptureFrames::Windows(source) = &self.frames
            && source
                .frame_source()
                .map_or(true, |s| s.validate_topology().is_err())
        {
            let refreshed =
                fb_win::WindowsCapture::new().map_err(|_| CaptureError::DisplayUnavailable)?;
            self.topology = refreshed.topology(self.topology.generation.saturating_add(1));
            self.frames = RuntimeCaptureFrames::Windows(refreshed);
        }
        let capture_id = CaptureId::new(self.next_capture);
        self.next_capture = self.next_capture.saturating_add(1);
        let mut output = match &self.frames {
            RuntimeCaptureFrames::Memory(_) | RuntimeCaptureFrames::Injected(_) => {
                self.topology.outputs.first().copied()
            }
            #[cfg(windows)]
            RuntimeCaptureFrames::Windows(native) => self.topology.output(native.pointer_output()?),
        }
        .ok_or(CaptureError::DisplayUnavailable)?;
        let secure = {
            let attempt = |runtime: &mut Self,
                           output_id: u64|
             -> Result<fb_image::SecureCapture, CaptureError> {
                let snapshot = Snapshot::at(
                    runtime.clock.now(),
                    format!("display-{output_id}"),
                    Vec::new(),
                );
                let mut coordinator = CaptureCoordinator::new(
                    runtime.clock.clone(),
                    &mut runtime.overlays,
                    &mut runtime.frames,
                );
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                if let Some(session) = match runtime.backend_status {
                    CaptureBackendStatus::Native(backend) => Some(backend.open()?),
                    _ => None,
                } {
                    return coordinator.capture_selected(
                        capture_id.value(),
                        capture_id,
                        snapshot,
                        |_, started| session.acquire(&runtime.clock, started, capture_id.value()),
                    );
                }
                coordinator.capture_output(
                    runtime.topology.clone(),
                    capture_id,
                    output_id,
                    snapshot,
                )
            };
            match attempt(self, output.id) {
                Ok(secure) => secure,
                #[cfg(windows)]
                Err(CaptureError::TopologyChanged)
                    if matches!(self.frames, RuntimeCaptureFrames::Windows(_)) =>
                {
                    let refreshed = fb_win::WindowsCapture::new()
                        .map_err(|_| CaptureError::DisplayUnavailable)?;
                    self.topology = refreshed.topology(self.topology.generation.saturating_add(1));
                    let next_output = self
                        .topology
                        .output(refreshed.pointer_output()?)
                        .ok_or(CaptureError::DisplayUnavailable)?;
                    self.frames = RuntimeCaptureFrames::Windows(refreshed);
                    output = next_output;
                    attempt(self, output.id)?
                }
                Err(error) => return Err(error),
            }
        };
        let hidden = secure.hidden().to_vec();
        let target = secure.target();
        let snapshot = secure.snapshot().clone();
        let mut frame = secure.into_frame();
        let extent = PixelExtent::new(frame.width, frame.height);
        let receipt = RuntimeCaptureReceipt {
            capture_id,
            revision,
            extent,
        };
        if self.backend_status != CaptureBackendStatus::OfflineMemory {
            self.display_id = Some(output.id);
            self.display_extent = (frame.width, frame.height);
            self.display_scale_percent = u32::from(output.dpi_percent).max(100);
        } else {
            self.display_id = None;
            self.display_extent = (0, 0);
            self.display_scale_percent = 100;
        }
        self.crop_origin = (0, 0);
        self.redactions_committed = false;
        if require_selection || self.backend_status != CaptureBackendStatus::OfflineMemory {
            #[cfg(windows)]
            if matches!(self.frames, RuntimeCaptureFrames::Windows(_)) {
                self.windows = fb_win::CaptureWindow::visible(target.rect_px);
                self.snap_windows = self
                    .windows
                    .iter()
                    .copied()
                    .map(|w| fb_ui::SnapWindow::new(w.bounds, move || w.controls()))
                    .collect();
            }
            self.frozen_frame = Some(frame);
            self.active_capture = Some(capture_id);
            self.active_hidden = hidden;
            self.last_target = Some(target);
            self.last_snapshot = Some(snapshot);
            self.last_receipt = Some(receipt.clone());
            return Ok(receipt);
        }
        // Offline adapter callers may supply an already-selected fixture.
        let crop_rect = RectPx::new(0, 0, frame.width, frame.height);
        let rgba8 = std::mem::take(&mut frame.rgba8);
        let prepared = (|| {
            let editor = EditorSession::new(extent, rgba8, crop_rect, revision)
                .map_err(|_| CaptureError::CaptureUnavailable)?;
            let crop = editor
                .masked_crop()
                .map_err(|_| CaptureError::CaptureUnavailable)?;
            let composite = CompositeRequest::new(crop, revision)
                .map_err(|_| CaptureError::CaptureUnavailable)?
                .render()
                .map_err(|_| CaptureError::CaptureUnavailable)?;
            Ok::<_, CaptureError>((editor, composite))
        })();
        let (editor, composite) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                for surface in hidden {
                    let _ = self.overlays.restore(surface, capture_id);
                }
                return Err(error);
            }
        };
        self.active_capture = Some(capture_id);
        self.active_hidden = hidden;
        self.last_target = Some(target);
        self.last_snapshot = Some(snapshot);
        let receipt = RuntimeCaptureReceipt {
            capture_id,
            revision,
            extent,
        };
        self.last_receipt = Some(receipt.clone());
        self.last_editor = Some(editor);
        self.last_composite = Some(composite);
        self.submit = Some(fb_image::SubmissionProtocol::new(revision));
        self.stale_translation_revision = None;
        Ok(receipt)
    }
}

impl Drop for CaptureRuntime {
    fn drop(&mut self) {
        self.zeroize_all_buffers();
    }
}
