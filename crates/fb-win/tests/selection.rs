use fb_core::{AutomationSelection, FocusId, SelectionAutomation, SelectionQueryError};
use fb_win::{MemorySelectionAutomation, WindowsSelectionAutomation};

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
fn native_adapter_is_explicitly_unavailable_until_com_is_wired() {
    let mut automation = WindowsSelectionAutomation;
    assert_eq!(automation.query(), Err(SelectionQueryError::Unavailable));
}
