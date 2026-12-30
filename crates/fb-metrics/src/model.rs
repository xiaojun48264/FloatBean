//! Metric domain models, frozen snapshots, and reading outputs.

use crate::MetricsCollector;
use fb_core::{DeviceGeneration, MonoTime, MonotonicClock};

/// Legacy aggregate sample retained for callers from the initial metrics crate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetricsSample {
    pub cpu_fraction: f32,
    pub memory_fraction: f32,
}

impl MetricsSample {
    pub fn new(cpu_fraction: f32, memory_fraction: f32) -> Self {
        Self {
            cpu_fraction: cpu_fraction.clamp(0.0, 1.0),
            memory_fraction: memory_fraction.clamp(0.0, 1.0),
        }
    }

    pub const fn schema(&self) -> fb_core::CoreIdentity {
        fb_core::CoreIdentity::current()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DeviceKind {
    Cpu,
    Memory,
    Gpu,
    Disk,
    Volume,
    Network,
}

/// Stable identity for one enumerated device generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeviceIdentity {
    pub kind: DeviceKind,
    pub id: u64,
    pub generation: DeviceGeneration,
}

impl DeviceIdentity {
    pub const fn new(kind: DeviceKind, id: u64, generation: DeviceGeneration) -> Self {
        Self {
            kind,
            id,
            generation,
        }
    }

    pub const fn cpu(id: u64, generation: DeviceGeneration) -> Self {
        Self::new(DeviceKind::Cpu, id, generation)
    }

    pub const fn memory(id: u64, generation: DeviceGeneration) -> Self {
        Self::new(DeviceKind::Memory, id, generation)
    }

    pub const fn gpu(id: u64, generation: DeviceGeneration) -> Self {
        Self::new(DeviceKind::Gpu, id, generation)
    }

    pub const fn disk(id: u64, generation: DeviceGeneration) -> Self {
        Self::new(DeviceKind::Disk, id, generation)
    }

    pub const fn volume(id: u64, generation: DeviceGeneration) -> Self {
        Self::new(DeviceKind::Volume, id, generation)
    }

    pub const fn network(id: u64, generation: DeviceGeneration) -> Self {
        Self::new(DeviceKind::Network, id, generation)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MetricKind {
    CpuTotal,
    CpuLogical(u16),
    MemoryUsed,
    MemoryAvailable,
    MemoryTotal,
    MemoryFraction,
    GpuUtilization,
    GpuDedicatedUsed,
    GpuDedicatedTotal,
    GpuSharedUsed,
    GpuSharedTotal,
    GpuTemperature,
    DiskReadBytesPerSecond,
    DiskWriteBytesPerSecond,
    DiskActivityFraction,
    VolumeAvailable,
    VolumeTotal,
    NetworkReceiveBytesPerSecond,
    NetworkTransmitBytesPerSecond,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleQuality {
    Valid,
    Warmup,
    Missing,
    Paused,
    Gap,
    Offline,
    Unsupported,
    PermissionDenied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricUnit {
    Fraction,
    Bytes,
    BytesPerSecond,
    Celsius,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MetricPoint {
    pub(crate) at: MonoTime,
    pub(crate) value: Option<f64>,
    pub(crate) quality: SampleQuality,
    pub(crate) unit: MetricUnit,
}

impl MetricPoint {
    pub(crate) fn usable(&self) -> bool {
        self.quality == SampleQuality::Valid && self.value.is_some_and(f64::is_finite)
    }
    pub fn new(at: MonoTime, value: Option<f64>, quality: SampleQuality, unit: MetricUnit) -> Self {
        Self {
            at,
            value,
            quality,
            unit,
        }
    }

    pub const fn at(&self) -> MonoTime {
        self.at
    }

    pub const fn value(&self) -> Option<f64> {
        self.value
    }

    pub const fn quality(&self) -> SampleQuality {
        self.quality
    }

    pub const fn unit(&self) -> MetricUnit {
        self.unit
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MetricSeriesSnapshot {
    pub(crate) device: DeviceIdentity,
    pub(crate) metric: MetricKind,
    pub(crate) points: Vec<MetricPoint>,
}

impl MetricSeriesSnapshot {
    pub const fn device(&self) -> DeviceIdentity {
        self.device
    }

    pub const fn metric(&self) -> MetricKind {
        self.metric
    }

    pub fn points(&self) -> &[MetricPoint] {
        &self.points
    }

    pub fn latest(&self) -> Option<&MetricPoint> {
        self.points.last()
    }
}

/// Immutable copy of all history visible at one monotonic instant.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricsSnapshot {
    pub(crate) at: MonoTime,
    pub(crate) series: Vec<MetricSeriesSnapshot>,
}

impl MetricsSnapshot {
    pub const fn at(&self) -> MonoTime {
        self.at
    }

    pub fn series(&self) -> &[MetricSeriesSnapshot] {
        &self.series
    }

    pub fn get(&self, device: DeviceIdentity, metric: MetricKind) -> Option<&MetricSeriesSnapshot> {
        self.series
            .iter()
            .find(|series| series.device == device && series.metric == metric)
    }

    pub fn points(&self, device: DeviceIdentity, metric: MetricKind) -> &[MetricPoint] {
        self.get(device, metric)
            .map(MetricSeriesSnapshot::points)
            .unwrap_or(&[])
    }

    pub(crate) fn selected(&self, devices: &[DeviceIdentity], metrics: &[MetricKind]) -> Self {
        let series = self
            .series
            .iter()
            .filter(|series| devices.contains(&series.device) && metrics.contains(&series.metric))
            .cloned()
            .collect();
        Self {
            at: self.at,
            series,
        }
    }
}

/// The devices and metric kinds captured at the screenshot trigger instant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotRequest {
    pub(crate) end_time: MonoTime,
    pub(crate) devices: Vec<DeviceIdentity>,
    pub(crate) metrics: Vec<MetricKind>,
}

impl SnapshotRequest {
    pub fn new<D, M>(end_time: MonoTime, devices: D, metrics: M) -> Self
    where
        D: IntoIterator<Item = DeviceIdentity>,
        M: IntoIterator<Item = MetricKind>,
    {
        Self {
            end_time,
            devices: devices.into_iter().collect(),
            metrics: metrics.into_iter().collect(),
        }
    }

    pub fn at<D, M>(end_time: MonoTime, devices: D, metrics: M) -> Self
    where
        D: IntoIterator<Item = DeviceIdentity>,
        M: IntoIterator<Item = MetricKind>,
    {
        Self::new(end_time, devices, metrics)
    }

    pub const fn end_time(&self) -> MonoTime {
        self.end_time
    }

    pub fn devices(&self) -> &[DeviceIdentity] {
        &self.devices
    }

    pub fn metrics(&self) -> &[MetricKind] {
        &self.metrics
    }
}

/// The actual interval represented by a frozen snapshot. `start` remains empty when
/// no selected series had a published point at the trigger instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotCoverage {
    pub start: Option<MonoTime>,
    pub end: MonoTime,
}

impl SnapshotCoverage {
    pub const fn duration_ms(self) -> u64 {
        match self.start {
            Some(start) => self.end.saturating_duration_since(start),
            None => 0,
        }
    }

    pub const fn is_empty(self) -> bool {
        self.start.is_none()
    }
}

/// Immutable performance data captured at one screenshot trigger instant.
#[derive(Debug, Clone, PartialEq)]
pub struct FrozenMetricsSnapshot {
    pub(crate) snapshot: MetricsSnapshot,
    pub(crate) coverage: SnapshotCoverage,
    pub(crate) performance_enabled: bool,
}

impl FrozenMetricsSnapshot {
    pub const fn end_time(&self) -> MonoTime {
        self.snapshot.at
    }

    pub const fn coverage(&self) -> SnapshotCoverage {
        self.coverage
    }

    pub fn points(&self, device: DeviceIdentity, metric: MetricKind) -> &[MetricPoint] {
        self.snapshot.points(device, metric)
    }

    pub fn series(&self) -> &[MetricSeriesSnapshot] {
        self.snapshot.series()
    }

    pub fn snapshot(&self) -> &MetricsSnapshot {
        &self.snapshot
    }

    pub const fn performance_enabled(&self) -> bool {
        self.performance_enabled
    }

    pub const fn is_empty(&self) -> bool {
        !self.performance_enabled
    }
}

/// A screenshot editing session owns one frozen snapshot. Device changes, text edits and
/// export retries only change presentation state and never query the live collector again.
#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotSession {
    frozen: FrozenMetricsSnapshot,
    selected_device: Option<DeviceIdentity>,
    selected_metrics: Vec<MetricKind>,
    attached_performance: bool,
}

impl SnapshotSession {
    pub fn begin<C>(collector: &MetricsCollector<C>, request: SnapshotRequest) -> Self
    where
        C: MonotonicClock,
    {
        let frozen = collector.freeze_snapshot(request.clone());
        let selected_device = request.devices.first().copied();
        Self {
            frozen,
            selected_device,
            selected_metrics: request.metrics,
            attached_performance: false,
        }
    }

    pub fn retry(&self) -> &FrozenMetricsSnapshot {
        &self.frozen
    }

    pub fn snapshot(&self) -> &FrozenMetricsSnapshot {
        &self.frozen
    }

    pub fn select_device(&mut self, device: DeviceIdentity) {
        self.selected_device = Some(device);
        self.attached_performance &= self.performance_enabled();
    }

    pub const fn selected_device(&self) -> Option<DeviceIdentity> {
        self.selected_device
    }

    pub fn cancel_metric(&mut self, metric: MetricKind) -> bool {
        let before = self.selected_metrics.len();
        self.selected_metrics
            .retain(|candidate| *candidate != metric);
        self.attached_performance &= self.performance_enabled();
        before != self.selected_metrics.len()
    }

    pub fn performance_enabled(&self) -> bool {
        self.frozen.series().iter().any(|series| {
            self.selected_device
                .is_none_or(|device| device.kind != series.device.kind || device == series.device)
                && self.selected_metrics.contains(&series.metric)
                && series.points().iter().any(MetricPoint::usable)
        })
    }

    pub fn set_attached_performance(&mut self, enabled: bool) {
        self.attached_performance = enabled && self.performance_enabled();
    }

    pub const fn attached_performance(&self) -> bool {
        self.attached_performance
    }

    pub fn selected_metrics(&self) -> &[MetricKind] {
        &self.selected_metrics
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CpuReading {
    pub at: MonoTime,
    pub device: DeviceIdentity,
    pub quality: SampleQuality,
    pub total_fraction: Option<f64>,
    pub logical_fractions: Vec<Option<f64>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MemoryReading {
    pub at: MonoTime,
    pub device: DeviceIdentity,
    pub quality: SampleQuality,
    pub total_bytes: Option<u64>,
    pub available_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
    pub used_fraction: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GpuReading {
    pub at: MonoTime,
    pub device: DeviceIdentity,
    pub quality: SampleQuality,
    pub utilization: Option<f64>,
    pub dedicated_used_bytes: Option<u64>,
    pub dedicated_total_bytes: Option<u64>,
    pub shared_used_bytes: Option<u64>,
    pub shared_total_bytes: Option<u64>,
    pub temperature_celsius: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiskReading {
    pub at: MonoTime,
    pub device: DeviceIdentity,
    pub quality: SampleQuality,
    pub read_bytes_per_second: Option<f64>,
    pub write_bytes_per_second: Option<f64>,
    pub activity_fraction: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NetworkReading {
    pub at: MonoTime,
    pub device: DeviceIdentity,
    pub quality: SampleQuality,
    pub receive_bytes_per_second: Option<f64>,
    pub transmit_bytes_per_second: Option<f64>,
}
