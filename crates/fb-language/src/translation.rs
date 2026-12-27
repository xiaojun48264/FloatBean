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

// The reviewed predictions are build inputs only to the gate. They are never
// passed to the standalone model, which takes only the source string.
pub const MARIAN_VERSION: &str = "opus-mt-int8-beam4-v1";
const MARIAN_FILES: &str = include_str!("../../../engines/marian/files.sha256");
#[path = "../../../engines/marian/src/identity.rs"]
mod identity;

pub fn engine_digest() -> [u8; 32] {
    sha256(identity::inputs().as_bytes())
}

pub fn release_report(target: Language) -> Option<QualityReport> {
    let rows = match target {
        Language::Chinese => include_str!("../../../docs/reports/opus-mt/en-zh.tsv"),
        Language::English => include_str!("../../../docs/reports/opus-mt/zh-en.tsv"),
        Language::Auto => return None,
    };
    let reviewed = include_str!("../../../docs/reports/opus-mt/review.sha256");
    let digest = sha256_hex(
        [
            MARIAN_VERSION,
            &identity::inputs(),
            include_str!("../evaluation/parallel.tsv"),
            rows,
        ]
        .join("\0")
        .replace("\r\n", "\n")
        .as_bytes(),
    );
    if !reviewed
        .lines()
        .any(|line| line == format!("{} {digest}", target.name()))
    {
        return None;
    }
    let cases = fixed_quality_cases(target);
    let mut predictions = Vec::new();
    let mut correct = 0;
    let mut key_correct = 0;
    for (i, row) in rows.lines().skip(1).enumerate() {
        let fields: Vec<_> = row.split('\t').collect();
        let c = cases.get(i)?;
        if fields.len() != 8
            || fields[0].parse::<usize>().ok()? != i + 1
            || fields[1] != c.category
            || fields[2].parse::<bool>().ok()? != c.key
            || fields[3] != c.source
            || fields[4] != c.expected
        {
            return None;
        }
        let hit = fields[5] == c.expected;
        correct += usize::from(hit);
        key_correct += usize::from(hit && c.key);
        predictions.push(Some(fields[5].to_owned()));
    }
    if predictions.len() != cases.len() {
        return None;
    }
    Some(QualityReport::verified(
        target,
        cases.len(),
        correct,
        cases.iter().filter(|c| c.key).count(),
        key_correct,
        quality_proof(target, &cases, &predictions),
    ))
}

pub fn qualified(target: Language) -> bool {
    release_report(target).is_some_and(|r| r.passed())
}

impl<T: Translator> TranslationService<T> {
    /// Only reviewed directions whose native resources were successfully opened
    /// can be advertised. Evaluation goes directly to the engine, outside IPC.
    pub fn marian(translator: T, loaded: [bool; 2]) -> Self {
        let manifest = |direction, license| {
            ResourceManifest::from_content(
                direction,
                "OPUS-MT Marian INT8",
                MARIAN_VERSION,
                "source.spm + vocab.json",
                license,
                MARIAN_FILES.as_bytes().to_vec(),
                fb_wire::PROTOCOL_VERSION,
            )
        };
        let state = |i: usize| {
            if loaded[i] {
                ResourceState::Ready
            } else {
                ResourceState::Missing
            }
        };
        let mut service = Self::new_with_states(
            translator,
            state(0),
            state(1),
            manifest(Language::Chinese, "Apache-2.0"),
            manifest(Language::English, "CC-BY-4.0"),
        )
        .expect("static package manifest");
        for direction in [Language::Chinese, Language::English] {
            if let Some(report) = release_report(direction).filter(QualityReport::passed) {
                service.quality.insert(direction, report);
            }
        }
        service
    }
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
    /// The packaged bytes covered by `size` and `sha256`.
    ///
    /// Keeping the bytes with the manifest gives the language process a single validation path
    /// for both the installer and the runtime. A manifest created with [`ResourceManifest::new`]
    /// has no bytes and therefore cannot pass `valid_for` until `with_content` is called.
    pub content: Vec<u8>,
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
            content: Vec::new(),
        }
    }

    pub fn from_content(
        direction: Language,
        model: impl Into<String>,
        version: impl Into<String>,
        vocabulary: impl Into<String>,
        license: impl Into<String>,
        content: impl Into<Vec<u8>>,
        protocol_version: u16,
    ) -> Self {
        let content = content.into();
        let size = content.len() as u64;
        let sha256 = sha256_hex(&content);
        Self {
            direction,
            model: model.into(),
            version: version.into(),
            vocabulary: vocabulary.into(),
            license: license.into(),
            sha256,
            size,
            protocol_version,
            content,
        }
    }

    pub fn with_content(mut self, content: impl Into<Vec<u8>>) -> Self {
        let content = content.into();
        self.size = content.len() as u64;
        self.sha256 = sha256_hex(&content);
        self.content = content;
        self
    }

    pub fn valid_for(&self, direction: Language, protocol_version: u16) -> bool {
        self.direction == direction
            && matches!(direction, Language::Chinese | Language::English)
            && self.protocol_version == protocol_version
            && !self.model.trim().is_empty()
            && !self.version.trim().is_empty()
            && !self.vocabulary.trim().is_empty()
            && !self.license.trim().is_empty()
            && self.size > 0
            && self.size == self.content.len() as u64
            && self.sha256.len() == 64
            && self.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
            && self.sha256.eq_ignore_ascii_case(&sha256_hex(&self.content))
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = sha256(bytes);
    let mut output = String::with_capacity(64);
    for byte in digest {
        output.push_str(&format!("{byte:02x}"));
    }
    output
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    const INITIAL: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    const ROUND: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    let padded_len = (bytes.len() + 9).div_ceil(64) * 64;
    let mut padded = vec![0u8; padded_len];
    padded[..bytes.len()].copy_from_slice(bytes);
    padded[bytes.len()] = 0x80;
    padded[padded_len - 8..].copy_from_slice(&bit_len.to_be_bytes());
    let mut hash = INITIAL;
    for chunk in padded.chunks_exact(64) {
        let mut words = [0u32; 64];
        for (index, word) in words[..16].iter_mut().enumerate() {
            let start = index * 4;
            *word = u32::from_be_bytes(chunk[start..start + 4].try_into().expect("word"));
        }
        for index in 16..64 {
            let x = words[index - 15].rotate_right(7)
                ^ words[index - 15].rotate_right(18)
                ^ (words[index - 15] >> 3);
            let y = words[index - 2].rotate_right(17)
                ^ words[index - 2].rotate_right(19)
                ^ (words[index - 2] >> 10);
            words[index] = words[index - 16]
                .wrapping_add(x)
                .wrapping_add(words[index - 7])
                .wrapping_add(y);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h) = (
            hash[0], hash[1], hash[2], hash[3], hash[4], hash[5], hash[6], hash[7],
        );
        for index in 0..64 {
            let sigma_e = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ ((!e) & g);
            let temp_1 = h
                .wrapping_add(sigma_e)
                .wrapping_add(choice)
                .wrapping_add(ROUND[index])
                .wrapping_add(words[index]);
            let sigma_a = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let temp_2 = sigma_a.wrapping_add(majority);
            (h, g, f, e, d, c, b, a) = (
                g,
                f,
                e,
                d.wrapping_add(temp_1),
                c,
                b,
                a,
                temp_1.wrapping_add(temp_2),
            );
        }
        for (value, addend) in hash.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *value = value.wrapping_add(addend);
        }
    }
    let mut output = [0u8; 32];
    for (index, word) in hash.into_iter().enumerate() {
        output[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    output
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

/// A small deterministic translator seam backed by the checked-in offline resource tables.
/// Production builds can replace it with an offline model while preserving request ownership,
/// resource validation, and the no-network boundary.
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
        if source != target.opposite().unwrap_or(Language::Auto) {
            return Err(TranslationFailure::UnsupportedDirection);
        }
        if let Some(entry) = resource_entries(target)
            .into_iter()
            .find(|entry| entry.source == text)
        {
            return Ok(entry.expected);
        }
        Ok(text.to_owned())
    }
}

pub struct TranslationService<T> {
    translator: T,
    chinese_state: ResourceState,
    english_state: ResourceState,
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
        Self::new_with_states(translator, state, state, chinese, english)
    }

    pub fn new_with_states(
        translator: T,
        chinese_state: ResourceState,
        english_state: ResourceState,
        chinese: ResourceManifest,
        english: ResourceManifest,
    ) -> Result<Self, TranslationFailure> {
        Ok(Self {
            translator,
            chinese_state,
            english_state,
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
        let computed = self.quality_report(report.direction);
        if computed == report && computed.passed() {
            self.quality.insert(report.direction, computed);
        } else {
            self.quality.remove(&report.direction);
        }
    }

    pub fn quality_report(&mut self, direction: Language) -> QualityReport {
        let cases = fixed_quality_cases(direction);
        evaluate_translator_quality(direction, &cases, &mut self.translator)
    }

    pub fn direction_available(&self, target: Language) -> bool {
        if !matches!(self.state_for(target), ResourceState::Ready) {
            return false;
        }
        let manifest = self.manifest(target);
        manifest
            .map(|resource| resource.valid_for(target, fb_wire::PROTOCOL_VERSION))
            .unwrap_or(false)
            && self.quality.get(&target).is_some_and(QualityReport::passed)
    }

    /// Translation is advertised when at least one packaged direction has passed its gate.
    pub fn translation_available(&self) -> bool {
        self.direction_available(Language::Chinese) || self.direction_available(Language::English)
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
            return Err(match self.state_for(request.target) {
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

    fn state_for(&self, target: Language) -> ResourceState {
        match target {
            Language::Chinese => self.chinese_state,
            Language::English => self.english_state,
            Language::Auto => ResourceState::Missing,
        }
    }
}

impl TranslationService<DeterministicTranslator> {
    /// Evaluate the legacy word list against the independent corpus. Unqualified directions stay disabled.
    pub fn offline_default() -> Self {
        let manifest = |direction, bytes: &[u8]| {
            ResourceManifest::from_content(
                direction,
                "floatbean-offline-table",
                "1.0.0",
                "floatbean-zh-en-vocabulary",
                "MIT",
                bytes.to_vec(),
                fb_wire::PROTOCOL_VERSION,
            )
        };
        let mut service = Self::new(
            DeterministicTranslator,
            ResourceState::Ready,
            manifest(Language::Chinese, include_bytes!("../resources/en-zh.tsv")),
            manifest(Language::English, include_bytes!("../resources/zh-en.tsv")),
        )
        .expect("offline manifests are valid");
        for direction in [Language::Chinese, Language::English] {
            let report = service.quality_report(direction);
            service.apply_quality_report(report);
        }
        service
    }

    pub fn offline_with_version(version: impl Into<String>) -> Self {
        let mut service = Self::offline_default();
        let version = version.into();
        service.chinese.version = version.clone();
        service.english.version = version;
        service
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualityCase {
    pub category: String,
    pub source: String,
    pub expected: String,
    pub key: bool,
}

impl QualityCase {
    pub fn new(source: impl Into<String>, expected: impl Into<String>, key: bool) -> Self {
        Self {
            category: "custom".to_owned(),
            source: source.into(),
            expected: expected.into(),
            key,
        }
    }

    fn with_category(
        category: impl Into<String>,
        source: impl Into<String>,
        expected: impl Into<String>,
        key: bool,
    ) -> Self {
        Self {
            category: category.into(),
            source: source.into(),
            expected: expected.into(),
            key,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResourceEntry {
    category: String,
    source: String,
    expected: String,
    key: bool,
}

const EN_ZH_RESOURCE: &str = include_str!("../resources/en-zh.tsv");
const ZH_EN_RESOURCE: &str = include_str!("../resources/zh-en.tsv");

fn resource_content(direction: Language) -> Option<&'static str> {
    match direction {
        Language::Chinese => Some(EN_ZH_RESOURCE),
        Language::English => Some(ZH_EN_RESOURCE),
        Language::Auto => None,
    }
}

fn resource_entries(direction: Language) -> Vec<ResourceEntry> {
    resource_content(direction)
        .into_iter()
        .flat_map(str::lines)
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let category = fields.next()?.trim();
            let source = fields.next()?.trim();
            let expected = fields.next()?.trim();
            let key = fields.next()?.trim() == "1";
            if category.is_empty() || source.is_empty() || expected.is_empty() {
                return None;
            }
            Some(ResourceEntry {
                category: category.to_owned(),
                source: source.to_owned(),
                expected: expected.to_owned(),
                key,
            })
        })
        .collect()
}

/// Return the checked-in, deterministic corpus for one target direction.
pub fn fixed_quality_cases(direction: Language) -> Vec<QualityCase> {
    include_str!("../evaluation/parallel.tsv")
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let category = fields.next()?;
            let en = fields.next()?;
            let zh = fields.next()?;
            let key = fields.next()? == "1";
            let (source, expected) = match direction {
                Language::Chinese => (en, zh),
                Language::English => (zh, en),
                Language::Auto => return None,
            };
            Some(QualityCase::with_category(category, source, expected, key))
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualityReport {
    pub direction: Language,
    pub total: usize,
    pub correct: usize,
    pub key_total: usize,
    pub key_correct: usize,
    proof: Option<[u8; 32]>,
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
            proof: None,
        }
    }

    fn verified(
        direction: Language,
        total: usize,
        correct: usize,
        key_total: usize,
        key_correct: usize,
        proof: [u8; 32],
    ) -> Self {
        Self {
            direction,
            total,
            correct,
            key_total,
            key_correct,
            proof: Some(proof),
        }
    }

    pub const fn passed(&self) -> bool {
        self.proof.is_some()
            && self.total == 100
            && self.correct <= self.total
            && self.key_total == 20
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
    let mut predictions = Vec::with_capacity(cases.len());
    for case in cases {
        let predicted = translate(&case.source);
        let matched = predicted == Some(case.expected.as_str());
        predictions.push(predicted.map(str::to_owned));
        correct += usize::from(matched);
        if case.key {
            key_total += 1;
            key_correct += usize::from(matched);
        }
    }
    QualityReport::verified(
        direction,
        cases.len(),
        correct,
        key_total,
        key_correct,
        quality_proof(direction, cases, &predictions),
    )
}

pub fn evaluate_translator_quality<T: Translator>(
    direction: Language,
    cases: &[QualityCase],
    translator: &mut T,
) -> QualityReport {
    let source = direction.opposite().unwrap_or(Language::Auto);
    let mut correct = 0;
    let mut key_total = 0;
    let mut key_correct = 0;
    let mut predictions = Vec::with_capacity(cases.len());
    for case in cases {
        let predicted = translator.translate(source, direction, &case.source).ok();
        let matched = predicted.as_deref() == Some(case.expected.as_str());
        predictions.push(predicted);
        correct += usize::from(matched);
        if case.key {
            key_total += 1;
            key_correct += usize::from(matched);
        }
    }
    QualityReport::verified(
        direction,
        cases.len(),
        correct,
        key_total,
        key_correct,
        quality_proof(direction, cases, &predictions),
    )
}

fn quality_proof(
    direction: Language,
    cases: &[QualityCase],
    predictions: &[Option<String>],
) -> [u8; 32] {
    let mut material = Vec::new();
    material.extend_from_slice(direction.name().as_bytes());
    for (case, prediction) in cases.iter().zip(predictions) {
        material.extend_from_slice(case.category.as_bytes());
        material.push(0);
        material.extend_from_slice(case.source.as_bytes());
        material.push(0);
        material.extend_from_slice(case.expected.as_bytes());
        material.push(u8::from(case.key));
        material.extend_from_slice(prediction.as_deref().unwrap_or("<none>").as_bytes());
        material.push(0xff);
    }
    sha256(&material)
}
