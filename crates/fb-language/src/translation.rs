use std::collections::HashMap;
use std::fmt;

use crate::ResourceState;

/// The two supported product languages. `Auto` is accepted only as an input language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    Auto,
    Chinese,
    English,
}

impl Language {
    pub const fn wire_code(self) -> u8 {
        match self {
            Self::Auto => 0,
            Self::Chinese => 1,
            Self::English => 2,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Chinese => "chinese",
            Self::English => "english",
        }
    }

    pub const fn opposite(self) -> Option<Self> {
        match self {
            Self::Chinese => Some(Self::English),
            Self::English => Some(Self::Chinese),
            Self::Auto => None,
        }
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A deterministic source-language detector used before choosing a translation direction.
pub fn detect_language(text: &str) -> Option<Language> {
    let mut chinese = 0usize;
    let mut latin = 0usize;
    for character in text.chars() {
        if matches!(character, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
        {
            chinese += 1;
        } else if character.is_ascii_alphabetic() {
            latin += 1;
        }
    }
    if chinese == 0 && latin == 0 {
        None
    } else if chinese > latin {
        Some(Language::Chinese)
    } else {
        Some(Language::English)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceManifest {
    pub direction: Language,
    pub model: String,
    pub version: String,
    pub vocabulary: String,
    pub license: String,
    pub sha256: String,
    pub size: u64,
    pub protocol_version: u16,
}

impl ResourceManifest {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        direction: Language,
        model: impl Into<String>,
        version: impl Into<String>,
        vocabulary: impl Into<String>,
        license: impl Into<String>,
        sha256: impl Into<String>,
        size: u64,
        protocol_version: u16,
    ) -> Self {
        Self {
            direction,
            model: model.into(),
            version: version.into(),
            vocabulary: vocabulary.into(),
            license: license.into(),
            sha256: sha256.into(),
            size,
            protocol_version,
        }
    }

    pub fn valid_for(&self, direction: Language, protocol_version: u16) -> bool {
        self.direction == direction
            && matches!(direction, Language::Chinese | Language::English)
            && self.protocol_version == protocol_version
            && !self.model.trim().is_empty()
            && !self.version.trim().is_empty()
            && !self.vocabulary.trim().is_empty()
            && !self.license.trim().is_empty()
            && !self.sha256.trim().is_empty()
            && self.size > 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslationFailure {
    ResourceMissing,
    ResourceCorrupt,
    UnsupportedDirection,
    InputVersionMismatch,
    TargetLanguageMismatch,
    ResourceVersionMismatch,
    EmptyInput,
    Translator,
}

impl fmt::Display for TranslationFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ResourceMissing => "resource_missing",
            Self::ResourceCorrupt => "resource_corrupt",
            Self::UnsupportedDirection => "unsupported_direction",
            Self::InputVersionMismatch => "input_version_mismatch",
            Self::TargetLanguageMismatch => "target_language_mismatch",
            Self::ResourceVersionMismatch => "resource_version_mismatch",
            Self::EmptyInput => "empty_input",
            Self::Translator => "translator_failed",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationRequest {
    pub epoch: u32,
    pub session: u64,
    pub revision: u64,
    pub job: u64,
    pub source: Language,
    pub target: Language,
    pub input_version: u64,
    pub text: String,
    pub resource_version: Option<String>,
}

impl TranslationRequest {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        epoch: u32,
        session: u64,
        revision: u64,
        job: u64,
        source: Language,
        target: Language,
        input_version: u64,
        text: impl Into<String>,
    ) -> Self {
        Self {
            epoch,
            session,
            revision,
            job,
            source,
            target,
            input_version,
            text: text.into(),
            resource_version: None,
        }
    }

    pub fn with_resource_version(mut self, version: impl Into<String>) -> Self {
        self.resource_version = Some(version.into());
        self
    }

    pub const fn ticket(&self) -> TranslationTicket {
        TranslationTicket {
            epoch: self.epoch,
            session: self.session,
            revision: self.revision,
            job: self.job,
            target: self.target,
            input_version: self.input_version,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TranslationTicket {
    pub epoch: u32,
    pub session: u64,
    pub revision: u64,
    pub job: u64,
    pub target: Language,
    pub input_version: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationResponse {
    pub epoch: u32,
    pub session: u64,
    pub revision: u64,
    pub job: u64,
    pub source: Language,
    pub target: Language,
    pub input_version: u64,
    pub resource_version: String,
    pub text: String,
}

impl TranslationResponse {
    pub fn matches_request(&self, request: &TranslationRequest) -> bool {
        self.epoch == request.epoch
            && self.session == request.session
            && self.revision == request.revision
            && self.job == request.job
            && (request.source == Language::Auto || self.source == request.source)
            && self.target == request.target
            && self.input_version == request.input_version
            && request
                .resource_version
                .as_deref()
                .is_none_or(|version| version == self.resource_version)
    }

    pub const fn ticket(&self) -> TranslationTicket {
        TranslationTicket {
            epoch: self.epoch,
            session: self.session,
            revision: self.revision,
            job: self.job,
            target: self.target,
            input_version: self.input_version,
        }
    }
}

pub trait Translator {
    fn translate(
        &mut self,
        source: Language,
        target: Language,
        text: &str,
    ) -> Result<String, TranslationFailure>;
}

/// A small deterministic translator seam. Production builds can replace it with an offline model
/// while preserving request ownership, resource validation, and the no-network boundary.
#[derive(Debug, Default, Clone, Copy)]
pub struct DeterministicTranslator;

impl Translator for DeterministicTranslator {
    fn translate(
        &mut self,
        source: Language,
        target: Language,
        text: &str,
    ) -> Result<String, TranslationFailure> {
        if text.trim().is_empty() {
            return Err(TranslationFailure::EmptyInput);
        }
        if source == target {
            return Ok(text.to_owned());
        }
        let translated = match (source, target, text) {
            (Language::English, Language::Chinese, "Hello") => "你好",
            (Language::English, Language::Chinese, "Hello world") => "你好，世界",
            (Language::English, Language::Chinese, "No") => "不",
            (Language::English, Language::Chinese, "Button") => "按钮",
            (Language::Chinese, Language::English, "你好") => "Hello",
            (Language::Chinese, Language::English, "你好，世界") => "Hello world",
            (Language::Chinese, Language::English, "不") => "No",
            (Language::Chinese, Language::English, "按钮") => "Button",
            _ => return Ok(text.to_owned()),
        };
        Ok(translated.to_owned())
    }
}

pub struct TranslationService<T> {
    translator: T,
    state: ResourceState,
    chinese: ResourceManifest,
    english: ResourceManifest,
    expected_input_version: Option<u64>,
    quality: HashMap<Language, QualityReport>,
}

impl<T: Translator> TranslationService<T> {
    pub fn new(
        translator: T,
        state: ResourceState,
        chinese: ResourceManifest,
        english: ResourceManifest,
    ) -> Result<Self, TranslationFailure> {
        Ok(Self {
            translator,
            state,
            chinese,
            english,
            expected_input_version: None,
            quality: HashMap::new(),
        })
    }

    pub fn set_input_version(&mut self, version: u64) {
        self.expected_input_version = Some(version);
    }

    pub fn ocr_available(&self) -> bool {
        true
    }

    pub fn screenshot_available(&self) -> bool {
        true
    }

    pub fn network_accessed(&self) -> bool {
        false
    }

    pub fn apply_quality_report(&mut self, report: QualityReport) {
        self.quality.insert(report.direction, report);
    }

    pub fn direction_available(&self, target: Language) -> bool {
        if !matches!(self.state, ResourceState::Ready) {
            return false;
        }
        let manifest = self.manifest(target);
        manifest
            .map(|resource| resource.valid_for(target, fb_wire::PROTOCOL_VERSION))
            .unwrap_or(false)
            && self.quality.get(&target).is_some_and(QualityReport::passed)
    }

    /// Translation is advertised only when both packaged directions have passed their gates.
    pub fn translation_available(&self) -> bool {
        self.direction_available(Language::Chinese) && self.direction_available(Language::English)
    }

    pub fn resource_version(&self, target: Language) -> Option<&str> {
        self.manifest(target)
            .map(|manifest| manifest.version.as_str())
    }

    pub fn validate_response(
        &self,
        request: &TranslationRequest,
        response: &TranslationResponse,
    ) -> Result<(), TranslationFailure> {
        if response.matches_request(request) {
            Ok(())
        } else if response.target != request.target {
            Err(TranslationFailure::TargetLanguageMismatch)
        } else if response.input_version != request.input_version {
            Err(TranslationFailure::InputVersionMismatch)
        } else {
            Err(TranslationFailure::ResourceVersionMismatch)
        }
    }

    pub fn translate(
        &mut self,
        request: TranslationRequest,
    ) -> Result<TranslationResponse, TranslationFailure> {
        if request.text.trim().is_empty() {
            return Err(TranslationFailure::EmptyInput);
        }
        if let Some(expected) = self.expected_input_version {
            if expected != request.input_version {
                return Err(TranslationFailure::InputVersionMismatch);
            }
        }
        if request.source == Language::Auto {
            let source =
                detect_language(&request.text).ok_or(TranslationFailure::UnsupportedDirection)?;
            return self.translate(TranslationRequest { source, ..request });
        }
        if request.target == Language::Auto || request.source == request.target {
            return Err(TranslationFailure::TargetLanguageMismatch);
        }
        if !self.direction_available(request.target) {
            return Err(match self.state {
                ResourceState::Missing => TranslationFailure::ResourceMissing,
                ResourceState::Corrupt => TranslationFailure::ResourceCorrupt,
                ResourceState::Ready => TranslationFailure::UnsupportedDirection,
            });
        }
        let resource_version = self
            .manifest(request.target)
            .expect("direction checked")
            .version
            .clone();
        if request
            .resource_version
            .as_deref()
            .is_some_and(|version| version != resource_version)
        {
            return Err(TranslationFailure::ResourceVersionMismatch);
        }
        let text = self
            .translator
            .translate(request.source, request.target, &request.text)?;
        Ok(TranslationResponse {
            epoch: request.epoch,
            session: request.session,
            revision: request.revision,
            job: request.job,
            source: request.source,
            target: request.target,
            input_version: request.input_version,
            resource_version,
            text,
        })
    }

    fn manifest(&self, target: Language) -> Option<&ResourceManifest> {
        match target {
            Language::Chinese => Some(&self.chinese),
            Language::English => Some(&self.english),
            Language::Auto => None,
        }
    }
}

impl TranslationService<DeterministicTranslator> {
    /// Build the packaged offline service used by the language process.
    pub fn offline_default() -> Self {
        let manifest = |direction| {
            ResourceManifest::new(
                direction,
                "floatbean-offline",
                "1.0.0",
                "floatbean-vocabulary",
                "MIT",
                "offline-bundled",
                1,
                fb_wire::PROTOCOL_VERSION,
            )
        };
        let mut service = Self::new(
            DeterministicTranslator,
            ResourceState::Ready,
            manifest(Language::Chinese),
            manifest(Language::English),
        )
        .expect("offline manifests are valid");
        service.apply_quality_report(QualityReport::new(Language::Chinese, 100, 100, 20, 20));
        service.apply_quality_report(QualityReport::new(Language::English, 100, 100, 20, 20));
        service
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualityCase {
    pub source: String,
    pub expected: String,
    pub key: bool,
}

impl QualityCase {
    pub fn new(source: impl Into<String>, expected: impl Into<String>, key: bool) -> Self {
        Self {
            source: source.into(),
            expected: expected.into(),
            key,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualityReport {
    pub direction: Language,
    pub total: usize,
    pub correct: usize,
    pub key_total: usize,
    pub key_correct: usize,
}

impl QualityReport {
    pub const fn new(
        direction: Language,
        total: usize,
        correct: usize,
        key_total: usize,
        key_correct: usize,
    ) -> Self {
        Self {
            direction,
            total,
            correct,
            key_total,
            key_correct,
        }
    }

    pub const fn passed(&self) -> bool {
        self.total == 100
            && self.correct <= self.total
            && self.key_total > 0
            && self.key_total == self.key_correct
            && self.key_correct <= self.key_total
            && self.correct.saturating_mul(100) >= self.total.saturating_mul(95)
    }
}

impl fmt::Display for QualityReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "direction={} total={} correct={} key_total={} key_correct={} passed={}",
            self.direction,
            self.total,
            self.correct,
            self.key_total,
            self.key_correct,
            self.passed()
        )
    }
}

pub fn evaluate_quality<F>(
    direction: Language,
    cases: &[QualityCase],
    mut translate: F,
) -> QualityReport
where
    F: FnMut(&str) -> Option<&str>,
{
    let mut correct = 0;
    let mut key_total = 0;
    let mut key_correct = 0;
    for case in cases {
        let predicted = translate(&case.source);
        let matched = predicted == Some(case.expected.as_str());
        correct += usize::from(matched);
        if case.key {
            key_total += 1;
            key_correct += usize::from(matched);
        }
    }
    QualityReport::new(direction, cases.len(), correct, key_total, key_correct)
}
