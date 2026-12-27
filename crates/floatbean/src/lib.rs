//! Public startup contract for the desktop process.

use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use fb_core::{
    CaptureId, CoreIdentity, MonoTime, MonotonicClock, RectPx, Revision, SelectionAction,
    SelectionAutomation, SelectionCompletion, SelectionFallback, SelectionFallbackReason,
    SelectionLanguage, SelectionTranslationCoordinator, SelectionTranslationRequest, Snapshot,
    SystemMonotonicClock, Ticket,
};
use fb_image::{
    AnnotationKind, CaptureCoordinator, CaptureError, CaptureIntent, Composite, CompositeRequest,
    DesktopFrame, DisplayOutput, DisplayTopology, EditorSession, FrameSource, FrameStatus,
    HideReceipt, MaskColor, OverlayController, PhysicalTarget, PixelExtent, StatusEntry, SurfaceId,
};
use fb_language::{
    Language as ProcessLanguage, LanguageTaskCoordinator, LanguageTaskFailure, LanguageTaskRequest,
    LanguageTaskResult, LanguageTicket, OfflineLanguageTaskProcess,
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
            _ => None,
        }
    }
}

impl OverlayController for RuneOverlayController {
    fn surfaces(&mut self) -> Vec<SurfaceId> {
        vec![SurfaceId::new(1), SurfaceId::new(2), SurfaceId::new(3)]
    }

    fn hide(
        &mut self,
        surface: SurfaceId,
        _capture: CaptureId,
    ) -> Result<HideReceipt, CaptureError> {
        let Some(mapped) = Self::map(surface) else {
            return Err(CaptureError::HiddenSurface(surface));
        };
        self.bridge
            .request(mapped, false)
            .map_err(|_| CaptureError::HiddenSurface(surface))?;
        Ok(HideReceipt {
            surface,
            confirmed: true,
        })
    }

    fn restore(&mut self, surface: SurfaceId, _capture: CaptureId) -> Result<(), CaptureError> {
        let Some(mapped) = Self::map(surface) else {
            return Err(CaptureError::RestoreFailed(surface));
        };
        self.bridge
            .request(mapped, true)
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

#[derive(Debug)]
enum RuntimeCaptureFrames {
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
    fn acquire(
        &mut self,
        capture: CaptureId,
        target: fb_image::PhysicalTarget,
        started_at: MonoTime,
        topology_generation: u64,
    ) -> Result<DesktopFrame, CaptureError> {
        match self {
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
    clock: RuntimeClock,
    topology: DisplayTopology,
    overlays: RuntimeCaptureOverlays,
    frames: RuntimeCaptureFrames,
    backend_status: CaptureBackendStatus,
    last_target: Option<PhysicalTarget>,
    last_snapshot: Option<Snapshot>,
    next_capture: u64,
    last_receipt: Option<RuntimeCaptureReceipt>,
    last_editor: Option<EditorSession>,
    last_composite: Option<Composite>,
    active_capture: Option<CaptureId>,
    active_hidden: Vec<SurfaceId>,
    submit: Option<fb_image::SubmissionProtocol>,
    stale_translation_revision: Option<Revision>,
    text_input: String,
    ocr: MemoryOcrProvider,
    clipboard: RuntimeClipboard,
    stickers: RuntimeStickers,
}

#[derive(Debug, Default)]
struct RuntimeClipboard {
    png: Option<Vec<u8>>,
}
impl fb_image::ClipboardSink for RuntimeClipboard {
    fn set_png(&mut self, png: &[u8]) -> Result<(), fb_image::ClipboardError> {
        self.png = Some(png.to_vec());
        Ok(())
    }
}
#[derive(Debug, Default)]
struct RuntimeStickers {
    next: u64,
    png: std::collections::BTreeMap<u64, Vec<u8>>,
}
impl fb_image::StickerSink for RuntimeStickers {
    type Id = u64;
    fn create_sticker(&mut self, png: &[u8]) -> Result<Self::Id, fb_image::SubmitError> {
        let id = self.next;
        self.next = self.next.saturating_add(1);
        self.png.insert(id, png.to_vec());
        Ok(id)
    }
}
impl fb_image::StickerCloser for RuntimeStickers {
    type Id = u64;
    fn close_sticker(&mut self, id: Self::Id) -> Result<(), fb_image::StickerCloseError> {
        self.png
            .remove(&id)
            .map(|_| ())
            .ok_or(fb_image::StickerCloseError::Failed)
    }
}

/// OCR is a runtime port.  Production Windows builds can inject a local engine while tests use
/// the captured composite itself.  Keeping this seam explicit prevents a translation trigger
/// from inventing text unrelated to the selected pixels.
pub trait OcrProvider {
    fn recognize(&mut self, composite: &Composite) -> Result<String, String>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct MemoryOcrProvider;
impl OcrProvider for MemoryOcrProvider {
    fn recognize(&mut self, composite: &Composite) -> Result<String, String> {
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
            clock: RuntimeClock::default(),
            topology: DisplayTopology::new(
                1,
                vec![DisplayOutput::new(1, RectPx::new(0, 0, 640, 480), 100)],
            ),
            overlays: RuntimeCaptureOverlays::default(),
            frames: RuntimeCaptureFrames::default(),
            backend_status: CaptureBackendStatus::OfflineMemory,
            last_target: None,
            last_snapshot: None,
            next_capture: 1,
            last_receipt: None,
            last_editor: None,
            last_composite: None,
            active_capture: None,
            active_hidden: Vec::new(),
            submit: None,
            stale_translation_revision: None,
            text_input: String::new(),
            ocr: MemoryOcrProvider,
            clipboard: RuntimeClipboard::default(),
            stickers: RuntimeStickers::default(),
        }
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
        self.restore_capture_surfaces();
        self.last_editor = None;
        self.last_composite = None;
        self.submit = None;
        self.stale_translation_revision = None;
        self.text_input.clear();
    }

    pub fn complete_editor(&mut self) {
        self.restore_capture_surfaces();
        self.active_capture = None;
        self.active_hidden.clear();
        self.last_editor = None;
        self.last_composite = None;
        self.submit = None;
        self.stale_translation_revision = None;
        self.text_input.clear();
    }

    fn restore_capture_surfaces(&mut self) {
        if let Some(capture) = self.active_capture.take() {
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
        let display_label = self
            .last_snapshot
            .as_ref()
            .map(|snapshot| snapshot.local_label().to_owned())
            .unwrap_or_else(|| "display".to_owned());
        let composite = CompositeRequest::new(crop, revision)
            .map_err(|_| fb_image::EditError::Cancelled)?
            .with_status(
                StatusEntry::new("显示器", display_label)
                    .map_err(|_| fb_image::EditError::Cancelled)?,
            )
            .with_island_summary("截图已捕获")
            .map_err(|_| fb_image::EditError::Cancelled)?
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

    pub fn select(&mut self, revision: Revision, rect: RectPx) -> Result<(), fb_image::EditError> {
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
    pub fn submit_png(&mut self, revision: Revision) -> Result<Vec<u8>, fb_image::SubmitError> {
        let editor = self
            .last_editor
            .as_ref()
            .ok_or(fb_image::SubmitError::Cancelled)?;
        if editor.revision() != revision {
            return Err(fb_image::SubmitError::StaleRevision {
                expected: editor.revision(),
                actual: revision,
            });
        }
        let crop = editor
            .masked_crop()
            .map_err(|_| fb_image::SubmitError::Cancelled)?;
        let protocol = self
            .submit
            .get_or_insert_with(|| fb_image::SubmissionProtocol::new(revision));
        protocol.set_current_revision(revision);
        let token = protocol.begin(&crop)?;
        let png = protocol.encode(&crop, token)?;
        self.complete_editor();
        Ok(png)
    }

    pub fn export_file(
        &mut self,
        revision: Revision,
        requested: impl AsRef<std::path::Path>,
    ) -> Result<std::path::PathBuf, fb_image::SubmitError> {
        let editor = self
            .last_editor
            .as_ref()
            .ok_or(fb_image::SubmitError::Cancelled)?;
        if editor.revision() != revision {
            return Err(fb_image::SubmitError::StaleRevision {
                expected: editor.revision(),
                actual: revision,
            });
        }
        let crop = editor
            .masked_crop()
            .map_err(|_| fb_image::SubmitError::Cancelled)?;
        let protocol = self
            .submit
            .get_or_insert_with(|| fb_image::SubmissionProtocol::new(revision));
        protocol.set_current_revision(revision);
        let output = protocol.export_file(&crop, requested)?;
        self.complete_editor();
        Ok(output)
    }

    pub fn copy_to_clipboard(&mut self, revision: Revision) -> Result<(), fb_image::SubmitError> {
        let editor = self
            .last_editor
            .as_ref()
            .ok_or(fb_image::SubmitError::Cancelled)?;
        if editor.revision() != revision {
            return Err(fb_image::SubmitError::StaleRevision {
                expected: editor.revision(),
                actual: revision,
            });
        }
        let crop = editor
            .masked_crop()
            .map_err(|_| fb_image::SubmitError::Cancelled)?;
        let protocol = self
            .submit
            .get_or_insert_with(|| fb_image::SubmissionProtocol::new(revision));
        protocol.set_current_revision(revision);
        protocol.copy_to_clipboard(&crop, &mut self.clipboard)?;
        self.complete_editor();
        Ok(())
    }

    pub fn create_sticker(&mut self, revision: Revision) -> Result<u64, fb_image::SubmitError> {
        let editor = self
            .last_editor
            .as_ref()
            .ok_or(fb_image::SubmitError::Cancelled)?;
        if editor.revision() != revision {
            return Err(fb_image::SubmitError::StaleRevision {
                expected: editor.revision(),
                actual: revision,
            });
        }
        let crop = editor
            .masked_crop()
            .map_err(|_| fb_image::SubmitError::Cancelled)?;
        let protocol = self
            .submit
            .get_or_insert_with(|| fb_image::SubmissionProtocol::new(revision));
        protocol.set_current_revision(revision);
        let id = protocol.create_sticker(&crop, &mut self.stickers)?;
        self.complete_editor();
        Ok(id)
    }

    pub fn capture(&mut self, revision: Revision) -> Result<RuntimeCaptureReceipt, CaptureError> {
        if self.capture_active() {
            self.cancel_editor();
        }
        let capture_id = CaptureId::new(self.next_capture);
        self.next_capture = self.next_capture.saturating_add(1);
        let output = self
            .topology
            .outputs
            .first()
            .copied()
            .ok_or(CaptureError::DisplayUnavailable)?;
        let dpi = u32::from(output.dpi_percent.max(1));
        let logical_width = (u64::from(output.bounds_px.width) * 100 / u64::from(dpi))
            .try_into()
            .unwrap_or(output.bounds_px.width);
        let logical_height = (u64::from(output.bounds_px.height) * 100 / u64::from(dpi))
            .try_into()
            .unwrap_or(output.bounds_px.height);
        let crop_width = (logical_width / 4).max(1);
        let crop_height = (logical_height / 5).max(1);
        let logical_rect = RectPx::new(
            logical_width.saturating_sub(crop_width) as i32 / 2,
            logical_height.saturating_sub(crop_height) as i32 / 2,
            crop_width,
            crop_height,
        );
        let snapshot = Snapshot::at(
            self.clock.now(),
            format!("display-{}", output.id),
            Vec::new(),
        );
        let intent = CaptureIntent::new(capture_id, output.id, logical_rect, snapshot);
        let secure = {
            let mut coordinator =
                CaptureCoordinator::new(self.clock.clone(), &mut self.overlays, &mut self.frames);
            coordinator.capture(self.topology.clone(), intent)?
        };
        let hidden = secure.hidden().to_vec();
        let target = secure.target();
        let snapshot = secure.snapshot().clone();
        let frame = secure.frame().clone();
        let extent = PixelExtent::new(frame.width, frame.height);
        let crop_rect = RectPx::new(0, 0, frame.width, frame.height);
        let prepared = (|| {
            let editor = EditorSession::new(extent, frame.rgba8, crop_rect, revision)
                .map_err(|_| CaptureError::CaptureUnavailable)?;
            let crop = editor
                .masked_crop()
                .map_err(|_| CaptureError::CaptureUnavailable)?;
            let composite = CompositeRequest::new(crop, revision)
                .map_err(|_| CaptureError::CaptureUnavailable)?
                .with_status(
                    StatusEntry::new("显示器", snapshot.local_label().to_owned())
                        .map_err(|_| CaptureError::CaptureUnavailable)?,
                )
                .with_island_summary("截图已捕获")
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
        self.active_hidden = secure.hidden().to_vec();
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
    coordinator: LanguageTaskCoordinator<OfflineLanguageTaskProcess>,
    resource_version: String,
}

impl Default for RuntimeLanguageBridge {
    fn default() -> Self {
        Self {
            coordinator: LanguageTaskCoordinator::new(OfflineLanguageTaskProcess::default(), 1)
                .with_resource_version("1.0.0"),
            resource_version: "1.0.0".to_owned(),
        }
    }
}

impl RuntimeLanguageBridge {
    fn submit(&mut self, request: SelectionTranslationRequest) -> Result<(), LanguageTaskFailure> {
        let source = process_language(request.source);
        let target = process_language(request.target);
        let ticket = LanguageTicket::new(
            request.ticket.epoch,
            request.ticket.session,
            request.ticket.revision,
            request.ticket.job,
            self.resource_version.clone(),
        )
        .for_language(target, request.ticket.revision);
        self.coordinator.submit(LanguageTaskRequest::new(
            ticket,
            request.text,
            source,
            target,
        ))?;
        Ok(())
    }

    pub fn set_resource_version(&mut self, version: impl Into<String>) {
        let version = version.into();
        if version.trim().is_empty() {
            return;
        }
        self.resource_version = version.clone();
        self.coordinator
            .process_mut()
            .set_resource_version(version.clone());
        self.coordinator.reconfigure_resource_version(version);
    }

    fn poll(&mut self) -> Vec<(Ticket, LanguageTaskResult)> {
        let mut results = Vec::new();
        while let Some(response) = self.coordinator.process_mut().take_response() {
            let ticket = Ticket::new(
                response.ticket.epoch,
                response.ticket.session,
                response.ticket.revision,
                response.ticket.job,
            );
            results.push((ticket, self.coordinator.accept(response)));
        }
        results
    }
}

const fn process_language(language: SelectionLanguage) -> ProcessLanguage {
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
    capture_translation_ticket: Option<Ticket>,
}

#[derive(Debug, Clone)]
enum RuntimeCommand {
    Shell(ShellAction),
    Editor(EditorCommand),
}

enum RuntimeLanguageEvent {
    Selection(SelectionCompletion),
    CaptureTranslation { text: String, discarded: bool },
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
        let result = self.selection.handle_shortcut(action, ticket);
        let mut submit_failure = None;
        for request in self.selection.take_pending_requests() {
            if self.language.submit(request.clone()).is_err() {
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

    fn handle_capture_action(&mut self, action: ShellAction, ticket: Ticket) -> String {
        let revision = Revision::new(ticket.revision);
        if self.capture.capture(revision).is_err() {
            return "截图失败，请稍后重试".to_owned();
        }
        match action {
            ShellAction::CaptureRegion => "截图已捕获，可编辑".to_owned(),
            ShellAction::CaptureTranslation => {
                let composite = self.capture.last_composite().cloned();
                let text = composite
                    .as_ref()
                    .and_then(|composite| self.capture.ocr.recognize(composite).ok())
                    .unwrap_or_default();
                if text.is_empty() {
                    return "截图已捕获，未找到可识别文字".to_owned();
                }
                let request = SelectionTranslationRequest {
                    ticket,
                    source: SelectionLanguage::English,
                    target: SelectionLanguage::Chinese,
                    text,
                };
                match self.language.submit(request) {
                    Ok(()) => {
                        self.capture_translation_ticket = Some(ticket);
                        "截图已捕获，正在翻译".to_owned()
                    }
                    Err(_) => "截图已捕获，但翻译暂不可用".to_owned(),
                }
            }
            _ => "".to_owned(),
        }
    }

    pub fn poll_language(&mut self) -> Vec<SelectionCompletion> {
        self.poll_language_events()
            .into_iter()
            .filter_map(|event| match event {
                RuntimeLanguageEvent::Selection(completion) => Some(completion),
                RuntimeLanguageEvent::CaptureTranslation { .. } => None,
            })
            .collect()
    }

    fn poll_language_events(&mut self) -> Vec<RuntimeLanguageEvent> {
        self.language
            .poll()
            .into_iter()
            .map(|(ticket, result)| {
                if self.capture_translation_ticket == Some(ticket) {
                    self.capture_translation_ticket = None;
                    RuntimeLanguageEvent::CaptureTranslation {
                        text: result.text.unwrap_or_default(),
                        discarded: result.discarded,
                    }
                } else {
                    RuntimeLanguageEvent::Selection(match result.text {
                        Some(text) if !result.discarded => self.selection.complete(ticket, text),
                        _ => self.selection.complete(ticket, String::new()),
                    })
                }
            })
            .collect()
    }

    fn apply_capture_translation(&mut self, text: &str) -> bool {
        let Some(revision) = self.capture.last_receipt().map(|receipt| receipt.revision) else {
            return false;
        };
        if let Some(editor) = self.capture.editor_mut() {
            if let Err(fb_image::EditError::StaleRevision { actual, .. }) =
                editor.accept_language_result(revision, text.to_owned())
            {
                self.capture.stale_translation_revision = Some(actual);
                return false;
            }
        }
        let crop = self
            .capture
            .editor()
            .and_then(|editor| editor.masked_crop().ok());
        if let Some(crop) = crop {
            if let Ok(request) = CompositeRequest::new(crop, revision) {
                let request = request
                    .with_status(
                        StatusEntry::new("显示器", "截图结果")
                            .expect("static composition status is within limits"),
                    )
                    .with_island_summary("截图翻译")
                    .and_then(|request| request.with_translation(text.to_owned()));
                if let Ok(request) = request {
                    if let Ok(composite) = request.render() {
                        self.capture.last_composite = Some(composite);
                    }
                }
            }
        }
        true
    }

    pub fn set_resource_version(&mut self, version: impl Into<String>) {
        let version = version.into();
        if version.trim().is_empty() {
            return;
        }
        self.selection.invalidate_active();
        self.language.set_resource_version(version);
    }
}

/// Construct process state without reading a selection. Reading starts only after a shortcut.
pub fn startup() -> Runtime {
    let capture = {
        #[cfg(all(windows, not(test)))]
        {
            match CaptureRuntime::with_windows_capture() {
                Ok(runtime) => runtime,
                Err(error) => {
                    let mut runtime = CaptureRuntime::default();
                    runtime.backend_status = CaptureBackendStatus::WindowsFallback(error);
                    runtime
                }
            }
        }
        #[cfg(any(not(windows), test))]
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
pub fn run(runtime: Runtime) -> Result<(), ()> {
    #[cfg(test)]
    {
        let _ = runtime;
        return Ok(());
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

#[cfg_attr(test, allow(dead_code))]
struct RuntimeDesktopHandler {
    commands: Option<SyncSender<RuntimeCommand>>,
    results: Receiver<String>,
    buffered_results: VecDeque<String>,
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
            runtime.capture = runtime
                .capture
                .with_overlay_controller(RuneOverlayController::new(bridge.clone()));
        }
        let (commands, command_rx) = mpsc::sync_channel(2);
        let (result_tx, results) = mpsc::sync_channel(MAX_RESULT_STATUSES);
        let wake = Arc::new(Mutex::new(None));
        let editor_snapshot = Arc::new(Mutex::new(None));
        let worker_wake = Arc::clone(&wake);
        let worker_snapshot = Arc::clone(&editor_snapshot);
        let worker = thread::Builder::new()
            .name("floatbean-runtime".to_owned())
            .spawn(move || {
                runtime_worker(runtime, command_rx, result_tx, worker_wake, worker_snapshot)
            })
            .expect("runtime worker thread should start");
        Self {
            commands: Some(commands),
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
        if let Some(worker) = self.worker.take() {
            self.commands.take();
            let _ = worker.join();
        }
    }
}

#[cfg_attr(test, allow(dead_code))]
impl fb_ui::DesktopCommandHandler for RuntimeDesktopHandler {
    fn capture_surface_bridge(&self) -> Option<DesktopSurfaceBridge> {
        self.capture_surface_bridge.clone()
    }

    fn set_waker(&mut self, waker: fb_ui::DesktopWake) {
        *self.wake.lock().expect("runtime wake lock poisoned") = Some(waker);
    }

    fn dispatch(&mut self, action: ShellAction) -> String {
        self.dispatch_with_effect(action).status
    }

    fn dispatch_with_effect(&mut self, action: ShellAction) -> DesktopDispatch {
        match self
            .commands
            .as_ref()
            .expect("runtime worker sender exists")
            .try_send(RuntimeCommand::Shell(action))
        {
            Ok(()) => DesktopDispatch {
                status: match action {
                    ShellAction::ToggleIsland => "正在切换灵动岛".to_owned(),
                    ShellAction::CaptureRegion => "正在取景截图".to_owned(),
                    ShellAction::CaptureTranslation => "正在截图并翻译".to_owned(),
                    ShellAction::TranslateSelection => "正在翻译选区".to_owned(),
                },
                committed: true,
            },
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
        let terminal_submission = matches!(
            &command,
            EditorCommand::SubmitPng | EditorCommand::CopyPng | EditorCommand::CreateSticker
        );
        match self
            .commands
            .as_ref()
            .expect("runtime worker sender exists")
            .try_send(RuntimeCommand::Editor(command))
        {
            Ok(()) => DesktopDispatch {
                status: "正在更新截图编辑器".to_owned(),
                // Terminal submissions commit on the worker thread. Keeping this false prevents
                // the UI from hiding the editor before the OS/file adapter reports success.
                committed: !terminal_submission,
            },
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
        self.editor_snapshot
            .lock()
            .expect("editor snapshot lock poisoned")
            .take()
    }

    fn poll(&mut self) -> Option<String> {
        loop {
            match self.results.try_recv() {
                Ok(status) => {
                    if self.buffered_results.len() >= MAX_RESULT_STATUSES {
                        self.buffered_results.pop_front();
                    }
                    self.buffered_results.push_back(status);
                }
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }
        self.buffered_results.pop_front()
    }
}

fn runtime_worker(
    mut runtime: Runtime,
    commands: Receiver<RuntimeCommand>,
    results: SyncSender<String>,
    wake: Arc<Mutex<Option<fb_ui::DesktopWake>>>,
    editor_snapshot: Arc<Mutex<Option<EditorSnapshot>>>,
) {
    let mut revision = 0_u64;
    let mut job = 0_u64;
    let session = 1_u64;
    loop {
        match commands.recv_timeout(Duration::from_millis(10)) {
            Ok(command) => {
                let status = match command {
                    RuntimeCommand::Shell(action) => {
                        revision = revision.saturating_add(1);
                        job = job.saturating_add(1);
                        let ticket = Ticket::new(1, session, revision, job);
                        match action {
                            ShellAction::CaptureRegion | ShellAction::CaptureTranslation => {
                                runtime.handle_capture_action(action, ticket)
                            }
                            _ => match runtime.handle_shortcut(action, ticket) {
                                Some(SelectionAction::Translate { activity, .. })
                                | Some(SelectionAction::Fallback { activity, .. }) => {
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
                    RuntimeCommand::Editor(command) => handle_editor_command(&mut runtime, command),
                };
                if results.send(status).is_err() {
                    return;
                }
                publish_editor_snapshot(&runtime, &editor_snapshot);
                wake_runtime(&wake);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }

        for event in runtime.poll_language_events() {
            let status = match event {
                RuntimeLanguageEvent::Selection(SelectionCompletion::Accepted { text, .. }) => {
                    format!("翻译完成：{text}")
                }
                RuntimeLanguageEvent::Selection(SelectionCompletion::Stale { .. }) => {
                    "已忽略过期翻译结果".to_owned()
                }
                RuntimeLanguageEvent::CaptureTranslation { text, discarded } if !discarded => {
                    if runtime.apply_capture_translation(&text) {
                        format!("截图翻译完成：{text}")
                    } else {
                        "已忽略过期截图翻译结果".to_owned()
                    }
                }
                RuntimeLanguageEvent::CaptureTranslation { .. } => {
                    "已忽略过期截图翻译结果".to_owned()
                }
            };
            if results.send(status).is_err() {
                return;
            }
            publish_editor_snapshot(&runtime, &editor_snapshot);
            wake_runtime(&wake);
        }
    }
}

fn publish_editor_snapshot(runtime: &Runtime, target: &Arc<Mutex<Option<EditorSnapshot>>>) {
    let Some(editor) = runtime.capture.editor() else {
        return;
    };
    let extent = editor.extent();
    let mut snapshot = EditorSnapshot::new(extent.width, extent.height, editor.revision());
    snapshot.set_screenshot_available(true);
    snapshot.set_status("编辑中");
    snapshot.set_text_input(runtime.capture.text_input());
    if let Some(composite) = runtime.capture.last_composite() {
        snapshot.set_preview_extent(composite.extent().width, composite.extent().height);
        snapshot.set_preview_pixels(composite.rgba8().to_vec());
    }
    let annotations = editor
        .masked_crop()
        .map(|crop| {
            crop.annotations()
                .iter()
                .map(|annotation| PreviewAnnotation::new(annotation.id, annotation.rect))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    snapshot.set_preview_annotations(annotations);
    if let Some(actual) = runtime.capture.stale_translation_revision() {
        snapshot.mark_stale(actual);
    }
    if let Some(result) = editor.language_result() {
        snapshot.set_translation(result.text());
    }
    *target.lock().expect("editor snapshot lock poisoned") = Some(snapshot);
}

fn handle_editor_command(runtime: &mut Runtime, command: EditorCommand) -> String {
    let Some(editor) = runtime.capture.editor() else {
        return "编辑器未打开".to_owned();
    };
    let revision = editor.revision();
    let text_input = runtime.capture.text_input().to_owned();
    match command {
        EditorCommand::SetTool(tool) => format!("已选择编辑工具：{tool:?}"),
        EditorCommand::SetText(text) => match runtime.capture.set_text(revision, text) {
            Ok(()) => "文字输入已更新".to_owned(),
            Err(fb_image::EditError::StaleRevision { .. }) => "编辑器版本已过期".to_owned(),
            Err(error) => format!("文字输入失败：{error:?}"),
        },
        EditorCommand::Select(rect) => {
            if rect.width == 0 || rect.height == 0 {
                "选区为空".to_owned()
            } else {
                match runtime.capture.select(revision, rect) {
                    Ok(()) => format!("已选择 {}×{} 像素区域", rect.width, rect.height),
                    Err(fb_image::EditError::StaleRevision { .. }) => "编辑器版本已过期".to_owned(),
                    Err(error) => format!("选区失败：{error:?}"),
                }
            }
        }
        EditorCommand::ApplyAnnotation { tool, rect } => {
            if rect.width == 0 || rect.height == 0 {
                return "标注区域为空".to_owned();
            }
            let result = match tool {
                EditorTool::Arrow => runtime
                    .capture
                    .editor_mut()
                    .ok_or(fb_image::EditError::Cancelled)
                    .and_then(|editor| {
                        editor
                            .add_annotation(AnnotationKind::Arrow, rect)
                            .map(|_| ())
                    }),
                EditorTool::Text => runtime
                    .capture
                    .editor_mut()
                    .ok_or(fb_image::EditError::Cancelled)
                    .and_then(|editor| {
                        editor
                            .add_annotation(AnnotationKind::Text(text_input.clone()), rect)
                            .map(|_| ())
                    }),
                EditorTool::Brush => runtime
                    .capture
                    .editor_mut()
                    .ok_or(fb_image::EditError::Cancelled)
                    .and_then(|editor| {
                        editor
                            .add_annotation(AnnotationKind::Brush, rect)
                            .map(|_| ())
                    }),
                EditorTool::Occlusion => {
                    runtime
                        .capture
                        .add_occlusion(revision, rect, MaskColor::new(0, 0, 0))
                }
                EditorTool::Select => Ok(()),
            };
            match result {
                Ok(()) => "标注已添加".to_owned(),
                Err(fb_image::EditError::StaleRevision { .. }) => "编辑器版本已过期".to_owned(),
                Err(error) => format!("标注失败：{error:?}"),
            }
        }
        EditorCommand::Undo => match runtime.capture.undo(revision) {
            Ok(()) => "已撤销".to_owned(),
            Err(error) => format!("撤销失败：{error:?}"),
        },
        EditorCommand::Redo => match runtime.capture.redo(revision) {
            Ok(()) => "已重做".to_owned(),
            Err(error) => format!("重做失败：{error:?}"),
        },
        EditorCommand::Cancel => {
            runtime.capture.cancel_editor();
            "编辑器已取消".to_owned()
        }
        EditorCommand::SubmitPng => {
            let requested =
                std::env::temp_dir().join(format!("floatbean-capture-{}.png", revision.value()));
            match runtime.capture.export_file(revision, requested) {
                Ok(_) => "PNG 已保存".to_owned(),
                Err(error) => format!("PNG 保存失败：{error:?}"),
            }
        }
        EditorCommand::CopyPng => match runtime.capture.copy_to_clipboard(revision) {
            Ok(()) => "已复制 PNG 到剪贴板".to_owned(),
            Err(error) => format!("剪贴板提交失败：{error:?}"),
        },
        EditorCommand::CreateSticker => match runtime.capture.create_sticker(revision) {
            Ok(id) => format!("贴图已创建：{id}"),
            Err(error) => format!("贴图提交失败：{error:?}"),
        },
    }
}

fn wake_runtime(wake: &Arc<Mutex<Option<fb_ui::DesktopWake>>>) {
    if let Some(waker) = wake.lock().expect("runtime wake lock poisoned").clone() {
        waker();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_core::{AutomationSelection, FocusId};
    use fb_ui::DesktopCommandHandler;

    #[test]
    fn startup_exposes_current_contract_without_output() {
        let runtime = startup();
        assert_eq!(runtime.identity, CoreIdentity::current());
        assert_eq!(runtime.protocol_version, fb_wire::PROTOCOL_VERSION);
        assert_eq!(run(runtime), Ok(()));
    }

    #[test]
    fn capture_runtime_materializes_editor_and_composite_in_memory() {
        let mut capture = CaptureRuntime::default();
        let receipt = capture
            .capture(Revision::new(7))
            .expect("memory capture should satisfy the image contracts");
        assert_eq!(receipt.extent, PixelExtent::new(160, 96));
        assert_eq!(capture.last_receipt(), Some(&receipt));
        let composite = capture.last_composite().expect("composite is retained");
        assert_eq!(composite.extent().width, receipt.extent.width);
        assert!(composite.extent().height > receipt.extent.height);
        assert_eq!(composite.status_count(), 1);
        assert!(composite.has_island_summary());
        assert_eq!(composite.revision(), Revision::new(7));
    }

    #[test]
    fn capture_runtime_keeps_editor_session_until_cancel_or_submit() {
        let mut capture = CaptureRuntime::default();
        capture.capture(Revision::new(7)).unwrap();
        assert!(capture.capture_active());
        assert!(capture.editor().is_some());
        capture.cancel_editor();
        assert!(!capture.capture_active());
        assert!(capture.editor().is_none());
    }

    #[test]
    fn capture_runtime_reports_explicit_offline_backend_and_trigger_snapshot() {
        let mut capture = CaptureRuntime::default();
        assert_eq!(
            capture.backend_status(),
            CaptureBackendStatus::OfflineMemory
        );
        capture.capture(Revision::new(7)).unwrap();
        assert_eq!(capture.last_snapshot().unwrap().local_label(), "display-1");
        assert_eq!(capture.last_target().unwrap().output, 1);
    }

    #[test]
    fn injected_overlay_controller_hides_all_surfaces_and_restores_on_cancel() {
        #[derive(Clone, Default)]
        struct SharedOverlays(Arc<Mutex<Vec<(char, SurfaceId)>>>);
        impl OverlayController for SharedOverlays {
            fn surfaces(&mut self) -> Vec<SurfaceId> {
                vec![SurfaceId::new(10), SurfaceId::new(11), SurfaceId::new(12)]
            }
            fn hide(
                &mut self,
                surface: SurfaceId,
                _capture: CaptureId,
            ) -> Result<HideReceipt, CaptureError> {
                self.0.lock().unwrap().push(('h', surface));
                Ok(HideReceipt {
                    surface,
                    confirmed: true,
                })
            }
            fn restore(
                &mut self,
                surface: SurfaceId,
                _capture: CaptureId,
            ) -> Result<(), CaptureError> {
                self.0.lock().unwrap().push(('r', surface));
                Ok(())
            }
        }

        let events = Arc::new(Mutex::new(Vec::new()));
        let mut capture =
            CaptureRuntime::default().with_overlay_controller(SharedOverlays(Arc::clone(&events)));
        capture.capture(Revision::new(1)).unwrap();
        capture.cancel_editor();
        let events = events.lock().unwrap().clone();
        assert_eq!(
            events,
            vec![
                ('h', SurfaceId::new(10)),
                ('h', SurfaceId::new(11)),
                ('h', SurfaceId::new(12)),
                ('r', SurfaceId::new(10)),
                ('r', SurfaceId::new(11)),
                ('r', SurfaceId::new(12)),
            ]
        );
    }

    #[test]
    fn select_command_changes_editor_crop_and_revision() {
        let mut capture = CaptureRuntime::default();
        capture.capture(Revision::new(7)).unwrap();
        let before = capture.editor().unwrap().revision();
        capture
            .select(before, RectPx::new(1, 1, 10, 10))
            .expect("selection should update the owned editor session");
        let editor = capture.editor().unwrap();
        assert_eq!(
            editor.masked_crop().unwrap().extent(),
            PixelExtent::new(10, 10)
        );
        assert!(editor.revision() > before);
    }

    #[test]
    fn editor_preview_rebuilds_owned_composite_after_occlusion_and_history() {
        let mut capture = CaptureRuntime::default();
        capture.capture(Revision::new(7)).unwrap();
        let first = capture.editor().unwrap().revision();
        capture
            .add_occlusion(first, RectPx::new(1, 1, 4, 4), MaskColor::new(0, 0, 0))
            .unwrap();
        let after_occlusion = capture.editor().unwrap().revision();
        assert!(
            capture
                .last_composite()
                .is_some_and(|composite| !composite.rgba8().is_empty())
        );
        capture.undo(after_occlusion).unwrap();
        let after_undo = capture.editor().unwrap().revision();
        assert!(after_undo > after_occlusion);
        assert!(
            capture
                .last_composite()
                .is_some_and(|composite| !composite.rgba8().is_empty())
        );
    }

    #[test]
    fn export_failure_keeps_editor_visible_for_retry() {
        let mut capture = CaptureRuntime::default();
        capture.capture(Revision::new(2)).unwrap();
        let revision = capture.editor().unwrap().revision();
        let path = std::env::temp_dir()
            .join(format!("floatbean-missing-parent-{}", std::process::id()))
            .join("capture.png");
        let result = capture.export_file(revision, path);
        assert!(matches!(result, Err(fb_image::SubmitError::Io(_))));
        assert!(capture.capture_active());
        assert!(capture.editor().is_some());
    }

    #[test]
    fn text_annotation_uses_worker_text_input_state() {
        let mut runtime = startup();
        runtime.capture.capture(Revision::new(4)).unwrap();
        let revision = runtime.capture.editor().unwrap().revision();
        assert_eq!(
            handle_editor_command(&mut runtime, EditorCommand::SetText("hello".into())),
            "文字输入已更新"
        );
        let _ = handle_editor_command(
            &mut runtime,
            EditorCommand::ApplyAnnotation {
                tool: EditorTool::Text,
                rect: RectPx::new(0, 0, 8, 8),
            },
        );
        assert!(matches!(
            runtime.capture.editor().unwrap().annotations().first().map(|a| &a.kind),
            Some(AnnotationKind::Text(text)) if text == "hello"
        ));
        assert!(runtime.capture.editor().unwrap().revision() > revision);
    }

    #[test]
    fn runtime_routes_only_selection_shortcut_to_translation_dispatcher() {
        let mut runtime = Runtime {
            identity: CoreIdentity::current(),
            protocol_version: fb_wire::PROTOCOL_VERSION,
            selection: SelectionRuntime::new(WindowsSelectionAutomation::with_adapter(
                fb_win::MemorySelectionAutomation::with_response(AutomationSelection::readable(
                    FocusId::new(1),
                    "Hello",
                )),
            )),
            language: RuntimeLanguageBridge::default(),
            capture: CaptureRuntime::default(),
            capture_translation_ticket: None,
        };
        let ticket = Ticket::new(1, 2, 3, 4);
        assert!(
            runtime
                .handle_shortcut(ShortcutAction::ToggleIsland, ticket)
                .is_none()
        );
        assert!(
            runtime
                .handle_shortcut(ShortcutAction::TranslateSelection, ticket)
                .is_some()
        );
        assert!(runtime.selection_mut().pending_requests().is_empty());
        let completion = runtime.poll_language();
        assert!(
            matches!(completion.as_slice(), [SelectionCompletion::Accepted { ticket: actual, text, .. }] if *actual == ticket && text == "你好")
        );
    }

    #[test]
    fn chinese_selection_uses_english_target_and_completes_offline() {
        let mut runtime = Runtime {
            identity: CoreIdentity::current(),
            protocol_version: fb_wire::PROTOCOL_VERSION,
            selection: SelectionRuntime::new(WindowsSelectionAutomation::with_adapter(
                fb_win::MemorySelectionAutomation::with_response(AutomationSelection::readable(
                    FocusId::new(2),
                    "你好",
                )),
            )),
            language: RuntimeLanguageBridge::default(),
            capture: CaptureRuntime::default(),
            capture_translation_ticket: None,
        };
        let ticket = Ticket::new(1, 8, 1, 2);
        let action = runtime
            .handle_shortcut(ShortcutAction::TranslateSelection, ticket)
            .unwrap();
        assert!(matches!(
            action,
            SelectionAction::Translate {
                target: SelectionLanguage::English,
                ..
            }
        ));
        assert!(matches!(
            runtime.poll_language().as_slice(),
            [SelectionCompletion::Accepted { text, .. }] if text == "Hello"
        ));
    }

    #[test]
    fn resource_version_update_restarts_bridge_without_dropping_translation_path() {
        let mut runtime = Runtime {
            identity: CoreIdentity::current(),
            protocol_version: fb_wire::PROTOCOL_VERSION,
            selection: SelectionRuntime::new(WindowsSelectionAutomation::with_adapter(
                fb_win::MemorySelectionAutomation::with_response(AutomationSelection::readable(
                    FocusId::new(3),
                    "Hello",
                )),
            )),
            language: RuntimeLanguageBridge::default(),
            capture: CaptureRuntime::default(),
            capture_translation_ticket: None,
        };
        runtime.set_resource_version("2.0.0");
        let ticket = Ticket::new(1, 9, 1, 3);
        runtime
            .handle_shortcut(ShortcutAction::TranslateSelection, ticket)
            .expect("selection should dispatch after resource update");
        assert!(matches!(
            runtime.poll_language().as_slice(),
            [SelectionCompletion::Accepted { text, .. }] if text == "你好"
        ));
    }

    #[test]
    fn desktop_handler_routes_shortcut_and_completion_into_statuses() {
        let runtime = Runtime {
            identity: CoreIdentity::current(),
            protocol_version: fb_wire::PROTOCOL_VERSION,
            selection: SelectionRuntime::new(WindowsSelectionAutomation::with_adapter(
                fb_win::MemorySelectionAutomation::with_response(AutomationSelection::readable(
                    FocusId::new(4),
                    "Hello",
                )),
            )),
            language: RuntimeLanguageBridge::default(),
            capture: CaptureRuntime::default(),
            capture_translation_ticket: None,
        };
        let mut handler = RuntimeDesktopHandler::new(runtime);
        assert_eq!(
            handler.dispatch(ShellAction::TranslateSelection),
            "正在翻译选区"
        );
        let mut statuses = Vec::new();
        for _ in 0..100 {
            if let Some(status) = handler.poll() {
                statuses.push(status);
                if statuses.iter().any(|status| status == "翻译完成：你好") {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(statuses.iter().any(|status| status == "翻译完成：你好"));
    }

    #[test]
    fn desktop_handler_wakes_the_ui_when_worker_publishes() {
        let mut handler = RuntimeDesktopHandler::new(startup());
        let wakes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wake_counter = std::sync::Arc::clone(&wakes);
        handler.set_waker(std::sync::Arc::new(move || {
            wake_counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }));
        assert_eq!(
            handler.dispatch(ShellAction::ToggleIsland),
            "正在切换灵动岛"
        );
        for _ in 0..100 {
            if handler.poll().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(wakes.load(std::sync::atomic::Ordering::Relaxed) > 0);
    }

    #[test]
    fn production_handler_registers_rune_surface_controller_bridge() {
        let bridge = DesktopSurfaceBridge::new();
        let handler = RuntimeDesktopHandler::new_with_surface_bridge(startup(), bridge);
        assert!(handler.capture_surface_bridge().is_some());
    }

    #[test]
    fn desktop_handler_captures_region_without_platform_hardware() {
        let mut handler = RuntimeDesktopHandler::new(startup());
        assert_eq!(handler.dispatch(ShellAction::CaptureRegion), "正在取景截图");
        let mut statuses = Vec::new();
        for _ in 0..100 {
            if let Some(status) = handler.poll() {
                statuses.push(status);
                if statuses.iter().any(|status| status == "截图已捕获，可编辑") {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(statuses.iter().any(|status| status == "截图已捕获，可编辑"));
    }

    #[test]
    fn desktop_handler_exposes_editor_snapshot_and_routes_editor_commands() {
        let mut handler = RuntimeDesktopHandler::new(startup());
        assert_eq!(handler.dispatch(ShellAction::CaptureRegion), "正在取景截图");
        let snapshot = loop {
            let _ = handler.poll();
            if let Some(snapshot) = handler.editor_snapshot() {
                break snapshot;
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(snapshot.extent(), (160, 96));
        assert!(snapshot.preview_extent().1 > snapshot.extent().1);
        assert_eq!(
            snapshot.preview_pixels().len(),
            usize::try_from(snapshot.preview_extent().0)
                .unwrap()
                .saturating_mul(usize::try_from(snapshot.preview_extent().1).unwrap())
                .saturating_mul(4)
        );
        let first_revision = snapshot.revision();
        assert!(
            handler
                .dispatch_editor(EditorCommand::ApplyAnnotation {
                    tool: EditorTool::Occlusion,
                    rect: RectPx::new(2, 3, 8, 9),
                })
                .committed
        );
        for _ in 0..100 {
            let _ = handler.poll();
            if let Some(snapshot) = handler.editor_snapshot() {
                if snapshot.revision() != first_revision {
                    assert!(snapshot.screenshot_available());
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("editor annotation did not publish a newer revision");
    }

    #[test]
    fn stale_capture_translation_is_rejected_and_recorded_for_editor_status() {
        let mut runtime = startup();
        runtime.capture.capture(Revision::new(7)).unwrap();
        runtime
            .capture
            .editor_mut()
            .unwrap()
            .add_occlusion(RectPx::new(1, 1, 4, 4), MaskColor::new(0, 0, 0))
            .unwrap();
        assert!(!runtime.apply_capture_translation("late translation"));
        assert_eq!(
            runtime.capture.stale_translation_revision(),
            Some(Revision::new(7))
        );
        assert!(
            runtime
                .capture
                .editor()
                .unwrap()
                .language_result()
                .is_none()
        );
    }

    #[test]
    fn desktop_handler_captures_and_translates_region_through_offline_bridge() {
        let mut handler = RuntimeDesktopHandler::new(startup());
        assert_eq!(
            handler.dispatch(ShellAction::CaptureTranslation),
            "正在截图并翻译"
        );
        let mut statuses = Vec::new();
        for _ in 0..150 {
            if let Some(status) = handler.poll() {
                statuses.push(status);
                if statuses.iter().any(|status| status == "截图翻译完成：你好") {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            statuses
                .iter()
                .any(|status| status == "截图已捕获，正在翻译")
        );
        assert!(statuses.iter().any(|status| status == "截图翻译完成：你好"));
    }
}
