//! Windows selection adapter seams.
//!
//! `WindowsSelectionAutomation` is the production boundary for UI Automation. The checked-in
//! implementation deliberately returns `Unavailable` until the native COM adapter is linked.
//! Tests and architecture verification use `MemorySelectionAutomation`, which models one query
//! at a time and never reads or writes the system clipboard.

use std::collections::VecDeque;

use fb_core::{AutomationSelection, SelectionAutomation, SelectionQueryError};

#[derive(Debug, Default)]
pub struct MemorySelectionAutomation {
    responses: VecDeque<Result<AutomationSelection, SelectionQueryError>>,
    queries: usize,
}

impl MemorySelectionAutomation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, response: Result<AutomationSelection, SelectionQueryError>) {
        self.responses.push_back(response);
    }

    pub fn push_selection(&mut self, selection: AutomationSelection) {
        self.push(Ok(selection));
    }

    pub fn push_error(&mut self, error: SelectionQueryError) {
        self.push(Err(error));
    }

    pub const fn query_count(&self) -> usize {
        self.queries
    }
}

impl SelectionAutomation for MemorySelectionAutomation {
    fn query(&mut self) -> Result<AutomationSelection, SelectionQueryError> {
        self.queries = self.queries.saturating_add(1);
        self.responses
            .pop_front()
            .unwrap_or(Err(SelectionQueryError::Unavailable))
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsSelectionAutomation;

impl SelectionAutomation for WindowsSelectionAutomation {
    fn query(&mut self) -> Result<AutomationSelection, SelectionQueryError> {
        Err(SelectionQueryError::Unavailable)
    }
}
