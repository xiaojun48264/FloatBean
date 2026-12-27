use fb_core::{
    AutomationSelection, FocusId, SelectionAction, SelectionAutomation, SelectionCompletion,
    SelectionFallback, SelectionLanguage, SelectionTranslationCoordinator, Ticket,
};

#[derive(Debug)]
struct FakeAutomation {
    result: Result<AutomationSelection, fb_core::SelectionQueryError>,
}

impl SelectionAutomation for FakeAutomation {
    fn query(&mut self) -> Result<AutomationSelection, fb_core::SelectionQueryError> {
        self.result.clone()
    }
}

#[test]
fn active_trigger_reads_selection_and_creates_owned_translation_request() {
    let automation = FakeAutomation {
        result: Ok(AutomationSelection::readable(
            FocusId::new(7),
            "The request timed out.",
        )),
    };
    let mut coordinator = SelectionTranslationCoordinator::new(automation, 500);
    let ticket = Ticket::new(3, 41, 2, 9);

    let action = coordinator.trigger(ticket, SelectionLanguage::Chinese);

    assert_eq!(
        action,
        SelectionAction::Translate {
            ticket,
            source: SelectionLanguage::English,
            target: SelectionLanguage::Chinese,
            text: "The request timed out.".to_owned(),
            activity: "正在翻译选区",
        }
    );
}

#[test]
fn password_control_is_rejected_and_offers_manual_fallback_without_clipboard_access() {
    let automation = FakeAutomation {
        result: Ok(AutomationSelection::password(FocusId::new(11))),
    };
    let mut coordinator = SelectionTranslationCoordinator::new(automation, 500);
    let ticket = Ticket::new(1, 2, 3, 4);

    let action = coordinator.trigger(ticket, SelectionLanguage::English);

    assert_eq!(
        action,
        SelectionAction::Fallback {
            ticket,
            reason: fb_core::SelectionFallbackReason::PasswordProtected,
            fallback: SelectionFallback::ManualPasteOrRegion,
            activity: "无法获取此区域，请手动输入或框选",
            preserve_clipboard: true,
        }
    );
    assert_eq!(coordinator.active_ticket(), None);
}

#[test]
fn empty_unreadable_focus_changed_and_slow_queries_all_fall_back() {
    let ticket = Ticket::new(2, 3, 4, 5);
    let cases = [
        (
            AutomationSelection::readable(FocusId::new(1), "   "),
            fb_core::SelectionFallbackReason::Empty,
        ),
        (
            AutomationSelection::readable(FocusId::new(1), "secret").unreadable(),
            fb_core::SelectionFallbackReason::Unreadable,
        ),
        (
            AutomationSelection::readable(FocusId::new(1), "text")
                .with_focus_after(FocusId::new(2)),
            fb_core::SelectionFallbackReason::FocusChanged,
        ),
        (
            AutomationSelection::readable(FocusId::new(1), "text").with_elapsed(501),
            fb_core::SelectionFallbackReason::TimedOut,
        ),
    ];

    for (selection, reason) in cases {
        let automation = FakeAutomation {
            result: Ok(selection),
        };
        let mut coordinator = SelectionTranslationCoordinator::new(automation, 500);
        assert_eq!(
            coordinator.trigger(ticket, SelectionLanguage::English),
            SelectionAction::Fallback {
                ticket,
                reason,
                fallback: SelectionFallback::ManualPasteOrRegion,
                activity: "无法获取此区域，请手动输入或框选",
                preserve_clipboard: true,
            }
        );
    }
}

#[test]
fn automation_errors_become_manual_fallbacks() {
    let ticket = Ticket::new(2, 3, 4, 5);
    for (error, reason) in [
        (
            fb_core::SelectionQueryError::TimedOut,
            fb_core::SelectionFallbackReason::TimedOut,
        ),
        (
            fb_core::SelectionQueryError::AccessDenied,
            fb_core::SelectionFallbackReason::AccessDenied,
        ),
        (
            fb_core::SelectionQueryError::Unavailable,
            fb_core::SelectionFallbackReason::Unavailable,
        ),
    ] {
        let automation = FakeAutomation { result: Err(error) };
        let mut coordinator = SelectionTranslationCoordinator::new(automation, 500);
        assert!(matches!(
            coordinator.trigger(ticket, SelectionLanguage::Chinese),
            SelectionAction::Fallback {
                reason: actual,
                preserve_clipboard: true,
                ..
            } if actual == reason
        ));
    }
}

#[test]
fn only_the_current_ticket_can_publish_translation_result() {
    let automation = FakeAutomation {
        result: Ok(AutomationSelection::readable(FocusId::new(7), "hello")),
    };
    let mut coordinator = SelectionTranslationCoordinator::new(automation, 500);
    let current = Ticket::new(3, 41, 2, 9);
    let stale = Ticket::new(3, 41, 1, 8);

    assert!(matches!(
        coordinator.trigger(current, SelectionLanguage::Chinese),
        SelectionAction::Translate { ticket, .. } if ticket == current
    ));
    assert_eq!(
        coordinator.complete(stale, "旧结果"),
        SelectionCompletion::Stale {
            ticket: stale,
            activity: "已忽略过期翻译结果",
        }
    );
    assert_eq!(
        coordinator.complete(current, "你好"),
        SelectionCompletion::Accepted {
            ticket: current,
            text: "你好".to_owned(),
            activity: "翻译完成",
        }
    );
    assert_eq!(coordinator.active_ticket(), None);
}

#[test]
fn chinese_selection_uses_requested_english_target() {
    let automation = FakeAutomation {
        result: Ok(AutomationSelection::readable(FocusId::new(8), "请求超时")),
    };
    let mut coordinator = SelectionTranslationCoordinator::new(automation, 500);

    assert!(matches!(
        coordinator.trigger(Ticket::new(4, 5, 6, 7), SelectionLanguage::English),
        SelectionAction::Translate {
            source: SelectionLanguage::Chinese,
            target: SelectionLanguage::English,
            ..
        }
    ));
}

#[test]
fn fallback_supersedes_an_in_flight_ticket() {
    let automation = QueueAutomation {
        results: vec![
            Ok(AutomationSelection::readable(FocusId::new(1), "first")),
            Ok(AutomationSelection::password(FocusId::new(2))),
        ],
    };
    let mut coordinator = SelectionTranslationCoordinator::new(automation, 500);
    let first = Ticket::new(1, 2, 3, 4);
    let second = Ticket::new(1, 2, 4, 5);

    assert!(matches!(
        coordinator.trigger(first, SelectionLanguage::Chinese),
        SelectionAction::Translate { ticket, .. } if ticket == first
    ));
    assert!(matches!(
        coordinator.trigger(second, SelectionLanguage::Chinese),
        SelectionAction::Fallback {
            ticket,
            reason: fb_core::SelectionFallbackReason::PasswordProtected,
            ..
        } if ticket == second
    ));
    assert_eq!(
        coordinator.complete(first, "late"),
        SelectionCompletion::Stale {
            ticket: first,
            activity: "已忽略过期翻译结果",
        }
    );
    assert_eq!(coordinator.active_ticket(), None);
}

#[derive(Debug)]
struct QueueAutomation {
    results: Vec<Result<AutomationSelection, fb_core::SelectionQueryError>>,
}

impl SelectionAutomation for QueueAutomation {
    fn query(&mut self) -> Result<AutomationSelection, fb_core::SelectionQueryError> {
        self.results.remove(0)
    }
}
