use fb_language::{
    CancelDisposition, LanguageTaskCoordinator, LanguageTaskFailure, LanguageTaskProcess,
    LanguageTaskRequest, LanguageTaskResponse, OfflineLanguageTaskProcess, ProcessRestart,
    TaskEvent, TaskStage,
};

struct FakeProcess {
    submitted: Vec<LanguageTaskRequest>,
    cancelled: Vec<fb_language::LanguageTicket>,
    fail_cancel: bool,
    cancel_disposition: CancelDisposition,
}
impl Default for FakeProcess {
    fn default() -> Self {
        Self {
            submitted: Vec::new(),
            cancelled: Vec::new(),
            fail_cancel: false,
            cancel_disposition: CancelDisposition::AwaitingAck,
        }
    }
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
        if self.fail_cancel {
            return Err(LanguageTaskFailure::ProcessUnavailable);
        }
        Ok(self.cancel_disposition)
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

#[test]
fn same_source_update_purges_queued_old_revision_before_dispatch() {
    let mut manager = LanguageTaskCoordinator::new(
        FakeProcess {
            cancel_disposition: CancelDisposition::Acknowledged,
            ..FakeProcess::default()
        },
        1,
    );
    let running = request(1, 1, 7);
    let old_waiting = request(2, 1, 7);
    let other = request(3, 1, 8);
    let update = request(4, 2, 7);
    manager.submit(running.clone()).unwrap();
    manager.submit(old_waiting).unwrap();
    manager.submit(other.clone()).unwrap();
    manager.submit(update.clone()).unwrap();
    assert_eq!(manager.waiting_len(), 1);
    assert_eq!(manager.current_ticket(), Some(other.ticket()));
    assert_eq!(manager.retryable(update.ticket()), None);
}

#[test]
fn submit_rejects_request_target_that_disagrees_with_ticket() {
    let mut manager = LanguageTaskCoordinator::new(FakeProcess::default(), 1);
    let ticket = fb_language::LanguageTicket::new(1, 7, 1, 1, "resource-v1")
        .for_language(fb_language::Language::English, 1);
    let request = LanguageTaskRequest::new(
        ticket.clone(),
        "Hello",
        fb_language::Language::Chinese,
        fb_language::Language::Chinese,
    );
    assert_eq!(
        manager.submit(request.clone()),
        Err(LanguageTaskFailure::TicketMismatch)
    );
    assert_eq!(manager.retryable(ticket), Some(&request));
}

#[test]
fn failed_cancel_preserves_new_intent_and_restores_cancel_state() {
    let mut manager = LanguageTaskCoordinator::new(
        FakeProcess {
            fail_cancel: true,
            ..FakeProcess::default()
        },
        1,
    );
    let old = request(1, 1, 7);
    let update = request(2, 2, 7);
    manager.submit(old.clone()).unwrap();
    assert_eq!(
        manager.submit(update.clone()),
        Err(LanguageTaskFailure::ProcessUnavailable)
    );
    assert!(!manager.is_cancel_requested(old.ticket()));
    assert_eq!(manager.retryable(update.ticket()), Some(&update));
}

#[test]
fn offline_process_bridge_produces_a_ticket_bound_response() {
    let mut process = OfflineLanguageTaskProcess::default();
    let ticket = fb_language::LanguageTicket::new(1, 7, 1, 1, "1.0.0");
    let request = LanguageTaskRequest::new(
        ticket.clone(),
        "Hello",
        fb_language::Language::English,
        fb_language::Language::Chinese,
    );
    process.submit(&request).unwrap();
    let response = process.take_response().unwrap();
    assert_eq!(response.ticket, ticket);
    assert_eq!(response.text, "你好");
    assert_eq!(response.resource_version, "1.0.0");
}

#[test]
fn offline_process_bridge_uses_injected_resource_version() {
    let mut process = OfflineLanguageTaskProcess::with_resource_version("2.0.0");
    let ticket = fb_language::LanguageTicket::new(1, 7, 1, 1, "2.0.0");
    let request = LanguageTaskRequest::new(
        ticket,
        "Hello",
        fb_language::Language::English,
        fb_language::Language::Chinese,
    );
    process.submit(&request).unwrap();
    assert_eq!(process.take_response().unwrap().resource_version, "2.0.0");
}

#[test]
fn offline_process_bridge_ignores_empty_resource_version_updates() {
    let mut process = OfflineLanguageTaskProcess::with_resource_version("2.0.0");
    process.set_resource_version(" ");
    let ticket = fb_language::LanguageTicket::new(1, 7, 1, 1, "2.0.0");
    let request = LanguageTaskRequest::new(
        ticket,
        "Hello",
        fb_language::Language::English,
        fb_language::Language::Chinese,
    );
    process.submit(&request).unwrap();
    assert_eq!(process.take_response().unwrap().resource_version, "2.0.0");
}
