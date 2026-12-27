use fb_language::{
    CropError, Handshake, MaskedCrop, OcrCoordinator, OcrFailure, OcrOutcome, OcrProcess,
    OcrRequest, OcrResponse, OcrTicket, ResourceState,
};

#[derive(Default)]
struct FakeProcess {
    submissions: Vec<OcrTicket>,
    cancellations: Vec<OcrTicket>,
}
impl OcrProcess for FakeProcess {
    fn handshake(&mut self) -> Result<Handshake, OcrFailure> {
        Ok(Handshake::new(1, 7, true))
    }
    fn submit(&mut self, request: &OcrRequest) -> Result<(), OcrFailure> {
        self.submissions.push(request.ticket);
        Ok(())
    }
    fn cancel(&mut self, ticket: OcrTicket) -> Result<(), OcrFailure> {
        self.cancellations.push(ticket);
        Ok(())
    }
}

fn crop() -> MaskedCrop {
    MaskedCrop::new(1, 1, vec![0, 0, 0, 255]).unwrap()
}
fn make_request(job: u64, revision: u64) -> OcrRequest {
    OcrRequest::new(crop(), OcrTicket::new(7, 11, revision, job))
}

fn make_request_at_epoch(epoch: u32, job: u64, revision: u64) -> OcrRequest {
    OcrRequest::new(crop(), OcrTicket::new(epoch, 11, revision, job))
}

#[test]
fn accepts_only_a_valid_masked_crop_and_keeps_pixels_owned() {
    let input = MaskedCrop::new(1, 1, vec![1, 2, 3, 255]).unwrap();
    assert_eq!(input.width(), 1);
    assert_eq!(input.height(), 1);
    assert_eq!(input.rgba8(), &[1, 2, 3, 255]);
    assert!(MaskedCrop::new(1, 1, vec![0; 3]).is_err());
    assert_eq!(
        MaskedCrop::new(8192, 8192, Vec::new()),
        Err(CropError::TooLarge)
    );
}

#[test]
fn handshake_and_english_chinese_results_work_offline() {
    let mut coordinator =
        OcrCoordinator::new(FakeProcess::default(), ResourceState::Ready).unwrap();
    let english = make_request(1, 1);
    coordinator.submit(english.clone()).unwrap();
    let result = coordinator
        .complete(OcrResponse::text(english.ticket, "Hello"))
        .unwrap();
    assert_eq!(result.outcome, OcrOutcome::Text("Hello".into()));
    let chinese = make_request(2, 2);
    coordinator.submit(chinese.clone()).unwrap();
    let result = coordinator
        .complete(OcrResponse::text(chinese.ticket, "你好"))
        .unwrap();
    assert_eq!(result.outcome, OcrOutcome::Text("你好".into()));
}

#[test]
fn empty_text_and_missing_resource_preserve_screenshot_fallback() {
    let mut ready = OcrCoordinator::new(FakeProcess::default(), ResourceState::Ready).unwrap();
    let request = make_request(1, 1);
    ready.submit(request.clone()).unwrap();
    let empty = ready
        .complete(OcrResponse::text(request.ticket, ""))
        .unwrap();
    assert_eq!(empty.outcome, OcrOutcome::Empty);
    assert!(empty.keep_screenshot());

    let mut missing = OcrCoordinator::new(FakeProcess::default(), ResourceState::Missing).unwrap();
    let request = make_request(2, 1);
    let error = missing.submit(request).unwrap_err();
    assert_eq!(error, OcrFailure::ResourceMissing);
    assert!(missing.keep_screenshot());
    assert!(!missing.translation_available());
}

#[test]
fn stale_response_is_discarded_and_releases_queue_slot() {
    let mut coordinator =
        OcrCoordinator::new(FakeProcess::default(), ResourceState::Ready).unwrap();
    let first = make_request(1, 1);
    let second = make_request(2, 2);
    coordinator.submit(first.clone()).unwrap();
    coordinator.submit(second.clone()).unwrap();
    assert_eq!(coordinator.in_flight(), 2);
    let discarded = coordinator
        .complete(OcrResponse::text(first.ticket, "old"))
        .unwrap();
    assert_eq!(discarded.outcome, OcrOutcome::Text("old".into()));
    coordinator.invalidate(first.ticket.revision + 1);
    let late = coordinator
        .complete(OcrResponse::text(first.ticket, "late"))
        .unwrap();
    assert!(late.discarded);
    assert_eq!(coordinator.in_flight(), 1);
}

#[test]
fn cancellation_and_timeout_do_not_accept_late_result() {
    let mut coordinator =
        OcrCoordinator::new(FakeProcess::default(), ResourceState::Ready).unwrap();
    let request = make_request(1, 1);
    coordinator.submit(request.clone()).unwrap();
    coordinator.cancel(request.ticket).unwrap();
    let late = coordinator
        .complete(OcrResponse::text(request.ticket, "late"))
        .unwrap();
    assert!(late.discarded);
    assert_eq!(coordinator.in_flight(), 0);
    let request = make_request(2, 1);
    coordinator.submit(request.clone()).unwrap();
    coordinator
        .fail(request.ticket, OcrFailure::Timeout)
        .unwrap();
    assert_eq!(coordinator.in_flight(), 0);
    assert!(coordinator.keep_screenshot());
}

#[test]
fn diagnostics_never_contain_ocr_body() {
    let mut coordinator =
        OcrCoordinator::new(FakeProcess::default(), ResourceState::Ready).unwrap();
    let request = make_request(1, 1);
    coordinator.submit(request.clone()).unwrap();
    coordinator
        .complete(OcrResponse::text(request.ticket, "secret body"))
        .unwrap();
    let diagnostics = coordinator.diagnostics();
    assert!(
        diagnostics
            .iter()
            .all(|entry| !entry.to_string().contains("secret body"))
    );
}

#[test]
fn rejects_tickets_from_a_previous_process_epoch_after_restart() {
    let mut coordinator =
        OcrCoordinator::new(FakeProcess::default(), ResourceState::Ready).unwrap();
    let old_ticket = make_request_at_epoch(6, 1, 1);
    assert_eq!(
        coordinator.submit(old_ticket),
        Err(OcrFailure::EpochMismatch)
    );
    assert_eq!(coordinator.in_flight(), 0);
    assert_eq!(coordinator.diagnostics()[0].code, OcrFailure::EpochMismatch);
}
