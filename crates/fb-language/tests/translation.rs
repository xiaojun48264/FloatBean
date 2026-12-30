mod common;

#[test]
fn hy_mt3_package_has_a_pinned_cpu_model_and_requires_local_resources() {
    use fb_language::translation::{hy_mt3_files, hy_mt3_resources_present};
    let files = hy_mt3_files().expect("complete packaged Hy-MT3 manifest");
    assert!(files.contains(&(
        "model.onnx.data",
        1_254_119_936,
        "cb51aa6ca17315fb0ab9a3ed1c41f79d9e2ec8207d6eb22d40505eb831a3c321",
    )));
    assert!(!hy_mt3_resources_present(std::path::Path::new("resources")));
}

#[test]
fn hy_mt3_routes_both_directions_and_rejects_stale_resource_versions() {
    let mut service = TranslationService::hy_mt3(common::Stub);
    for (target, text, expected) in [
        (Language::Chinese, "Hello", "你好"),
        (Language::English, "你好", "Hello"),
    ] {
        let request = TranslationRequest::new(1, 2, 3, 4, Language::Auto, target, 5, text);
        let outdated = request
            .clone()
            .with_resource_version("opus-mt-int8-beam4-v1");
        assert_eq!(
            service.translate(outdated),
            Err(TranslationFailure::ResourceVersionMismatch)
        );
        let result = service.translate(request).unwrap();
        assert_eq!(result.resource_version, "hy-mt3-1.8b-ort-int4-v1");
        assert_eq!(result.text, expected);
    }
    assert!(!service.direction_available(Language::Auto));
}
use fb_language::{
    DeterministicTranslator, Language, QualityCase, QualityReport, ResourceManifest, ResourceState,
    TranslationFailure, TranslationRequest, TranslationService, detect_language, evaluate_quality,
    fixed_quality_cases,
};

fn manifest(direction: Language) -> ResourceManifest {
    ResourceManifest::from_content(
        direction,
        "1.2.0",
        "model.bin",
        "vocab.json",
        "MIT",
        b"test-resource-content".to_vec(),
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
        common::Stub,
        ResourceState::Ready,
        manifest(Language::Chinese),
        manifest(Language::English),
    )
    .unwrap();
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
        common::Stub,
        ResourceState::Ready,
        manifest(Language::Chinese),
        manifest(Language::English),
    )
    .unwrap();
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
    let mut service = common::service();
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
    let service = TranslationService::new(
        common::Stub,
        ResourceState::Ready,
        bad,
        manifest(Language::English),
    )
    .unwrap();
    assert!(!service.direction_available(Language::Chinese));
    assert!(service.direction_available(Language::English));
}

#[test]
fn offline_availability_is_independent_of_missing_or_low_quality_scores() {
    let mut service = TranslationService::new(
        DeterministicTranslator,
        ResourceState::Ready,
        manifest(Language::Chinese),
        manifest(Language::English),
    )
    .unwrap();
    for direction in [Language::Chinese, Language::English] {
        assert!(service.direction_available(direction));
        let report = service.quality_report(direction);
        assert!(!report.passed());
        assert!(service.direction_available(direction));
    }
}

#[test]
fn diagnostic_benchmark_requires_all_key_cases_and_ninety_five_percent() {
    let mut cases = Vec::with_capacity(100);
    cases.push(QualityCase::new("Hello", "你好", true));
    cases.push(QualityCase::new("No", "不", true));
    cases.push(QualityCase::new("42", "42", false));
    cases.push(QualityCase::new("Button", "按钮", false));
    for index in 4..100 {
        cases.push(QualityCase::new(
            format!("case-{index}"),
            format!("case-{index}"),
            index < 22,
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
fn both_evaluators_score_matches_misses_and_failures_identically() {
    let cases = [
        QualityCase::new("Good morning", "早上好", true),
        QualityCase::new("Hello", "错误答案", false),
        QualityCase::new("", "空输入", true),
    ];
    let expected = evaluate_quality(Language::Chinese, &cases, |text| match text {
        "Good morning" => Some("早上好"),
        "Hello" => Some("你好"),
        _ => None,
    });
    let actual = fb_language::evaluate_translator_quality(
        Language::Chinese,
        &cases,
        &mut DeterministicTranslator,
    );
    assert_eq!(actual, expected);
    assert_eq!((actual.total, actual.correct), (3, 1));
    assert_eq!((actual.key_total, actual.key_correct), (2, 1));
}

#[test]
fn quality_report_can_be_serialized_without_text_or_network() {
    let report = QualityReport::new(Language::English, 100, 96, 20, 20);
    let text = report.to_string();
    assert!(text.contains("english"));
    assert!(!text.contains("Hello"));
    assert!(!text.contains("http"));
}

#[test]
fn fixed_corpus_runs_one_hundred_cases_per_direction() {
    for direction in [Language::Chinese, Language::English] {
        let cases = fixed_quality_cases(direction);
        assert_eq!(cases.len(), 100);
        assert_eq!(cases.iter().filter(|case| case.key).count(), 20);
        let mut category_counts = std::collections::BTreeMap::new();
        for case in &cases {
            *category_counts
                .entry(case.category.as_str())
                .or_insert(0usize) += 1;
        }
        assert_eq!(category_counts.len(), 5);
        assert!(category_counts.values().all(|count| *count == 20));
        assert_eq!(
            cases
                .iter()
                .map(|c| c.source.as_str())
                .collect::<std::collections::HashSet<_>>()
                .len(),
            100
        );
        let expected_phrase = match direction {
            Language::Chinese => "The request timed out. Please try again later.",
            Language::English => "请求超时，请稍后重试。",
            Language::Auto => unreachable!(),
        };
        assert!(cases.iter().any(|case| case.source == expected_phrase));
        let mut translator = DeterministicTranslator;
        let report = fb_language::evaluate_translator_quality(direction, &cases, &mut translator);
        assert_eq!(report.direction, direction);
        assert_eq!(report.total, 100);
        assert_eq!(
            report.correct, 0,
            "the fixture table must not contain evaluation answers"
        );
        assert_eq!(report.key_total, 20);
        assert_eq!(report.key_correct, 0);
        assert!(!report.passed());
    }
}

#[test]
fn manifest_requires_matching_content_size_and_sha256() {
    let manifest = ResourceManifest::from_content(
        Language::Chinese,
        "model",
        "1",
        "vocabulary",
        "MIT",
        b"abc".to_vec(),
        1,
    );
    assert_eq!(
        manifest.sha256,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert!(manifest.valid_for(Language::Chinese, 1));
    let mut tampered = manifest.clone();
    tampered.size += 1;
    assert!(!tampered.valid_for(Language::Chinese, 1));
    let mut tampered = manifest;
    tampered.content[0] ^= 1;
    assert!(!tampered.valid_for(Language::Chinese, 1));
}

#[test]
fn direction_resource_failures_are_independent() {
    let mut service = TranslationService::new_with_states(
        common::Stub,
        ResourceState::Missing,
        ResourceState::Ready,
        manifest(Language::Chinese),
        manifest(Language::English),
    )
    .unwrap();
    assert!(!service.direction_available(Language::Chinese));
    assert!(service.direction_available(Language::English));
    assert!(service.translation_available());
    let english =
        TranslationRequest::new(1, 1, 1, 1, Language::Chinese, Language::English, 1, "你好");
    assert!(service.translate(english).is_ok());
    let chinese =
        TranslationRequest::new(1, 1, 1, 2, Language::English, Language::Chinese, 1, "Hello");
    assert_eq!(
        service.translate(chinese),
        Err(TranslationFailure::ResourceMissing)
    );
}

#[test]
fn a_claimed_score_without_predictions_never_passes_the_diagnostic() {
    let report = QualityReport::new(Language::Chinese, 100, 100, 20, 20);
    assert!(!report.passed());
}
