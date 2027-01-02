//! Desktop event loop bridge, background runtime worker, and tray/editor dispatch.

use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use fb_core::{
    CaptureId, Revision, SelectionAction, SelectionCompletion, SelectionLanguage,
    SelectionTranslationRequest, Ticket,
};
use fb_language::Language as ProcessLanguage;
use fb_ui::{DesktopDispatch, DesktopSurfaceBridge, EditorCommand, EditorSnapshot, ShellAction};

use crate::capture::RuneOverlayController;
#[cfg(windows)]
use crate::desktop_preferences;
use crate::editor::{handle_editor_command_with_auth, publish_editor_snapshot};
use crate::{Runtime, RuntimeCommand, RuntimeLanguageBridge, RuntimeLanguageEvent, monitor};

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
pub(crate) struct TranslationInbox {
    pub(crate) model_unavailable: bool,
    pub(crate) fallback: Option<&'static str>,
    pub(crate) selection_generation: u64,
    pub(crate) running: bool,
    pub(crate) reply: Option<fb_ui::TranslationReply>,
}

#[cfg_attr(test, allow(dead_code))]
pub(crate) struct RuntimeDesktopHandler {
    #[cfg(windows)]
    pub(crate) preferences: desktop_preferences::DesktopPreferences,
    pub(crate) panel: Arc<Mutex<TranslationInbox>>,
    pub(crate) monitor: monitor::Monitor,
    pub(crate) update: crate::update::UpdateManager,
    pub(crate) commands: Option<SyncSender<(u64, RuntimeCommand)>>,
    pub(crate) privacy_epoch: Arc<AtomicU64>,
    pub(crate) current_preview: Option<(CaptureId, Revision, Arc<AtomicBool>)>,
    editor_queue: VecDeque<EditorCommand>,
    next_request: u64,
    in_flight: Option<u64>,
    output_in_flight: bool,
    pub(crate) closed_through: CaptureId,
    pub(crate) unsaved: bool,
    pub(crate) results: Receiver<(u64, Result<String, fb_ui::CaptureFailure>)>,
    pub(crate) buffered_results: VecDeque<Result<String, fb_ui::CaptureFailure>>,
    pub(crate) worker: Option<JoinHandle<()>>,
    pub(crate) wake: Arc<Mutex<Option<fb_ui::DesktopWake>>>,
    pub(crate) editor_snapshot: Arc<Mutex<Option<EditorSnapshot>>>,
    pub(crate) capture_surface_bridge: Option<DesktopSurfaceBridge>,
}

const MAX_RESULT_STATUSES: usize = 8;

#[cfg_attr(test, allow(dead_code))]
impl RuntimeDesktopHandler {
    #[cfg(test)]
    pub(crate) fn new(runtime: Runtime) -> Self {
        Self::spawn(runtime, None)
    }

    pub(crate) fn new_with_surface_bridge(runtime: Runtime, bridge: DesktopSurfaceBridge) -> Self {
        Self::spawn(runtime, Some(bridge))
    }

    pub(crate) fn spawn(
        mut runtime: Runtime,
        capture_surface_bridge: Option<DesktopSurfaceBridge>,
    ) -> Self {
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
        let update = crate::update::UpdateManager::new(wake.clone());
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
            update,
            current_preview: None,
            editor_queue: VecDeque::new(),
            next_request: 1,
            in_flight: None,
            output_in_flight: false,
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
    // Enqueue the next mutation only after the worker published the preceding
    // request's result. Translations can publish snapshots between the two.
    fn pump_editor(&mut self) -> bool {
        let Some((capture, revision, valid)) = self.current_preview.clone() else {
            return false;
        };
        while self.in_flight.is_none() {
            let Some(command) = self.editor_queue.pop_front() else {
                break;
            };
            let wait = !tool_setting(&command);
            let cancel = matches!(
                command,
                EditorCommand::Cancel | EditorCommand::ConfirmDiscard { .. }
            );
            let request = self.next_request;
            let message = RuntimeCommand::Editor {
                request,
                command,
                capture,
                revision,
                valid: valid.clone(),
            };
            match self
                .commands
                .as_ref()
                .expect("active worker")
                .try_send((self.privacy_epoch.load(Ordering::Acquire), message))
            {
                Ok(()) => {
                    self.next_request += 1;
                    if cancel {
                        self.closed_through = capture;
                        self.current_preview = None;
                        self.unsaved = false;
                        break;
                    }
                    if wait {
                        self.in_flight = Some(request);
                    }
                }
                Err(mpsc::TrySendError::Full((_, RuntimeCommand::Editor { command, .. }))) => {
                    // Only edits can be replayed against the next acknowledged
                    // revision. An output must keep its original authorization.
                    if command.is_output()
                        || matches!(
                            command,
                            EditorCommand::CommitDraft(_) | EditorCommand::Select(_)
                        )
                    {
                        return false;
                    }
                    // Each drained worker message wakes the desktop for a retry.
                    self.editor_queue.push_front(command);
                    break;
                }
                Err(_) => {
                    self.editor_queue.clear();
                    return false;
                }
            }
        }
        true
    }
}

impl Drop for RuntimeDesktopHandler {
    fn drop(&mut self) {
        self.update.shutdown();
        self.privacy_epoch.fetch_add(1, Ordering::AcqRel);
        if let Some((_, _, valid)) = self.current_preview.take() {
            valid.store(false, Ordering::Release);
        }
        self.commands.take();
        if let Some(bridge) = self.capture_surface_bridge.as_ref() {
            bridge.close();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn tool_setting(command: &EditorCommand) -> bool {
    matches!(
        command,
        EditorCommand::SetTool(_)
            | EditorCommand::SetAnnotationStyle(_)
            | EditorCommand::SetRedactionMode(_)
    )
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
        let (prefs, notice) = self.preferences.start(self.translation_available());
        self.update
            .set_auto_check_enabled(prefs.general.auto_check_updates);
        #[cfg(not(test))]
        if prefs.general.auto_check_updates {
            self.update.schedule_startup_check();
        }
        (prefs, notice)
    }
    #[cfg(windows)]
    fn save_preferences(&mut self, value: &fb_core::Preferences) -> Result<(), String> {
        let result = self.preferences.apply(value);
        if result.is_ok() {
            self.update
                .set_auto_check_enabled(value.general.auto_check_updates);
        }
        result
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
    fn cursor_position() -> Option<(i32, i32)> {
        fb_win::island_cursor_position()
    }
    #[cfg(windows)]
    fn island_environment() -> Option<fb_ui::IslandEnvironment> {
        let env = fb_win::island_environment()?;
        Some(fb_ui::IslandEnvironment {
            displays: env.displays,
            work_offsets: env.work_offsets,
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
    fn update_status(&self) -> fb_core::UpdateStatus {
        self.update.status()
    }
    fn take_update_status(&mut self) -> Option<fb_core::UpdateStatus> {
        self.update.take_status()
    }
    fn dispatch_update(&mut self, action: fb_core::UpdateAction) {
        self.update.dispatch(action);
    }
    fn take_update_exit_requested(&mut self) -> bool {
        self.update.take_exit_requested()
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

    fn has_unsaved_editor(&self) -> bool {
        self.unsaved
    }

    fn session_locked(&mut self) {
        self.output_in_flight = false;
        self.editor_queue.clear();
        self.in_flight = None;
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
                RuntimeCommand::Shell(action, generation, focus),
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

    fn output_in_flight(&self) -> bool {
        self.output_in_flight
    }

    fn dispatch_editor(&mut self, command: EditorCommand) -> DesktopDispatch {
        let Some((_, revision, valid)) = self.current_preview.clone() else {
            return DesktopDispatch {
                status: "编辑器未打开".into(),
                committed: false,
            };
        };
        let cancel = matches!(
            command,
            EditorCommand::Cancel | EditorCommand::ConfirmDiscard { .. }
        );
        let dirty = matches!(
            command,
            EditorCommand::ToggleLanguage(_)
                | EditorCommand::CommitDraft(_)
                | EditorCommand::ApplyAnnotation { .. }
                | EditorCommand::ApplyDirectedArrow { .. }
                | EditorCommand::ApplyBrushStroke { .. }
                | EditorCommand::MoveAnnotation(..)
                | EditorCommand::ResizeAnnotation(..)
                | EditorCommand::EditArrow { .. }
                | EditorCommand::UpdateAnnotationStyle { .. }
                | EditorCommand::DeleteAnnotation(_)
                | EditorCommand::AddText { .. }
                | EditorCommand::SetText(_)
                | EditorCommand::Undo
                | EditorCommand::Redo
                | EditorCommand::CommitSelection {
                    next: fb_ui::PostSelectAction::ApplyAnnotation { .. }
                        | fb_ui::PostSelectAction::ApplyDirectedArrow { .. }
                        | fb_ui::PostSelectAction::ApplyBrushStroke { .. }
                        | fb_ui::PostSelectAction::AddText { .. },
                    ..
                }
        );
        let terminal_submission = command.is_output();
        let selection = matches!(command, EditorCommand::Select(_));
        let draft = matches!(command, EditorCommand::CommitDraft(_));
        if let EditorCommand::CommitDraft(d) = &command
            && d.based_on != revision
        {
            return DesktopDispatch {
                status: "截图已更新，请核对文字后重试".into(),
                committed: false,
            };
        }
        if cancel {
            self.editor_queue.clear();
            self.in_flight = None;
            self.output_in_flight = false;
        } else if ((terminal_submission || draft || selection)
            && (self.in_flight.is_some()
                || !self.editor_queue.is_empty()
                || !valid.load(Ordering::Acquire)))
            || self.editor_queue.len() >= 128
        {
            return DesktopDispatch {
                status: "正在应用修改，请核对预览后重试".into(),
                committed: false,
            };
        }
        // Tool changes do not redraw or publish a replacement preview. Revoking
        // this one would cancel every subsequent export until the next edit.
        let keep_preview_valid = terminal_submission || tool_setting(&command);
        // Absolute pointer/keyboard targets supersede earlier unsent targets.
        if matches!((self.editor_queue.back(),&command),
            (Some(EditorCommand::MoveAnnotation(a,..)),EditorCommand::MoveAnnotation(b,..)) if a==b)
        {
            self.editor_queue.pop_back();
        }
        self.editor_queue.push_back(command);
        self.unsaved |= dirty;
        let sent = self.pump_editor();
        if sent && terminal_submission {
            self.output_in_flight = true;
        }
        if sent && !keep_preview_valid {
            valid.store(false, Ordering::Release);
        }
        DesktopDispatch {
            status: if sent {
                "正在更新截图编辑器"
            } else if terminal_submission || draft || selection {
                "未输出，请核对预览后重试"
            } else {
                "桌面运行时已停止"
            }
            .into(),
            committed: sent && !terminal_submission,
        }
    }

    fn editor_snapshot(&mut self) -> Option<EditorSnapshot> {
        if self.in_flight.is_none() && !self.editor_queue.is_empty() {
            self.pump_editor();
        }
        let snapshot = self
            .editor_snapshot
            .lock()
            .expect("editor snapshot lock poisoned")
            .take()?;
        if snapshot.screenshot_available() && snapshot.capture_id <= self.closed_through {
            return None;
        }
        if !snapshot.screenshot_available()
            || self
                .current_preview
                .as_ref()
                .is_none_or(|(id, _, _)| *id != snapshot.capture_id)
        {
            self.editor_queue.clear();
        } else if let Some(request) = self.in_flight
            && request != snapshot.processed_request
        {
            return None;
        }
        self.in_flight = None;
        self.output_in_flight = false;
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
            if !self.editor_queue.is_empty() {
                self.pump_editor();
                if self.in_flight.is_some() {
                    // Scroll controls can be queued in bursts before a crop
                    // exists. They never constitute an unsaved annotation.
                    self.unsaved = snapshot.scrolling.is_none();
                    return None;
                }
            }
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

pub(crate) fn runtime_worker(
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
                let skip_snapshot = matches!(&command, RuntimeCommand::Editor { command, .. } if tool_setting(command));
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
                    RuntimeCommand::Shell(action, generation, focus) => {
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
                                let status = runtime.handle_capture_action(action, ticket);
                                if !runtime.capture.capture_active() {
                                    failed_action = Some(action);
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
                        request,
                        command,
                        capture,
                        revision,
                        valid,
                    } => {
                        if runtime.capture.active_capture != Some(capture) {
                            continue;
                        }
                        if !skip_snapshot {
                            runtime.capture.processed_request = request;
                        }
                        if matches!(command, EditorCommand::Undo | EditorCommand::Redo) {
                            runtime.capture.history_completed += 1;
                        }
                        if command != EditorCommand::Cancel
                            && !skip_snapshot
                            && runtime.capture.current_revision() != Some(revision)
                        {
                            if let EditorCommand::CommitDraft(draft) = &command {
                                runtime.capture.draft_receipt = Some(fb_ui::DraftReceipt {
                                    token: draft.token,
                                    committed: None,
                                });
                            }
                            "截图已更改，请核对预览后重试".into()
                        } else {
                            if let Some(protocol) = runtime.capture.submit.as_mut() {
                                protocol.authorize_preview(valid.clone());
                            }
                            handle_editor_command_with_auth(&mut runtime, command, Some(valid))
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
                if !suspended && !skip_snapshot {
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
        #[cfg(windows)]
        if !suspended && runtime.capture.tick_scroll() {
            publish_editor_snapshot(&runtime, &editor_snapshot, &privacy_epoch, epoch);
            wake_runtime(&wake);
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

pub(crate) fn wake_runtime(wake: &Arc<Mutex<Option<fb_ui::DesktopWake>>>) {
    if let Some(waker) = wake.lock().expect("runtime wake lock poisoned").clone() {
        waker();
    }
}
