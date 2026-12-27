use fb_core::{
    AutomationSelection, FocusId, SelectionAction, SelectionAutomation, SelectionCompletion,
    SelectionFallbackReason, SelectionLanguage, SelectionTranslationCoordinator, Ticket,
};
use fb_ui::{
    MemorySelectionTranslationDispatcher, SelectionActivityPhase, SelectionActivityPresenter,
    SelectionShortcutController,
};

#[derive(Debug)]
struct FakeAutomation(Option<AutomationSelection>);

impl SelectionAutomation for FakeAutomation {
    fn query(&mut self) -> Result<AutomationSelection, fb_core::SelectionQueryError> {
        self.0
            .take()
            .ok_or(fb_core::SelectionQueryError::Unavailable)
    }
}

#[test]
fn activity_presenter_exposes_translation_and_manual_fallback_prompts() {
    let ticket = Ticket::new(1, 2, 3, 4);
    let translating = SelectionAction::Translate {
        ticket,
        source: fb_core::SelectionLanguage::English,
        target: fb_core::SelectionLanguage::Chinese,
        text: "hello".to_owned(),
        activity: "正在翻译选区",
    };
    let fallback = SelectionAction::Fallback {
        ticket,
        reason: SelectionFallbackReason::Empty,
        fallback: fb_core::SelectionFallback::ManualPasteOrRegion,
        activity: "无法获取此区域，请手动输入或框选",
        preserve_clipboard: true,
    };

    assert_eq!(
        SelectionActivityPresenter::action(&translating).phase,
        SelectionActivityPhase::Translating
    );
    assert_eq!(
        SelectionActivityPresenter::action(&fallback).message,
        "无法获取此区域，请手动输入或框选"
    );
}

#[test]
fn activity_presenter_marks_stale_result_without_showing_it_as_complete() {
    let completion = SelectionCompletion::Stale {
        ticket: Ticket::new(1, 2, 3, 4),
        activity: "已忽略过期翻译结果",
    };

    let activity = SelectionActivityPresenter::completion(&completion);

    assert_eq!(activity.phase, SelectionActivityPhase::Stale);
    assert_eq!(activity.message, "已忽略过期翻译结果");
}

#[test]
fn translate_selection_shortcut_dispatches_owned_request() {
    let automation = FakeAutomation(Some(AutomationSelection::readable(
        FocusId::new(7),
        "Hello",
    )));
    let coordinator = SelectionTranslationCoordinator::new(automation, 500);
    let mut controller = SelectionShortcutController::new(
        coordinator,
        MemorySelectionTranslationDispatcher::default(),
        SelectionLanguage::Chinese,
    );
    let ticket = Ticket::new(3, 4, 5, 6);

    assert!(matches!(
        controller.on_shortcut(fb_ui::ShortcutAction::TranslateSelection, ticket),
        Some(SelectionAction::Translate { ticket: actual, .. }) if actual == ticket
    ));
    let request = &controller.dispatcher().requests()[0];
    assert_eq!(request.ticket, ticket);
    assert_eq!(request.source, SelectionLanguage::English);
    assert_eq!(request.target, SelectionLanguage::Chinese);
    assert_eq!(request.text, "Hello");
}
