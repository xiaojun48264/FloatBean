//! UI-facing activity prompts for active selection translation.

use fb_core::{SelectionAction, SelectionCompletion, Ticket};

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
