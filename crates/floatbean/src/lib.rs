//! Public startup contract for the desktop process.

use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::Duration;
#[cfg(windows)]
mod desktop_preferences;
mod editor;
mod monitor;

use editor::{StickerCopy, handle_editor_command, publish_editor_snapshot, save_selected};

use fb_core::{
    CaptureId, CoreIdentity, MonoTime, MonotonicClock, RectPx, Revision, SelectionAction,
    SelectionAutomation, SelectionCompletion, SelectionFallback, SelectionFallbackReason,
    SelectionLanguage, SelectionTranslationCoordinator, SelectionTranslationRequest, Snapshot,
    SystemMonotonicClock, Ticket,
};
use fb_image::{
    CaptureCoordinator, CaptureError, Composite, CompositeRequest, DesktopFrame, DisplayOutput,
    DisplayTopology, EditorSession, FrameSource, FrameStatus, HideReceipt, OverlayController,
    PhysicalTarget, PixelExtent, SurfaceId,
};
use fb_language::{
    Language as ProcessLanguage, LanguageTaskFailure,
    client::{Job, Outcome},
};
use fb_win::WindowsSelectionAutomation;

pub use fb_ui::{
    CleanupAdapter, DesktopDispatch, DesktopSurface, DesktopSurfaceBridge, EditorCommand,
    EditorSnapshot, EditorTool, EscapeOutcome, FocusLayer, HotkeyError, HotkeyManager,
    InstanceLease, InstanceStart, MemoryCleanupAdapter, MemoryInstanceBroker,
    MemoryShortcutRegistry, MemoryTray, PreviewAnnotation, ShellAction, ShellLifecycle, ShellState,
    Shortcut, ShortcutAction, ShortcutBindings, ShortcutModifiers, ShortcutParseError,
    ShortcutRegistrar, TrayAction, TrayAdapter,
};

/// Runtime-owned queue handed to the language-process bridge by the desktop event loop.
#[derive(Debug, Default)]
pub struct RuntimeTranslationDispatcher {
    requests: Vec<SelectionTranslationRequest>,
}

impl RuntimeTranslationDispatcher {
    pub fn pending(&self) -> &[SelectionTranslationRequest] {
        &self.requests
    }

    pub fn take_pending(&mut self) -> Vec<SelectionTranslationRequest> {
        std::mem::take(&mut self.requests)
    }

    /// Encode queued selection requests for the existing language-process wire boundary.
    pub fn take_wire_requests(&mut self) -> Result<Vec<(Ticket, Vec<u8>)>, fb_wire::PayloadError> {
        let encoded = self
            .requests
            .iter()
            .map(|request| {
                let source = selection_language_code(request.source);
                let target = selection_language_code(request.target);
                fb_wire::encode_translate_payload(source, target, &request.text)
                    .map(|payload| (request.ticket, payload))
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.requests.clear();
        Ok(encoded)
    }
}

const fn selection_language_code(language: SelectionLanguage) -> u8 {
    match language {
        SelectionLanguage::Auto => 0,
        SelectionLanguage::Chinese => 1,
        SelectionLanguage::English => 2,
    }
}

impl fb_ui::SelectionTranslationDispatcher for RuntimeTranslationDispatcher {
    fn dispatch(&mut self, request: SelectionTranslationRequest) {
        self.requests.push(request);
    }
}

pub struct SelectionRuntime<A = WindowsSelectionAutomation> {
    controller: fb_ui::SelectionShortcutController<A, RuntimeTranslationDispatcher>,
}

impl<A: SelectionAutomation> SelectionRuntime<A> {
    pub fn new(automation: A) -> Self {
        Self {
            controller: fb_ui::SelectionShortcutController::new(
                SelectionTranslationCoordinator::new(automation, 500),
                RuntimeTranslationDispatcher::default(),
                SelectionLanguage::Chinese,
            ),
        }
    }

    /// Handle one shell event. Only the selection shortcut performs an automation query.
    pub fn handle_shortcut(
        &mut self,
        action: ShortcutAction,
        ticket: Ticket,
    ) -> Option<SelectionAction> {
        self.controller.on_shortcut(action, ticket)
    }

    pub fn complete(&mut self, ticket: Ticket, text: impl Into<String>) -> SelectionCompletion {
        self.controller.complete(ticket, text)
    }

    fn invalidate(&mut self, ticket: Ticket) {
        self.controller.coordinator_mut().invalidate(ticket);
    }

    fn invalidate_active(&mut self) {
        if let Some(ticket) = self.controller.coordinator().active_ticket() {
            self.controller.coordinator_mut().invalidate(ticket);
        }
    }

    pub fn pending_requests(&self) -> &[SelectionTranslationRequest] {
        self.controller.dispatcher().pending()
    }

    pub fn take_pending_requests(&mut self) -> Vec<SelectionTranslationRequest> {
        self.controller.dispatcher_mut().take_pending()
    }

    pub fn take_wire_requests(&mut self) -> Result<Vec<(Ticket, Vec<u8>)>, fb_wire::PayloadError> {
        self.controller.dispatcher_mut().take_wire_requests()
    }
}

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
struct RuntimeClock(Arc<SystemMonotonicClock>);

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
struct MemoryCaptureOverlays {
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

enum RuntimeCaptureOverlays {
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
struct RuneOverlayController {
    bridge: fb_ui::DesktopSurfaceBridge,
}

impl RuneOverlayController {
    fn new(bridge: fb_ui::DesktopSurfaceBridge) -> Self {
        Self { bridge }
    }

    fn map(surface: SurfaceId) -> Option<DesktopSurface> {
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
struct MemoryCaptureFrames;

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

struct InjectedFrames(Box<dyn FrameSource + Send>);

impl std::fmt::Debug for InjectedFrames {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InjectedFrames")
    }
}

#[derive(Debug)]
enum RuntimeCaptureFrames {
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
    performance: Option<fb_image::FrozenMetricsSnapshot>,
    charts: [bool; 5],
    sticker_bridge: Option<DesktopSurfaceBridge>,
    clock: RuntimeClock,
    topology: DisplayTopology,
    overlays: RuntimeCaptureOverlays,
    frames: RuntimeCaptureFrames,
    backend_status: CaptureBackendStatus,
    last_target: Option<PhysicalTarget>,
    last_snapshot: Option<Snapshot>,
    next_capture: u64,
    last_receipt: Option<RuntimeCaptureReceipt>,
    frozen_frame: Option<DesktopFrame>,
    translate_after_selection: Option<Ticket>,
    last_editor: Option<EditorSession>,
    last_composite: Option<Composite>,
    saved_revision: Option<Revision>,
    active_capture: Option<CaptureId>,
    active_hidden: Vec<SurfaceId>,
    submit: Option<fb_image::SubmissionProtocol>,
    stale_translation_revision: Option<Revision>,
    text_input: String,
    original: Option<(Revision, String)>,
    original_target: SelectionLanguage,
    attach_language: bool,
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
            performance: None,
            charts: [false; 5],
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
        }
    }
}

fn capture_error_message(error: CaptureError) -> &'static str {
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
        Ok(Self {
            topology: native.topology(1),
            frames: RuntimeCaptureFrames::Windows(native),
            backend_status: CaptureBackendStatus::WindowsDxgi,
            ..Self::default()
        })
    }

    /// Build a single-output adapter runtime without replacing an active editor.
    pub fn with_adapters(
        overlays: impl OverlayController + Send + 'static,
        frames: impl FrameSource + Send + 'static,
        output: DisplayOutput,
    ) -> Self {
        Self {
            topology: DisplayTopology::new(1, vec![output]),
            frames: RuntimeCaptureFrames::Injected(InjectedFrames(Box::new(frames))),
            backend_status: CaptureBackendStatus::Injected,
            ..Self::default().with_overlay_controller(overlays)
        }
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

    pub fn complete_editor(&mut self) {
        self.restore_capture_surfaces();
        self.active_capture = None;
        self.last_receipt = None;
        self.performance = None;
        self.charts = [false; 5];
        self.original = None;
        self.attach_language = false;
        self.last_snapshot = None;
        self.last_target = None;
        self.frozen_frame = None;
        self.translate_after_selection = None;
        self.last_editor = None;
        self.last_composite = None;
        self.saved_revision = None;
        self.submit = None;
        self.stale_translation_revision = None;
        self.text_input.clear();
    }

    fn restore_capture_surfaces(&mut self) {
        if let Some(capture) = self.active_capture {
            for surface in std::mem::take(&mut self.active_hidden) {
                let _ = self.overlays.restore(surface, capture);
            }
        }
    }

    fn rebuild_composite(&mut self, revision: Revision) -> Result<(), fb_image::EditError> {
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
        let mut request =
            CompositeRequest::new(crop, revision).map_err(|_| fb_image::EditError::Cancelled)?;
        if let Some(frozen) = &self.performance
            && self.charts.iter().any(|v| *v)
        {
            let metrics = frozen
                .series()
                .iter()
                .map(|s| s.metric())
                .filter(|m| monitor::group(*m).is_some_and(|i| self.charts[i]));
            request = request
                .with_performance(frozen.clone())
                .with_metrics(metrics)
                .map_err(|_| fb_image::EditError::Cancelled)?;
        }
        if self
            .original
            .as_ref()
            .is_some_and(|(r, _)| *r != editor.language_revision())
        {
            self.original = None;
            self.attach_language = false;
        }
        if self.attach_language {
            let text = editor
                .language_result()
                .map(|r| r.text())
                .or_else(|| self.original.as_ref().map(|(_, s)| s.as_str()));
            if let Some(text) = text {
                request = request
                    .with_translation(text)
                    .map_err(|_| fb_image::EditError::Cancelled)?;
            } else {
                self.attach_language = false;
            }
        }
        let composite = request
            .render()
            .map_err(|_| fb_image::EditError::Cancelled)?;
        self.last_composite = Some(composite);
        Ok(())
    }

    pub fn add_occlusion(
        &mut self,
        revision: Revision,
        rect: RectPx,
        color: fb_image::MaskColor,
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
        editor.add_occlusion(rect, color)?;
        let next_revision = editor.revision();
        self.rebuild_composite(next_revision)?;
        self.submit = Some(fb_image::SubmissionProtocol::new(next_revision));
        Ok(())
    }

    fn current_revision(&self) -> Option<Revision> {
        self.editor()
            .map(EditorSession::revision)
            .or_else(|| self.last_receipt().map(|r| r.revision))
    }

    fn frozen_display_changed(&self) -> bool {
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
            let frame = self.frozen_frame.take().unwrap();
            self.last_editor = Some(EditorSession::new(
                PixelExtent::new(frame.width, frame.height),
                frame.rgba8,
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
    fn confirmed_output(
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
        protocol.encode(&crop, token)
    }

    pub fn export_file(
        &mut self,
        revision: Revision,
        requested: impl AsRef<std::path::Path>,
    ) -> Result<std::path::PathBuf, fb_image::SubmitError> {
        let crop = self.confirmed_output(revision)?;
        let protocol = self
            .submit
            .get_or_insert_with(|| fb_image::SubmissionProtocol::new(revision));
        protocol.set_current_revision(revision);
        let saved = save_selected(protocol, &crop, requested.as_ref())?;
        self.saved_revision = Some(revision);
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
        self.complete_editor();
        Ok(id)
    }

    pub fn capture(&mut self, revision: Revision) -> Result<RuntimeCaptureReceipt, CaptureError> {
        self.begin_capture(revision, false)
    }

    fn begin_capture(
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
        let output = match &self.frames {
            RuntimeCaptureFrames::Memory(_) | RuntimeCaptureFrames::Injected(_) => {
                self.topology.outputs.first().copied()
            }
            #[cfg(windows)]
            RuntimeCaptureFrames::Windows(native) => self.topology.output(native.pointer_output()?),
        }
        .ok_or(CaptureError::DisplayUnavailable)?;
        let series = self
            .performance
            .iter()
            .flat_map(|f| f.series())
            .map(|s| fb_core::MetricSeries {
                device: s.device().id,
                metric: format!("{:?}", s.metric()),
                points: s
                    .points()
                    .iter()
                    .map(|p| fb_core::Sample {
                        at: p.at(),
                        value: p.value(),
                    })
                    .collect(),
            })
            .collect();
        let snapshot = Snapshot::at(
            self.performance
                .as_ref()
                .map_or_else(|| self.clock.now(), |f| f.end_time()),
            self.performance
                .as_ref()
                .and_then(|s| s.local_time())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("display-{}", output.id)),
            series,
        );
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let session = match self.backend_status {
            CaptureBackendStatus::Native(backend) => Some(backend.open()?),
            _ => None,
        };
        let secure = {
            let mut coordinator =
                CaptureCoordinator::new(self.clock.clone(), &mut self.overlays, &mut self.frames);
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            if let Some(session) = session {
                coordinator.capture_selected(
                    capture_id.value(),
                    capture_id,
                    snapshot,
                    |_, started| session.acquire(&self.clock, started, capture_id.value()),
                )?
            } else {
                coordinator.capture_output(
                    self.topology.clone(),
                    capture_id,
                    output.id,
                    snapshot,
                )?
            }
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            coordinator.capture_output(self.topology.clone(), capture_id, output.id, snapshot)?
        };
        let hidden = secure.hidden().to_vec();
        let target = secure.target();
        let snapshot = secure.snapshot().clone();
        let frame = secure.into_frame();
        let extent = PixelExtent::new(frame.width, frame.height);
        let receipt = RuntimeCaptureReceipt {
            capture_id,
            revision,
            extent,
        };
        if require_selection || self.backend_status != CaptureBackendStatus::OfflineMemory {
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
        let prepared = (|| {
            let editor = EditorSession::new(extent, frame.rgba8, crop_rect, revision)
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

pub struct RuntimeLanguageBridge {
    panel: Option<(Ticket, fb_ui::TranslationInput)>,
    client: Option<fb_language::client::Client>,
    resource_version: String,
    sequence: u64,
    #[cfg(test)]
    fixtures: VecDeque<(Ticket, Outcome)>,
}
fn route(ticket: Ticket) -> fb_language::OcrTicket {
    fb_language::OcrTicket::new(ticket.epoch, ticket.session, ticket.revision, ticket.job)
}
impl Default for RuntimeLanguageBridge {
    fn default() -> Self {
        Self {
            panel: None,
            client: fb_language::client::Client::installed().ok(),
            resource_version: fb_language::translation::HY_MT3_VERSION.to_owned(),
            sequence: 0,
            #[cfg(test)]
            fixtures: VecDeque::new(),
        }
    }
}
impl RuntimeLanguageBridge {
    fn cancel(&mut self, ticket: Ticket) {
        if let Some(client) = self.client.as_mut() {
            client.cancel(route(ticket));
        }
        #[cfg(test)]
        self.fixtures.retain(|(t, _)| *t != ticket);
    }
    fn submit_job(
        &mut self,
        job: Result<Job, fb_wire::PayloadError>,
    ) -> Result<(), LanguageTaskFailure> {
        self.client
            .as_mut()
            .ok_or(LanguageTaskFailure::ProcessUnavailable)?
            .submit(job.map_err(|_| LanguageTaskFailure::ProcessUnavailable)?)
            .map_err(|_| LanguageTaskFailure::ProcessUnavailable)
    }
    fn submit(&mut self, request: SelectionTranslationRequest) -> Result<(), LanguageTaskFailure> {
        let source = process_language(request.source);
        let target = process_language(request.target);
        #[cfg(test)]
        {
            use fb_language::{
                LanguageTaskProcess, LanguageTaskRequest, LanguageTicket,
                OfflineLanguageTaskProcess,
            };
            let t = request.ticket;
            let mut process =
                OfflineLanguageTaskProcess::with_resource_version(&self.resource_version);
            let ticket = LanguageTicket::new(
                t.epoch,
                t.session,
                t.revision,
                t.job,
                &self.resource_version,
            )
            .for_language(target, t.revision);
            process.submit(&LanguageTaskRequest::new(
                ticket,
                request.text,
                source,
                target,
            ))?;
            self.fixtures.push_back((
                t,
                Outcome::Translated(process.take_response().unwrap().text),
            ));
            Ok(())
        }
        #[cfg(not(test))]
        self.submit_job(Job::translate(
            route(request.ticket),
            source,
            target,
            &self.resource_version,
            &request.text,
        ))
    }
    pub fn set_resource_version(&mut self, version: impl Into<String>) {
        let version = version.into();
        if !version.trim().is_empty() && version != self.resource_version {
            *self = Self {
                resource_version: version,
                ..Self::default()
            };
        }
    }
    fn poll(&mut self) -> Option<(Ticket, Outcome)> {
        #[cfg(test)]
        if let Some(done) = self.fixtures.pop_front() {
            return Some(done);
        }
        let (t, outcome) = self.client.as_mut()?.poll()?;
        Some((Ticket::new(t.epoch, t.session, t.revision, t.job), outcome))
    }
}
fn process_language(language: SelectionLanguage) -> ProcessLanguage {
    match language {
        SelectionLanguage::Chinese => ProcessLanguage::Chinese,
        SelectionLanguage::English => ProcessLanguage::English,
        SelectionLanguage::Auto => ProcessLanguage::Auto,
    }
}

pub struct Runtime {
    pub identity: CoreIdentity,
    pub protocol_version: u16,
    selection: SelectionRuntime,
    language: RuntimeLanguageBridge,
    capture: CaptureRuntime,
    capture_translation_ticket: Option<(Ticket, CaptureId, Revision, bool)>,
}

enum RuntimeCommand {
    Translate(Option<fb_ui::TranslationInput>),
    StickerExport(fb_ui::StickerExport),
    Shell(
        ShellAction,
        Option<monitor::Trigger>,
        u64,
        Option<fb_win::SelectionFocus>,
    ),
    Editor {
        command: EditorCommand,
        capture: CaptureId,
        revision: Revision,
        valid: Arc<AtomicBool>,
    },
}

enum RuntimeLanguageEvent {
    Panel(fb_ui::TranslationReply),
    Status(String),
    Selection(SelectionCompletion),
    CaptureTranslation { text: String, revision: Revision },
}

impl Runtime {
    pub fn selection_mut(&mut self) -> &mut SelectionRuntime {
        &mut self.selection
    }

    pub fn capture_runtime(&self) -> &CaptureRuntime {
        &self.capture
    }

    pub fn handle_shortcut(
        &mut self,
        action: ShortcutAction,
        ticket: Ticket,
    ) -> Option<SelectionAction> {
        self.guarded_shortcut(action, ticket, || true)
    }

    fn guarded_shortcut(
        &mut self,
        action: ShortcutAction,
        ticket: Ticket,
        mut still_focused: impl FnMut() -> bool,
    ) -> Option<SelectionAction> {
        let changed = || {
            Some(SelectionAction::Fallback {
                ticket,
                reason: SelectionFallbackReason::FocusChanged,
                fallback: SelectionFallback::ManualPasteOrRegion,
                activity: "焦点已变化，请重新划词或手动输入",
                preserve_clipboard: true,
            })
        };
        if action == ShortcutAction::TranslateSelection {
            self.cancel_panel();
            if !still_focused() {
                return changed();
            }
        }
        let result = self.selection.handle_shortcut(action, ticket);
        if action == ShortcutAction::TranslateSelection && !still_focused() {
            self.selection.take_pending_requests();
            self.selection.invalidate(ticket);
            return changed();
        }
        let mut submit_failure = None;
        for request in self.selection.take_pending_requests() {
            self.language.panel = Some((
                request.ticket,
                fb_ui::TranslationInput {
                    id: 0,
                    text: request.text.clone(),
                    target: request.target,
                },
            ));
            if self.language.submit(request.clone()).is_err() {
                self.language.panel = None;
                submit_failure = Some(request.ticket);
                break;
            }
        }
        if let Some(ticket) = submit_failure {
            self.selection.invalidate(ticket);
            return Some(SelectionAction::Fallback {
                ticket,
                reason: SelectionFallbackReason::Unavailable,
                fallback: SelectionFallback::ManualPasteOrRegion,
                activity: "翻译任务不可用，请手动输入或框选",
                preserve_clipboard: true,
            });
        }
        result
    }

    fn cancel_panel(&mut self) {
        if let Some((ticket, _)) = self.language.panel.take() {
            self.selection.invalidate(ticket);
            self.language.cancel(ticket);
        }
    }
    fn handle_capture_action(&mut self, action: ShellAction, ticket: Ticket) -> String {
        let revision = Revision::new(ticket.revision);
        // Retry a failed startup only on an explicit capture command. The memory
        // placeholder remains unreachable when no real backend can be acquired.
        #[cfg(windows)]
        if matches!(
            self.capture.backend_status,
            CaptureBackendStatus::WindowsFallback(_)
        ) {
            let source = match fb_win::WindowsCapture::new() {
                Ok(source) => source,
                Err(error) => {
                    return capture_error_message(match error {
                        fb_win::CaptureInitError::AccessDenied => {
                            CaptureError::FrameRejected(fb_image::FrameRejection::ProtectedContent)
                        }
                        fb_win::CaptureInitError::NoOutputs => CaptureError::DisplayUnavailable,
                        _ => CaptureError::CaptureUnavailable,
                    })
                    .into();
                }
            };
            self.capture.topology =
                source.topology(self.capture.topology.generation.saturating_add(1));
            self.capture.frames = RuntimeCaptureFrames::Windows(source);
            self.capture.backend_status = CaptureBackendStatus::WindowsDxgi;
        }
        if let Err(error) = self.capture.begin_capture(revision, true) {
            return capture_error_message(error).into();
        }
        if let Some(frame) = &self.capture.frozen_frame {
            if action == ShellAction::CaptureTranslation {
                self.capture.translate_after_selection = Some(ticket);
            }
            if frame.status == FrameStatus::ProtectedContent {
                return "部分内容已由系统遮蔽，请拖动框选需要的区域".into();
            }
            return "请拖动框选需要的区域".into();
        }
        match action {
            ShellAction::CaptureRegion => "截图已捕获，可编辑".to_owned(),
            ShellAction::CaptureTranslation => self.extract_text(true),
            _ => String::new(),
        }
    }
    fn close_language(&mut self) {
        self.cancel_pending_capture();
        self.capture.original = None;
        let attached = std::mem::take(&mut self.capture.attach_language);
        if let Some(editor) = self.capture.editor_mut() {
            editor.clear_language_result();
            if attached {
                editor.output_options_changed();
                let revision = editor.revision();
                self.capture.last_composite = None;
                let _ = self.capture.rebuild_composite(revision);
            }
        }
    }
    fn cancel_pending_capture(&mut self) {
        if let Some((ticket, ..)) = self.capture_translation_ticket.take() {
            self.language.cancel(ticket);
        }
    }
    fn extract_text(&mut self, translate: bool) -> String {
        if self.capture.attach_language {
            return "请先移除附文，再重新识别".into();
        }
        self.close_language();
        let Some(editor) = self.capture.editor() else {
            return "请先框选".into();
        };
        let revision = editor.language_revision();
        let capture = self.capture.active_capture.unwrap();
        let Ok(crop) = editor.masked_crop() else {
            return "选区不可用".into();
        };
        self.language.sequence += 1;
        let ticket = Ticket::new(
            1,
            capture.value(),
            revision.value(),
            (1 << 63) | self.language.sequence,
        );
        self.capture_translation_ticket = Some((ticket, capture, revision, translate));
        #[cfg(test)]
        if self.capture.backend_status == CaptureBackendStatus::OfflineMemory {
            let value = MemoryOcrProvider.recognize(&crop).unwrap_or_default();
            if translate && !value.is_empty() {
                return self.translate_original(ticket, capture, revision, value);
            }
            self.language
                .fixtures
                .push_back((ticket, Outcome::Recognized(value)));
            return "正在本地识别".into();
        }
        let size = crop.extent();
        let job = Job::ocr(route(ticket), size.width, size.height, crop.rgba8());
        if job.is_err() {
            self.capture_translation_ticket = None;
            return "选区过大，请缩小范围后重试".into();
        }
        if self.language.submit_job(job).is_err() {
            self.capture_translation_ticket = None;
            return "无法启动本地语言服务，可重试或继续编辑".into();
        }
        "正在本地识别".into()
    }
    fn translate_original(
        &mut self,
        ticket: Ticket,
        capture: CaptureId,
        revision: Revision,
        text: String,
    ) -> String {
        self.capture.original = Some((revision, text.clone()));
        let (source, target) = match fb_language::detect_language(&text) {
            Some(ProcessLanguage::Chinese) => {
                (SelectionLanguage::Chinese, SelectionLanguage::English)
            }
            Some(ProcessLanguage::English) => {
                (SelectionLanguage::English, SelectionLanguage::Chinese)
            }
            _ => {
                self.capture_translation_ticket = None;
                return "已提取原文，未识别到中英文".into();
            }
        };
        self.capture.original_target = target;
        #[cfg(not(test))]
        if !self
            .language
            .client
            .as_ref()
            .is_some_and(|client| client.supports_target(process_language(target)))
        {
            self.capture_translation_ticket = None;
            return "已提取原文，离线翻译资源不可用".into();
        }
        // Translation has its own job, so a duplicate OCR response can never complete it.
        self.language.sequence += 1;
        let ticket = Ticket::new(
            ticket.epoch,
            ticket.session,
            ticket.revision,
            (1 << 63) | self.language.sequence,
        );
        self.capture_translation_ticket = Some((ticket, capture, revision, false));
        if self
            .language
            .submit(SelectionTranslationRequest {
                ticket,
                source,
                target,
                text,
            })
            .is_err()
        {
            self.capture_translation_ticket = None;
            return "已保留原文，翻译暂不可用".into();
        }
        "截图已捕获，正在翻译".into()
    }

    pub fn poll_language(&mut self) -> Vec<SelectionCompletion> {
        self.poll_language_events()
            .into_iter()
            .filter_map(|event| match event {
                RuntimeLanguageEvent::Selection(c) => Some(c),
                _ => None,
            })
            .collect()
    }
    fn poll_language_events(&mut self) -> Vec<RuntimeLanguageEvent> {
        if let Some((_, capture, revision, _)) = self.capture_translation_ticket
            && (self.capture.active_capture != Some(capture)
                || self.capture.editor().map(EditorSession::language_revision) != Some(revision))
        {
            self.cancel_pending_capture();
        }
        let mut events = Vec::new();
        while let Some((ticket, outcome)) = self.language.poll() {
            let Some((_, capture, revision, translate)) = self
                .capture_translation_ticket
                .filter(|(t, ..)| *t == ticket)
            else {
                if self
                    .language
                    .panel
                    .as_ref()
                    .is_some_and(|(t, _)| *t == ticket)
                {
                    let (_, input) = self.language.panel.take().unwrap();
                    let output = if let Outcome::Translated(text) = &outcome {
                        Some(text.clone())
                    } else {
                        None
                    };
                    let manual = input.id != 0;
                    if manual
                        || self.selection.controller.coordinator().active_ticket() == Some(ticket)
                    {
                        events.push(RuntimeLanguageEvent::Panel(fb_ui::TranslationReply {
                            input,
                            output,
                        }));
                    }
                    if manual {
                        continue;
                    }
                }
                if self.selection.controller.coordinator().active_ticket() != Some(ticket) {
                    continue;
                }
                if let Outcome::Translated(text) = outcome {
                    events.push(RuntimeLanguageEvent::Selection(
                        self.selection.complete(ticket, text),
                    ));
                } else {
                    self.selection.invalidate(ticket);
                    events.push(RuntimeLanguageEvent::Status("本地翻译不可用".into()));
                }
                continue;
            };
            self.capture_translation_ticket = None;
            let status = match outcome {
                Outcome::Recognized(text) if text.trim().is_empty() => {
                    "未识别到文字，可重新框选".into()
                }
                Outcome::Recognized(text) if translate => {
                    self.translate_original(ticket, capture, revision, text)
                }
                Outcome::Recognized(text) => {
                    self.capture.original_target = match fb_language::detect_language(&text) {
                        Some(ProcessLanguage::Chinese) => SelectionLanguage::English,
                        _ => SelectionLanguage::Chinese,
                    };
                    self.capture.original = Some((revision, text));
                    "已提取文字，可更正和复制".into()
                }
                Outcome::Translated(text) => {
                    events.push(RuntimeLanguageEvent::CaptureTranslation { text, revision });
                    continue;
                }
                Outcome::Timeout => "本地处理超时，可重试".into(),
                Outcome::Unavailable if self.capture.original.is_some() => {
                    "已保留原文，本地翻译不可用".into()
                }
                Outcome::Unavailable => "缺少本地识别引擎或语言包".into(),
                Outcome::Failed => "本地语言任务失败，可重试".into(),
            };
            events.push(RuntimeLanguageEvent::Status(status));
        }
        events
    }
    fn apply_capture_translation(&mut self, revision: Revision, text: &str) -> bool {
        let Some(editor) = self.capture.editor_mut() else {
            return false;
        };
        match editor.accept_language_result(revision, text.to_owned()) {
            Ok(()) => {
                self.capture.stale_translation_revision = None;
                true
            }
            Err(fb_image::EditError::StaleRevision { actual, .. }) => {
                self.capture.stale_translation_revision = Some(actual);
                false
            }
            Err(_) => false,
        }
    }

    pub fn set_resource_version(&mut self, version: impl Into<String>) {
        let version = version.into();
        if version.trim().is_empty() {
            return;
        }
        self.selection.invalidate_active();
        self.cancel_pending_capture();
        self.language.set_resource_version(version);
    }
}

/// Construct process state without reading a selection. Reading starts only after a shortcut.
pub fn startup() -> Runtime {
    #[cfg(windows)]
    fb_image::install_glyph_rasterizer(fb_win::glyphs::rasterize);
    let capture = {
        #[cfg(all(windows, not(test)))]
        {
            match CaptureRuntime::with_windows_capture() {
                Ok(runtime) => runtime,
                Err(error) => CaptureRuntime {
                    backend_status: CaptureBackendStatus::WindowsFallback(error),
                    ..CaptureRuntime::default()
                },
            }
        }
        #[cfg(all(any(target_os = "linux", target_os = "macos"), not(test)))]
        {
            CaptureRuntime {
                backend_status: CaptureBackendStatus::Native(
                    fb_win::unix_capture::Backend::current(),
                ),
                ..CaptureRuntime::default()
            }
        }
        #[cfg(any(not(any(windows, target_os = "linux", target_os = "macos")), test))]
        {
            CaptureRuntime::default()
        }
    };
    Runtime {
        identity: CoreIdentity::current(),
        protocol_version: fb_wire::PROTOCOL_VERSION,
        selection: SelectionRuntime::new(WindowsSelectionAutomation::default()),
        language: RuntimeLanguageBridge::default(),
        capture,
        capture_translation_ticket: None,
    }
}

/// Run the current process contract.
// The process entrypoint intentionally erases platform-specific UI errors at this boundary.
#[allow(clippy::result_unit_err)]
pub fn run(runtime: Runtime) -> Result<(), ()> {
    #[cfg(test)]
    {
        let _ = runtime;
        Ok(())
    }

    #[cfg(not(test))]
    {
        let surface_bridge = DesktopSurfaceBridge::new();
        fb_ui::run_desktop(RuntimeDesktopHandler::new_with_surface_bridge(
            runtime,
            surface_bridge,
        ))
        .map_err(|_| ())
    }
}

#[derive(Default)]
struct TranslationInbox {
    model_unavailable: bool,
    fallback: Option<&'static str>,
    selection_generation: u64,
    running: bool,
    reply: Option<fb_ui::TranslationReply>,
}

#[cfg_attr(test, allow(dead_code))]
struct RuntimeDesktopHandler {
    #[cfg(windows)]
    preferences: desktop_preferences::DesktopPreferences,
    panel: Arc<Mutex<TranslationInbox>>,
    monitor: monitor::Monitor,
    commands: Option<SyncSender<(u64, RuntimeCommand)>>,
    privacy_epoch: Arc<AtomicU64>,
    current_preview: Option<(CaptureId, Revision, Arc<AtomicBool>)>,
    closed_through: CaptureId,
    unsaved: bool,
    results: Receiver<(u64, Result<String, fb_ui::CaptureFailure>)>,
    buffered_results: VecDeque<Result<String, fb_ui::CaptureFailure>>,
    worker: Option<JoinHandle<()>>,
    wake: Arc<Mutex<Option<fb_ui::DesktopWake>>>,
    editor_snapshot: Arc<Mutex<Option<EditorSnapshot>>>,
    capture_surface_bridge: Option<DesktopSurfaceBridge>,
}

const MAX_RESULT_STATUSES: usize = 8;

#[cfg_attr(test, allow(dead_code))]
impl RuntimeDesktopHandler {
    #[cfg(test)]
    fn new(runtime: Runtime) -> Self {
        Self::spawn(runtime, None)
    }

    fn new_with_surface_bridge(runtime: Runtime, bridge: DesktopSurfaceBridge) -> Self {
        Self::spawn(runtime, Some(bridge))
    }

    fn spawn(mut runtime: Runtime, capture_surface_bridge: Option<DesktopSurfaceBridge>) -> Self {
        if let Some(bridge) = capture_surface_bridge.as_ref() {
            runtime.capture.sticker_bridge = Some(bridge.clone());
            runtime.capture = runtime
                .capture
                .with_overlay_controller(RuneOverlayController::new(bridge.clone()));
        }
        let (commands, command_rx) = mpsc::sync_channel(2);
        let (result_tx, results) = mpsc::sync_channel(MAX_RESULT_STATUSES);
        let wake = Arc::new(Mutex::new(None));
        let editor_snapshot = Arc::new(Mutex::new(None));
        let panel = Arc::new(Mutex::new(TranslationInbox::default()));
        let worker_panel = panel.clone();
        let worker_wake = Arc::clone(&wake);
        let worker_snapshot = Arc::clone(&editor_snapshot);
        let privacy_epoch = Arc::new(AtomicU64::new(0));
        let worker_epoch = privacy_epoch.clone();
        let monitor = monitor::Monitor::start(
            runtime.capture.clock.clone(),
            wake.clone(),
            privacy_epoch.clone(),
        );
        let worker = thread::Builder::new()
            .name("floatbean-runtime".to_owned())
            .spawn(move || {
                runtime_worker(
                    runtime,
                    command_rx,
                    result_tx,
                    worker_wake,
                    worker_snapshot,
                    worker_epoch,
                    worker_panel,
                )
            })
            .expect("runtime worker thread should start");
        Self {
            panel,
            #[cfg(windows)]
            preferences: Default::default(),
            commands: Some(commands),
            privacy_epoch,
            monitor,
            current_preview: None,
            closed_through: CaptureId::default(),
            unsaved: false,
            results,
            buffered_results: VecDeque::new(),
            worker: Some(worker),
            wake,
            editor_snapshot,
            capture_surface_bridge,
        }
    }
}

impl Drop for RuntimeDesktopHandler {
    fn drop(&mut self) {
        self.privacy_epoch.fetch_add(1, Ordering::AcqRel);
        if let Some((_, _, valid)) = self.current_preview.take() {
            valid.store(false, Ordering::Release);
        }
        self.commands.take();
        // An outstanding surface request may still require the UI thread.
        if let Some(worker) = self.worker.take().filter(|w| w.is_finished()) {
            let _ = worker.join();
        }
    }
}

#[cfg_attr(test, allow(dead_code))]
impl fb_ui::DesktopCommandHandler for RuntimeDesktopHandler {
    #[cfg(windows)]
    fn overlay_focus(&mut self, action: fb_ui::OverlayFocus) {
        self.preferences.overlay_focus(action);
    }
    #[cfg(windows)]
    fn before_tray_menu(&self) -> Option<fb_ui::DesktopWake> {
        Some(self.preferences.before_menu())
    }
    #[cfg(windows)]
    fn start_preferences(&mut self) -> (fb_core::Preferences, String) {
        self.preferences.start(self.translation_available())
    }
    #[cfg(windows)]
    fn save_preferences(&mut self, value: &fb_core::Preferences) -> Result<(), String> {
        self.preferences.apply(value)
    }
    #[cfg(windows)]
    fn poll_shortcut(&mut self) -> Option<ShellAction> {
        self.preferences.poll()
    }
    #[cfg(windows)]
    fn shortcut_warning(&self) -> String {
        self.preferences.warning()
    }
    #[cfg(windows)]
    fn island_presented() {
        fb_win::prevent_island_click_activation();
    }
    #[cfg(windows)]
    fn island_pointer_hit(display: u64) -> bool {
        fb_win::island_pointer_hit(display)
    }
    #[cfg(windows)]
    fn island_environment() -> Option<fb_ui::IslandEnvironment> {
        let env = fb_win::island_environment()?;
        Some(fb_ui::IslandEnvironment {
            displays: env.displays,
            pointer: env.pointer,
            foreground: env.foreground,
            fullscreen: env.fullscreen,
            reduced_motion: env.reduced_motion,
        })
    }
    fn submit_translation(&mut self, input: Option<fb_ui::TranslationInput>) -> bool {
        {
            let mut inbox = self.panel.lock().unwrap();
            inbox.reply.take();
            inbox.fallback = None;
            inbox.running = false;
            inbox.selection_generation += 1;
        }
        self.commands.as_ref().is_some_and(|c| {
            c.try_send((
                self.privacy_epoch.load(Ordering::Acquire),
                RuntimeCommand::Translate(input),
            ))
            .is_ok()
        })
    }
    fn take_translation(&mut self) -> Option<fb_ui::TranslationReply> {
        self.panel.lock().unwrap().reply.take()
    }
    fn take_selection_fallback(&mut self) -> Option<&'static str> {
        self.panel.lock().unwrap().fallback.take()
    }
    fn selection_running(&self) -> bool {
        self.panel.lock().unwrap().running
    }
    fn translation_available(&self) -> bool {
        self.translation_directions().contains(&true)
    }
    fn translation_directions(&self) -> [bool; 2] {
        if self.panel.lock().unwrap().model_unavailable {
            return [false; 2];
        }
        if cfg!(test) {
            return [true; 2];
        }
        static INSTALLED: std::sync::OnceLock<[bool; 2]> = std::sync::OnceLock::new();
        *INSTALLED.get_or_init(|| {
            let Ok(exe) = std::env::current_exe() else {
                return [false; 2];
            };
            let model = exe.with_file_name("language").join("hy-mt3");
            let installed = exe.with_file_name("fb-language.exe").is_file()
                && fb_language::translation::hy_mt3_resources_present(&model);
            [installed; 2]
        })
    }
    fn take_monitor(&mut self) -> Option<fb_ui::MonitorView> {
        self.monitor.take()
    }
    fn monitor_action(&mut self, action: fb_ui::MonitorAction) {
        self.monitor.action(action)
    }
    fn confirm_sticker_exit(&self, count: usize) -> bool {
        count == 0 || cfg!(test) || fb_win::confirm_sticker_exit(count)
    }

    fn export_sticker(&mut self, export: fb_ui::StickerExport) -> bool {
        self.commands.as_ref().is_some_and(|tx| {
            tx.try_send((
                self.privacy_epoch.load(Ordering::Acquire),
                RuntimeCommand::StickerExport(export),
            ))
            .is_ok()
        })
    }
    fn session_unlocked() -> bool {
        cfg!(test) || fb_win::interactive_session()
    }

    fn confirm_discard(&self, exit: bool, draft: bool) -> bool {
        !(self.unsaved || draft) || cfg!(test) || fb_win::confirm_discard(exit)
    }

    fn session_locked(&mut self) {
        self.privacy_epoch.fetch_add(1, Ordering::AcqRel);
        self.monitor.clear();
        {
            let mut panel = self.panel.lock().unwrap();
            *panel = TranslationInbox {
                model_unavailable: panel.model_unavailable,
                ..TranslationInbox::default()
            };
        }
        if let Some((_, _, valid)) = self.current_preview.take() {
            valid.store(false, Ordering::Release);
        }
        self.editor_snapshot.lock().unwrap().take();
        self.buffered_results.clear();
    }

    fn capture_surface_bridge(&self) -> Option<DesktopSurfaceBridge> {
        self.capture_surface_bridge.clone()
    }

    fn set_waker(&mut self, waker: fb_ui::DesktopWake) {
        #[cfg(windows)]
        self.preferences.set_waker(waker.clone());
        *self.wake.lock().expect("runtime wake lock poisoned") = Some(waker);
    }

    fn dispatch(&mut self, action: ShellAction) -> String {
        self.dispatch_with_effect(action).status
    }

    fn dispatch_with_effect(&mut self, action: ShellAction) -> DesktopDispatch {
        let focus = (action == ShellAction::TranslateSelection)
            .then(fb_win::SelectionFocus::current)
            .flatten();
        let mut inbox = if action == ShellAction::TranslateSelection {
            if !self.translation_available() {
                return DesktopDispatch {
                    status: "当前没有可用的离线翻译方向".into(),
                    committed: false,
                };
            }
            Some(self.panel.lock().unwrap())
        } else {
            None
        };
        let generation = inbox.as_ref().map_or(0, |i| i.selection_generation + 1);
        match self
            .commands
            .as_ref()
            .expect("runtime worker sender exists")
            .try_send((
                self.privacy_epoch.load(Ordering::Acquire),
                RuntimeCommand::Shell(
                    action,
                    matches!(
                        action,
                        ShellAction::CaptureRegion | ShellAction::CaptureTranslation
                    )
                    .then(|| self.monitor.freeze()),
                    generation,
                    focus,
                ),
            )) {
            Ok(()) => {
                if let Some(slot) = inbox.as_mut() {
                    slot.selection_generation = generation;
                    slot.running = false;
                    slot.reply = None;
                    slot.fallback = None;
                }
                DesktopDispatch {
                    status: match action {
                        ShellAction::ToggleIsland => "正在切换灵动岛".to_owned(),
                        ShellAction::CaptureRegion => "正在取景截图".to_owned(),
                        ShellAction::CaptureTranslation if !self.translation_available() => {
                            "正在截图提取文字".into()
                        }
                        ShellAction::CaptureTranslation => "正在截图并翻译".to_owned(),
                        ShellAction::TranslateSelection => "正在翻译选区".to_owned(),
                    },
                    committed: true,
                }
            }
            Err(mpsc::TrySendError::Full(_)) => DesktopDispatch {
                status: "操作繁忙，请稍后再试".to_owned(),
                committed: false,
            },
            Err(mpsc::TrySendError::Disconnected(_)) => DesktopDispatch {
                status: "桌面运行时已停止".to_owned(),
                committed: false,
            },
        }
    }

    fn dispatch_editor(&mut self, command: EditorCommand) -> DesktopDispatch {
        let Some((capture, revision, valid)) = self.current_preview.clone() else {
            return DesktopDispatch {
                status: "编辑器未打开".into(),
                committed: false,
            };
        };
        let cancel = matches!(command, EditorCommand::Cancel);
        let dirty = matches!(
            command,
            EditorCommand::TogglePerformance
                | EditorCommand::ToggleLanguage(_)
                | EditorCommand::ToggleChart(_)
                | EditorCommand::ApplyAnnotation { .. }
                | EditorCommand::MoveAnnotation(..)
                | EditorCommand::DeleteAnnotation(_)
                | EditorCommand::AddText { .. }
                | EditorCommand::SetText(_)
                | EditorCommand::Undo
                | EditorCommand::Redo
        );
        let terminal_submission = matches!(
            &command,
            EditorCommand::SubmitPng
                | EditorCommand::SaveTo(_)
                | EditorCommand::CopyPng
                | EditorCommand::CreateSticker
        );
        if !terminal_submission {
            valid.store(false, Ordering::Release);
        }
        match self
            .commands
            .as_ref()
            .expect("runtime worker sender exists")
            .try_send((
                self.privacy_epoch.load(Ordering::Acquire),
                RuntimeCommand::Editor {
                    command,
                    capture,
                    revision,
                    valid: valid.clone(),
                },
            )) {
            Ok(()) => {
                if dirty {
                    self.unsaved = true;
                }
                if cancel {
                    self.closed_through = capture;
                    self.current_preview = None;
                    self.unsaved = false;
                }
                DesktopDispatch {
                    status: "正在更新截图编辑器".to_owned(),
                    // Terminal submissions commit on the worker thread. Keeping this false prevents
                    // the UI from hiding the editor before the OS/file adapter reports success.
                    committed: !terminal_submission,
                }
            }
            Err(mpsc::TrySendError::Full(_)) => DesktopDispatch {
                status: "编辑器操作繁忙，请稍后再试".to_owned(),
                committed: false,
            },
            Err(mpsc::TrySendError::Disconnected(_)) => DesktopDispatch {
                status: "桌面运行时已停止".to_owned(),
                committed: false,
            },
        }
    }

    fn editor_snapshot(&mut self) -> Option<EditorSnapshot> {
        let snapshot = self
            .editor_snapshot
            .lock()
            .expect("editor snapshot lock poisoned")
            .take()?;
        if snapshot.screenshot_available() && snapshot.capture_id <= self.closed_through {
            return None;
        }
        if let Some((_, _, valid)) = self.current_preview.take() {
            valid.store(false, Ordering::Release);
        }
        self.unsaved = snapshot.unsaved;
        if snapshot.screenshot_available() {
            self.current_preview = Some((
                snapshot.capture_id,
                snapshot.revision(),
                Arc::new(AtomicBool::new(true)),
            ));
        }
        Some(snapshot)
    }

    fn poll(&mut self) -> Option<String> {
        self.poll_feedback()
            .map(|result| result.unwrap_or_else(|failure| failure.message))
    }

    fn poll_feedback(&mut self) -> Option<Result<String, fb_ui::CaptureFailure>> {
        while let Ok((epoch, status)) = self.results.try_recv() {
            if epoch != self.privacy_epoch.load(Ordering::Acquire) {
                continue;
            }
            if self.buffered_results.len() >= MAX_RESULT_STATUSES {
                self.buffered_results.pop_front();
            }
            self.buffered_results.push_back(status);
        }
        self.buffered_results.pop_front()
    }
}

fn runtime_worker(
    mut runtime: Runtime,
    commands: Receiver<(u64, RuntimeCommand)>,
    results: SyncSender<(u64, Result<String, fb_ui::CaptureFailure>)>,
    wake: Arc<Mutex<Option<fb_ui::DesktopWake>>>,
    editor_snapshot: Arc<Mutex<Option<EditorSnapshot>>>,
    privacy_epoch: Arc<AtomicU64>,
    panel: Arc<Mutex<TranslationInbox>>,
) {
    let mut revision = 0_u64;
    let mut selection_generation = 0;
    let mut job = 0_u64;
    let mut epoch = 0;
    let mut suspended = false;
    let mut last_display_check = std::time::Instant::now();
    loop {
        let received = commands.recv_timeout(Duration::from_millis(10));
        let current = privacy_epoch.load(Ordering::Acquire);
        if current != epoch {
            epoch = current;
            suspended = true;
            runtime.selection.invalidate_active();
            runtime.close_language();
            runtime.language = RuntimeLanguageBridge::default();
            if runtime.capture.frozen_frame.is_some()
                || runtime.capture.editor().is_some_and(|e| {
                    !e.has_edits()
                        && runtime.capture.text_input.is_empty()
                        && runtime
                            .capture
                            .last_receipt()
                            .is_some_and(|receipt| e.revision() == receipt.revision)
                })
            {
                runtime.capture.cancel_editor();
            }
            editor_snapshot.lock().unwrap().take();
        }
        match received {
            Ok((issued, command)) => {
                if issued != epoch {
                    continue;
                }
                if matches!(
                    command,
                    RuntimeCommand::Shell(
                        ShellAction::CaptureRegion | ShellAction::CaptureTranslation,
                        ..
                    )
                ) {
                    suspended = false;
                }
                let mut failed_action = None;
                let status = match command {
                    RuntimeCommand::Translate(input) => {
                        runtime.cancel_panel();
                        let Some(input) = input else {
                            continue;
                        };
                        job += 1;
                        let ticket = Ticket::new(1, job, input.id, job);
                        let request = SelectionTranslationRequest {
                            ticket,
                            source: match input.target {
                                SelectionLanguage::Chinese => SelectionLanguage::English,
                                SelectionLanguage::English => SelectionLanguage::Chinese,
                                SelectionLanguage::Auto => SelectionLanguage::Auto,
                            },
                            target: input.target,
                            text: input.text.clone(),
                        };
                        if runtime.language.submit(request).is_ok() {
                            runtime.language.panel = Some((ticket, input));
                            "正在本地翻译".into()
                        } else {
                            let mut slot = panel.lock().unwrap();
                            if epoch == privacy_epoch.load(Ordering::Acquire) {
                                slot.reply = Some(fb_ui::TranslationReply {
                                    input,
                                    output: None,
                                });
                            }
                            "翻译不可用，原文已保留".into()
                        }
                    }
                    RuntimeCommand::StickerExport(export) => {
                        let status = export.execute();
                        if epoch == privacy_epoch.load(Ordering::Acquire) {
                            let _ = results.send((epoch, Ok(status)));
                            wake_runtime(&wake);
                        }
                        continue;
                    }
                    RuntimeCommand::Shell(action, performance, generation, focus) => {
                        if action == ShellAction::TranslateSelection {
                            selection_generation = generation;
                            runtime.cancel_panel();
                        }
                        revision = revision.saturating_add(1);
                        job = job.saturating_add(1);
                        let ticket = Ticket::new(1, job, revision, job);
                        if action == ShellAction::TranslateSelection
                            && runtime.capture.capture_active()
                        {
                            let _ = results.send((epoch, Ok("请先结束当前取景再划词翻译".into())));
                            wake_runtime(&wake);
                            continue;
                        }
                        match action {
                            ShellAction::CaptureRegion | ShellAction::CaptureTranslation => {
                                if !runtime.capture.capture_active() {
                                    runtime.capture.performance =
                                        performance.map(monitor::Trigger::resolve);
                                }
                                let status = runtime.handle_capture_action(action, ticket);
                                if !runtime.capture.capture_active() {
                                    failed_action = Some(action);
                                    runtime.capture.performance = None;
                                }
                                status
                            }
                            _ => match runtime.guarded_shortcut(action, ticket, || {
                                epoch == privacy_epoch.load(Ordering::Acquire)
                                    && (cfg!(test)
                                        || focus.is_some()
                                            && focus == fb_win::SelectionFocus::current())
                            }) {
                                Some(SelectionAction::Translate { activity, .. }) => {
                                    activity.to_owned()
                                }
                                Some(SelectionAction::Fallback { activity, .. }) => {
                                    let mut slot = panel.lock().unwrap();
                                    if slot.selection_generation == generation
                                        && epoch == privacy_epoch.load(Ordering::Acquire)
                                    {
                                        slot.fallback = Some(activity);
                                    }
                                    activity.to_owned()
                                }
                                None => match action {
                                    ShellAction::ToggleIsland => "灵动岛切换已完成".to_owned(),
                                    ShellAction::TranslateSelection => "选区翻译已开始".to_owned(),
                                    ShellAction::CaptureRegion
                                    | ShellAction::CaptureTranslation => {
                                        unreachable!("capture actions are handled above")
                                    }
                                },
                            },
                        }
                    }
                    RuntimeCommand::Editor {
                        command,
                        capture,
                        revision,
                        valid,
                    } => {
                        if runtime.capture.active_capture != Some(capture) {
                            continue;
                        }
                        if command != EditorCommand::Cancel
                            && runtime.capture.current_revision() != Some(revision)
                        {
                            "截图已更改，请核对预览后重试".into()
                        } else {
                            if let Some(protocol) = runtime.capture.submit.as_mut() {
                                protocol.authorize_preview(valid);
                            }
                            handle_editor_command(&mut runtime, command)
                        }
                    }
                };
                if epoch != privacy_epoch.load(Ordering::Acquire) {
                    continue;
                }
                {
                    let mut inbox = panel.lock().unwrap();
                    if inbox.selection_generation == selection_generation
                        && epoch == privacy_epoch.load(Ordering::Acquire)
                    {
                        inbox.running = runtime
                            .language
                            .panel
                            .as_ref()
                            .is_some_and(|(_, i)| i.id == 0);
                    }
                }
                let feedback = match failed_action {
                    Some(action) => Err(fb_ui::CaptureFailure {
                        action,
                        message: status,
                    }),
                    None => Ok(status),
                };
                if results.send((epoch, feedback)).is_err() {
                    return;
                }
                if !suspended {
                    publish_editor_snapshot(&runtime, &editor_snapshot, &privacy_epoch, epoch);
                }
                wake_runtime(&wake);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if runtime.capture.frozen_frame.is_some()
                    && last_display_check.elapsed() >= Duration::from_millis(100)
                {
                    last_display_check = std::time::Instant::now();
                    if runtime.capture.frozen_display_changed() {
                        runtime.capture.cancel_editor();
                        publish_editor_snapshot(&runtime, &editor_snapshot, &privacy_epoch, epoch);
                        let _ = results.try_send((
                            epoch,
                            Err(fb_ui::CaptureFailure {
                                action: ShellAction::CaptureRegion,
                                message: "显示器已变更，请重新取景".into(),
                            }),
                        ));
                        wake_runtime(&wake);
                    }
                }
            }
        }

        if epoch != privacy_epoch.load(Ordering::Acquire) {
            continue;
        }
        for event in runtime.poll_language_events() {
            // The desktop only checks file sizes at launch. Honor the worker's
            // full integrity verdict without disabling the independent OCR path.
            if let Some(client) = runtime.language.client.as_ref().filter(|c| c.ready()) {
                panel.lock().unwrap().model_unavailable = !client
                    .supports_target(ProcessLanguage::Chinese)
                    && !client.supports_target(ProcessLanguage::English);
            }
            let status = match event {
                RuntimeLanguageEvent::Panel(reply) => {
                    let manual = reply.input.id != 0;
                    let success = reply.output.is_some();
                    let mut slot = panel.lock().unwrap();
                    if epoch != privacy_epoch.load(Ordering::Acquire) {
                        continue;
                    }
                    if !manual && selection_generation != slot.selection_generation {
                        continue;
                    }
                    slot.running = false;
                    slot.reply = Some(reply);
                    if !manual {
                        continue;
                    }
                    if success {
                        "翻译完成".into()
                    } else {
                        "本地翻译失败，原文已保留".into()
                    }
                }
                RuntimeLanguageEvent::Selection(SelectionCompletion::Accepted { .. }) => {
                    "翻译完成".to_owned()
                }
                RuntimeLanguageEvent::Selection(SelectionCompletion::Stale { .. }) => {
                    "已忽略过期翻译结果".to_owned()
                }
                RuntimeLanguageEvent::CaptureTranslation { text, revision } => {
                    if runtime.apply_capture_translation(revision, &text) {
                        "截图翻译完成".to_owned()
                    } else {
                        "已忽略过期截图翻译结果".to_owned()
                    }
                }
                RuntimeLanguageEvent::Status(status) => status,
            };
            if results.send((epoch, Ok(status))).is_err() {
                return;
            }
            if !suspended {
                publish_editor_snapshot(&runtime, &editor_snapshot, &privacy_epoch, epoch);
            }
            wake_runtime(&wake);
        }
    }
}

fn wake_runtime(wake: &Arc<Mutex<Option<fb_ui::DesktopWake>>>) {
    if let Some(waker) = wake.lock().expect("runtime wake lock poisoned").clone() {
        waker();
    }
}

#[cfg(test)]
mod tests;
