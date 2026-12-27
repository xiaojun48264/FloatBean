//! Windows selection automation behind an injectable UI Automation adapter.
//!
//! The adapter boundary keeps COM and UI-thread details in `fb-win`. The coordinator receives a
//! value snapshot and applies privacy and focus rules without clipboard access.

use std::collections::VecDeque;

use fb_core::{AutomationSelection, SelectionAutomation, SelectionQueryError};

/// Native UI Automation implementations provide one focused selection snapshot per query.
pub trait UiAutomationAdapter: Send {
    fn query_selection(&mut self) -> Result<AutomationSelection, SelectionQueryError>;
}

impl<T> UiAutomationAdapter for T
where
    T: SelectionAutomation + Send,
{
    fn query_selection(&mut self) -> Result<AutomationSelection, SelectionQueryError> {
        self.query()
    }
}

#[derive(Debug, Default)]
pub struct MemorySelectionAutomation {
    responses: VecDeque<Result<AutomationSelection, SelectionQueryError>>,
    queries: usize,
}

impl MemorySelectionAutomation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_response(response: AutomationSelection) -> Self {
        let mut automation = Self::new();
        automation.push_selection(response);
        automation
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

/// Placeholder for the COM-backed adapter. Linking the native implementation happens behind
/// this seam, while tests and alternate hosts can inject a real adapter with `with_adapter`.
#[derive(Debug, Default)]
pub struct NativeUiAutomation {
    snapshot: Option<AutomationSelection>,
}

impl NativeUiAutomation {
    /// Construct an adapter for a focused snapshot obtained by the platform event thread.
    /// The COM implementation can replace this constructor without changing the coordinator.
    pub fn with_snapshot(snapshot: AutomationSelection) -> Self {
        Self {
            snapshot: Some(snapshot),
        }
    }
}

impl UiAutomationAdapter for NativeUiAutomation {
    fn query_selection(&mut self) -> Result<AutomationSelection, SelectionQueryError> {
        self.snapshot.take().ok_or(SelectionQueryError::Unavailable)
    }
}

pub struct WindowsSelectionAutomation {
    adapter: Box<dyn UiAutomationAdapter>,
}

impl std::fmt::Debug for WindowsSelectionAutomation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WindowsSelectionAutomation")
            .finish_non_exhaustive()
    }
}

impl WindowsSelectionAutomation {
    /// Build the production boundary around a native or test UI Automation adapter.
    pub fn with_adapter<A>(adapter: A) -> Self
    where
        A: UiAutomationAdapter + 'static,
    {
        Self {
            adapter: Box::new(adapter),
        }
    }

    pub fn native() -> Self {
        Self::with_adapter(NativeUiAutomation::default())
    }

    /// Build the production boundary from one platform-owned UI Automation snapshot.
    pub fn from_snapshot(snapshot: AutomationSelection) -> Self {
        Self::with_adapter(NativeUiAutomation::with_snapshot(snapshot))
    }
}

impl Default for WindowsSelectionAutomation {
    fn default() -> Self {
        Self::native()
    }
}

impl SelectionAutomation for WindowsSelectionAutomation {
    fn query(&mut self) -> Result<AutomationSelection, SelectionQueryError> {
        self.adapter.query_selection()
    }
}
