//! Public startup contract for the desktop process.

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
    runtime: Runtime,
    session: u64,
    revision: u64,
    job: u64,
}

#[cfg_attr(test, allow(dead_code))]
impl RuntimeDesktopHandler {
    fn new(runtime: Runtime) -> Self {
        Self {
            runtime,
            session: 1,
            revision: 0,
            job: 0,
        }
    }

    fn next_ticket(&mut self) -> Ticket {
        self.revision = self.revision.saturating_add(1);
        self.job = self.job.saturating_add(1);
        Ticket::new(1, self.session, self.revision, self.job)
    }
}

#[cfg_attr(test, allow(dead_code))]
impl fb_ui::DesktopCommandHandler for RuntimeDesktopHandler {
    fn dispatch(&mut self, action: ShellAction) -> String {
        let ticket = self.next_ticket();
        match self.runtime.handle_shortcut(action, ticket) {
            Some(SelectionAction::Translate { activity, .. }) => activity.to_owned(),
            Some(SelectionAction::Fallback { activity, .. }) => activity.to_owned(),
            None => match action {
                ShellAction::ToggleIsland => "灵动岛已切换".to_owned(),
                ShellAction::CaptureRegion => "已准备取景截图".to_owned(),
                ShellAction::CaptureTranslation => "已准备截图翻译".to_owned(),
                ShellAction::TranslateSelection => "未能开始选区翻译".to_owned(),
            },
        }
    }

    fn poll(&mut self) -> Option<String> {
        self.runtime
            .poll_language()
            .into_iter()
            .next()
            .map(|completion| match completion {
                SelectionCompletion::Accepted { text, .. } => format!("翻译完成：{text}"),
                SelectionCompletion::Stale { .. } => "已忽略过期翻译结果".to_owned(),
            })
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
        assert_eq!(handler.poll().as_deref(), Some("翻译完成：你好"));
    }
}
