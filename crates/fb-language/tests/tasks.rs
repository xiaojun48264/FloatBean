use fb_language::{
    CancelDisposition, LanguageTaskCoordinator, LanguageTaskFailure, LanguageTaskProcess,
    LanguageTaskRequest, LanguageTaskResponse, ProcessRestart, TaskEvent, TaskStage,
};

#[derive(Default)]
struct FakeProcess {
    submitted: Vec<LanguageTaskRequest>,
    cancelled: Vec<fb_language::LanguageTicket>,
}
impl LanguageTaskProcess for FakeProcess {
    fn submit(&mut self, request: &LanguageTaskRequest) -> Result<(), LanguageTaskFailure> {
        self.submitted.push(request.clone());
        Ok(())
    }
    fn cancel(
        &mut self,
        ticket: fb_language::LanguageTicket,
    ) -> Result<CancelDisposition, LanguageTaskFailure> {
        self.cancelled.push(ticket);
        Ok(CancelDisposition::AwaitingAck)
    }
}

fn request(job: u64, revision: u64, source: u64) -> LanguageTaskRequest {
    LanguageTaskRequest::new(
        fb_language::LanguageTicket::new(1, source, revision, job, "resource-v1"),
        "Hello",
        fb_language::Language::English,
        fb_language::Language::Chinese,
    )
}

#[test]
fn admits_one_running_and_two_waiting_then_preserves_overflow_for_retry() {
    let mut manager = LanguageTaskCoordinator::new(FakeProcess::default(), 1);
    let first = request(1, 1, 7);
    let second = request(2, 1, 8);
    let third = request(3, 1, 9);
    let fourth = request(4, 1, 10);
    assert_eq!(manager.submit(first.clone()), Ok(TaskStage::Running));
    assert_eq!(manager.submit(second.clone()), Ok(TaskStage::Queued));
    assert_eq!(manager.submit(third.clone()), Ok(TaskStage::Queued));
    assert_eq!(
        manager.submit(fourth.clone()),
        Err(LanguageTaskFailure::QueueFull)
    );
    assert_eq!(manager.retryable(fourth.ticket()), Some(&fourth));
    assert_eq!(manager.waiting_len(), 2);
}

#[test]
fn same_source_update_cancels_old_task_and_keeps_new_intent() {
    let mut manager = LanguageTaskCoordinator::new(FakeProcess::default(), 1);
    let old = request(1, 1, 7);
    let update = request(2, 2, 7);
    manager.submit(old.clone()).unwrap();
    manager.submit(update.clone()).unwrap();
    assert!(manager.is_cancel_requested(old.ticket()));
    assert!(manager.retryable(old.ticket()).is_none());
    assert_eq!(manager.current_ticket(), Some(old.ticket()));
    manager.cancel_ack(old.ticket()).unwrap();
    assert_eq!(manager.current_ticket(), Some(update.ticket()));
}

#[test]
fn cancel_ack_and_timeout_release_slot_but_late_result_is_discarded() {
    let mut manager = LanguageTaskCoordinator::new(FakeProcess::default(), 1);
    let first = request(1, 1, 7);
    let next = request(2, 1, 8);
    manager.submit(first.clone()).unwrap();
    manager.submit(next.clone()).unwrap();
    assert_eq!(
        manager.cancel(first.ticket()),
        Ok(CancelDisposition::AwaitingAck)
    );
    assert!(
        manager
            .accept(LanguageTaskResponse::success(first.ticket(), "旧"))
            .discarded
    );
    assert_eq!(manager.current_ticket(), Some(next.ticket()));
    manager.cancel(next.ticket()).unwrap();
    manager.cancel_timeout(next.ticket()).unwrap();
    assert_eq!(manager.current_ticket(), None);
}

#[test]
fn restart_invalidates_epoch_and_explicit_retry_gets_new_job() {
    let mut manager = LanguageTaskCoordinator::new(FakeProcess::default(), 1);
    let request = request(10, 3, 4);
    manager.submit(request.clone()).unwrap();
    assert_eq!(
        manager.restart(),
        ProcessRestart {
            old_epoch: 1,
            new_epoch: 2
        }
    );
    assert!(
        manager
            .accept(LanguageTaskResponse::success(request.ticket(), "late"))
            .discarded
    );
    let retry = manager.retry(request.ticket()).unwrap();
    assert_eq!(retry.ticket().epoch, 2);
    assert_eq!(retry.ticket().job, 11);
    assert_eq!(manager.submit(retry.clone()), Ok(TaskStage::Running));
}

#[test]
fn completion_adds_activity_and_tray_without_focus_change() {
    let mut manager = LanguageTaskCoordinator::new(FakeProcess::default(), 1);
    let request = request(1, 1, 7);
    manager.submit(request.clone()).unwrap();
    let result = manager.accept(LanguageTaskResponse::success(request.ticket(), "你好"));
    assert!(!result.discarded);
    assert_eq!(result.focus_policy(), fb_language::FocusPolicy::Preserve);
    assert!(
        manager
            .events()
            .iter()
            .any(|event| matches!(event, TaskEvent::ActivityPrompt { .. }))
    );
    assert_eq!(manager.tray_entries().len(), 1);
}

#[test]
fn resource_version_mismatch_is_discarded_and_releases_slot() {
    let mut manager = LanguageTaskCoordinator::new(FakeProcess::default(), 1)
        .with_resource_version("resource-v1");
    let request = request(1, 1, 7);
    manager.submit(request.clone()).unwrap();
    let stale =
        LanguageTaskResponse::success(request.ticket(), "旧").with_resource_version("resource-v0");
    assert!(manager.accept(stale).discarded);
    assert_eq!(manager.current_ticket(), None);
}

#[test]
fn accepted_result_dispatches_the_next_waiting_task() {
    let mut manager = LanguageTaskCoordinator::new(FakeProcess::default(), 1);
    let first = request(1, 1, 7);
    let next = request(2, 1, 8);
    manager.submit(first.clone()).unwrap();
    manager.submit(next.clone()).unwrap();
    assert!(
        !manager
            .accept(LanguageTaskResponse::success(first.ticket(), "好"))
            .discarded
    );
    assert_eq!(manager.current_ticket(), Some(next.ticket()));
}
