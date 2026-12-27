//! Public startup contract for the desktop process.

use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use fb_core::{
    CoreIdentity, SelectionAction, SelectionAutomation, SelectionCompletion, SelectionFallback,
    SelectionFallbackReason, SelectionLanguage, SelectionTranslationCoordinator,
    SelectionTranslationRequest, Ticket,
};
use fb_language::{
    Language as ProcessLanguage, LanguageTaskCoordinator, LanguageTaskFailure, LanguageTaskRequest,
    LanguageTaskResult, LanguageTicket, OfflineLanguageTaskProcess,
};
use fb_win::WindowsSelectionAutomation;

pub use fb_ui::{
    CleanupAdapter, EscapeOutcome, FocusLayer, HotkeyError, HotkeyManager, InstanceLease,
    InstanceStart, MemoryCleanupAdapter, MemoryInstanceBroker, MemoryShortcutRegistry, MemoryTray,
    ShellAction, ShellLifecycle, ShellState, Shortcut, ShortcutAction, ShortcutBindings,
    ShortcutModifiers, ShortcutParseError, ShortcutRegistrar, TrayAction, TrayAdapter,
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
}

impl Runtime {
    pub fn selection_mut(&mut self) -> &mut SelectionRuntime {
        &mut self.selection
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

    pub fn poll_language(&mut self) -> Vec<SelectionCompletion> {
        self.language
            .poll()
            .into_iter()
            .map(|(ticket, result)| match result.text {
                Some(text) if !result.discarded => self.selection.complete(ticket, text),
                _ => self.selection.complete(ticket, String::new()),
            })
            .collect()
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
    Runtime {
        identity: CoreIdentity::current(),
        protocol_version: fb_wire::PROTOCOL_VERSION,
        selection: SelectionRuntime::new(WindowsSelectionAutomation::default()),
        language: RuntimeLanguageBridge::default(),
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
        fb_ui::run_desktop(RuntimeDesktopHandler::new(runtime)).map_err(|_| ())
    }
}

#[cfg_attr(test, allow(dead_code))]
struct RuntimeDesktopHandler {
    commands: Option<SyncSender<ShellAction>>,
    results: Receiver<String>,
    buffered_results: VecDeque<String>,
    worker: Option<JoinHandle<()>>,
    wake: Arc<Mutex<Option<fb_ui::DesktopWake>>>,
}

const MAX_RESULT_STATUSES: usize = 8;

#[cfg_attr(test, allow(dead_code))]
impl RuntimeDesktopHandler {
    fn new(runtime: Runtime) -> Self {
        let (commands, command_rx) = mpsc::sync_channel(2);
        let (result_tx, results) = mpsc::sync_channel(MAX_RESULT_STATUSES);
        let wake = Arc::new(Mutex::new(None));
        let worker_wake = Arc::clone(&wake);
        let worker = thread::Builder::new()
            .name("floatbean-runtime".to_owned())
            .spawn(move || runtime_worker(runtime, command_rx, result_tx, worker_wake))
            .expect("runtime worker thread should start");
        Self {
            commands: Some(commands),
            results,
            buffered_results: VecDeque::new(),
            worker: Some(worker),
            wake,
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
    fn set_waker(&mut self, waker: fb_ui::DesktopWake) {
        *self.wake.lock().expect("runtime wake lock poisoned") = Some(waker);
    }

    fn dispatch(&mut self, action: ShellAction) -> String {
        match self
            .commands
            .as_ref()
            .expect("runtime worker sender exists")
            .try_send(action)
        {
            Ok(()) => match action {
                ShellAction::ToggleIsland => "正在切换灵动岛".to_owned(),
                ShellAction::CaptureRegion => "取景截图功能尚未连接".to_owned(),
                ShellAction::CaptureTranslation => "截图翻译功能尚未连接".to_owned(),
                ShellAction::TranslateSelection => "正在翻译选区".to_owned(),
            },
            Err(mpsc::TrySendError::Full(_)) => "操作繁忙，请稍后再试".to_owned(),
            Err(mpsc::TrySendError::Disconnected(_)) => "桌面运行时已停止".to_owned(),
        }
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
    commands: Receiver<ShellAction>,
    results: SyncSender<String>,
    wake: Arc<Mutex<Option<fb_ui::DesktopWake>>>,
) {
    let mut revision = 0_u64;
    let mut job = 0_u64;
    let session = 1_u64;
    let mut island_visible = false;
    loop {
        match commands.recv_timeout(Duration::from_millis(10)) {
            Ok(action) => {
                revision = revision.saturating_add(1);
                job = job.saturating_add(1);
                let ticket = Ticket::new(1, session, revision, job);
                let status = match runtime.handle_shortcut(action, ticket) {
                    Some(SelectionAction::Translate { activity, .. })
                    | Some(SelectionAction::Fallback { activity, .. }) => activity.to_owned(),
                    None => match action {
                        ShellAction::ToggleIsland => {
                            island_visible = !island_visible;
                            if island_visible {
                                "灵动岛已显示".to_owned()
                            } else {
                                "灵动岛已隐藏".to_owned()
                            }
                        }
                        ShellAction::CaptureRegion => "取景截图功能尚未连接".to_owned(),
                        ShellAction::CaptureTranslation => "截图翻译功能尚未连接".to_owned(),
                        ShellAction::TranslateSelection => "选区翻译已开始".to_owned(),
                    },
                };
                if results.send(status).is_err() {
                    return;
                }
                wake_runtime(&wake);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }

        for completion in runtime.poll_language() {
            let status = match completion {
                SelectionCompletion::Accepted { text, .. } => format!("翻译完成：{text}"),
                SelectionCompletion::Stale { .. } => "已忽略过期翻译结果".to_owned(),
            };
            if results.send(status).is_err() {
                return;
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
}
