//! Language job contracts and replaceable adapter ports.

use super::*;
use std::collections::VecDeque;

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
