//! A test double for exercising successful routing. Excluded from all installed binaries.
use fb_language::{
    Language, ResourceManifest, ResourceState, TranslationFailure, TranslationService, Translator,
};
pub struct Stub;
impl Translator for Stub {
    fn translate(
        &mut self,
        _: Language,
        target: Language,
        text: &str,
    ) -> Result<String, TranslationFailure> {
        match text {
            "Hello" => Ok("你好".into()),
            "你好" => Ok("Hello".into()),
            _ => fb_language::fixed_quality_cases(target)
                .into_iter()
                .find(|c| c.source == text)
                .map(|c| c.expected)
                .ok_or(TranslationFailure::UnsupportedDirection),
        }
    }
}
pub fn service() -> TranslationService<Stub> {
    let manifest = |direction| {
        ResourceManifest::from_content(direction, "stub", "1.0.0", "test", "MIT", vec![1], 1)
    };
    let mut service = TranslationService::new(
        Stub,
        ResourceState::Ready,
        manifest(Language::Chinese),
        manifest(Language::English),
    )
    .unwrap();
    for direction in [Language::Chinese, Language::English] {
        let report = service.quality_report(direction);
        service.apply_quality_report(report);
    }
    service
}
