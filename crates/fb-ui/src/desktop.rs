//! Rune-backed desktop shell.
//!
//! The shell owns the event loop, tray, shortcuts and the shared window for settings,
//! translation and prompts. The screenshot editor has its own overlay.

use crate::sticker::{self, Board, Event, StickerExport};
use rune::{AppHandle, OverlaySpec, Tx};
use std::fmt::Display;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(test)]
use fb_core::RectPx;
use fb_core::{DisplayInfo, IslandPlacement, PlacementResolver};
mod islands;
pub use islands::IslandEnvironment;

use crate::{
    EditorCommand, EditorSnapshot, EscapeOutcome, IslandOverlayState, IslandSurface,
    RuneEditorSurface, RuneIslandSurface, ShellAction, ShellState,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DesktopConfirm {
    ExitStickers {
        count: usize,
    },
    ReplaceStickerPng {
        id: u64,
        path: std::path::PathBuf,
    },
    InstallUpdate {
        unsaved_editor: bool,
        stickers: usize,
    },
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
    fn cursor_position() -> Option<(i32, i32)> {
        None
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
    fn export_sticker(&mut self, _: StickerExport) -> bool {
        false
    }
    fn has_unsaved_editor(&self) -> bool {
        false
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
    fn output_in_flight(&self) -> bool {
        false
    }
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
    fn update_status(&self) -> fb_core::UpdateStatus {
        fb_core::UpdateStatus::Idle
    }
    fn take_update_status(&mut self) -> Option<fb_core::UpdateStatus> {
        None
    }
    fn dispatch_update(&mut self, _action: fb_core::UpdateAction) {}
    fn take_update_exit_requested(&mut self) -> bool {
        false
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopDispatch {
    pub status: String,
    pub committed: bool,
}

type VisibilityProbe = Arc<dyn Fn() -> bool + Send + Sync>;
pub type DesktopWake = Arc<dyn Fn() + Send + Sync + 'static>;

mod surface;
#[cfg(test)]
mod tests;
mod tray;
mod views;

pub use surface::{DesktopSurface, DesktopSurfaceBridge, DesktopSurfaceRequest};
pub use tray::run_desktop;
pub use views::snap_surface_fixture;
#[cfg(test)]
pub(crate) use views::{desktop_on_key, desktop_view};

/// Mutable Rune state. The product handler is deliberately kept behind this UI-owned state so
/// tray and shortcut callbacks always enqueue work on the Rune thread.
pub struct DesktopAppState<H: DesktopCommandHandler> {
    islands: islands::Islands,
    island_host: Option<AppHandle<Self>>,
    pub(crate) preferences: crate::preferences::PreferencesUi,
    applied_font: Option<Option<String>>,
    panel: crate::translation::Panel,
    selection_pending: bool,
    stickers: Board,
    resume_stickers: bool,
    resume_main_window: bool,
    resume_islands: bool,
    handler: H,
    hidden: std::collections::BTreeMap<DesktopSurface, (fb_core::CaptureId, bool)>,
    locked: bool,
    pending: std::collections::VecDeque<ShellAction>,
    capture_failure: Option<CaptureFailure>,
    pub(crate) confirm: Option<DesktopConfirm>,
    status: String,
    shell: ShellState,
    editor: Option<RuneEditorSurface>,
    visible: bool,
    quit_requested: bool,
    command_wake: Option<DesktopWake>,
    show_callback: Option<DesktopWake>,
    hide_callback: Option<DesktopWake>,
    capture_hide_callback: Option<DesktopWake>,
    surface_bridge: Option<DesktopSurfaceBridge>,
}

impl<H: DesktopCommandHandler> DesktopAppState<H> {
    pub fn new(mut handler: H) -> Self {
        let (prefs, notice) = handler.start_preferences();
        let mut preferences = crate::preferences::PreferencesUi::new(prefs);
        preferences.translation_enabled = handler.translation_available();
        preferences.notice = notice;
        preferences.update = handler.update_status();
        Self {
            preferences,
            applied_font: None,
            handler,
            panel: Default::default(),
            selection_pending: false,
            stickers: Board::default(),
            resume_stickers: false,
            resume_main_window: false,
            resume_islands: false,
            islands: Default::default(),
            island_host: None,
            hidden: Default::default(),
            locked: false,
            pending: std::collections::VecDeque::new(),
            capture_failure: None,
            confirm: None,
            status: "浮豆已启动，等待快捷键或托盘命令".to_owned(),
            shell: ShellState::default(),
            editor: None,
            visible: false,
            quit_requested: false,
            command_wake: None,
            show_callback: None,
            hide_callback: None,
            capture_hide_callback: None,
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

    pub(crate) fn sync_interface_font(&mut self, tx: &mut Tx) {
        let desired = self.preferences.value.general.interface_font.clone();
        if self.applied_font.as_ref() != Some(&desired) {
            crate::preferences::apply_interface_font(desired.as_deref(), tx);
            self.applied_font = Some(desired);
        }
    }

    pub(crate) fn dispatch_update(&mut self, action: fb_core::UpdateAction) {
        self.handler.dispatch_update(action);
        self.preferences.update = self.handler.update_status();
    }

    pub(crate) fn request_update_install(&mut self) {
        let unsaved_editor = self.editor_visible() && self.editor_needs_discard_confirm();
        let stickers = self.stickers.count();
        if unsaved_editor || stickers > 0 {
            self.open_confirm(DesktopConfirm::InstallUpdate {
                unsaved_editor,
                stickers,
            });
            return;
        }
        self.dispatch_update(fb_core::UpdateAction::Install);
    }

    pub(crate) fn open_update_check(&mut self, tx: &mut Tx) {
        if !self.can_activate_main() || self.confirm.is_some() {
            return;
        }
        self.capture_failure = None;
        self.restore();
        while self.preferences.back() {}
        tx.scroll_into_view("update-card");
        if matches!(
            self.preferences.update,
            fb_core::UpdateStatus::Idle
                | fb_core::UpdateStatus::UpToDate { .. }
                | fb_core::UpdateStatus::Failed { release: None, .. }
        ) {
            self.dispatch_update(fb_core::UpdateAction::Check { silent: false });
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    fn has_main_content(&self) -> bool {
        self.preferences.open
            || self.panel.open
            || self.confirm.is_some()
            || self.capture_failure.is_some()
    }

    fn can_activate_main(&self) -> bool {
        !self.locked && self.hidden.is_empty() && !self.editor_visible()
    }

    fn main_on_screen(&self) -> bool {
        self.visible
            && self
                .surface_bridge
                .as_ref()
                .and_then(|bridge| bridge.main_visible.lock().unwrap().clone())
                .is_none_or(|visible| visible())
    }

    // A tray activation token and an ordinary reopen must select the same
    // content before the host makes the window visible. Keep prompts on top.
    fn prepare_activation(&mut self) -> bool {
        if !self.can_activate_main() {
            return false;
        }
        if self.confirm.is_none() && self.capture_failure.is_none() {
            if !self.preferences.open {
                self.handler.overlay_focus(OverlayFocus::Remember);
                while self.preferences.back() {}
            }
            self.panel.open = false;
            self.preferences.open = true;
        }
        self.resume_main_window = false;
        self.shell.open_editor();
        self.visible = true;
        true
    }

    /// Hide the app and clear keyboard focus before returning Esc to the foreground app.
    pub fn hide(&mut self) {
        self.hide_main_window(false);
    }

    fn hide_main_window(&mut self, for_capture: bool) {
        let callback = if for_capture && self.visible {
            self.capture_hide_callback
                .as_ref()
                .or(self.hide_callback.as_ref())
        } else {
            self.hide_callback.as_ref()
        };
        self.visible = false;
        self.shell.blur();
        if let Some(callback) = callback {
            callback();
        }
    }

    /// Open the main window at settings, preserving any pending prompt.
    pub fn restore(&mut self) {
        if self.prepare_activation() {
            self.show_main_window();
        }
    }

    fn reveal_card(&mut self) {
        if self.locked || !self.hidden.is_empty() {
            return;
        }
        self.shell.open_editor();
        self.show_main_window();
    }

    fn show_main_window(&mut self) {
        // A capture can invalidate the translation that originally occupied
        // this window. A deferred restore must never open an empty window.
        if !self.has_main_content() {
            return;
        }
        self.visible = true;
        if let Some(callback) = self.show_callback.as_ref() {
            callback();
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
                        DesktopSurface::MainWindow => {
                            if self.editor_visible() {
                                // Keep the main window hidden until the fullscreen editor closes
                                // so committing the first annotation never steals focus or flashes.
                                self.resume_main_window = true;
                            } else {
                                self.show_main_window();
                            }
                        }
                        DesktopSurface::Island => {
                            if self.editor_visible()
                                && self.preferences.value.island.hide_during_capture
                            {
                                self.resume_islands = true;
                            }
                        }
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
                if self.editor_visible() && self.preferences.value.island.hide_during_capture {
                    self.resume_islands = true;
                } else {
                    self.reconcile_islands();
                }
            }
            request.respond(Ok(()));
            return;
        }
        if self.locked {
            request.respond(Err("会话已锁定".into()));
            return;
        }
        // A system close or a queued hide may have already hidden the host.
        // Only remember a window that was actually on screen before capture.
        let main_visible = surface == DesktopSurface::MainWindow && self.main_on_screen();
        if main_visible
            && views::showing_preferences(self)
            && !self.preferences.value.capture.hide_windows_during_capture
        {
            // Keep the capture barrier, but never reopen or focus a window we left visible.
            self.hidden.insert(surface, (request.capture, false));
            request.include_settings();
            return;
        }
        let hide_island = self.preferences.value.island.hide_during_capture;
        let visible = match surface {
            DesktopSurface::MainWindow => main_visible,
            DesktopSurface::Island => hide_island && self.island_visible(),
            DesktopSurface::Editor => false,
            DesktopSurface::Stickers => self.stickers.count() > 0 || self.panel.pinned,
        };
        self.hidden.insert(surface, (request.capture, visible));
        match surface {
            DesktopSurface::MainWindow => {
                self.hide_main_window(true);
                request.respond(Ok(()));
            }
            DesktopSurface::Island => {
                if hide_island {
                    self.islands.hide_confirmed(request);
                } else {
                    request.respond(Ok(()));
                }
            }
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
        if !self.locked && !self.editor_visible() && self.hidden.is_empty() {
            if std::mem::take(&mut self.resume_main_window) {
                self.show_main_window();
            }
            if std::mem::take(&mut self.resume_islands) {
                self.reconcile_islands();
            }
            if std::mem::take(&mut self.resume_stickers) {
                self.stickers.resume_after_capture();
                if self.panel.pinned
                    && let Some(h) = &self.panel.pin
                {
                    h.show();
                }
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
            self.resume_main_window = false;
            self.resume_islands = false;
            self.hide();
            self.islands.suspend();
            self.preferences.open = false;
            if let Some(editor) = self.editor.as_mut() {
                editor.clear();
            }
            self.status.clear();
            self.capture_failure = None;
            self.confirm = None;
            self.selection_pending = false;
            self.panel.clear();
            self.panel.unpin();
            self.preferences.monitor = Default::default();
            for island in &self.islands.windows {
                island.update_monitor(Default::default());
            }
            self.stickers.lock();
            if let Some(bridge) = &self.surface_bridge {
                bridge.clear_stickers();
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
        let events = bridge.take_sticker_events();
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
                    if let Some(path) = path {
                        if path.try_exists().unwrap_or(false) {
                            self.open_confirm(DesktopConfirm::ReplaceStickerPng { id, path });
                        } else if let Some(export) = self.stickers.export(id, Some(path), false)
                            && !self.handler.export_sticker(export)
                        {
                            self.apply_status("贴图输出繁忙，请重试".into());
                        }
                    } else if let Some(export) = self.stickers.export(id, None, false)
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

    fn editor_needs_discard_confirm(&self) -> bool {
        self.handler.has_unsaved_editor()
            || self
                .editor_snapshot()
                .is_some_and(EditorSnapshot::needs_discard_confirm)
    }

    fn close_editor_now(&mut self) {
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

    /// Close only the editor surface. When unsaved edits exist, open the self-drawn discard
    /// confirmation modal inside the editor overlay instead of a native OS window.
    pub fn close_editor(&mut self) {
        if self.editor_needs_discard_confirm() {
            if let Some(editor) = self.editor.as_mut()
                && !self.locked
            {
                self.shell.open_editor();
                if !editor.is_visible() {
                    self.handler.overlay_focus(OverlayFocus::Remember);
                    editor.show();
                }
                editor.prompt_discard(crate::DiscardPrompt::CloseEditor);
            }
            return;
        }
        self.close_editor_now();
    }

    fn open_confirm(&mut self, confirm: DesktopConfirm) {
        if self.locked {
            return;
        }
        self.confirm = Some(confirm);
        self.reveal_card();
    }

    pub(crate) fn dismiss_confirm(&mut self) {
        let Some(confirm) = self.confirm.take() else {
            return;
        };
        if matches!(confirm, DesktopConfirm::ReplaceStickerPng { .. }) {
            self.apply_status("已取消保存贴图".into());
        }
        if !self.has_main_content() {
            self.hide();
        }
    }

    pub(crate) fn accept_confirm(&mut self, tx: &mut Tx) {
        let Some(confirm) = self.confirm.take() else {
            return;
        };
        match confirm {
            DesktopConfirm::ExitStickers { .. } => {
                self.stickers.lock();
                self.handler.session_locked();
                tx.quit();
            }
            DesktopConfirm::InstallUpdate { .. } => {
                // Keep unsaved edits and stickers intact until the installer has been
                // verified and spawned (`take_update_exit_requested()`).
                self.dispatch_update(fb_core::UpdateAction::Install);
            }
            DesktopConfirm::ReplaceStickerPng { id, path } => {
                if let Some(export) = self.stickers.export(id, Some(path), true)
                    && !self.handler.export_sticker(export)
                {
                    self.apply_status("贴图输出繁忙，请重试".into());
                }
            }
        }
        if !self.has_main_content() {
            self.hide();
        }
    }

    pub(crate) fn request_exit(&mut self, tx: &mut Tx) {
        let sticker_count = self.stickers.count();
        if self.editor_visible() && self.editor_needs_discard_confirm() {
            if let Some(editor) = self.editor.as_mut() {
                editor.prompt_discard(crate::DiscardPrompt::ExitApp {
                    stickers: sticker_count,
                });
            }
            return;
        }
        if sticker_count > 0 {
            self.open_confirm(DesktopConfirm::ExitStickers {
                count: sticker_count,
            });
            return;
        }
        self.stickers.lock();
        self.handler.session_locked();
        tx.quit();
    }

    pub(crate) fn take_quit_requested(&mut self) -> bool {
        std::mem::take(&mut self.quit_requested)
    }

    #[cfg(test)]
    pub(crate) fn set_locked_for_test(&mut self, locked: bool) {
        self.locked = locked;
    }

    #[cfg(test)]
    pub(crate) fn handler_for_test(&self) -> &H {
        &self.handler
    }

    #[cfg(test)]
    pub(crate) fn handler_mut_for_test(&mut self) -> &mut H {
        &mut self.handler
    }

    #[cfg(test)]
    pub(crate) fn drain_commands_for_test(&mut self) -> bool {
        self.drain_commands()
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
            self.capture_failure = Some(failure);
            self.reveal_card();
        }
    }

    fn dismiss_capture_failure(&mut self) {
        if self.capture_failure.take().is_some() && !self.has_main_content() {
            self.hide();
        }
    }

    fn apply_status(&mut self, status: String) {
        self.status = status;
        if let Some(editor) = self.editor.as_mut().filter(|editor| editor.is_visible()) {
            editor.set_status(self.status.clone());
        }
    }

    fn close_translation(&mut self) {
        let deferred = self.panel.from_editor.is_some() && self.resume_main_window;
        self.selection_pending = false;
        self.islands.clear_activity();
        self.panel.clear();
        self.handler.submit_translation(None);
        if deferred
            && self.visible
            && self.editor_visible()
            && self.confirm.is_none()
            && self.capture_failure.is_none()
        {
            self.hide();
        }
    }
    fn show_translation(&mut self) {
        if self.panel.from_editor.is_some()
            && self.preferences.open
            && self.editor_visible()
            && (self.resume_main_window || self.main_on_screen())
        {
            // This result borrows the shared window until the editor closes.
            // Keep the settings page and its current tab underneath it.
            self.resume_main_window = true;
        } else {
            self.preferences.open = false;
        }
        self.panel.open = true;
        self.reveal_card();
    }
    fn dismiss_result(&mut self) {
        self.handler.overlay_focus(OverlayFocus::ReturnMain);
        self.close_translation();
        if self.visible {
            self.hide();
        }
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
                changed = true;
                continue;
            }
            if matches!(
                command,
                EditorCommand::CreateSticker
                    | EditorCommand::CommitSelection {
                        next: crate::PostSelectAction::CreateSticker,
                        ..
                    }
            ) && self.stickers.count() >= sticker::STICKER_LIMIT
            {
                if let Some(editor) = self.editor.as_mut() {
                    editor.choose_sticker_to_close(self.stickers.ids());
                }
                changed = true;
                continue;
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
                    self.show_translation();
                }
                changed = true;
                continue;
            }
            if matches!(
                command,
                EditorCommand::Cancel
                    | EditorCommand::ConfirmDiscard { .. }
                    | EditorCommand::CloseLanguage
                    | EditorCommand::Select(_)
                    | EditorCommand::CommitSelection { .. }
                    | EditorCommand::ExtractText
                    | EditorCommand::TranslateSelection
                    | EditorCommand::FlipTranslationTarget
                    | EditorCommand::Undo
                    | EditorCommand::Redo
                    | EditorCommand::MoveAnnotation(..)
                    | EditorCommand::ResizeAnnotation(..)
                    | EditorCommand::EditArrow { .. }
                    | EditorCommand::CommitDraft(_)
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
                            | EditorCommand::TranslateSelection
                            | EditorCommand::FlipTranslationTarget
                    )
                {
                    self.panel.unpin();
                }
            }
            if let EditorCommand::ConfirmDiscard { exit } = command {
                self.close_editor_now();
                if exit {
                    self.stickers.lock();
                    self.handler.session_locked();
                    self.quit_requested = true;
                }
                return true;
            }
            if command == EditorCommand::Cancel {
                self.close_editor();
                return true;
            }
            let token = if let EditorCommand::CommitDraft(d) = &command {
                Some(d.token)
            } else {
                None
            };
            let history = matches!(command, EditorCommand::Undo | EditorCommand::Redo);
            let selection = matches!(command, EditorCommand::Select(_) | EditorCommand::Scroll(_));
            let output = command.is_output();
            let dispatch = self.handler.dispatch_editor(command);
            if output
                && !self.handler.output_in_flight()
                && let Some(editor) = &self.editor
            {
                editor.reject_output();
            }
            if selection
                && !dispatch.committed
                && let Some(editor) = &self.editor
            {
                editor.reject_selection();
            }
            if history
                && !dispatch.committed
                && let Some(editor) = &self.editor
            {
                editor.reject_history();
            }
            if !dispatch.committed
                && let Some(token) = token
                && let Some(editor) = &self.editor
            {
                editor.reject_draft(token);
            }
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
                if editor.is_visible() {
                    self.handler.overlay_focus(OverlayFocus::Return);
                }
                editor.clear();
                self.shell.blur();
            }
            return true;
        }
        false
    }

    fn drain_commands(&mut self) -> bool {
        let mut changed = self.drain_surface_requests();
        if let Some(status) = self.handler.take_update_status() {
            if let fb_core::UpdateStatus::Available { ref release } = status {
                self.status = format!("发现新版本 v{}，可在设置中更新", release.version);
            }
            self.preferences.update = status;
            changed = true;
        }
        if self.handler.take_update_exit_requested() {
            if self.editor_visible() {
                self.close_editor_now();
            }
            self.stickers.lock();
            self.handler.session_locked();
            self.quit_requested = true;
            return true;
        }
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
                self.dismiss_capture_failure();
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
            self.show_translation();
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
        if self.visible && !self.has_main_content() {
            self.hide();
            changed = true;
        }
        self.resume_stickers_if_idle();
        changed
    }
}
