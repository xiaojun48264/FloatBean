//! Public startup contract for the desktop process.

use fb_core::{
    CoreIdentity, SelectionAction, SelectionAutomation, SelectionCompletion, SelectionLanguage,
    SelectionTranslationCoordinator, SelectionTranslationRequest, Ticket,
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
                SelectionLanguage::Auto,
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

pub struct Runtime {
    pub identity: CoreIdentity,
    pub protocol_version: u16,
    selection: SelectionRuntime,
}

impl Runtime {
    pub fn selection_mut(&mut self) -> &mut SelectionRuntime {
        &mut self.selection
    }
}

/// Construct process state without reading a selection. Reading starts only after a shortcut.
pub fn startup() -> Runtime {
    Runtime {
        identity: CoreIdentity::current(),
        protocol_version: fb_wire::PROTOCOL_VERSION,
        selection: SelectionRuntime::new(WindowsSelectionAutomation::default()),
    }
}

/// Run the current process contract.
pub fn run(_runtime: Runtime) -> Result<(), ()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_core::{AutomationSelection, FocusId};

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
        };
        let ticket = Ticket::new(1, 2, 3, 4);
        assert!(
            runtime
                .selection_mut()
                .handle_shortcut(ShortcutAction::ToggleIsland, ticket)
                .is_none()
        );
        assert!(
            runtime
                .selection_mut()
                .handle_shortcut(ShortcutAction::TranslateSelection, ticket)
                .is_some()
        );
        assert_eq!(runtime.selection_mut().pending_requests().len(), 1);
        let wire = runtime.selection_mut().take_wire_requests().unwrap();
        assert_eq!(wire[0].0, ticket);
        assert_eq!(
            fb_wire::decode_translate_payload(&wire[0].1).unwrap().text,
            "Hello"
        );
    }
}
