use fb_core::{SelectionAction, SelectionCompletion, SelectionFallbackReason, Ticket};
use fb_ui::{SelectionActivityPhase, SelectionActivityPresenter};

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
