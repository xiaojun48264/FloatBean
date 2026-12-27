//! UI-facing activity prompts for active selection translation.

use fb_core::{
    SelectionAction, SelectionAutomation, SelectionCompletion, SelectionTranslationCoordinator,
    SelectionTranslationRequest, Ticket,
};

use crate::ShortcutAction;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionActivityPhase {
    Translating,
    NeedsManualInput,
    Completed,
    Stale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionActivity {
    pub ticket: Ticket,
    pub phase: SelectionActivityPhase,
    pub message: &'static str,
}

pub struct SelectionActivityPresenter;

impl SelectionActivityPresenter {
    pub fn action(action: &SelectionAction) -> SelectionActivity {
        match action {
            SelectionAction::Translate {
                ticket, activity, ..
            } => SelectionActivity {
                ticket: *ticket,
                phase: SelectionActivityPhase::Translating,
                message: activity,
            },
            SelectionAction::Fallback {
                ticket, activity, ..
            } => SelectionActivity {
                ticket: *ticket,
                phase: SelectionActivityPhase::NeedsManualInput,
                message: activity,
            },
        }
    }

    pub fn completion(completion: &SelectionCompletion) -> SelectionActivity {
        match completion {
            SelectionCompletion::Accepted {
                ticket, activity, ..
            } => SelectionActivity {
                ticket: *ticket,
                phase: SelectionActivityPhase::Completed,
                message: activity,
            },
            SelectionCompletion::Stale { ticket, activity } => SelectionActivity {
                ticket: *ticket,
                phase: SelectionActivityPhase::Stale,
                message: activity,
            },
        }
    }
}

/// Boundary used by the desktop process to hand a selected region to the language process.
/// Implementations can enqueue a wire request or invoke a language task coordinator.
pub trait SelectionTranslationDispatcher {
    fn dispatch(&mut self, request: SelectionTranslationRequest);
}

/// Shortcut-to-translation wiring. Keeping this controller in the UI package makes the
/// TranslateSelection hotkey produce an owned request instead of leaving the core coordinator
/// as an isolated test seam.
pub struct SelectionShortcutController<A, D> {
    coordinator: SelectionTranslationCoordinator<A>,
    dispatcher: D,
    target: fb_core::SelectionLanguage,
}

impl<A: SelectionAutomation, D: SelectionTranslationDispatcher> SelectionShortcutController<A, D> {
    pub fn new(
        coordinator: SelectionTranslationCoordinator<A>,
        dispatcher: D,
        target: fb_core::SelectionLanguage,
    ) -> Self {
        Self {
            coordinator,
            dispatcher,
            target,
        }
    }

    pub fn on_shortcut(
        &mut self,
        action: ShortcutAction,
        ticket: Ticket,
    ) -> Option<SelectionAction> {
        if action != ShortcutAction::TranslateSelection {
            return None;
        }
        let selection_action = self.coordinator.trigger(ticket, self.target);
        if let SelectionAction::Translate {
            ticket,
            source,
            target,
            text,
            ..
        } = &selection_action
        {
            self.dispatcher.dispatch(SelectionTranslationRequest {
                ticket: *ticket,
                source: *source,
                target: *target,
                text: text.clone(),
            });
        }
        Some(selection_action)
    }

    pub fn complete(&mut self, ticket: Ticket, text: impl Into<String>) -> SelectionCompletion {
        self.coordinator.complete(ticket, text)
    }

    pub fn coordinator(&self) -> &SelectionTranslationCoordinator<A> {
        &self.coordinator
    }

    pub fn coordinator_mut(&mut self) -> &mut SelectionTranslationCoordinator<A> {
        &mut self.coordinator
    }

    pub fn dispatcher(&self) -> &D {
        &self.dispatcher
    }

    pub fn dispatcher_mut(&mut self) -> &mut D {
        &mut self.dispatcher
    }
}

#[derive(Debug, Default)]
pub struct MemorySelectionTranslationDispatcher {
    requests: Vec<SelectionTranslationRequest>,
}

impl MemorySelectionTranslationDispatcher {
    pub fn requests(&self) -> &[SelectionTranslationRequest] {
        &self.requests
    }
}

impl SelectionTranslationDispatcher for MemorySelectionTranslationDispatcher {
    fn dispatch(&mut self, request: SelectionTranslationRequest) {
        self.requests.push(request);
    }
}
