use fb_language::{
    DeterministicTranslator, Language, QualityCase, QualityReport, ResourceManifest, ResourceState,
    TranslationFailure, TranslationRequest, TranslationService, detect_language, evaluate_quality,
};

fn manifest(direction: Language) -> ResourceManifest {
    ResourceManifest::new(
        direction,
        "1.2.0",
        "model.bin",
        "vocab.json",
        "MIT",
        "abc123",
        42,
        1,
    )
}

#[test]
fn detects_source_language_without_network() {
    assert_eq!(detect_language("Hello world"), Some(Language::English));
    assert_eq!(detect_language("你好，世界"), Some(Language::Chinese));
    assert_eq!(detect_language(""), None);
}

#[test]
fn translates_both_directions_and_echoes_ticket_fields() {
    let mut service = TranslationService::new(
        DeterministicTranslator::default(),
        ResourceState::Ready,
        manifest(Language::Chinese),
        manifest(Language::English),
    )
    .unwrap();
    service.apply_quality_report(QualityReport::new(Language::Chinese, 100, 100, 20, 20));
    service.apply_quality_report(QualityReport::new(Language::English, 100, 100, 20, 20));
    let request = TranslationRequest::new(
        4,
        9,
        3,
        17,
        Language::English,
        Language::Chinese,
        11,
        "Hello",
    );
    let response = service.translate(request.clone()).unwrap();
    assert_eq!(response.target, Language::Chinese);
    assert_eq!(response.ticket(), request.ticket());
    assert_eq!(response.text, "你好");
    let reverse = TranslationRequest::new(
        4,
        9,
        3,
        18,
        Language::Chinese,
        Language::English,
        12,
        "你好",
    );
    assert_eq!(service.translate(reverse).unwrap().text, "Hello");
}

#[test]
fn stale_input_or_resource_is_rejected_and_screenshot_ocr_remain_available() {
    let mut service = TranslationService::new(
        DeterministicTranslator::default(),
        ResourceState::Ready,
        manifest(Language::Chinese),
        manifest(Language::English),
    )
    .unwrap();
    service.apply_quality_report(QualityReport::new(Language::English, 100, 100, 20, 20));
    let request =
        TranslationRequest::new(1, 2, 3, 4, Language::English, Language::Chinese, 9, "Hello");
    service.set_input_version(3);
    let mut stale = request.clone();
    stale.input_version = 10;
    assert_eq!(
        service.translate(stale),
        Err(TranslationFailure::InputVersionMismatch)
    );
    assert!(service.ocr_available());
    assert!(service.screenshot_available());
}

#[test]
fn auto_source_response_validates_against_resolved_source() {
    let mut service = TranslationService::offline_default();
    let request =
        TranslationRequest::new(1, 2, 3, 4, Language::Auto, Language::Chinese, 9, "Hello");
    let response = service.translate(request.clone()).unwrap();
    assert_eq!(response.source, Language::English);
    assert!(service.validate_response(&request, &response).is_ok());
}

#[test]
fn bad_resource_disables_only_affected_direction() {
    let mut bad = manifest(Language::Chinese);
    bad.sha256 = "".into();
    let mut service = TranslationService::new(
        DeterministicTranslator::default(),
        ResourceState::Ready,
        bad,
        manifest(Language::English),
    )
    .unwrap();
    service.apply_quality_report(QualityReport::new(Language::English, 100, 100, 20, 20));
    assert!(!service.direction_available(Language::Chinese));
    assert!(service.direction_available(Language::English));
}

#[test]
fn missing_quality_report_disables_direction() {
    let service = TranslationService::new(
        DeterministicTranslator::default(),
        ResourceState::Ready,
        manifest(Language::Chinese),
        manifest(Language::English),
    )
    .unwrap();
    assert!(!service.direction_available(Language::Chinese));
    assert!(!service.direction_available(Language::English));
}

#[test]
fn quality_gate_requires_all_key_cases_and_ninety_five_percent() {
    let mut cases = Vec::with_capacity(100);
    cases.push(QualityCase::new("Hello", "你好", true));
    cases.push(QualityCase::new("No", "不", true));
    cases.push(QualityCase::new("42", "42", false));
    cases.push(QualityCase::new("Button", "按钮", false));
    for index in 4..100 {
        cases.push(QualityCase::new(
            format!("case-{index}"),
            format!("case-{index}"),
            false,
        ));
    }
    let report = evaluate_quality(Language::Chinese, &cases, |input| {
        Some(match input {
            "Hello" => "你好",
            "No" => "不",
            "42" => "42",
            "Button" => "按钮",
            input => input,
        })
    });
    assert!(report.passed());
    assert_eq!(report.total, 100);
    assert_eq!(report.correct, 100);
    let failed = evaluate_quality(Language::Chinese, &cases, |_| Some("wrong"));
    assert!(!failed.passed());
    assert_eq!(failed.total, 100);
    assert_eq!(failed.key_correct, 0);
}

#[test]
fn quality_report_can_be_serialized_without_text_or_network() {
    let report = QualityReport::new(Language::English, 100, 96, 20, 20);
    let text = report.to_string();
    assert!(text.contains("english"));
    assert!(!text.contains("Hello"));
    assert!(!text.contains("http"));
}
