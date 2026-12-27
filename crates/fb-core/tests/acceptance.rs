use fb_core::{AcceptanceReport, EvidenceRecord, EvidenceStatus};

#[test]
fn report_preserves_first_failure_when_retested() {
    let mut report = AcceptanceReport::new("0.1.0", "Windows 11 x64");
    report.record(
        EvidenceRecord::new("L02", EvidenceStatus::Failed, "first run")
            .with_first_result("password window blocked"),
    );
    report.record(
        EvidenceRecord::new("L02", EvidenceStatus::Passed, "retest")
            .with_retest_result("readable editor"),
    );
    assert_eq!(
        report.records()[0].first_result.as_deref(),
        Some("password window blocked")
    );
    assert_eq!(
        report.records()[0].retest_result.as_deref(),
        Some("readable editor")
    );
}

#[test]
fn report_requires_each_case_to_be_passed_or_explicitly_blocked() {
    let mut report = AcceptanceReport::new("0.1.0", "offline");
    report.record(EvidenceRecord::new(
        "T18",
        EvidenceStatus::Passed,
        "install tests",
    ));
    report.record(EvidenceRecord::new(
        "T19",
        EvidenceStatus::Blocked,
        "interactive Windows session unavailable",
    ));
    assert!(report.complete_or_blocked(&["T18", "T19"]));
    report.add_p0_blocker("real session not available");
    assert!(report.unresolved_p0());
}
