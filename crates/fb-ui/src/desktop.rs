//! Rune-backed desktop shell.
//!
//! The shell owns the event loop, tray lifetime, global shortcut registrations, and the small
//! visible status window. Product code supplies a command handler so Rune remains isolated at the
//! UI boundary.

use crate::sticker::{self, Board, Event, StickerExport, StickerSource};
use rune::{
    App, AppHandle, AppSpec, Cx, El, Key, KeyEvent, OverlaySpec, Tray, TrayEvent, TrayIcon,
    TrayItem, TraySpec, Tx, col, text,
};
use std::fmt::Display;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, SyncSender},
};
use std::thread;
use std::time::Duration;

#[cfg(test)]
use fb_core::RectPx;
use fb_core::{DisplayInfo, IslandPlacement, PlacementResolver};
mod islands;
pub use islands::IslandEnvironment;

use crate::{
    EditorCommand, EditorSnapshot, EscapeOutcome, IslandOverlayState, IslandSurface,
    RuneEditorSurface, RuneIslandSurface, ShellAction, ShellState, editor_overlay_view,
};

const MAX_PENDING_ACTIONS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SingleInstanceOutcome {
    Primary,
    Forwarded,
}

fn single_instance_outcome(claimed: bool) -> SingleInstanceOutcome {
    if claimed {
        SingleInstanceOutcome::Primary
    } else {
        SingleInstanceOutcome::Forwarded
    }
}

/// A one-shot focus handoff. Native window handles stay inside the platform adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayFocus {
    Remember,
    Return,
    ReturnMain,
    Forget,
}

#[derive(Debug, Clone)]
pub struct CaptureFailure {
    pub action: ShellAction,
    pub message: String,
}

/// Commands emitted by the desktop shell are handled by the product runtime.
pub trait DesktopCommandHandler: 'static {
    /// Tray and single-instance identities must agree. A separate host (such
    /// as the Windows integration fixture) must not reopen a user's session.
    const APPLICATION_ID: &'static str = "com.floatbean.desktop";
    fn overlay_focus(&mut self, _: OverlayFocus) {}
    /// Runs on the tray thread before Windows activates the menu owner.
    fn before_tray_menu(&self) -> Option<DesktopWake> {
        None
    }
    fn start_preferences(&mut self) -> (fb_core::Preferences, String) {
        Default::default()
    }
    fn save_preferences(&mut self, value: &fb_core::Preferences) -> Result<(), String> {
        value.validate().map_err(|_| "请检查设置与快捷键".into())
    }
    fn poll_shortcut(&mut self) -> Option<ShellAction> {
        None
    }
    fn shortcut_warning(&self) -> String {
        String::new()
    }
    fn island_environment() -> Option<IslandEnvironment> {
        None
    }
    fn island_pointer_hit(_display: u64) -> bool {
        true
    }
    fn island_presented() {}
    fn take_selection_fallback(&mut self) -> Option<&'static str> {
        None
    }
    fn selection_running(&self) -> bool {
        false
    }
    fn submit_translation(&mut self, _: Option<crate::TranslationInput>) -> bool {
        false
    }
    fn take_translation(&mut self) -> Option<crate::TranslationReply> {
        None
    }
    fn translation_directions(&self) -> [bool; 2] {
        [true; 2]
    }
    fn translation_available(&self) -> bool {
        true
    }
    fn take_monitor(&mut self) -> Option<crate::MonitorView> {
        None
    }
    fn monitor_action(&mut self, _: crate::MonitorAction) {}
    fn session_unlocked() -> bool {
        true
    }
    fn session_locked(&mut self) {}
    fn confirm_sticker_exit(&self, _count: usize) -> bool {
        true
    }
    fn export_sticker(&mut self, _: StickerExport) -> bool {
        false
    }
    fn confirm_discard(&self, _exit: bool, _draft: bool) -> bool {
        true
    }
    fn dispatch(&mut self, action: ShellAction) -> String;
    /// Dispatch plus an explicit commit bit.  UI mutations must happen only after the
    /// command was accepted by the runtime.  The default keeps existing handlers source
    /// compatible and treats their status as accepted.
    fn dispatch_with_effect(&mut self, action: ShellAction) -> DesktopDispatch {
        DesktopDispatch {
            status: self.dispatch(action),
            committed: true,
        }
    }
    fn poll(&mut self) -> Option<String>;
    /// Capture failures require a visible response even when the shell is hidden.
    fn poll_feedback(&mut self) -> Option<Result<String, CaptureFailure>> {
        self.poll().map(Ok)
    }
    /// Dispatch a command from the visible screenshot editor. Runtime handlers can translate
    /// these into `EditorSession` operations. The default keeps older handlers source-compatible.
    fn dispatch_editor(&mut self, _command: EditorCommand) -> DesktopDispatch {
        DesktopDispatch {
            status: "编辑器命令未接入".into(),
            committed: false,
        }
    }
    /// Return the latest worker-owned editor snapshot. `None` means the offline handler has no
    /// frame yet. The UI retains its last snapshot in that case.
    fn editor_snapshot(&mut self) -> Option<EditorSnapshot> {
        None
    }
    fn set_waker(&mut self, _waker: DesktopWake) {}

    /// Return the worker-owned bridge used to marshal native surface changes onto Rune's UI
    /// thread. Production handlers opt in, while memory-only handlers keep the default path.
    fn capture_surface_bridge(&self) -> Option<DesktopSurfaceBridge> {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopDispatch {
    pub status: String,
    pub committed: bool,
}

type VisibilityProbe = Arc<dyn Fn() -> bool + Send + Sync>;
pub type DesktopWake = Arc<dyn Fn() + Send + Sync + 'static>;

/// Rune surfaces participating in secure display capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DesktopSurface {
    MainWindow,
    Island,
    Editor,
    Stickers,
}

/// A request sent by the capture worker and completed by the Rune UI thread.
pub struct DesktopSurfaceRequest {
    capture: fb_core::CaptureId,
    surface: DesktopSurface,
    visible: bool,
    reply: SyncSender<Result<(), String>>,
}

impl DesktopSurfaceRequest {
    pub fn surface(&self) -> DesktopSurface {
        self.surface
    }

    pub const fn visible(&self) -> bool {
        self.visible
    }

    pub fn respond(self, result: Result<(), String>) {
        let _ = self.reply.send(result);
    }
}

/// Thread-safe queue bridging the capture worker to Rune's UI thread. Rune handles are never
/// touched from the worker. Each request waits for an explicit UI-thread acknowledgement.
#[derive(Clone)]
pub struct DesktopSurfaceBridge {
    stickers: Arc<Mutex<std::collections::VecDeque<Event>>>,
    queue: Arc<Mutex<std::collections::VecDeque<DesktopSurfaceRequest>>>,
    wake: Arc<Mutex<Option<DesktopWake>>>,
    main_visible: Arc<Mutex<Option<VisibilityProbe>>>,
}

impl std::fmt::Debug for DesktopSurfaceBridge {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DesktopSurfaceBridge")
            .field(
                "queued",
                &self.queue.lock().map(|queue| queue.len()).unwrap_or(0),
            )
            .finish()
    }
}

impl DesktopSurfaceBridge {
    pub fn new() -> Self {
        Self {
            stickers: Default::default(),
            queue: Arc::new(Mutex::new(std::collections::VecDeque::new())),
            wake: Arc::new(Mutex::new(None)),
            main_visible: Default::default(),
        }
    }

    pub fn set_waker(&self, waker: DesktopWake) {
        *self.wake.lock().expect("surface bridge wake lock poisoned") = Some(waker);
    }

    pub(crate) fn sticker_event(&self, event: Event) {
        self.stickers.lock().unwrap().push_back(event);
        if let Some(wake) = self.wake.lock().unwrap().clone() {
            wake()
        }
    }

    pub fn present_sticker(
        &self,
        image: Arc<dyn StickerSource>,
        valid: Arc<AtomicBool>,
    ) -> Option<u64> {
        if !valid.load(Ordering::Acquire) || self.wake.lock().unwrap().is_none() {
            return None;
        }
        // A rendezvous prevents a late presentation from outliving an abandoned submission.
        let (reply, rx) = mpsc::sync_channel(0);
        self.sticker_event(Event::Open(sticker::Request {
            image,
            valid: valid.clone(),
            reply,
        }));
        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(id) => Some(id),
            Err(_) => {
                valid.store(false, Ordering::Release);
                None
            }
        }
    }

    pub fn request(&self, surface: DesktopSurface, visible: bool) -> Result<(), String> {
        self.request_for(fb_core::CaptureId::default(), surface, visible)
    }

    pub fn request_for(
        &self,
        capture: fb_core::CaptureId,
        surface: DesktopSurface,
        visible: bool,
    ) -> Result<(), String> {
        let started = std::time::Instant::now();
        let (reply, response) = mpsc::sync_channel(1);
        self.queue
            .lock()
            .expect("surface bridge queue lock poisoned")
            .push_back(DesktopSurfaceRequest {
                capture,
                surface,
                visible,
                reply,
            });
        if let Some(waker) = self
            .wake
            .lock()
            .expect("surface bridge wake lock poisoned")
            .clone()
        {
            waker();
        }
        response
            .recv_timeout(std::time::Duration::from_secs(1))
            .map_err(|_| "Rune surface request timed out".to_owned())??;
        if !visible && let Some(is_visible) = self.main_visible.lock().unwrap().clone() {
            while is_visible() {
                if started.elapsed() >= Duration::from_secs(1) {
                    return Err("主窗口尚未隐藏".into());
                }
                thread::sleep(Duration::from_millis(2));
            }
        }
        Ok(())
    }

    pub fn take_requests(&self) -> Vec<DesktopSurfaceRequest> {
        let mut queue = self
            .queue
            .lock()
            .expect("surface bridge queue lock poisoned");
        queue.drain(..).collect()
    }
}

impl Default for DesktopSurfaceBridge {
    fn default() -> Self {
        Self::new()
    }
}

/// Mutable Rune state. The product handler is deliberately kept behind this UI-owned state so
/// tray and shortcut callbacks always enqueue work on the Rune thread.
pub struct DesktopAppState<H: DesktopCommandHandler> {
    islands: islands::Islands,
    island_host: Option<AppHandle<Self>>,
    pub(crate) preferences: crate::preferences::PreferencesUi,
    panel: crate::translation::Panel,
    selection_pending: bool,
    stickers: Board,
    resume_stickers: bool,
    handler: H,
    hidden: std::collections::BTreeMap<DesktopSurface, (fb_core::CaptureId, bool)>,
    locked: bool,
    pending: std::collections::VecDeque<ShellAction>,
    capture_failure: Option<CaptureFailure>,
    failure_revealed_shell: bool,
    status: String,
    ticks: u64,
    shell: ShellState,
    editor: Option<RuneEditorSurface>,
    visible: bool,
    command_wake: Option<DesktopWake>,
    show_callback: Option<DesktopWake>,
    hide_callback: Option<DesktopWake>,
    surface_bridge: Option<DesktopSurfaceBridge>,
}

impl<H: DesktopCommandHandler> DesktopAppState<H> {
    pub fn new(mut handler: H) -> Self {
        let (prefs, notice) = handler.start_preferences();
        let mut preferences = crate::preferences::PreferencesUi::new(prefs);
        preferences.translation_enabled = handler.translation_available();
        preferences.notice = notice;
        Self {
            preferences,
            handler,
            panel: Default::default(),
            selection_pending: false,
            stickers: Board::default(),
            resume_stickers: false,
            islands: Default::default(),
            island_host: None,
            hidden: Default::default(),
            locked: false,
            pending: std::collections::VecDeque::new(),
            capture_failure: None,
            failure_revealed_shell: false,
            status: "浮豆已启动，等待快捷键或托盘命令".to_owned(),
            ticks: 0,
            shell: ShellState::default(),
            editor: None,
            visible: true,
            command_wake: None,
            show_callback: None,
            hide_callback: None,
            surface_bridge: None,
        }
    }

    /// Attach one already-created display surface.
    pub fn attach_island(&mut self, surface: RuneIslandSurface) {
        self.islands.windows.push(surface);
    }

    pub fn island_visible(&self) -> bool {
        self.islands
            .windows
            .iter()
            .any(RuneIslandSurface::is_visible)
    }

    /// Attach the single Rune editor overlay created by the desktop host.
    pub fn attach_editor(&mut self, surface: RuneEditorSurface) {
        self.editor = Some(surface);
    }

    pub fn editor_visible(&self) -> bool {
        self.editor
            .as_ref()
            .is_some_and(RuneEditorSurface::is_visible)
    }

    pub fn editor_snapshot(&self) -> Option<&EditorSnapshot> {
        self.editor.as_ref().map(RuneEditorSurface::snapshot)
    }

    pub fn enqueue(&mut self, action: ShellAction) -> bool {
        if self.locked {
            return false;
        }
        if self.pending.len() >= MAX_PENDING_ACTIONS {
            self.status = "操作繁忙，请稍后再试".to_owned();
            if matches!(
                action,
                ShellAction::CaptureRegion | ShellAction::CaptureTranslation
            ) {
                self.report_capture_failure(CaptureFailure {
                    action,
                    message: self.status.clone(),
                });
            }
            return false;
        }
        self.pending.push_back(action);
        true
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn tick_count(&self) -> u64 {
        self.ticks
    }

    pub fn set_waker(&mut self, waker: DesktopWake) {
        self.command_wake = Some(waker.clone());
        self.handler.set_waker(waker);
    }

    pub fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
    }

    /// Install the native show operation while keeping visibility state testable without Rune.
    pub fn set_show_callback(&mut self, callback: DesktopWake) {
        self.show_callback = Some(callback);
    }

    pub fn set_hide_callback(&mut self, callback: DesktopWake) {
        self.hide_callback = Some(callback);
    }

    pub fn attach_surface_bridge(&mut self, bridge: DesktopSurfaceBridge) {
        self.surface_bridge = Some(bridge);
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Mark the app visible after an external AppHandle::show call.
    pub fn mark_visible(&mut self) {
        self.visible = true;
    }

    /// Hide the app and clear keyboard focus before returning Esc to the foreground app.
    pub fn hide(&mut self) {
        self.visible = false;
        self.shell.blur();
        if let Some(callback) = self.hide_callback.as_ref() {
            callback();
        }
    }

    /// Restore the app from a tray or shortcut command and request native visibility.
    pub fn restore(&mut self) {
        if self.locked || !self.hidden.is_empty() {
            return;
        }
        self.visible = true;
        self.shell.open_editor();
        if let Some(callback) = self.show_callback.as_ref() {
            callback();
        }
    }

    fn set_native_visibility(&mut self, visible: bool) {
        self.visible = visible;
        if visible {
            if let Some(callback) = self.show_callback.as_ref() {
                callback();
            }
        } else {
            self.shell.blur();
            if let Some(callback) = self.hide_callback.as_ref() {
                callback();
            }
        }
    }

    fn apply_surface_request(&mut self, request: DesktopSurfaceRequest) {
        let surface = request.surface();
        if request.visible() {
            // Restore only what this capture actually hid. Never resurrect an editor.
            if let Some(&(owner, was_visible)) = self.hidden.get(&surface)
                && owner == request.capture
            {
                self.hidden.remove(&surface);
                if was_visible && !self.locked {
                    match surface {
                        DesktopSurface::MainWindow => self.set_native_visibility(true),
                        DesktopSurface::Island => {}
                        DesktopSurface::Editor => {}
                        DesktopSurface::Stickers => {
                            // Topmost stickers would obscure the crop and the
                            // close-one-to-continue controls in the editor.
                            self.resume_stickers = true;
                            self.resume_stickers_if_idle();
                        }
                    }
                }
            }
            if self.hidden.is_empty() && !self.locked {
                self.reconcile_islands();
            }
            request.respond(Ok(()));
            return;
        }
        if self.locked {
            request.respond(Err("会话已锁定".into()));
            return;
        }
        let visible = match surface {
            DesktopSurface::MainWindow => self.visible,
            DesktopSurface::Island => self.island_visible(),
            DesktopSurface::Editor => false,
            DesktopSurface::Stickers => self.stickers.count() > 0 || self.panel.pinned,
        };
        self.hidden.insert(surface, (request.capture, visible));
        match surface {
            DesktopSurface::MainWindow => {
                self.set_native_visibility(false);
                request.respond(Ok(()));
            }
            DesktopSurface::Island => self.islands.hide_confirmed(request),
            DesktopSurface::Editor => match self.editor.as_mut() {
                Some(editor) => editor.hide_confirmed(move || request.respond(Ok(()))),
                None => request.respond(Err("缺少编辑器窗口".into())),
            },
            DesktopSurface::Stickers => {
                if let Some(h) = &self.panel.pin
                    && self.panel.pinned
                {
                    let remaining = Arc::new(Mutex::new((2, Some(request))));
                    let done = move || {
                        let mut guard = remaining.lock().unwrap();
                        guard.0 -= 1;
                        if guard.0 == 0
                            && let Some(req) = guard.1.take()
                        {
                            req.respond(Ok(()));
                        }
                    };
                    h.hide();
                    let pin_done = done.clone();
                    h.after_hidden(move |_, _| pin_done());
                    self.stickers.hide_confirmed(done);
                } else {
                    self.stickers
                        .hide_confirmed(move || request.respond(Ok(())));
                }
            }
        }
    }

    fn resume_stickers_if_idle(&mut self) {
        if self.resume_stickers && !self.locked && !self.editor_visible() && self.hidden.is_empty()
        {
            self.resume_stickers = false;
            self.stickers.resume_after_capture();
            if self.panel.pinned
                && let Some(h) = &self.panel.pin
            {
                h.show();
            }
        }
    }

    fn session_changed(&mut self, unlocked: bool) {
        if self.locked != unlocked {
            return;
        }
        self.locked = !unlocked;
        if self.locked {
            self.handler.overlay_focus(OverlayFocus::Forget);
            self.pending.clear();
            // A pending capture no longer owns the right to restore any window.
            self.hidden.clear();
            self.resume_stickers = false;
            self.set_native_visibility(false);
            self.islands.suspend();
            self.preferences.open = false;
            if let Some(editor) = self.editor.as_mut() {
                editor.clear();
            }
            self.status.clear();
            self.capture_failure = None;
            self.selection_pending = false;
            self.panel.clear();
            self.panel.unpin();
            self.preferences.monitor = Default::default();
            for island in &self.islands.windows {
                island.update_monitor(Default::default());
            }
            self.stickers.lock();
            if let Some(bridge) = &self.surface_bridge {
                bridge.stickers.lock().unwrap().clear();
            }
            self.handler.session_locked();
        } else {
            self.reconcile_islands();
        }
    }

    fn drain_sticker_events(&mut self) -> bool {
        let Some(bridge) = self.surface_bridge.clone() else {
            return false;
        };
        self.stickers.discard_revoked();
        let events = std::mem::take(&mut *bridge.stickers.lock().unwrap());
        let changed = !events.is_empty();
        for event in events {
            if self.locked || !self.hidden.is_empty() {
                continue;
            }
            match event {
                Event::Open(req) if H::session_unlocked() => {
                    self.stickers
                        .open(req, &bridge, self.islands.pointer_scale())
                }
                Event::Open(_) => {}
                Event::Presented(id, shown) => {
                    self.stickers.presented(id, shown && H::session_unlocked())
                }
                Event::Close(id) => self.stickers.close(id),
                Event::Resize(id, size) => self.stickers.resize(id, size),
                Event::Export(id, path) => {
                    if let Some(export) = self.stickers.export(id, path)
                        && !self.handler.export_sticker(export)
                    {
                        self.apply_status("贴图输出繁忙，请重试".into());
                    }
                }
            }
        }
        changed
    }

    fn drain_surface_requests(&mut self) -> bool {
        let requests = self
            .surface_bridge
            .as_ref()
            .map(DesktopSurfaceBridge::take_requests)
            .unwrap_or_default();
        let changed = !requests.is_empty();
        for request in requests {
            self.apply_surface_request(request);
        }
        changed
    }

    /// Close only the editor surface. The desktop shell remains available, and Esc is never
    /// forwarded to hide the whole application from this path.
    pub fn close_editor(&mut self) {
        if !self.handler.confirm_discard(
            false,
            self.editor_snapshot()
                .is_some_and(EditorSnapshot::has_draft),
        ) {
            return;
        }
        let dispatch = self.handler.dispatch_editor(EditorCommand::Cancel);
        if dispatch.committed {
            self.handler.overlay_focus(OverlayFocus::Return);
            if let Some(editor) = self.editor.as_mut() {
                editor.clear();
            }
            self.shell.blur();
            self.resume_stickers_if_idle();
        }
        self.status = dispatch.status;
    }

    pub fn show_editor(&mut self) {
        if self.locked {
            return;
        }
        self.handler.overlay_focus(OverlayFocus::Remember);
        self.shell.open_editor();
        if let Some(editor) = self.editor.as_mut() {
            editor.show();
        }
    }

    pub fn report_shortcut_error(&mut self, error: impl Display) {
        self.status = format!("快捷键不可用，请从托盘执行：{error}");
    }

    fn report_capture_failure(&mut self, failure: CaptureFailure) {
        if self.locked {
            return;
        }
        self.apply_status(failure.message.clone());
        if !self.editor_visible() {
            if self.capture_failure.is_none() {
                self.failure_revealed_shell = !self.visible;
            }
            self.capture_failure = Some(failure);
            self.restore();
        }
    }

    fn apply_status(&mut self, status: String) {
        self.status = status;
        if let Some(editor) = self.editor.as_mut().filter(|editor| editor.is_visible()) {
            editor.set_status(self.status.clone());
        }
    }

    fn close_translation(&mut self) {
        self.selection_pending = false;
        self.islands.clear_activity();
        self.panel.clear();
        self.handler.submit_translation(None);
    }
    fn dismiss_result(&mut self) {
        self.close_translation();
        self.handler.overlay_focus(OverlayFocus::ReturnMain);
        self.hide();
    }
    fn update_editor_result(&mut self) {
        if let Some((capture, revision)) = self.panel.from_editor
            && self
                .editor_snapshot()
                .is_some_and(|s| s.capture_id == capture && s.original_revision() == Some(revision))
        {
            let dispatch = self.handler.dispatch_editor(EditorCommand::UpdateResult {
                revision,
                source: self.panel.edit.text.clone(),
                target: self.panel.target(),
                translation: self.panel.output().map(str::to_owned),
            });
            if !dispatch.committed {
                self.panel.message = "编辑器忙，请核对截图附文";
            }
        }
    }
    fn invalidate_translation_edit(&mut self) -> bool {
        if !self.panel.invalidate_edit() {
            return false;
        }
        self.islands.clear_panel_activity();
        self.handler.submit_translation(None);
        self.update_editor_result();
        true
    }
    fn drain_editor_commands(&mut self) -> bool {
        let commands = self
            .editor
            .as_ref()
            .map(RuneEditorSurface::take_commands)
            .unwrap_or_default();
        let mut changed = false;
        for command in commands {
            if let EditorCommand::CloseSticker(id) = command {
                if self
                    .editor_snapshot()
                    .is_some_and(|s| s.sticker_choices.contains(&id))
                {
                    self.stickers.close(id);
                    if let Some(editor) = self.editor.as_mut() {
                        editor.choose_sticker_to_close(Vec::new());
                    }
                    self.apply_status("可继续创建新贴图".into());
                }
                return true;
            }
            if command == EditorCommand::CreateSticker
                && self.stickers.count() >= sticker::STICKER_LIMIT
            {
                if let Some(editor) = self.editor.as_mut() {
                    editor.choose_sticker_to_close(self.stickers.ids());
                }
                return true;
            }
            if command == EditorCommand::PinTranslation {
                if let Some(s) = self.editor_snapshot()
                    && let (Some(value), Some(revision)) = (s.translation(), s.original_revision())
                {
                    self.panel
                        .pin_text(value.to_owned(), Some((s.capture_id, revision)));
                }
                continue;
            }
            if let EditorCommand::OpenResult(source) = command {
                if let Some(snap) = self.editor_snapshot()
                    && let Some(revision) = snap.original_revision()
                {
                    let owner = (snap.capture_id, revision);
                    let output = snap.translation().map(str::to_owned);
                    let target = snap.target;
                    self.close_translation();
                    self.panel.receive(crate::TranslationReply {
                        input: crate::TranslationInput {
                            id: 0,
                            text: source,
                            target,
                        },
                        output,
                    });
                    self.panel.from_editor = Some(owner);
                    self.panel.open = true;
                    self.restore();
                }
                return true;
            }
            if matches!(
                command,
                EditorCommand::Cancel
                    | EditorCommand::CloseLanguage
                    | EditorCommand::Select(_)
                    | EditorCommand::ExtractText
                    | EditorCommand::Undo
                    | EditorCommand::Redo
                    | EditorCommand::MoveAnnotation(..)
                    | EditorCommand::DeleteAnnotation(_)
                    | EditorCommand::ApplyAnnotation {
                        tool: crate::EditorTool::Occlusion,
                        ..
                    }
            ) {
                if self.panel.from_editor.is_some() {
                    self.close_translation();
                }
                if self.panel.pinned_from.is_some()
                    && !matches!(
                        command,
                        EditorCommand::Cancel
                            | EditorCommand::CloseLanguage
                            | EditorCommand::ExtractText
                    )
                {
                    self.panel.unpin();
                }
            }
            if command == EditorCommand::Cancel {
                self.close_editor();
                return true;
            }
            let dispatch = self.handler.dispatch_editor(command);
            self.apply_status(dispatch.status);
            changed = true;
        }
        changed
    }

    fn sync_editor_snapshot(&mut self) -> bool {
        let Some(mut snapshot) = self.handler.editor_snapshot() else {
            return false;
        };
        if self.panel.from_editor.is_some_and(|(id, v)| {
            id != snapshot.capture_id || Some(v) != snapshot.original_revision()
        }) {
            self.close_translation();
        }
        if self.panel.pinned_from.is_some_and(|(id, v)| {
            id == snapshot.capture_id
                && snapshot
                    .original_revision()
                    .is_some_and(|current| current != v)
        }) {
            self.panel.unpin();
        }
        snapshot.can_translate = self.handler.translation_available();
        self.islands.editor_changed(
            &snapshot,
            self.editor.as_ref().map(|e| e.snapshot()),
            std::time::Instant::now(),
        );
        if let Some(editor) = self.editor.as_mut() {
            if snapshot.screenshot_available() {
                snapshot.set_wake(self.command_wake.clone());
                snapshot.set_status(self.status.clone());
                editor.update_snapshot(snapshot);
                if !editor.is_visible() {
                    self.handler.overlay_focus(OverlayFocus::Remember);
                    self.shell.open_editor();
                    editor.show();
                }
            } else {
                editor.clear();
                self.shell.blur();
            }
            return true;
        }
        false
    }

    fn drain_commands(&mut self) -> bool {
        let mut changed = self.drain_surface_requests();
        if self.locked {
            self.drain_sticker_events();
            self.pending.clear();
            while self.handler.poll().is_some() {}
            return changed;
        }
        changed |= self.invalidate_translation_edit();
        changed |= self.drain_editor_commands();
        changed |= self.drain_sticker_events();
        while let Some(action) = self.pending.pop_front() {
            let dispatch = self.handler.dispatch_with_effect(action);
            if matches!(
                action,
                ShellAction::CaptureRegion | ShellAction::CaptureTranslation
            ) {
                if !dispatch.committed {
                    self.report_capture_failure(CaptureFailure {
                        action,
                        message: dispatch.status,
                    });
                    changed = true;
                    continue;
                }
                // A retry must not restore the transient error window after capture.
                if self.capture_failure.take().is_some() && self.failure_revealed_shell {
                    self.hide();
                }
            }
            self.apply_status(dispatch.status);
            if dispatch.committed && action == ShellAction::TranslateSelection {
                self.panel.clear();
                self.islands.clear_activity();
                self.selection_pending = true;
            }
            if dispatch.committed && action == ShellAction::ToggleIsland && self.hidden.is_empty() {
                self.toggle_islands();
            }
            changed = true;
        }
        while let Some(feedback) = self.handler.poll_feedback() {
            match feedback {
                Ok(status) => self.apply_status(status),
                Err(failure) => self.report_capture_failure(failure),
            }
            changed = true;
        }
        if let Some(view) = self.handler.take_monitor() {
            for island in &self.islands.windows {
                island.update_monitor(view.clone());
            }
            self.preferences.monitor = view;
            changed = true;
        }
        if let Some(message) = self.handler.take_selection_fallback()
            && self.selection_pending
        {
            self.selection_pending = false;
            self.panel.clear();
            self.panel.message = message;
            self.panel.open = true;
            self.restore();
            changed = true;
        }
        if let Some(reply) = self.handler.take_translation()
            && (reply.input.id != 0 || self.selection_pending)
        {
            self.selection_pending = false;
            if self.panel.receive(reply) {
                if self.panel.output().is_some() {
                    self.islands.panel_completed(std::time::Instant::now());
                }
                self.update_editor_result();
                changed = true;
            }
        }
        changed |= self.sync_editor_snapshot();
        self.resume_stickers_if_idle();
        changed
    }
}

fn translation_view<H: DesktopCommandHandler>(state: &DesktopAppState<H>) -> El {
    use crate::theme;
    use rune::{Color, TextStyle, el, row};
    let panel = &state.panel;
    let enabled = state.handler.translation_directions()[usize::from(panel.english)];
    let has_output = panel.output().is_some();
    let card_btn = |key: &'static str,
                    title: &'static str,
                    width: f32,
                    primary: bool,
                    soft: bool,
                    action: fn(&mut DesktopAppState<H>, &mut Tx)| {
        let (bg, hover, ink, weight) = if primary {
            (
                theme::brand_primary(),
                theme::brand_primary_hover(),
                Color::WHITE,
                600.,
            )
        } else if soft {
            (
                theme::brand_soft(),
                theme::brand_soft_hover(),
                theme::brand_accent_ink(),
                550.,
            )
        } else {
            (
                Color::BLACK.alpha(0.045),
                Color::BLACK.alpha(0.085),
                theme::card_ink_primary(),
                500.,
            )
        };
        el().key(key)
            .role("button")
            .label(title)
            .size(width, 32.)
            .radius(9.)
            .center()
            .hit()
            .fill(bg)
            .hover_fill(hover)
            .child(theme::label(title, 12., weight, ink))
            .on_press(action)
    };
    let mut left_footer = row().center_y().gap(8.);
    if enabled {
        let submit_label = if panel.pending.is_some() {
            "取消"
        } else if panel.reply.is_some() {
            "重新翻译"
        } else {
            "翻译"
        };
        left_footer = left_footer.child(card_btn(
            "card-submit",
            submit_label,
            if submit_label == "重新翻译" {
                82.
            } else {
                72.
            },
            !has_output && panel.pending.is_none(),
            false,
            |s, tx| {
                if s.panel.pending.take().is_some() {
                    s.handler.submit_translation(None);
                    s.panel.message = "已取消，原文已保留";
                } else if s.panel.edit.text.trim().is_empty() {
                    s.panel.message = "请先输入原文";
                } else if s.panel.edit.text.len() > 8192 {
                    s.panel.message = "文字过长，请分段翻译";
                } else {
                    s.selection_pending = false;
                    s.invalidate_translation_edit();
                    let request = s.panel.begin();
                    if !s.handler.submit_translation(Some(request)) {
                        s.panel.pending = None;
                        s.panel.message = "服务繁忙，请重试";
                    }
                }
                tx.request_poll();
            },
        ));
    }
    let mut right_footer = row().center_y().gap(8.);
    if has_output {
        right_footer = right_footer
            .child(card_btn(
                "card-pin",
                "钉住译文",
                82.,
                false,
                true,
                |s, _| s.panel.pin_result(),
            ))
            .child(card_btn(
                "card-copy",
                "复制译文",
                88.,
                true,
                false,
                |s, tx| {
                    if let Some(text) = s.panel.output() {
                        tx.copy(text.to_owned());
                    }
                },
            ));
    }
    let status_text = if enabled {
        panel.message
    } else {
        "离线翻译资源不可用"
    };
    let status_ink = if !enabled
        || status_text.contains("受保护")
        || status_text.contains("未能")
        || status_text.contains("繁忙")
        || status_text.contains("过长")
    {
        theme::status_error()
    } else if has_output {
        theme::status_ok()
    } else {
        theme::card_ink_muted()
    };
    col()
        .key("translation-panel")
        .fill(theme::card_surface())
        .w_full()
        .h_full()
        .padding(14.)
        .gap(7.)
        .child(
            row()
                .w_full()
                .h(40.)
                .center_y()
                .border_sides([0., 0., 1., 0.], theme::card_divider())
                .child(theme::logo_tinted(18., theme::brand_primary()))
                .child(el().w(7.))
                .child(theme::label(
                    "离线翻译",
                    14.5,
                    650.,
                    theme::card_ink_primary(),
                ))
                .child(el().grow(1.))
                .child(card_btn(
                    "card-direction",
                    if panel.english {
                        "中文 → 英文"
                    } else {
                        "英文 → 中文"
                    },
                    104.,
                    false,
                    true,
                    |s, _| {
                        s.panel.english = !s.panel.english;
                        s.invalidate_translation_edit();
                    },
                ))
                .child(el().w(6.))
                .child(
                    el().key("card-close")
                        .role("button")
                        .label("关闭")
                        .size(28., 28.)
                        .radius(8.)
                        .center()
                        .hover_fill(Color::BLACK.alpha(0.06))
                        .hit()
                        .child(theme::stroke_icon(
                            theme::ICON_CLOSE,
                            theme::card_ink_muted(),
                            14.5,
                        ))
                        .on_press(|s: &mut DesktopAppState<H>, _: &mut Tx| s.dismiss_result()),
                ),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .child(theme::label(
                    "原文 · 可编辑或粘贴",
                    12.,
                    500.,
                    theme::card_ink_muted(),
                ))
                .child(el().grow(1.))
                .child(
                    el().h(20.)
                        .radius(10.)
                        .fill(theme::brand_soft().alpha(0.75))
                        .center_y()
                        .child(
                            row()
                                .child(el().w(8.))
                                .child(theme::label(
                                    "离线本地处理",
                                    11.,
                                    550.,
                                    theme::brand_accent_ink(),
                                ))
                                .child(el().w(8.)),
                        ),
                ),
        )
        .child(
            rune::text_input(&panel.edit, TextStyle::new(14., 450.))
                .key("card-input")
                .label("待翻译原文")
                .fill(theme::card_surface_subtle())
                .border(1., theme::card_input_border())
                .color(theme::card_ink_primary())
                .radius(10.)
                .padding(8.)
                .w_full()
                .h(52.)
                .on_edit(|s: &mut DesktopAppState<H>| &mut s.panel.edit),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .child(theme::label("译文", 12., 500., theme::card_ink_muted()))
                .child(el().grow(1.))
                .child(theme::label(status_text, 12., 550., status_ink).key("card-status")),
        )
        .child(
            col()
                .key("card-output")
                .w_full()
                .grow(1.)
                .h(56.)
                .padding(10.)
                .radius(10.)
                .fill(theme::card_surface())
                .border(1., theme::card_border())
                .scroll(rune::ScrollSpec::default())
                .child(
                    text(panel.output().unwrap_or(""))
                        .font(TextStyle::new(14.5, 500.))
                        .color(theme::card_ink_primary())
                        .wrap()
                        .w_full(),
                ),
        )
        .child(
            row()
                .w_full()
                .h(34.)
                .center_y()
                .child(left_footer)
                .child(el().grow(1.))
                .child(right_footer),
        )
}

pub(crate) fn desktop_view<H: DesktopCommandHandler>(
    state: &DesktopAppState<H>,
    cx: &mut Cx<DesktopAppState<H>>,
) -> El {
    if state.preferences.open && !state.locked && state.capture_failure.is_none() {
        cx.set_titlebar(rune::Titlebar::new(48.).controls(false));
        return crate::preferences::view(state);
    }
    let light_shell = !state.locked && (state.panel.open || state.capture_failure.is_some());
    let (bar_fill, bar_ink, bar_border) = if light_shell {
        (
            crate::theme::card_surface_subtle(),
            crate::theme::card_ink_primary(),
            crate::theme::card_divider(),
        )
    } else {
        (
            rune::Color::srgb(0x14171A),
            rune::Color::WHITE,
            rune::Color::WHITE.alpha(0.08),
        )
    };
    // Other views share the main window. Leave room for Rune's caption buttons.
    rune::col()
        .w_full()
        .h_full()
        .fill(if light_shell {
            crate::theme::card_surface()
        } else {
            rune::Color::srgb(0x0B0D0F)
        })
        .child(
            rune::row()
                .h(36.)
                .w_full()
                .fill(bar_fill)
                .border_sides([0., 0., 1., 0.], bar_border)
                .window_drag()
                .center_y()
                .child(rune::el().w(14.))
                .child(crate::theme::logo_tinted(
                    16.,
                    if light_shell {
                        crate::theme::brand_primary()
                    } else {
                        crate::theme::hud_mint()
                    },
                ))
                .child(rune::el().w(7.))
                .child(crate::theme::label("浮豆", 13., 600., bar_ink)),
        )
        .child(rune::el().w_full().grow(1.).child(main_content(state)))
}

fn main_content<H: DesktopCommandHandler>(state: &DesktopAppState<H>) -> El {
    if !state.locked
        && let Some(failure) = &state.capture_failure
    {
        use crate::theme;
        use rune::{Color, el, row};
        let action = failure.action;
        let button = |key: &'static str, title: &'static str, primary: bool| {
            el().key(key)
                .role("button")
                .label(title)
                .size(if primary { 108. } else { 82. }, 36.)
                .radius(9.)
                .center()
                .hit()
                .fill(if primary {
                    theme::brand_primary()
                } else {
                    Color::BLACK.alpha(0.05)
                })
                .hover_fill(if primary {
                    theme::brand_primary_hover()
                } else {
                    Color::BLACK.alpha(0.09)
                })
                .child(theme::label(
                    title,
                    13.,
                    if primary { 600. } else { 500. },
                    if primary {
                        Color::WHITE
                    } else {
                        theme::card_ink_primary()
                    },
                ))
        };
        return col()
            .w_full()
            .h_full()
            .padding(20.)
            .center()
            .fill(theme::card_surface_subtle())
            .child(
                col()
                    .w_full()
                    .radius(16.)
                    .padding(20.)
                    .gap(16.)
                    .fill(theme::card_surface())
                    .border(1., theme::card_border())
                    .shadow(10., 28., Color::BLACK.alpha(0.10))
                    .child(
                        row()
                            .gap(14.)
                            .child(
                                el().size(40., 40.)
                                    .radius(12.)
                                    .fill(theme::status_error_bg())
                                    .center()
                                    .child(theme::stroke_icon(
                                        theme::ICON_WARN,
                                        theme::status_error(),
                                        20.,
                                    )),
                            )
                            .child(
                                col()
                                    .grow(1.)
                                    .gap(6.)
                                    .child(
                                        theme::label(
                                            "无法获取当前画面",
                                            15.,
                                            650.,
                                            theme::card_ink_primary(),
                                        )
                                        .key("capture-error-title"),
                                    )
                                    .child(
                                        text(&failure.message)
                                            .font(rune::TextStyle::new(13., 450.))
                                            .color(theme::card_ink_muted())
                                            .wrap()
                                            .w_full()
                                            .key("capture-error"),
                                    )
                                    .child(theme::label(
                                        "原焦点与剪贴板均未受影响，请检查权限后重试。",
                                        12.,
                                        450.,
                                        theme::card_ink_muted(),
                                    )),
                            ),
                    )
                    .child(
                        row()
                            .w_full()
                            .child(el().grow(1.))
                            .child(button("capture-dismiss", "返回", false).on_press(
                                |s: &mut DesktopAppState<H>, _: &mut Tx| {
                                    s.capture_failure = None;
                                },
                            ))
                            .child(el().w(10.))
                            .child(button("capture-retry", "重新取景", true).on_press(
                                move |s: &mut DesktopAppState<H>, tx: &mut Tx| {
                                    s.enqueue(action);
                                    tx.request_poll();
                                },
                            )),
                    ),
            );
    }

    if state.panel.open && !state.locked {
        return translation_view(state);
    }
    let action_button = |key: &'static str, label: &'static str, action: ShellAction| {
        rune::el()
            .key(key)
            .role("button")
            .label(label)
            .w_full()
            .h(34.0)
            .hit()
            .on_press(move |s: &mut DesktopAppState<H>, tx: &mut Tx| {
                if action != ShellAction::TranslateSelection {
                    s.restore();
                }
                s.enqueue(action);
                tx.request_poll();
            })
            .child(text(label))
    };

    col()
        .w_full()
        .h_full()
        .padding(18.0)
        .gap(10.0)
        .child(
            rune::row().gap(28.).child(text("浮豆").key("title")).child(
                rune::el()
                    .key("open-preferences")
                    .role("button")
                    .label("灵动岛设置")
                    .w(156.)
                    .h(28.)
                    .hit()
                    .child(text("灵动岛设置"))
                    .on_press(|s: &mut DesktopAppState<H>, _: &mut Tx| s.open_preferences()),
            ),
        )
        .child(text(state.status()).key("status"))
        .child(
            text(&state.preferences.notice)
                .key("shortcut-notice")
                .wrap()
                .w_full(),
        )
        .child(action_button(
            "island",
            "切换灵动岛",
            ShellAction::ToggleIsland,
        ))
        .child(action_button(
            "capture",
            "取景截图",
            ShellAction::CaptureRegion,
        ))
        .child(action_button(
            "capture-translation",
            if state.handler.translation_available() {
                "截图并翻译"
            } else {
                "截图提取文字"
            },
            ShellAction::CaptureTranslation,
        ))
        .child(if state.handler.translation_available() {
            action_button(
                "translate-selection",
                "翻译当前选区",
                ShellAction::TranslateSelection,
            )
        } else {
            text("离线翻译资源不可用，可提取和复制原文")
        })
        .child(
            rune::el()
                .key("open-editor")
                .role("button")
                .label("取景或返回当前编辑")
                .w_full()
                .h(34.0)
                .hit()
                .on_press(|s: &mut DesktopAppState<H>, tx: &mut Tx| {
                    s.enqueue(ShellAction::CaptureRegion);
                    tx.request_poll();
                })
                .child(text("取景或返回当前编辑")),
        )
        .child(if state.handler.translation_available() {
            rune::el()
                .key("open-translation")
                .role("button")
                .label(if state.panel.reply.is_some() {
                    "查看译文"
                } else {
                    "手动输入或粘贴"
                })
                .h(30.)
                .hit()
                .child(text(if state.panel.reply.is_some() {
                    "查看译文"
                } else {
                    "手动输入或粘贴"
                }))
                .on_press(|s: &mut DesktopAppState<H>, _: &mut Tx| {
                    if s.selection_pending {
                        s.close_translation();
                    }
                    s.panel.open = true;
                })
        } else {
            text(format!("事件循环已运行 {} 次", state.tick_count())).key("ticks")
        })
}

fn desktop_poll<H: DesktopCommandHandler>(
    state: &mut DesktopAppState<H>,
    _: f64,
    tx: &mut Tx,
) -> bool {
    state.ticks = state.ticks.saturating_add(1);
    while let Some(action) = state.handler.poll_shortcut() {
        if action == ShellAction::ToggleIsland {
            state.activate_island();
        } else {
            state.enqueue(action);
        }
    }
    let changed = state.drain_commands();
    state.tick_islands(std::time::Instant::now(), tx);
    changed
}

pub(crate) fn desktop_on_key<H: DesktopCommandHandler>(
    state: &mut DesktopAppState<H>,
    event: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if event.key != Key::Escape {
        return false;
    }
    if state.capture_failure.take().is_some() {
        if !state.preferences.open && !state.panel.open {
            state.hide();
        }
        return true;
    }
    if state.preferences.open {
        if !state.preferences.back() {
            state.close_preferences();
        }
        return true;
    }
    if state.panel.open {
        state.dismiss_result();
        return true;
    }
    match state.shell.on_escape() {
        EscapeOutcome::Handled(crate::FocusLayer::Editor) => {
            state.close_editor();
            tx.request_poll();
            true
        }
        EscapeOutcome::Handled(_) => true,
        EscapeOutcome::PassThrough => false,
    }
}

fn enqueue_tray_action<H: DesktopCommandHandler>(
    handle: &AppHandle<DesktopAppState<H>>,
    action: ShellAction,
) {
    handle.update(move |state, tx| {
        state.enqueue(action);
        tx.request_poll();
    });
}

fn brand_tray_icon() -> TrayIcon {
    // The supplied ICO contains PNG frames. Give Rune the original sizes so
    // Windows can select the closest match for its small-icon DPI.
    let ico = include_bytes!("../../../assets/brand/FloatBean-app.ico");
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    ico[6..]
        .as_chunks::<16>()
        .0
        .iter()
        .take(count)
        .filter_map(|entry| {
            let len = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
            let offset = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
            TrayIcon::from_png(ico.get(offset..offset.checked_add(len)?)?).ok()
        })
        .reduce(TrayIcon::with_representation)
        .unwrap_or_else(|| {
            TrayIcon::from_png_resized(
                include_bytes!("../../../assets/brand/FloatBean-app.png"),
                32,
            )
            .expect("invalid bundled FloatBean icon")
        })
}

#[cfg(test)]
#[test]
fn tray_uses_every_original_icon_size_without_template_tinting() {
    let icon = brand_tray_icon();
    assert!(!icon.template);
    let sizes = std::iter::once(icon.width)
        .chain(icon.variants.iter().map(|v| v.width))
        .collect::<Vec<_>>();
    assert_eq!(sizes, [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]);
    for i in [0, 15, 240, 255] {
        assert_eq!(icon.rgba[i * 4 + 3], 0);
    }
    let large = icon.variants.iter().find(|v| v.width == 256).unwrap();
    assert_eq!(large.rgba[3], 0);
    assert!(
        icon.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] == 255 && px[1].saturating_sub(px[0]) > 40)
    );
}

fn tray_spec(id: &'static str, translation: bool) -> TraySpec {
    let icon = brand_tray_icon();
    let mut items = vec![
        TrayItem::Action {
            id: "settings".into(),
            label: "灵动岛设置与快捷键".into(),
            enabled: true,
        },
        TrayItem::Action {
            id: "overview".into(),
            label: "性能总览".into(),
            enabled: true,
        },
        TrayItem::Action {
            id: "pause".into(),
            label: "暂停或恢复采样".into(),
            enabled: true,
        },
        TrayItem::Action {
            id: "toggle-island".to_owned(),
            label: "切换灵动岛".to_owned(),
            enabled: true,
        },
        TrayItem::Action {
            id: "capture-region".to_owned(),
            label: "取景截图".to_owned(),
            enabled: true,
        },
        TrayItem::Action {
            id: "capture-translation".to_owned(),
            label: if translation {
                "截图并翻译"
            } else {
                "截图提取文字"
            }
            .to_owned(),
            enabled: true,
        },
        TrayItem::Action {
            id: "show".to_owned(),
            label: "打开浮豆窗口".to_owned(),
            enabled: true,
        },
        TrayItem::Action {
            id: "restore-stickers".to_owned(),
            label: "恢复贴图".to_owned(),
            enabled: true,
        },
        TrayItem::Action {
            id: "exit".to_owned(),
            label: "退出".to_owned(),
            enabled: true,
        },
    ];
    if translation {
        items.push(TrayItem::Action {
            id: "translation-result".into(),
            label: "翻译任务".into(),
            enabled: true,
        });
        items.insert(
            1,
            TrayItem::Action {
                id: "translate-selection".to_owned(),
                label: "翻译当前选区".to_owned(),
                enabled: true,
            },
        );
    }
    TraySpec::new(id, "浮豆", icon)
        .tooltip("浮豆桌面助手")
        .menu(items)
}

/// Apply the same restore path used by tray and shortcut activation when Rune receives a
/// forwarded launch from its single-instance pipe. Keeping this in one function makes the
/// cross-process handoff observable at the shell seam without exposing Rune's callback ABI.
fn reopen_state<H: DesktopCommandHandler>(state: &mut DesktopAppState<H>) {
    state.restore();
}

#[allow(dead_code)]
fn desktop_on_reopen<H: DesktopCommandHandler>(
    state: &mut DesktopAppState<H>,
    _has_visible_windows: bool,
    _tx: &mut Tx,
) -> bool {
    if state.locked || !state.hidden.is_empty() {
        return true;
    }
    reopen_state(state);
    // Let Rune's platform default restore and focus the native window after the shell state has
    // recorded the activation. The callback's show request is idempotent with that default.
    false
}

/// Run the native Rune desktop shell until the user exits.
pub fn run_desktop<H: DesktopCommandHandler>(handler: H) -> Result<(), String> {
    // FloatBean has no deep-link or file-open command surface. Registering an empty allowlist
    // keeps arbitrary launch arguments from being interpreted as work while still allowing every
    // duplicate launch to use the single-instance reopen path.
    rune::url_schemes(std::iter::empty::<&str>());
    if matches!(
        single_instance_outcome(rune::single_instance(H::APPLICATION_ID)),
        SingleInstanceOutcome::Forwarded
    ) {
        // Rune's Windows adapter forwards the launch over its per-user named pipe. Linux uses a
        // user-scoped socket and other targets keep their existing fallback semantics. The
        // primary process handles the forwarded launch on its UI thread via `on_reopen` below.
        return Ok(());
    }

    let translation = handler.translation_available();
    let capture_surface_bridge = handler.capture_surface_bridge();
    #[cfg(all(windows, target_env = "msvc"))]
    rune::set_app_icon_resource(1);
    let mut spec = AppSpec::without_init("浮豆", (520.0, 660.0), desktop_view::<H>);
    spec.min_size = Some((480., 320.));
    spec.poll = Some(desktop_poll::<H>);
    spec.on_key = Some(desktop_on_key::<H>);
    let mut initial = DesktopAppState::new(handler);
    let before_menu = initial.handler.before_tray_menu();
    initial.visible = false;
    let mut app = App::new(spec)
        .titlebar(rune::Titlebar::new(36.))
        .on_reopen(desktop_on_reopen::<H>)
        .with_state(initial)
        .windowless();
    let editor_handle = app.overlay(
        OverlaySpec::new("floatbean-editor", (900.0, 680.0), editor_overlay_view)
            .options(rune::OverlayOptions {
                keys: rune::KeyPolicy::OnDemand,
                ..Default::default()
            })
            .on_key(crate::editor::editor_key)
            .interactive(true),
        EditorSnapshot::new(640, 480, fb_core::Revision::new(0)),
    );
    let pin = app.overlay(
        OverlaySpec::new(
            "floatbean-translation-pin",
            crate::theme::PIN_WINDOW_SIZE,
            crate::translation::pin_view,
        )
        .interactive(true),
        crate::translation::Pin::default(),
    );
    let handle = app.handle();
    let close = handle.clone();
    let monitor_handle = handle.clone();
    let sticker_handles = [
        "floatbean-sticker-1",
        "floatbean-sticker-2",
        "floatbean-sticker-3",
        "floatbean-sticker-4",
        "floatbean-sticker-5",
    ]
    .into_iter()
    .map(|name| {
        app.overlay(
            OverlaySpec::new(name, (100.0, 100.0), sticker::view).interactive(true),
            sticker::View::default(),
        )
    })
    .collect::<Vec<_>>();
    handle.update(move |state, _| {
        state.panel.pin = Some(pin);
        state.panel.close_pin = Some(Arc::new(move || close.update(|s, _| s.panel.unpin())));
        state.stickers = Board::new(sticker_handles);
        state.island_host = Some(monitor_handle);
        state.session_changed(H::session_unlocked());
        state.environment_changed(H::island_environment());
        state.attach_editor(RuneEditorSurface::new(
            editor_handle,
            EditorSnapshot::new(640, 480, fb_core::Revision::new(0)),
        ));
    });
    if let Some(bridge) = capture_surface_bridge {
        let bridge_wake_handle = handle.clone();
        let visibility_handle = handle.clone();
        *bridge.main_visible.lock().unwrap() =
            Some(Arc::new(move || visibility_handle.is_visible()));
        handle.update(move |state, _| {
            bridge.set_waker(Arc::new(move || {
                bridge_wake_handle.update(|_, tx| tx.request_poll())
            }));
            state.attach_surface_bridge(bridge);
        });
    }
    let wake_handle = handle.clone();
    let show_handle = handle.clone();
    let hide_handle = handle.clone();
    handle.update(move |state, _| {
        state.set_waker(Arc::new(move || {
            wake_handle.update(|_, tx| tx.request_poll())
        }));
        state.set_show_callback(Arc::new(move || show_handle.open()));
        state.set_hide_callback(Arc::new(move || hide_handle.hide()));
    });
    let shortcut_monitor_stop = Arc::new(AtomicBool::new(false));
    let shortcut_monitor = {
        let stop = Arc::clone(&shortcut_monitor_stop);
        let monitor_handle = handle.clone();
        thread::Builder::new()
            .name("floatbean-shortcut-monitor".to_owned())
            .spawn(move || {
                let mut previous = None;
                while !stop.load(Ordering::Relaxed) {
                    let unlocked = H::session_unlocked();
                    let env = if unlocked {
                        H::island_environment()
                    } else {
                        None
                    };
                    let observation = (unlocked, env);
                    if previous.as_ref() != Some(&observation) {
                        previous = Some(observation.clone());
                        let (_, env) = observation;
                        monitor_handle.update(move |state, tx| {
                            if !unlocked {
                                state.session_changed(false);
                            }
                            state.environment_changed(env);
                            if unlocked {
                                state.session_changed(true);
                            }
                            tx.request_poll();
                        });
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            })
            .ok()
    };
    let tray = match Tray::new(tray_spec(H::APPLICATION_ID, translation), {
        let handle = handle.clone();
        move |event| match event {
            TrayEvent::MenuOpened => {
                if let Some(remember) = &before_menu {
                    remember();
                }
            }
            TrayEvent::Activate { token } => {
                let activate = handle.clone();
                handle.update(move |state, _| {
                    if state.locked || !state.hidden.is_empty() {
                        return;
                    }
                    if let Some(token) = token {
                        activate.activate(token);
                        state.mark_visible();
                        state.shell.open_editor();
                    } else {
                        state.restore();
                    }
                });
            }
            TrayEvent::Menu(id) => match id.as_str() {
                "settings" => handle.update(|state, _| state.open_preferences()),
                "overview" => handle.update(|state, tx| {
                    state.activate_island();
                    tx.request_poll();
                }),
                "pause" => handle
                    .update(|state, _| state.handler.monitor_action(crate::MonitorAction::Pause)),
                "translation-result" if translation => {
                    handle.update(|state, _| state.view_result())
                }
                "toggle-island" => enqueue_tray_action(&handle, ShellAction::ToggleIsland),
                "translate-selection" => {
                    enqueue_tray_action(&handle, ShellAction::TranslateSelection)
                }
                "capture-region" => enqueue_tray_action(&handle, ShellAction::CaptureRegion),
                "capture-translation" => {
                    enqueue_tray_action(&handle, ShellAction::CaptureTranslation)
                }
                "show" => handle.update(|state, _| state.restore()),
                "restore-stickers" => handle.update(|state, _| {
                    if !state.locked && state.hidden.is_empty() {
                        state.stickers.restore()
                    }
                }),
                "exit" => handle.update(|state, tx| {
                    if state.handler.confirm_discard(
                        true,
                        state
                            .editor_snapshot()
                            .is_some_and(EditorSnapshot::has_draft),
                    ) && state.handler.confirm_sticker_exit(state.stickers.count())
                    {
                        state.stickers.lock();
                        state.handler.session_locked();
                        tx.quit();
                    }
                }),
                _ => {}
            },
            _ => {}
        }
    }) {
        Ok(tray) => Some(tray),
        Err(error) => {
            eprintln!("floatbean: tray unavailable: {error}");
            handle.update(|state, _| {
                state.status = "托盘不可用，已保留主窗口和快捷键".into();
                state.restore();
            });
            None
        }
    };

    let result = app.try_run();
    shortcut_monitor_stop.store(true, Ordering::Relaxed);
    if let Some(monitor) = shortcut_monitor {
        let _ = monitor.join();
    }
    drop(tray);
    result
}

#[doc(hidden)]
pub fn snap_surface_fixture(kind: &str) {
    struct FixtureHandler;
    impl DesktopCommandHandler for FixtureHandler {
        fn dispatch(&mut self, _: ShellAction) -> String {
            String::new()
        }
        fn poll(&mut self) -> Option<String> {
            None
        }
        fn translation_directions(&self) -> [bool; 2] {
            [true, true]
        }
        fn translation_available(&self) -> bool {
            true
        }
    }
    match kind {
        "standalone" => rune::run(AppSpec::new(
            "独立翻译预览",
            (500., 400.),
            || {
                let mut s = DesktopAppState::new(FixtureHandler);
                s.panel.receive(crate::TranslationReply {
                    input: crate::TranslationInput {
                        id: 0,
                        text: "The request timed out. Please try again later.".into(),
                        target: fb_core::SelectionLanguage::Chinese,
                    },
                    output: Some("请求超时，请稍后重试。".into()),
                });
                s.panel.open = true;
                s
            },
            desktop_view::<FixtureHandler>,
        )),
        "standalone-protected" => rune::run(AppSpec::new(
            "受保护选区兜底预览",
            (500., 380.),
            || {
                let mut s = DesktopAppState::new(FixtureHandler);
                s.panel.clear();
                s.panel.message = "受保护输入框无法读取，请手动粘贴或框选";
                s.panel.open = true;
                s
            },
            desktop_view::<FixtureHandler>,
        )),
        "failure" => rune::run(AppSpec::new(
            "取景失败预览",
            (480., 320.),
            || {
                let mut s = DesktopAppState::new(FixtureHandler);
                s.capture_failure = Some(CaptureFailure {
                    action: ShellAction::CaptureRegion,
                    message: "取景超时或目标窗口受内容保护。".into(),
                });
                s
            },
            desktop_view::<FixtureHandler>,
        )),
        "pin" => rune::run(AppSpec::new(
            "钉住译文预览",
            crate::theme::PIN_WINDOW_SIZE,
            || {
                crate::translation::Pin::preview(
                    "请求超时，请稍后重试。如果问题持续出现，请检查本地代理或服务日志。",
                    true,
                )
            },
            crate::translation::pin_view,
        )),
        "sticker" => rune::run(AppSpec::new(
            "桌面贴图预览",
            (420., 220.),
            || crate::sticker::View::preview(420, 220, true),
            crate::sticker::view,
        )),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeHandler {
        fallback: Option<&'static str>,
        return_to_editing: bool,
        actions: Vec<ShellAction>,
        editor_commands: Vec<EditorCommand>,
        polls: u32,
    }

    #[test]
    fn unreadable_selection_opens_an_empty_manual_form() {
        let mut state = DesktopAppState::new(FakeHandler {
            fallback: Some("无法获取此区域，请手动输入或框选"),
            ..Default::default()
        });
        state.hide();
        state.panel.edit.text = "previous".into();
        state.enqueue(ShellAction::TranslateSelection);
        state.drain_commands();
        assert!(state.is_visible() && state.panel.open);
        assert!(state.panel.edit.text.is_empty());
        assert!(!state.selection_pending);
        assert!(state.panel.message.contains("手动输入"));
    }

    impl DesktopCommandHandler for FakeHandler {
        fn take_selection_fallback(&mut self) -> Option<&'static str> {
            self.fallback.take()
        }
        fn confirm_discard(&self, _: bool, _: bool) -> bool {
            !self.return_to_editing
        }
        fn dispatch(&mut self, action: ShellAction) -> String {
            self.actions.push(action);
            format!("handled:{action:?}")
        }

        fn poll(&mut self) -> Option<String> {
            self.polls += 1;
            None
        }

        fn dispatch_editor(&mut self, command: EditorCommand) -> DesktopDispatch {
            self.editor_commands.push(command);
            DesktopDispatch {
                status: "编辑器已更新".to_owned(),
                committed: true,
            }
        }
    }

    #[test]
    fn monitor_hover_obeys_both_deadlines_and_reentry_cancels_dismissal() {
        use crate::MonitorAction::Hover;
        let mut s = DesktopAppState::new(FakeHandler::default());
        let mut tx = Tx::default();
        let (_, handle) = rune::OverlayHandle::<IslandOverlayState>::pending();
        let mut surface =
            RuneIslandSurface::new(handle, IslandPlacement::new(1, RectPx::new(0, 0, 460, 92)));
        surface.show();
        s.attach_island(surface);
        let t = std::time::Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        s.monitor_event(1, Hover(true), t, &mut tx);
        for (ms, expanded) in [(299, false), (300, true)] {
            s.tick_islands(at(ms), &mut tx);
            assert_eq!(s.islands.windows[0].motion.expanded(), expanded);
        }
        s.monitor_event(1, Hover(false), at(320), &mut tx);
        s.monitor_event(1, Hover(true), at(769), &mut tx);
        s.tick_islands(at(770), &mut tx);
        assert!(s.islands.windows[0].motion.expanded());
        s.monitor_event(1, Hover(false), at(800), &mut tx);
        for (ms, expanded) in [(1249, true), (1250, false)] {
            s.tick_islands(at(ms), &mut tx);
            assert_eq!(s.islands.windows[0].motion.expanded(), expanded);
        }
    }

    #[test]
    fn translation_card_can_switch_retry_pin_and_close_without_leaking_to_status() {
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.panel.receive(crate::TranslationReply {
            input: crate::TranslationInput {
                id: 0,
                text: "Hello".into(),
                target: fb_core::SelectionLanguage::Chinese,
            },
            output: Some("秘密译文".into()),
        });
        assert!(!state.panel.open);
        assert!(!state.status().contains("秘密译文"));
        state.panel.open = true;
        let mut rt = rune::Runtime::new(
            state,
            desktop_view::<FakeHandler>,
            (480., 320.),
            rune::Env::new(false, 1.),
        );
        rt.frame(0.);
        for key in [
            "card-copy",
            "card-pin",
            "card-close",
            "card-input",
            "card-output",
            "card-submit",
        ] {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            assert!(x < 480. && y < 320., "clipped {key}");
        }
        for key in ["card-direction", "card-close"] {
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.016);
            assert!(rt.state.panel.output().is_none());
        }
        assert!(rt.state.panel.edit.text.is_empty());
        assert!(!rt.state.panel.open);
    }
    #[test]
    fn shell_reduces_queued_actions_through_the_handler() {
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.enqueue(ShellAction::ToggleIsland);
        assert!(state.drain_commands());
        assert_eq!(state.status(), "handled:ToggleIsland");
        assert_eq!(state.handler.actions, [ShellAction::ToggleIsland]);
        assert_eq!(state.handler.polls, 1);
    }

    #[test]
    fn failed_dispatch_does_not_toggle_island_surface() {
        #[derive(Default)]
        struct Failing;
        impl DesktopCommandHandler for Failing {
            fn dispatch(&mut self, _action: ShellAction) -> String {
                "failed".to_owned()
            }
            fn dispatch_with_effect(&mut self, action: ShellAction) -> DesktopDispatch {
                DesktopDispatch {
                    status: self.dispatch(action),
                    committed: false,
                }
            }
            fn poll(&mut self) -> Option<String> {
                None
            }
        }
        let (_, handle) = rune::OverlayHandle::<IslandOverlayState>::pending();
        let mut state = DesktopAppState::new(Failing);
        state.attach_island(RuneIslandSurface::new(
            handle,
            IslandPlacement::new(1, RectPx::new(0, 0, 460, 92)),
        ));
        state.enqueue(ShellAction::ToggleIsland);
        state.drain_commands();
        assert!(!state.island_visible());
    }

    #[test]
    fn shell_view_contains_product_actions() {
        let state = DesktopAppState::new(FakeHandler::default());
        let mut runtime = rune::Runtime::new(
            state,
            desktop_view::<FakeHandler>,
            (480.0, 320.0),
            rune::Env::new(false, 1.0),
        );
        runtime.frame(0.0);
        assert!(runtime.find("translate-selection").is_some());
        assert!(runtime.find("capture-translation").is_some());
        assert!(runtime.find("open-editor").is_some());
    }

    #[test]
    fn desktop_bridge_waits_for_presentation_and_keeps_a_committed_copy_across_capture() {
        struct Image;
        impl StickerSource for Image {
            fn extent(&self) -> (u32, u32) {
                (1, 1)
            }
            fn rgba(&self) -> &[u8] {
                &[1, 2, 3, 255]
            }
            fn export(&self, _: Option<std::path::PathBuf>, _: Arc<AtomicBool>) -> String {
                unreachable!()
            }
        }
        let bridge = DesktopSurfaceBridge::new();
        let (signal, wake) = mpsc::channel();
        bridge.set_waker(Arc::new(move || {
            let _ = signal.send(());
        }));
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.stickers = Board::new(vec![rune::OverlayHandle::pending().1]);
        state.attach_surface_bridge(bridge.clone());
        let worker = bridge.clone();
        let join = thread::spawn(move || {
            worker.present_sticker(Arc::new(Image), Arc::new(AtomicBool::new(true)))
        });
        wake.recv_timeout(Duration::from_secs(2)).unwrap();
        state.drain_commands();
        assert!(!join.is_finished());
        assert!(state.stickers.export(1, None).is_none());
        bridge.sticker_event(Event::Presented(1, true));
        state.drain_commands();
        assert_eq!(join.join().unwrap(), Some(1));
        assert!(state.stickers.export(1, None).is_some());
        state.session_changed(false);
        state.session_changed(true);
        state.stickers.resume_after_capture();
        assert!(state.stickers.export(1, None).is_none());
        state.stickers.restore();
        assert!(state.stickers.export(1, None).is_some());
        bridge.sticker_event(Event::Close(1));
        state.drain_commands();
        assert_eq!(state.stickers.count(), 0);
    }

    #[test]
    fn lock_drops_private_ui_and_unlock_requires_explicit_restore() {
        let (_, handle) = rune::OverlayHandle::<EditorSnapshot>::pending();
        let mut state = DesktopAppState::new(FakeHandler::default());
        let mut snapshot = EditorSnapshot::new(1, 1, fb_core::Revision::new(2));
        snapshot.set_screenshot_available(true);
        snapshot.set_preview_pixels(vec![10, 20, 30, 255]);
        snapshot.set_translation("private");
        state.attach_editor(RuneEditorSurface::new(handle, snapshot));
        state.show_editor();
        state.session_changed(false);
        assert!(!state.editor_visible());
        assert!(state.editor_snapshot().unwrap().preview_pixels().is_empty());
        state.session_changed(true);
        assert!(!state.editor_visible());
        assert!(state.editor_snapshot().unwrap().translation().is_none());
    }

    #[test]
    fn only_the_owning_capture_can_restore_a_previously_visible_surface() {
        let mut state = DesktopAppState::new(FakeHandler::default());
        let request = |id, visible| DesktopSurfaceRequest {
            capture: fb_core::CaptureId::new(id),
            surface: DesktopSurface::MainWindow,
            visible,
            reply: mpsc::sync_channel(1).0,
        };
        state.apply_surface_request(request(2, false));
        state.apply_surface_request(request(1, true));
        assert!(!state.is_visible());
        state.apply_surface_request(request(2, true));
        assert!(state.is_visible());
        state.hide();
        state.apply_surface_request(request(3, false));
        state.apply_surface_request(request(3, true));
        assert!(!state.is_visible());
        state.restore();
        state.apply_surface_request(request(4, false));
        state.session_changed(false);
        state.session_changed(true);
        state.apply_surface_request(request(4, true));
        assert!(
            !state.is_visible(),
            "late restore must respect session lock"
        );
    }

    #[test]
    fn declining_discard_preserves_the_editor_and_does_not_send_cancel() {
        let (_, handle) = rune::OverlayHandle::<EditorSnapshot>::pending();
        let mut state = DesktopAppState::new(FakeHandler {
            return_to_editing: true,
            ..Default::default()
        });
        let mut snapshot = EditorSnapshot::new(1, 1, fb_core::Revision::new(2));
        snapshot.set_screenshot_available(true);
        snapshot.set_preview_pixels(vec![1, 2, 3, 255]);
        state.attach_editor(RuneEditorSurface::new(handle, snapshot));
        state.show_editor();
        state.close_editor();
        assert!(state.editor_visible());
        assert_eq!(
            state.editor_snapshot().unwrap().preview_pixels(),
            &[1, 2, 3, 255]
        );
        assert!(state.handler.editor_commands.is_empty());
    }

    #[test]
    fn cancel_drops_the_ui_copy_of_pixels_and_private_text() {
        let (_, handle) = rune::OverlayHandle::<EditorSnapshot>::pending();
        let mut state = DesktopAppState::new(FakeHandler::default());
        let mut snapshot = EditorSnapshot::new(1, 1, fb_core::Revision::new(2));
        snapshot.set_screenshot_available(true);
        snapshot.set_preview_pixels(vec![1, 2, 3, 255]);
        snapshot.set_translation("private");
        snapshot.set_text_input("private");
        state.attach_editor(RuneEditorSurface::new(handle, snapshot));
        state.show_editor();
        state.close_editor();
        let cleared = state.editor_snapshot().unwrap();
        assert!(cleared.preview_pixels().is_empty());
        assert!(cleared.translation().is_none());
        assert!(cleared.text_input().is_empty());
        assert!(cleared.take_commands().is_empty());
    }

    #[test]
    fn editor_cancel_closes_only_editor_surface_and_dispatches_public_command() {
        let (_, handle) = rune::OverlayHandle::<EditorSnapshot>::pending();
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.attach_editor(RuneEditorSurface::new(
            handle,
            EditorSnapshot::new(640, 480, fb_core::Revision::new(2)),
        ));
        state.show_editor();
        assert!(state.editor_visible());
        state.close_editor();
        assert!(!state.editor_visible());
        assert!(state.is_visible());
        assert_eq!(state.handler.editor_commands, [EditorCommand::Cancel]);
    }

    #[test]
    fn stickers_wait_for_editor_exit_and_lock_cancels_restoration() {
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.attach_editor(RuneEditorSurface::new(
            rune::OverlayHandle::pending().1,
            EditorSnapshot::new(100, 100, fb_core::Revision::new(1)),
        ));
        state.show_editor();
        state.resume_stickers = true;
        state.resume_stickers_if_idle();
        assert!(state.resume_stickers);
        state.close_editor();
        assert!(!state.resume_stickers);
        state.resume_stickers = true;
        state.session_changed(false);
        assert!(!state.resume_stickers);
    }

    #[test]
    fn saving_never_closes_the_editor_even_on_success() {
        #[derive(Default)]
        struct SubmitHandler {
            next_status: Option<String>,
        }
        impl DesktopCommandHandler for SubmitHandler {
            fn dispatch(&mut self, _action: ShellAction) -> String {
                String::new()
            }
            fn poll(&mut self) -> Option<String> {
                self.next_status.take()
            }
            fn dispatch_editor(&mut self, _command: EditorCommand) -> DesktopDispatch {
                DesktopDispatch {
                    status: "正在更新截图编辑器".to_owned(),
                    committed: false,
                }
            }
        }

        let (_, handle) = rune::OverlayHandle::<EditorSnapshot>::pending();
        let mut state = DesktopAppState::new(SubmitHandler::default());
        state.attach_editor(RuneEditorSurface::new(
            handle,
            EditorSnapshot::new(640, 480, fb_core::Revision::new(2)),
        ));
        state.show_editor();
        state
            .editor
            .as_ref()
            .unwrap()
            .snapshot()
            .queue_command(EditorCommand::SubmitPng);
        state.drain_commands();
        assert!(state.editor_visible());

        state.handler.next_status = Some("PNG 保存失败：Io(\"denied\")".to_owned());
        state.drain_commands();
        assert!(state.editor_visible());

        state.show_editor();
        state
            .editor
            .as_ref()
            .unwrap()
            .snapshot()
            .queue_command(EditorCommand::SubmitPng);
        state.drain_commands();
        state.handler.next_status = Some("PNG 已保存".to_owned());
        state.drain_commands();
        assert!(state.editor_visible());
    }

    #[test]
    fn island_capture_failure_opens_hidden_shell_and_retry_preserves_action() {
        for extract in [false, true] {
            let mut s = DesktopAppState::new(FakeHandler::default());
            let (_, handle) = rune::OverlayHandle::<IslandOverlayState>::pending();
            let mut surface =
                RuneIslandSurface::new(handle, IslandPlacement::new(1, RectPx::new(0, 0, 460, 92)));
            surface.show();
            s.attach_island(surface);
            s.hide();
            s.monitor_event(
                1,
                crate::MonitorAction::Capture(extract),
                std::time::Instant::now(),
                &mut Tx::default(),
            );
            s.drain_commands();
            let action = if extract {
                ShellAction::CaptureTranslation
            } else {
                ShellAction::CaptureRegion
            };
            assert_eq!(s.handler.actions, [action]);
            s.report_capture_failure(CaptureFailure {
                action,
                message: "截图超时".into(),
            });
            assert!(s.is_visible());
            let mut rt = rune::Runtime::new(
                s,
                desktop_view::<FakeHandler>,
                (480., 320.),
                rune::Env::new(false, 1.),
            );
            rt.frame(0.);
            let (x, y) = rt.find("capture-retry").unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.016);
            rt.state.drain_commands();
            assert_eq!(rt.state.handler.actions, [action, action]);
            assert!(rt.state.capture_failure.is_none());
            assert!(!rt.state.is_visible());
        }
    }

    #[test]
    fn retry_preserves_a_shell_that_was_already_visible() {
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.restore();
        let action = ShellAction::CaptureRegion;
        state.report_capture_failure(CaptureFailure {
            action,
            message: "超时".into(),
        });
        state.enqueue(action);
        state.drain_commands();
        assert!(state.is_visible());
        assert!(state.capture_failure.is_none());
    }

    #[test]
    fn shell_applies_backpressure_to_pending_commands() {
        let mut state = DesktopAppState::new(FakeHandler::default());
        assert!(state.enqueue(ShellAction::ToggleIsland));
        assert!(state.enqueue(ShellAction::CaptureRegion));
        assert!(!state.enqueue(ShellAction::CaptureTranslation));
        assert_eq!(state.status(), "操作繁忙，请稍后再试");
        assert!(state.capture_failure.is_some());
        state.session_changed(false);
        assert!(state.capture_failure.is_none());
        assert!(!state.is_visible());
    }

    #[test]
    fn toggle_action_drives_the_attached_rune_island_surface() {
        let (_, handle) = rune::OverlayHandle::<IslandOverlayState>::pending();
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.attach_island(RuneIslandSurface::new(
            handle,
            IslandPlacement::new(1, RectPx::new(0, 0, 460, 92)),
        ));

        assert!(state.enqueue(ShellAction::ToggleIsland));
        assert!(state.drain_commands());
        assert!(state.island_visible());
        assert!(state.enqueue(ShellAction::ToggleIsland));
        assert!(state.drain_commands());
        assert!(!state.island_visible());
    }

    #[test]
    fn tray_restore_reveals_and_focuses_the_shell() {
        let shown = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let shown_counter = std::sync::Arc::clone(&shown);
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.set_show_callback(std::sync::Arc::new(move || {
            shown_counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }));

        state.hide();
        assert!(!state.is_visible());
        state.restore();

        assert!(state.is_visible());
        assert!(state.shell.has_focus());
        assert_eq!(shown.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn shortcut_failure_is_visible_and_preserves_tray_fallback_message() {
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.report_shortcut_error("Alt+Shift+T is already occupied");
        assert_eq!(
            state.status(),
            "快捷键不可用，请从托盘执行：Alt+Shift+T is already occupied"
        );
    }

    #[test]
    fn a_secondary_launch_is_forwarded_and_can_exit_successfully() {
        assert_eq!(
            single_instance_outcome(false),
            SingleInstanceOutcome::Forwarded
        );
        assert_eq!(
            single_instance_outcome(true),
            SingleInstanceOutcome::Primary
        );
    }

    #[test]
    fn instance_reopen_restores_shell_and_requests_native_visibility() {
        let shown = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let shown_counter = std::sync::Arc::clone(&shown);
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.set_show_callback(std::sync::Arc::new(move || {
            shown_counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }));
        state.hide();

        reopen_state(&mut state);

        assert!(state.is_visible());
        assert!(state.shell.has_focus());
        assert_eq!(shown.load(std::sync::atomic::Ordering::Relaxed), 1);
    }
    #[test]
    fn capture_surface_bridge_round_trips_worker_request_on_ui_thread() {
        let bridge = DesktopSurfaceBridge::new();
        let worker_bridge = bridge.clone();
        let worker = std::thread::spawn(move || {
            worker_bridge
                .request(DesktopSurface::Editor, false)
                .expect("UI should acknowledge editor hide");
        });
        let request = loop {
            if let Some(request) = bridge.take_requests().pop() {
                break request;
            }
            std::thread::yield_now();
        };
        assert_eq!(request.surface(), DesktopSurface::Editor);
        assert!(!request.visible());
        request.respond(Ok(()));
        worker
            .join()
            .expect("capture worker should receive acknowledgement");
    }
}
