use fb_core::{AutomationSelection, FocusId, SelectionAutomation, SelectionQueryError};
use fb_win::{MemorySelectionAutomation, NativeUiAutomation, WindowsSelectionAutomation};

#[test]
fn memory_ui_automation_replacement_replays_one_query_without_clipboard_side_effects() {
    let mut automation = MemorySelectionAutomation::new();
    automation.push_selection(AutomationSelection::readable(FocusId::new(4), "选区"));

    let selection = automation.query().unwrap();

    assert_eq!(selection.text, "选区");
    assert_eq!(automation.query_count(), 1);
    assert!(automation.query().is_err());
}

#[test]
fn native_adapter_queries_real_ui_or_reports_a_classified_failure() {
    let mut automation = WindowsSelectionAutomation::with_adapter(NativeUiAutomation::default());
    match automation.query() {
        Ok(selection) => assert!(selection.readable || selection.password),
        Err(error) => assert!(matches!(
            error,
            SelectionQueryError::Unavailable
                | SelectionQueryError::AccessDenied
                | SelectionQueryError::TimedOut
        )),
    }
}

#[test]
fn platform_snapshot_constructor_reads_a_real_selection_value() {
    let mut automation = WindowsSelectionAutomation::from_snapshot(AutomationSelection::readable(
        FocusId::new(12),
        "platform value",
    ));
    assert_eq!(automation.query().unwrap().text, "platform value");
}

#[test]
fn windows_boundary_delegates_readable_and_protected_snapshots() {
    let mut adapter = MemorySelectionAutomation::new();
    adapter.push_selection(AutomationSelection::readable(FocusId::new(8), "readable"));
    adapter.push_selection(AutomationSelection::password(FocusId::new(8)));
    let mut automation = WindowsSelectionAutomation::with_adapter(adapter);

    assert_eq!(automation.query().unwrap().text, "readable");
    assert!(automation.query().unwrap().password);
}
