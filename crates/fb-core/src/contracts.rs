//! Versioned domain values and replaceable adapter ports.
//!
//! This module is deliberately platform independent. Production adapters can implement the
//! ports, while tests use the in-memory adapters below. Every operation accepts a cancellation
//! token and reports a stable [`ErrorCode`] so orchestration can make a deterministic decision.

use std::collections::VecDeque;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct MonoTime(u64);

pub type MonotonicTime = MonoTime;

impl MonoTime {
    pub const fn from_millis(value: u64) -> Self {
        Self(value)
    }
    pub const fn as_millis(self) -> u64 {
        self.0
    }
    pub const fn saturating_duration_since(self, earlier: Self) -> u64 {
        self.0.saturating_sub(earlier.0)
    }
}

pub trait MonotonicClock: Send + Sync {
    fn now(&self) -> MonoTime;
}

pub trait Clock: MonotonicClock {}
impl<T: MonotonicClock + ?Sized> Clock for T {}

#[derive(Debug)]
pub struct SystemMonotonicClock {
    origin: Instant,
}

impl Default for SystemMonotonicClock {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl MonotonicClock for SystemMonotonicClock {
    fn now(&self) -> MonoTime {
        MonoTime::from_millis(self.origin.elapsed().as_millis().min(u64::MAX as u128) as u64)
    }
}

#[derive(Debug, Clone, Default)]
pub struct TestClock {
    now: Arc<AtomicU64>,
}

impl TestClock {
    pub fn new(millis: u64) -> Self {
        Self {
            now: Arc::new(AtomicU64::new(millis)),
        }
    }
    pub fn set(&self, millis: u64) {
        self.now.store(millis, Ordering::SeqCst);
    }
    pub fn advance(&self, millis: u64) {
        self.now.fetch_add(millis, Ordering::SeqCst);
    }
}

impl MonotonicClock for TestClock {
    fn now(&self) -> MonoTime {
        MonoTime::from_millis(self.now.load(Ordering::SeqCst))
    }
}

#[derive(Debug, Clone, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

pub type Cancellation = CancellationToken;

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum ErrorCode {
    Cancelled = 1,
    TimedOut = 2,
    Rejected = 3,
    Unavailable = 4,
    Crashed = 5,
    InvalidRequest = 6,
    Io = 7,
    Protocol = 8,
}

impl ErrorCode {
    pub const fn as_u16(self) -> u16 {
        self as u16
    }
    #[allow(non_upper_case_globals)]
    pub const Timeout: Self = Self::TimedOut;
    #[allow(non_upper_case_globals)]
    pub const Canceled: Self = Self::Cancelled;
}

impl From<ErrorCode> for u16 {
    fn from(code: ErrorCode) -> Self {
        code.as_u16()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterError {
    pub code: ErrorCode,
    pub message: Option<String>,
}

impl AdapterError {
    pub const fn new(code: ErrorCode) -> Self {
        Self {
            code,
            message: None,
        }
    }
    pub fn with_message(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: Some(message.into()),
        }
    }
    pub const fn code(&self) -> ErrorCode {
        self.code
    }
}

impl std::fmt::Display for AdapterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.message {
            Some(m) => write!(f, "{:?}: {m}", self.code),
            None => write!(f, "{:?}", self.code),
        }
    }
}
impl std::error::Error for AdapterError {}
pub type AdapterResult<T> = Result<T, AdapterError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Revision(u64);
impl Revision {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn value(self) -> u64 {
        self.0
    }
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// Semantic aliases keep call sites explicit while sharing one monotonic value representation.
pub type InputRevision = Revision;
pub type TranslationRevision = Revision;
pub type ExportRevision = Revision;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct DeviceGeneration(u64);
impl DeviceGeneration {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn value(self) -> u64 {
        self.0
    }
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct CaptureId(u64);
impl CaptureId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn value(self) -> u64 {
        self.0
    }
}
impl From<u64> for CaptureId {
    fn from(value: u64) -> Self {
        Self::new(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct SnapshotId(u64);
impl SnapshotId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn value(self) -> u64 {
        self.0
    }
}
impl From<u64> for SnapshotId {
    fn from(value: u64) -> Self {
        Self::new(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ticket {
    pub epoch: u32,
    pub session: u64,
    pub revision: u64,
    pub job: u64,
}
impl Ticket {
    pub const fn new(epoch: u32, session: u64, revision: u64, job: u64) -> Self {
        Self {
            epoch,
            session,
            revision,
            job,
        }
    }
    pub const fn matches(self, other: Self) -> bool {
        self.epoch == other.epoch
            && self.session == other.session
            && self.revision == other.revision
            && self.job == other.job
    }
}

#[derive(Debug, Clone, Default)]
pub struct TicketGate {
    current: Option<Ticket>,
    grant: Option<Ticket>,
}
impl TicketGate {
    pub const fn new() -> Self {
        Self {
            current: None,
            grant: None,
        }
    }
    pub fn begin(&mut self, ticket: Ticket) {
        self.current = Some(ticket);
        self.grant = None;
    }
    pub fn current(&self) -> Option<Ticket> {
        self.current
    }
    pub fn grant(&mut self, ticket: Ticket) -> bool {
        if self.current == Some(ticket) {
            self.grant = Some(ticket);
            true
        } else {
            false
        }
    }
    pub fn consume_grant(&mut self, ticket: Ticket) -> bool {
        if self.current == Some(ticket) && self.grant == Some(ticket) {
            self.grant = None;
            true
        } else {
            false
        }
    }
    pub fn is_current(&self, ticket: Ticket) -> bool {
        self.current == Some(ticket)
    }
    pub fn invalidate(&mut self) {
        self.current = None;
        self.grant = None;
    }
    pub fn complete(&mut self, ticket: Ticket) -> bool {
        if self.current != Some(ticket) {
            false
        } else {
            self.invalidate();
            true
        }
    }
}
pub type ResultGate = TicketGate;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RevisionSet {
    input: Revision,
    translation: Option<Revision>,
    export: Option<Revision>,
    translation_input: Option<Revision>,
    export_input: Option<Revision>,
    translation_counter: Revision,
    export_counter: Revision,
}

pub type LanguageVersions = RevisionSet;
pub type VersionSet = RevisionSet;
impl RevisionSet {
    pub const fn new(input: Revision) -> Self {
        Self {
            input,
            translation: None,
            export: None,
            translation_input: None,
            export_input: None,
            translation_counter: Revision::new(0),
            export_counter: Revision::new(0),
        }
    }
    pub const fn input(&self) -> Revision {
        self.input
    }
    pub const fn translation(&self) -> Option<Revision> {
        self.translation
    }
    pub const fn export(&self) -> Option<Revision> {
        self.export
    }
    pub fn start_input(&self) -> Revision {
        self.input
    }
    pub fn bump_input(&mut self) -> Revision {
        self.input = self.input.next();
        self.translation = None;
        self.export = None;
        self.translation_input = None;
        self.export_input = None;
        self.input
    }
    pub fn bump_translation(&mut self) -> Option<Revision> {
        self.translation_counter = self.translation_counter.next();
        self.translation = Some(self.translation_counter);
        self.translation_input = Some(self.input);
        self.export = None;
        self.export_input = None;
        self.translation
    }
    pub fn bump_export(&mut self) -> Option<Revision> {
        if self.translation_input == Some(self.input) {
            self.export_counter = self.export_counter.next();
            self.export = Some(self.export_counter);
            self.export_input = Some(self.input);
            self.export
        } else {
            None
        }
    }
    pub fn mark_translation(&mut self, revision: Revision) -> bool {
        if revision == self.input {
            if revision > self.translation_counter {
                self.translation_counter = revision;
            }
            self.translation = Some(self.translation_counter);
            self.translation_input = Some(revision);
            self.export = None;
            self.export_input = None;
            true
        } else {
            false
        }
    }
    pub fn mark_export(&mut self, revision: Revision) -> bool {
        if self.translation == Some(revision) && self.translation_input == Some(self.input) {
            if self.export.is_none() {
                let next_counter = revision.next();
                if self.export_counter < next_counter {
                    self.export_counter = next_counter;
                }
                self.export = Some(revision);
                self.export_input = Some(self.input);
                return true;
            }
            if self.translation == Some(revision) && self.export_counter < revision {
                self.export_counter = revision;
            }
            self.export_counter = self.export_counter.next();
            self.export = Some(self.export_counter);
            self.export_input = Some(self.input);
            true
        } else {
            false
        }
    }
    pub fn translation_is_current(&self, revision: Revision) -> bool {
        self.translation == Some(revision) && self.translation_input == Some(self.input)
    }
    pub fn export_is_current(&self, revision: Revision) -> bool {
        self.export.is_some() && self.export_input == Some(revision) && revision == self.input
    }
    /// Reports whether an export token still belongs to the current input and translation.
    ///
    /// `export_is_current` remains input-oriented for compatibility with existing callers.
    pub fn export_token_is_current(&self, export_token: Revision) -> bool {
        self.export == Some(export_token)
            && self.export_input == Some(self.input)
            && self.translation.is_some()
            && self.translation_input == Some(self.input)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionInvalidationReason {
    SourceChanged,
    Closed,
    Locked,
    UserCancelled,
    ProcessRestarted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Active,
    Invalidated(SessionInvalidationReason),
    Closed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionTransitionError {
    AlreadyInvalidated,
    AlreadyClosed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    id: u64,
    state: SessionState,
}
impl Session {
    pub const fn new(id: u64) -> Self {
        Self {
            id,
            state: SessionState::Active,
        }
    }
    pub const fn id(&self) -> u64 {
        self.id
    }
    pub const fn state(&self) -> SessionState {
        self.state
    }
    pub const fn invalidation_reason(&self) -> Option<SessionInvalidationReason> {
        match self.state {
            SessionState::Invalidated(reason) => Some(reason),
            _ => None,
        }
    }
    pub fn invalidate(
        &mut self,
        reason: SessionInvalidationReason,
    ) -> Result<(), SessionTransitionError> {
        match self.state {
            SessionState::Active => {
                self.state = SessionState::Invalidated(reason);
                Ok(())
            }
            SessionState::Invalidated(_) => Err(SessionTransitionError::AlreadyInvalidated),
            SessionState::Closed => Err(SessionTransitionError::AlreadyClosed),
        }
    }
    pub fn close(&mut self) -> Result<(), SessionTransitionError> {
        match self.state {
            SessionState::Closed => Err(SessionTransitionError::AlreadyClosed),
            _ => {
                self.state = SessionState::Closed;
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RectPx {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}
impl RectPx {
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crop {
    pub rect: RectPx,
}
impl Crop {
    pub const fn new(rect: RectPx) -> Self {
        Self { rect }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKind {
    Annotation,
    Occlusion,
    Text,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    pub kind: LayerKind,
    pub rect: RectPx,
}
impl Layer {
    pub const fn new(kind: LayerKind, rect: RectPx) -> Self {
        Self { kind, rect }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub at: MonoTime,
    pub value: Option<f64>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct MetricSeries {
    pub device: u64,
    pub metric: String,
    pub points: Vec<Sample>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coverage {
    pub start: Option<MonoTime>,
    pub end: MonoTime,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    end_time: MonoTime,
    local_label: String,
    pub series: Vec<MetricSeries>,
    pub coverage: Coverage,
}
impl Snapshot {
    pub fn at(end_time: MonoTime, local_label: String, series: Vec<MetricSeries>) -> Self {
        let start = series
            .iter()
            .flat_map(|s| s.points.iter().map(|p| p.at))
            .min();
        Self {
            end_time,
            local_label,
            series,
            coverage: Coverage {
                start,
                end: end_time,
            },
        }
    }
    pub const fn end_time(&self) -> MonoTime {
        self.end_time
    }
    pub fn local_label(&self) -> &str {
        &self.local_label
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct Capture {
    pub id: CaptureId,
    pub revision: Revision,
    pub screen: u64,
    pub rect_px: RectPx,
    pub crop: Crop,
    pub layers: Vec<Layer>,
    pub snapshot: Snapshot,
}
impl Capture {
    pub fn new(
        id: CaptureId,
        revision: Revision,
        screen: u64,
        rect_px: RectPx,
        snapshot: Snapshot,
    ) -> Self {
        Self {
            id,
            revision,
            screen,
            crop: Crop::new(rect_px),
            rect_px,
            layers: Vec::new(),
            snapshot,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Auto,
    Chinese,
    English,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageJobStage {
    Queued,
    Recognizing,
    Translating,
    Completed,
    Failed,
    Cancelled,
}
impl LanguageJobStage {
    #[allow(non_upper_case_globals)]
    pub const Recognize: Self = Self::Recognizing;
    #[allow(non_upper_case_globals)]
    pub const Translate: Self = Self::Translating;
    #[allow(non_upper_case_globals)]
    pub const Complete: Self = Self::Completed;
    #[allow(non_upper_case_globals)]
    pub const Cancel: Self = Self::Cancelled;
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageJobTransitionError {
    AlreadyTerminal,
    InvalidStage,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageResponse {
    pub text: String,
}
impl LanguageResponse {
    pub fn new(text: String) -> Self {
        Self { text }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageRequest {
    pub text: String,
    pub source: Language,
    pub target: Language,
    pub ticket: Ticket,
}
impl LanguageRequest {
    pub fn new(
        text: impl Into<String>,
        source: Language,
        target: Language,
        ticket: Ticket,
    ) -> Self {
        Self {
            text: text.into(),
            source,
            target,
            ticket,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageJob {
    pub id: u64,
    pub owner_id: u64,
    pub revision: Revision,
    pub source: Language,
    pub target: Language,
    stage: LanguageJobStage,
    result: Option<LanguageResponse>,
}
impl LanguageJob {
    pub fn new(
        id: u64,
        owner_id: u64,
        revision: Revision,
        source: Language,
        target: Language,
    ) -> Self {
        Self {
            id,
            owner_id,
            revision,
            source,
            target,
            stage: LanguageJobStage::Queued,
            result: None,
        }
    }
    pub const fn stage(&self) -> LanguageJobStage {
        self.stage
    }
    pub fn result(&self) -> Option<&LanguageResponse> {
        self.result.as_ref()
    }
    pub fn start_recognizing(&mut self) -> Result<(), LanguageJobTransitionError> {
        if self.stage != LanguageJobStage::Queued {
            return Err(LanguageJobTransitionError::InvalidStage);
        }
        self.stage = LanguageJobStage::Recognizing;
        Ok(())
    }
    pub fn start_translating(&mut self) -> Result<(), LanguageJobTransitionError> {
        if !matches!(
            self.stage,
            LanguageJobStage::Recognizing | LanguageJobStage::Queued
        ) {
            return Err(LanguageJobTransitionError::InvalidStage);
        }
        self.stage = LanguageJobStage::Translating;
        Ok(())
    }
    pub fn cancel(&mut self) -> Result<(), LanguageJobTransitionError> {
        if matches!(
            self.stage,
            LanguageJobStage::Completed | LanguageJobStage::Failed | LanguageJobStage::Cancelled
        ) {
            Err(LanguageJobTransitionError::AlreadyTerminal)
        } else {
            self.stage = LanguageJobStage::Cancelled;
            Ok(())
        }
    }
    pub fn complete(
        &mut self,
        response: LanguageResponse,
    ) -> Result<(), LanguageJobTransitionError> {
        if matches!(
            self.stage,
            LanguageJobStage::Cancelled | LanguageJobStage::Failed | LanguageJobStage::Completed
        ) {
            return Err(LanguageJobTransitionError::AlreadyTerminal);
        }
        self.stage = LanguageJobStage::Completed;
        self.result = Some(response);
        Ok(())
    }
    pub fn fail(&mut self) -> Result<(), LanguageJobTransitionError> {
        if matches!(
            self.stage,
            LanguageJobStage::Completed | LanguageJobStage::Failed | LanguageJobStage::Cancelled
        ) {
            Err(LanguageJobTransitionError::AlreadyTerminal)
        } else {
            self.stage = LanguageJobStage::Failed;
            Ok(())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRequest {
    pub at: MonoTime,
}
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorSnapshot {
    pub snapshot: Snapshot,
}

/// A raw aggregate CPU counter reading supplied by a platform adapter.
///
/// Counters are cumulative. Consumers calculate utilization from two readings and must not
/// interpret a single reading as a percentage. Logical processor counters are optional because
/// some platforms only expose aggregate CPU time.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CpuCounterSnapshot {
    pub total_ticks: u64,
    pub idle_ticks: u64,
    pub logical_processors: Vec<LogicalProcessorCounter>,
}

impl CpuCounterSnapshot {
    pub fn new(
        total_ticks: u64,
        idle_ticks: u64,
        logical_processors: Vec<LogicalProcessorCounter>,
    ) -> Self {
        Self {
            total_ticks,
            idle_ticks,
            logical_processors,
        }
    }

    /// Build an aggregate reading by summing logical processor counters.
    pub fn from_logical(logical_processors: Vec<LogicalProcessorCounter>) -> Self {
        let total_ticks = logical_processors
            .iter()
            .map(|processor| processor.total_ticks)
            .sum();
        let idle_ticks = logical_processors
            .iter()
            .map(|processor| processor.idle_ticks)
            .sum();
        Self::new(total_ticks, idle_ticks, logical_processors)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LogicalProcessorCounter {
    pub total_ticks: u64,
    pub idle_ticks: u64,
}

impl LogicalProcessorCounter {
    pub const fn new(total_ticks: u64, idle_ticks: u64) -> Self {
        Self {
            total_ticks,
            idle_ticks,
        }
    }
}

/// A raw physical-memory reading supplied by a platform adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MemoryCounterSnapshot {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

/// Cumulative work counters for one GPU engine. The ratio of the delta of
/// `busy_ticks` to the delta of `total_ticks` is that engine's utilization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GpuEngineCounter {
    pub id: u16,
    pub busy_ticks: u64,
    pub total_ticks: u64,
}

impl GpuEngineCounter {
    pub const fn new(id: u16, busy_ticks: u64, total_ticks: u64) -> Self {
        Self {
            id,
            busy_ticks,
            total_ticks,
        }
    }
}

/// A raw GPU reading. Engine counters are cumulative. Memory and temperature
/// values are gauges and remain optional when the adapter cannot provide them.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuCounterSnapshot {
    pub engines: Vec<GpuEngineCounter>,
    pub dedicated_used_bytes: Option<u64>,
    pub dedicated_total_bytes: Option<u64>,
    pub shared_used_bytes: Option<u64>,
    pub shared_total_bytes: Option<u64>,
    pub temperature_celsius: Option<f64>,
}

impl GpuCounterSnapshot {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        engines: Vec<GpuEngineCounter>,
        dedicated_used_bytes: Option<u64>,
        dedicated_total_bytes: Option<u64>,
        shared_used_bytes: Option<u64>,
        shared_total_bytes: Option<u64>,
        temperature_celsius: Option<f64>,
    ) -> Self {
        Self {
            engines,
            dedicated_used_bytes,
            dedicated_total_bytes,
            shared_used_bytes,
            shared_total_bytes,
            temperature_celsius,
        }
    }
}

/// A volume capacity reading. The same volume can occur in multiple physical
/// disk mappings and must be published only once per sample timestamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VolumeCounterSnapshot {
    pub id: u64,
    pub total_bytes: u64,
    pub available_bytes: u64,
}

impl VolumeCounterSnapshot {
    pub const fn new(id: u64, total_bytes: u64, available_bytes: u64) -> Self {
        Self {
            id,
            total_bytes,
            available_bytes,
        }
    }
}

/// Cumulative physical-disk counters plus the volumes mapped to that disk.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiskCounterSnapshot {
    pub read_bytes: u64,
    pub write_bytes: u64,
    pub idle_ticks: u64,
    pub total_ticks: u64,
    pub volumes: Vec<VolumeCounterSnapshot>,
}

impl DiskCounterSnapshot {
    pub fn new(
        read_bytes: u64,
        write_bytes: u64,
        idle_ticks: u64,
        total_ticks: u64,
        volumes: Vec<VolumeCounterSnapshot>,
    ) -> Self {
        Self {
            read_bytes,
            write_bytes,
            idle_ticks,
            total_ticks,
            volumes,
        }
    }
}

/// Cumulative interface counters for one network adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NetworkCounterSnapshot {
    pub received_bytes: u64,
    pub transmitted_bytes: u64,
}

impl NetworkCounterSnapshot {
    pub const fn new(received_bytes: u64, transmitted_bytes: u64) -> Self {
        Self {
            received_bytes,
            transmitted_bytes,
        }
    }
}

impl MemoryCounterSnapshot {
    pub const fn new(total_bytes: u64, available_bytes: u64) -> Self {
        Self {
            total_bytes,
            available_bytes,
        }
    }
}

/// Raw CPU and memory ports. The Windows implementation belongs in `fb-win`; tests use the
/// in-memory adapters below.
pub trait CpuMetricsSource {
    fn read_cpu(
        &mut self,
        request: MonitorRequest,
        cancellation: &CancellationToken,
    ) -> AdapterResult<CpuCounterSnapshot>;
}

pub trait MemoryMetricsSource {
    fn read_memory(
        &mut self,
        request: MonitorRequest,
        cancellation: &CancellationToken,
    ) -> AdapterResult<MemoryCounterSnapshot>;
}

pub type CpuSource = dyn CpuMetricsSource;
pub type MemorySource = dyn MemoryMetricsSource;

#[derive(Debug, Default)]
pub struct TestCpuMetricsSource {
    responses: VecDeque<AdapterResult<CpuCounterSnapshot>>,
}

impl TestCpuMetricsSource {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, response: AdapterResult<CpuCounterSnapshot>) {
        self.responses.push_back(response);
    }
}

impl CpuMetricsSource for TestCpuMetricsSource {
    fn read_cpu(
        &mut self,
        _request: MonitorRequest,
        cancellation: &CancellationToken,
    ) -> AdapterResult<CpuCounterSnapshot> {
        if cancellation.is_cancelled() {
            return Err(AdapterError::new(ErrorCode::Cancelled));
        }
        self.responses
            .pop_front()
            .unwrap_or_else(|| Err(AdapterError::new(ErrorCode::Unavailable)))
    }
}

#[derive(Debug, Default)]
pub struct TestMemoryMetricsSource {
    responses: VecDeque<AdapterResult<MemoryCounterSnapshot>>,
}

pub type InMemoryCpuSource = TestCpuMetricsSource;
pub type InMemoryMemorySource = TestMemoryMetricsSource;

impl TestMemoryMetricsSource {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, response: AdapterResult<MemoryCounterSnapshot>) {
        self.responses.push_back(response);
    }
}

impl MemoryMetricsSource for TestMemoryMetricsSource {
    fn read_memory(
        &mut self,
        _request: MonitorRequest,
        cancellation: &CancellationToken,
    ) -> AdapterResult<MemoryCounterSnapshot> {
        if cancellation.is_cancelled() {
            return Err(AdapterError::new(ErrorCode::Cancelled));
        }
        self.responses
            .pop_front()
            .unwrap_or_else(|| Err(AdapterError::new(ErrorCode::Unavailable)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureRequest {
    pub capture: CaptureId,
    pub rect_px: RectPx,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureFrame {
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputRequest {
    pub capture: CaptureId,
    pub revision: Revision,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputReceipt {
    pub bytes_written: usize,
}

pub trait MonitorSource {
    fn sample(
        &mut self,
        request: MonitorRequest,
        cancellation: &CancellationToken,
    ) -> AdapterResult<MonitorSnapshot> {
        let _ = (request, cancellation);
        Err(AdapterError::new(ErrorCode::Unavailable))
    }
    fn read(
        &mut self,
        request: MonitorRequest,
        cancellation: &CancellationToken,
    ) -> AdapterResult<MonitorSnapshot> {
        self.sample(request, cancellation)
    }
}
pub trait CaptureSource {
    fn capture(
        &mut self,
        request: CaptureRequest,
        cancellation: &CancellationToken,
    ) -> AdapterResult<CaptureFrame>;
}
pub trait OutputSink {
    fn write(
        &mut self,
        request: OutputRequest,
        bytes: &[u8],
        cancellation: &CancellationToken,
    ) -> AdapterResult<OutputReceipt>;
}
pub trait LanguageProcess {
    fn execute(
        &mut self,
        request: LanguageRequest,
        cancellation: &CancellationToken,
    ) -> AdapterResult<LanguageResponse>;
    fn cancel(&mut self, _ticket: Ticket) -> AdapterResult<()> {
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct TestMonitorSource {
    responses: VecDeque<AdapterResult<MonitorSnapshot>>,
}
impl TestMonitorSource {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn push(&mut self, response: AdapterResult<MonitorSnapshot>) {
        self.responses.push_back(response);
    }
}
impl MonitorSource for TestMonitorSource {
    fn sample(
        &mut self,
        _request: MonitorRequest,
        cancellation: &CancellationToken,
    ) -> AdapterResult<MonitorSnapshot> {
        if cancellation.is_cancelled() {
            return Err(AdapterError::new(ErrorCode::Cancelled));
        }
        self.responses
            .pop_front()
            .unwrap_or_else(|| Err(AdapterError::new(ErrorCode::Unavailable)))
    }
}
#[derive(Debug, Default)]
pub struct TestCaptureSource {
    responses: VecDeque<AdapterResult<CaptureFrame>>,
}
impl TestCaptureSource {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn push(&mut self, response: AdapterResult<CaptureFrame>) {
        self.responses.push_back(response);
    }
}
impl CaptureSource for TestCaptureSource {
    fn capture(
        &mut self,
        _request: CaptureRequest,
        cancellation: &CancellationToken,
    ) -> AdapterResult<CaptureFrame> {
        if cancellation.is_cancelled() {
            return Err(AdapterError::new(ErrorCode::Cancelled));
        }
        self.responses
            .pop_front()
            .unwrap_or_else(|| Err(AdapterError::new(ErrorCode::Unavailable)))
    }
}
#[derive(Debug, Default)]
pub struct TestOutputSink {
    pub writes: Vec<Vec<u8>>,
    pub next: Option<AdapterError>,
}
impl TestOutputSink {
    pub fn new() -> Self {
        Self::default()
    }
}
impl OutputSink for TestOutputSink {
    fn write(
        &mut self,
        _request: OutputRequest,
        bytes: &[u8],
        cancellation: &CancellationToken,
    ) -> AdapterResult<OutputReceipt> {
        if cancellation.is_cancelled() {
            return Err(AdapterError::new(ErrorCode::Cancelled));
        }
        if let Some(error) = self.next.take() {
            return Err(error);
        }
        self.writes.push(bytes.to_vec());
        Ok(OutputReceipt {
            bytes_written: bytes.len(),
        })
    }
}
#[derive(Debug, Default)]
pub struct TestLanguageProcess {
    pub responses: VecDeque<AdapterResult<LanguageResponse>>,
    pub requests: Vec<LanguageRequest>,
}
impl TestLanguageProcess {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn push(&mut self, response: AdapterResult<LanguageResponse>) {
        self.responses.push_back(response);
    }
}
impl LanguageProcess for TestLanguageProcess {
    fn execute(
        &mut self,
        request: LanguageRequest,
        cancellation: &CancellationToken,
    ) -> AdapterResult<LanguageResponse> {
        if cancellation.is_cancelled() {
            return Err(AdapterError::new(ErrorCode::Cancelled));
        }
        self.requests.push(request.clone());
        self.responses
            .pop_front()
            .unwrap_or_else(|| Ok(LanguageResponse::new(request.text)))
    }
}
