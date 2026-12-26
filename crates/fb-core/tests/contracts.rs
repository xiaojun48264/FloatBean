use fb_core::{
    AdapterError, CancellationToken, CaptureFrame, CaptureId, CaptureRequest, CaptureSource,
    CpuMetricsSource, ErrorCode, Language, LanguageJob, LanguageJobStage, LanguageProcess,
    LanguageRequest, LanguageResponse, MemoryMetricsSource, MonitorSource, MonotonicClock,
    OutputRequest, OutputSink, RectPx, Revision, RevisionSet, Session, SessionInvalidationReason,
    Snapshot, TestCaptureSource, TestClock, TestCpuMetricsSource, TestLanguageProcess,
    TestMemoryMetricsSource, TestMonitorSource, TestOutputSink, Ticket, TicketGate,
};

#[test]
fn stale_ticket_cannot_clear_new_job() {
    let mut gate = TicketGate::default();
    let old = Ticket::new(1, 10, 2, 7);
    let current = Ticket::new(1, 10, 3, 8);
    gate.begin(current);
    assert!(!gate.complete(old));
    assert_eq!(gate.current(), Some(current));
    assert!(gate.complete(current));
    assert_eq!(gate.current(), None);
}

#[test]
fn revision_changes_invalidate_translation_and_export_preview() {
    let mut versions = RevisionSet::default();
    let first = versions.start_input();
    versions.mark_translation(first);
    let first_translation = versions.translation().unwrap();
    assert!(versions.translation_is_current(first_translation));
    versions.mark_export(first);
    let first_export = versions.export().unwrap();
    assert!(versions.export_is_current(first));

    let translation_version = versions.bump_translation().unwrap();
    assert_ne!(translation_version, first_translation);
    assert!(!versions.translation_is_current(first_translation));
    assert!(versions.translation_is_current(translation_version));
    let export_version = versions.bump_export().unwrap();
    assert_ne!(export_version, translation_version);
    assert_ne!(export_version, first_export);
    assert!(versions.export_is_current(first));

    let second = versions.bump_input();
    assert_ne!(second, first);
    assert!(!versions.translation_is_current(first));
    assert!(!versions.export_is_current(first));
    assert_eq!(versions.translation(), None);
    assert_eq!(versions.export(), None);
}

#[test]
fn same_input_old_translation_and_export_tokens_are_stale_after_each_bump() {
    let mut versions = RevisionSet::default();
    let input = versions.input();
    versions.mark_translation(input);
    let translation_before = versions.translation().unwrap();
    assert!(versions.mark_export(translation_before));
    let export_before = versions.export().unwrap();

    let translation_after = versions.bump_translation().unwrap();
    assert!(!versions.translation_is_current(translation_before));
    assert!(versions.translation_is_current(translation_after));

    assert!(!versions.mark_export(translation_before));
    assert!(!versions.export_is_current(input));

    let export_after = versions.bump_export().unwrap();
    assert_ne!(export_after, export_before);
    assert!(versions.export_is_current(input));
}

#[test]
fn export_currentness_tracks_input_when_translation_token_changes() {
    let mut versions = RevisionSet::new(Revision::new(0));
    let input = versions.input();
    assert!(versions.mark_translation(input));

    let translation_token = versions.bump_translation().unwrap();
    assert_eq!(translation_token, Revision::new(1));
    assert!(versions.mark_export(translation_token));
    assert!(versions.export_is_current(input));

    let next_input = versions.bump_input();
    assert_eq!(next_input, Revision::new(1));
    assert!(!versions.export_is_current(input));
}

#[test]
fn injected_clock_controls_snapshot_time_without_system_time() {
    let clock = TestClock::new(1234);
    let snapshot = Snapshot::at(clock.now(), "display".into(), vec![]);
    assert_eq!(snapshot.end_time().as_millis(), 1234);
    clock.set(5678);
    assert_eq!(clock.now().as_millis(), 5678);
}

#[test]
fn cancellation_is_explicit_and_adapter_reports_unified_code() {
    let cancel = CancellationToken::new();
    cancel.cancel();
    let mut process = TestLanguageProcess::default();
    let request = LanguageRequest::new(
        "hello",
        Language::English,
        Language::Chinese,
        Ticket::new(1, 1, 1, 1),
    );
    let result = process.execute(request, &cancel);
    assert_eq!(result, Err(AdapterError::new(ErrorCode::Cancelled)));
}

#[test]
fn language_job_transitions_reject_invalid_results_after_cancel() {
    let mut job = LanguageJob::new(
        1,
        5,
        RevisionSet::default().input(),
        Language::English,
        Language::Chinese,
    );
    assert_eq!(job.stage(), LanguageJobStage::Queued);
    job.cancel().unwrap();
    assert_eq!(job.stage(), LanguageJobStage::Cancelled);
    assert!(job.complete(LanguageResponse::new("late".into())).is_err());
}

#[test]
fn session_reason_is_preserved_when_invalidated() {
    let mut session = Session::new(42);
    session
        .invalidate(SessionInvalidationReason::SourceChanged)
        .unwrap();
    assert_eq!(
        session.invalidation_reason(),
        Some(SessionInvalidationReason::SourceChanged)
    );
    assert!(
        session
            .invalidate(SessionInvalidationReason::Locked)
            .is_err()
    );
}

#[test]
fn test_adapters_share_the_same_cancellation_and_error_contract() {
    let token = CancellationToken::new();
    let mut monitor = TestMonitorSource::new();
    let monitor_error = monitor
        .sample(
            fb_core::MonitorRequest {
                at: fb_core::MonoTime::from_millis(1),
            },
            &token,
        )
        .unwrap_err();
    assert_eq!(monitor_error.code(), ErrorCode::Unavailable);

    let mut capture = TestCaptureSource::new();
    capture.push(Ok(CaptureFrame {
        width: 1,
        height: 1,
        rgba8: vec![0, 0, 0, 255],
    }));
    let frame = capture
        .capture(
            CaptureRequest {
                capture: CaptureId::new(1),
                rect_px: RectPx::new(0, 0, 1, 1),
            },
            &token,
        )
        .unwrap();
    assert_eq!(frame.width, 1);

    let mut sink = TestOutputSink::new();
    let receipt = sink
        .write(
            OutputRequest {
                capture: CaptureId::new(1),
                revision: Revision::new(1),
            },
            b"png",
            &token,
        )
        .unwrap();
    assert_eq!(receipt.bytes_written, 3);

    token.cancel();
    let mut process = TestLanguageProcess::new();
    let error = process
        .execute(
            LanguageRequest::new(
                "text".to_string(),
                Language::Auto,
                Language::English,
                Ticket::new(1, 1, 1, 1),
            ),
            &token,
        )
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::Cancelled);
}

#[test]
fn metric_memory_adapters_are_replaceable_and_cancellable() {
    let token = CancellationToken::new();
    let mut cpu = TestCpuMetricsSource::new();
    cpu.push(Ok(fb_core::CpuCounterSnapshot::from_logical(vec![
        fb_core::LogicalProcessorCounter::new(10, 4),
    ])));
    let counters = cpu
        .read_cpu(
            fb_core::MonitorRequest {
                at: fb_core::MonoTime::from_millis(1),
            },
            &token,
        )
        .unwrap();
    assert_eq!(counters.total_ticks, 10);
    assert_eq!(counters.idle_ticks, 4);

    let mut memory = TestMemoryMetricsSource::new();
    memory.push(Ok(fb_core::MemoryCounterSnapshot::new(32, 12)));
    let reading = memory
        .read_memory(
            fb_core::MonitorRequest {
                at: fb_core::MonoTime::from_millis(1),
            },
            &token,
        )
        .unwrap();
    assert_eq!(reading, fb_core::MemoryCounterSnapshot::new(32, 12));

    token.cancel();
    assert_eq!(
        cpu.read_cpu(
            fb_core::MonitorRequest {
                at: fb_core::MonoTime::from_millis(2),
            },
            &token,
        )
        .unwrap_err()
        .code(),
        ErrorCode::Cancelled
    );
    assert_eq!(
        memory
            .read_memory(
                fb_core::MonitorRequest {
                    at: fb_core::MonoTime::from_millis(2),
                },
                &token,
            )
            .unwrap_err()
            .code(),
        ErrorCode::Cancelled
    );
}

#[test]
fn error_codes_distinguish_failure_modes() {
    let codes = [
        ErrorCode::Cancelled,
        ErrorCode::TimedOut,
        ErrorCode::Rejected,
        ErrorCode::Unavailable,
        ErrorCode::Crashed,
    ];
    for (index, code) in codes.iter().enumerate() {
        assert_eq!(AdapterError::new(*code).code(), *code);
        assert!(codes[index + 1..].iter().all(|other| other != code));
    }
}

#[test]
fn export_token_currentness_tracks_export_token_and_input_lineage() {
    let mut versions = RevisionSet::new(Revision::new(0));
    let input = versions.input();
    assert!(versions.mark_translation(input));
    assert_eq!(versions.bump_translation(), Some(Revision::new(1)));
    let translation = versions.translation().unwrap();
    assert!(versions.mark_export(translation));
    let old_export = versions.export().unwrap();
    assert!(versions.export_token_is_current(old_export));
    assert!(versions.export_is_current(input));

    let current_export = versions.bump_export().unwrap();
    assert_ne!(current_export, old_export);
    assert!(!versions.export_token_is_current(old_export));
    assert!(versions.export_token_is_current(current_export));
    assert!(versions.export_is_current(input));

    versions.bump_input();
    assert!(!versions.export_token_is_current(current_export));
    assert!(!versions.export_is_current(input));
}
