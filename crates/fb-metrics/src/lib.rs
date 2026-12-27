//! Platform-independent CPU and memory metric normalization.
//!
//! `fb-win` supplies cumulative counters through the ports in `fb-core`. This crate turns those
//! counters into rates and percentages, tracks quality, and keeps a bounded read-only history.
//! The implementation deliberately uses no operating-system APIs so the same seams can be driven
//! by the in-memory adapters in tests.

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};

use fb_core::{
    CpuCounterSnapshot, DeviceGeneration, MemoryCounterSnapshot, MonoTime, MonotonicClock,
};
pub use fb_core::{
    DiskCounterSnapshot, GpuCounterSnapshot, GpuEngineCounter, NetworkCounterSnapshot,
    VolumeCounterSnapshot,
};

pub const HISTORY_WINDOW_MS: u64 = 60_000;
pub const DEFAULT_SAMPLE_INTERVAL_MS: u64 = 1_000;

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

/// Alias used by callers that describe the metric as a key.
pub type MetricKey = MetricKind;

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

pub type MetricQuality = SampleQuality;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricUnit {
    Fraction,
    Bytes,
    BytesPerSecond,
    Celsius,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MetricPoint {
    at: MonoTime,
    value: Option<f64>,
    quality: SampleQuality,
    unit: MetricUnit,
}

impl MetricPoint {
    fn usable(&self) -> bool {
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
    device: DeviceIdentity,
    metric: MetricKind,
    points: Vec<MetricPoint>,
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
    at: MonoTime,
    series: Vec<MetricSeriesSnapshot>,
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

    fn selected(&self, devices: &[DeviceIdentity], metrics: &[MetricKind]) -> Self {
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

pub type HistorySnapshot = MetricsSnapshot;
pub type MetricSnapshot = MetricsSnapshot;

/// The devices and metric kinds captured at the screenshot trigger instant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotRequest {
    end_time: MonoTime,
    devices: Vec<DeviceIdentity>,
    metrics: Vec<MetricKind>,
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
    snapshot: MetricsSnapshot,
    coverage: SnapshotCoverage,
    performance_enabled: bool,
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

pub type PerformanceSnapshot = FrozenMetricsSnapshot;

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

pub type SnapshotHandle = SnapshotSession;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct SeriesKey {
    device: DeviceIdentity,
    metric: MetricKind,
}

#[derive(Debug, Default, Clone)]
struct MetricHistory {
    series: BTreeMap<SeriesKey, VecDeque<MetricPoint>>,
}

impl MetricHistory {
    fn record(&mut self, key: SeriesKey, point: MetricPoint) {
        let points = self.series.entry(key).or_default();
        // Delayed readings cannot rewrite the published history. Equal timestamps are also
        // rejected to keep a sample immutable once it has been observed.
        if points.back().is_some_and(|last| point.at <= last.at) {
            return;
        }
        points.push_back(point);
        let cutoff = points.back().and_then(|last| {
            if last.at.as_millis() >= HISTORY_WINDOW_MS {
                Some(last.at.as_millis() - HISTORY_WINDOW_MS)
            } else {
                None
            }
        });
        if let Some(cutoff) = cutoff {
            while points
                .front()
                .is_some_and(|point| point.at.as_millis() <= cutoff)
            {
                points.pop_front();
            }
        }
    }

    fn clear_device(&mut self, device: DeviceIdentity) {
        self.series.retain(|key, _| key.device != device);
    }

    fn snapshot_at(
        &self,
        at: MonoTime,
        device_filter: Option<DeviceIdentity>,
        gap_after_ms: u64,
    ) -> MetricsSnapshot {
        let cutoff = if at.as_millis() >= HISTORY_WINDOW_MS {
            Some(at.as_millis() - HISTORY_WINDOW_MS)
        } else {
            None
        };
        let series =
            self.series
                .iter()
                .filter(|(key, _)| device_filter.is_none_or(|device| key.device == device))
                .filter_map(|(key, points)| {
                    let latest = points
                        .iter()
                        .rev()
                        .find(|point| point.at.as_millis() <= at.as_millis());
                    let mut points = points
                        .iter()
                        .filter(|point| {
                            cutoff.is_none_or(|cutoff| point.at.as_millis() > cutoff)
                                && point.at.as_millis() <= at.as_millis()
                        })
                        .cloned()
                        .collect::<Vec<_>>();
                    let stale = latest
                        .is_some_and(|point| at.saturating_duration_since(point.at) > gap_after_ms);
                    if stale {
                        points.push(MetricPoint::new(
                            at,
                            None,
                            SampleQuality::Gap,
                            points.last().map(MetricPoint::unit).unwrap_or_else(|| {
                                match key.metric {
                                    MetricKind::CpuTotal
                                    | MetricKind::CpuLogical(_)
                                    | MetricKind::MemoryFraction
                                    | MetricKind::GpuUtilization
                                    | MetricKind::DiskActivityFraction => MetricUnit::Fraction,
                                    MetricKind::MemoryUsed
                                    | MetricKind::MemoryAvailable
                                    | MetricKind::MemoryTotal
                                    | MetricKind::GpuDedicatedUsed
                                    | MetricKind::GpuDedicatedTotal
                                    | MetricKind::GpuSharedUsed
                                    | MetricKind::GpuSharedTotal
                                    | MetricKind::VolumeAvailable
                                    | MetricKind::VolumeTotal => MetricUnit::Bytes,
                                    MetricKind::DiskReadBytesPerSecond
                                    | MetricKind::DiskWriteBytesPerSecond
                                    | MetricKind::NetworkReceiveBytesPerSecond
                                    | MetricKind::NetworkTransmitBytesPerSecond => {
                                        MetricUnit::BytesPerSecond
                                    }
                                    MetricKind::GpuTemperature => MetricUnit::Celsius,
                                }
                            }),
                        ));
                    }
                    if points.is_empty() {
                        None
                    } else {
                        Some(MetricSeriesSnapshot {
                            device: key.device,
                            metric: key.metric,
                            points,
                        })
                    }
                })
                .collect();
        MetricsSnapshot { at, series }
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct GpuBaseline {
    engines: Vec<GpuEngineCounter>,
    at: MonoTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DiskBaseline {
    read_bytes: u64,
    write_bytes: u64,
    idle_ticks: u64,
    total_ticks: u64,
    at: MonoTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NetworkBaseline {
    received_bytes: u64,
    transmitted_bytes: u64,
    at: MonoTime,
}

/// Normalize CPU and memory counters and publish a 60-second immutable history.
#[derive(Debug, Clone)]
pub struct MetricsCollector<C> {
    clock: C,
    interval_ms: u64,
    history: MetricHistory,
    cpu_baselines: BTreeMap<DeviceIdentity, CpuCounterSnapshot>,
    cpu_last_at: BTreeMap<DeviceIdentity, MonoTime>,
    memory_last_at: BTreeMap<DeviceIdentity, MonoTime>,
    cpu_rebaseline: BTreeMap<DeviceIdentity, bool>,
    memory_rebaseline: BTreeMap<DeviceIdentity, bool>,
    gpu_baselines: BTreeMap<DeviceIdentity, GpuBaseline>,
    disk_baselines: BTreeMap<DeviceIdentity, DiskBaseline>,
    network_baselines: BTreeMap<DeviceIdentity, NetworkBaseline>,
    gpu_rebaseline: BTreeMap<DeviceIdentity, bool>,
    disk_rebaseline: BTreeMap<DeviceIdentity, bool>,
    network_rebaseline: BTreeMap<DeviceIdentity, bool>,
    volume_sample_at: BTreeMap<u64, MonoTime>,
    cpu_resume_gap: bool,
    memory_resume_gap: bool,
    paused: bool,
    last_now: Cell<MonoTime>,
}

pub type MetricsHistory<C> = MetricsCollector<C>;

fn valid_capacity(used: Option<u64>, total: Option<u64>) -> Option<()> {
    match (used, total) {
        (Some(used), Some(total)) if used <= total => Some(()),
        _ => None,
    }
}

impl<C: MonotonicClock> MetricsCollector<C> {
    pub fn new(clock: C) -> Self {
        Self::with_interval(clock, DEFAULT_SAMPLE_INTERVAL_MS)
    }

    pub fn with_interval(clock: C, interval_ms: u64) -> Self {
        Self {
            clock,
            interval_ms: interval_ms.max(1),
            history: MetricHistory::default(),
            cpu_baselines: BTreeMap::new(),
            cpu_last_at: BTreeMap::new(),
            memory_last_at: BTreeMap::new(),
            cpu_rebaseline: BTreeMap::new(),
            memory_rebaseline: BTreeMap::new(),
            gpu_baselines: BTreeMap::new(),
            disk_baselines: BTreeMap::new(),
            network_baselines: BTreeMap::new(),
            gpu_rebaseline: BTreeMap::new(),
            disk_rebaseline: BTreeMap::new(),
            network_rebaseline: BTreeMap::new(),
            volume_sample_at: BTreeMap::new(),
            cpu_resume_gap: false,
            memory_resume_gap: false,
            paused: false,
            last_now: Cell::new(MonoTime::from_millis(0)),
        }
    }

    pub fn interval_ms(&self) -> u64 {
        self.interval_ms
    }

    pub fn pause(&mut self) {
        self.paused = true;
        self.cpu_resume_gap = true;
        self.memory_resume_gap = true;
        self.mark_rebaseline_devices();
    }

    pub fn resume(&mut self) {
        self.paused = false;
        self.cpu_resume_gap = true;
        self.memory_resume_gap = true;
        self.mark_rebaseline_devices();
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// PDH has already normalized these rates over its sample interval.
    pub fn sample_formatted(
        &mut self,
        device: DeviceIdentity,
        metric: MetricKind,
        value: Option<f64>,
    ) {
        if self.paused {
            return;
        }
        let unit = match (device.kind, metric) {
            (DeviceKind::Gpu, MetricKind::GpuUtilization)
            | (DeviceKind::Disk, MetricKind::DiskActivityFraction) => MetricUnit::Fraction,
            (
                DeviceKind::Disk,
                MetricKind::DiskReadBytesPerSecond | MetricKind::DiskWriteBytesPerSecond,
            ) => MetricUnit::BytesPerSecond,
            (DeviceKind::Gpu, MetricKind::GpuDedicatedUsed | MetricKind::GpuSharedUsed) => {
                MetricUnit::Bytes
            }
            _ => return,
        };
        self.prepare_device(device);
        let value = value
            .filter(|v| v.is_finite() && *v >= 0.0 && (unit != MetricUnit::Fraction || *v <= 1.0));
        self.record_gpu_gauge(
            self.current_time(),
            device,
            metric,
            value,
            value.is_some(),
            unit,
        );
    }

    pub fn sample_cpu(
        &mut self,
        device: DeviceIdentity,
        counters: CpuCounterSnapshot,
    ) -> CpuReading {
        let at = self.current_time();
        let mut logical_fractions = vec![None; counters.logical_processors.len()];
        if self.paused {
            return CpuReading {
                at,
                device,
                quality: SampleQuality::Paused,
                total_fraction: None,
                logical_fractions,
            };
        }
        self.prepare_device(device);
        let gap = self.cpu_resume_gap
            || self.is_gap(self.cpu_last_at.get(&device).copied(), at)
            || self.cpu_rebaseline.remove(&device).unwrap_or(false);
        self.cpu_resume_gap = false;
        self.cpu_last_at.insert(device, at);
        let previous = self.cpu_baselines.insert(device, counters.clone());
        if gap {
            self.record_cpu_none(
                at,
                device,
                counters.logical_processors.len(),
                SampleQuality::Gap,
            );
            return CpuReading {
                at,
                device,
                quality: SampleQuality::Gap,
                total_fraction: None,
                logical_fractions,
            };
        }
        let Some(previous) = previous else {
            self.record_cpu_none(
                at,
                device,
                counters.logical_processors.len(),
                SampleQuality::Warmup,
            );
            return CpuReading {
                at,
                device,
                quality: SampleQuality::Warmup,
                total_fraction: None,
                logical_fractions,
            };
        };
        let Some(total_fraction) = cpu_fraction(
            previous.total_ticks,
            previous.idle_ticks,
            counters.total_ticks,
            counters.idle_ticks,
        ) else {
            self.record_cpu_none(
                at,
                device,
                counters.logical_processors.len(),
                SampleQuality::Missing,
            );
            return CpuReading {
                at,
                device,
                quality: SampleQuality::Missing,
                total_fraction: None,
                logical_fractions,
            };
        };
        if previous.logical_processors.len() != counters.logical_processors.len() {
            self.record_cpu_none(
                at,
                device,
                counters.logical_processors.len(),
                SampleQuality::Missing,
            );
            return CpuReading {
                at,
                device,
                quality: SampleQuality::Missing,
                total_fraction: None,
                logical_fractions,
            };
        }
        for (index, (before, after)) in previous
            .logical_processors
            .iter()
            .zip(counters.logical_processors.iter())
            .enumerate()
        {
            logical_fractions[index] = cpu_fraction(
                before.total_ticks,
                before.idle_ticks,
                after.total_ticks,
                after.idle_ticks,
            );
        }
        if logical_fractions.iter().any(Option::is_none) {
            self.record_cpu_none(
                at,
                device,
                counters.logical_processors.len(),
                SampleQuality::Missing,
            );
            return CpuReading {
                at,
                device,
                quality: SampleQuality::Missing,
                total_fraction: None,
                logical_fractions,
            };
        }
        self.history.record(
            SeriesKey {
                device,
                metric: MetricKind::CpuTotal,
            },
            MetricPoint::new(
                at,
                Some(total_fraction),
                SampleQuality::Valid,
                MetricUnit::Fraction,
            ),
        );
        for (index, fraction) in logical_fractions.iter().enumerate() {
            self.history.record(
                SeriesKey {
                    device,
                    metric: MetricKind::CpuLogical(index as u16),
                },
                MetricPoint::new(at, *fraction, SampleQuality::Valid, MetricUnit::Fraction),
            );
        }
        CpuReading {
            at,
            device,
            quality: SampleQuality::Valid,
            total_fraction: Some(total_fraction),
            logical_fractions,
        }
    }

    pub fn collect_cpu(
        &mut self,
        device: DeviceIdentity,
        counters: CpuCounterSnapshot,
    ) -> CpuReading {
        self.sample_cpu(device, counters)
    }

    pub fn sample_memory(
        &mut self,
        device: DeviceIdentity,
        counters: MemoryCounterSnapshot,
    ) -> MemoryReading {
        let at = self.current_time();
        if self.paused {
            return MemoryReading {
                at,
                device,
                quality: SampleQuality::Paused,
                total_bytes: None,
                available_bytes: None,
                used_bytes: None,
                used_fraction: None,
            };
        }
        self.prepare_device(device);
        let gap = self.memory_resume_gap
            || self.is_gap(self.memory_last_at.get(&device).copied(), at)
            || self.memory_rebaseline.remove(&device).unwrap_or(false);
        self.memory_resume_gap = false;
        self.memory_last_at.insert(device, at);
        if gap {
            self.record_memory_none(at, device, SampleQuality::Gap);
            return MemoryReading {
                at,
                device,
                quality: SampleQuality::Gap,
                total_bytes: None,
                available_bytes: None,
                used_bytes: None,
                used_fraction: None,
            };
        }
        if counters.total_bytes == 0 || counters.available_bytes > counters.total_bytes {
            self.record_memory_none(at, device, SampleQuality::Missing);
            return MemoryReading {
                at,
                device,
                quality: SampleQuality::Missing,
                total_bytes: None,
                available_bytes: None,
                used_bytes: None,
                used_fraction: None,
            };
        }
        let used_bytes = counters.total_bytes - counters.available_bytes;
        let used_fraction = used_bytes as f64 / counters.total_bytes as f64;
        self.history.record(
            SeriesKey {
                device,
                metric: MetricKind::MemoryTotal,
            },
            MetricPoint::new(
                at,
                Some(counters.total_bytes as f64),
                SampleQuality::Valid,
                MetricUnit::Bytes,
            ),
        );
        self.history.record(
            SeriesKey {
                device,
                metric: MetricKind::MemoryAvailable,
            },
            MetricPoint::new(
                at,
                Some(counters.available_bytes as f64),
                SampleQuality::Valid,
                MetricUnit::Bytes,
            ),
        );
        self.history.record(
            SeriesKey {
                device,
                metric: MetricKind::MemoryUsed,
            },
            MetricPoint::new(
                at,
                Some(used_bytes as f64),
                SampleQuality::Valid,
                MetricUnit::Bytes,
            ),
        );
        self.history.record(
            SeriesKey {
                device,
                metric: MetricKind::MemoryFraction,
            },
            MetricPoint::new(
                at,
                Some(used_fraction),
                SampleQuality::Valid,
                MetricUnit::Fraction,
            ),
        );
        MemoryReading {
            at,
            device,
            quality: SampleQuality::Valid,
            total_bytes: Some(counters.total_bytes),
            available_bytes: Some(counters.available_bytes),
            used_bytes: Some(used_bytes),
            used_fraction: Some(used_fraction),
        }
    }

    pub fn collect_memory(
        &mut self,
        device: DeviceIdentity,
        counters: MemoryCounterSnapshot,
    ) -> MemoryReading {
        self.sample_memory(device, counters)
    }

    pub fn sample_gpu(
        &mut self,
        device: DeviceIdentity,
        counters: GpuCounterSnapshot,
    ) -> GpuReading {
        let at = self.current_time();
        if self.paused {
            return GpuReading {
                at,
                device,
                quality: SampleQuality::Paused,
                utilization: None,
                dedicated_used_bytes: None,
                dedicated_total_bytes: None,
                shared_used_bytes: None,
                shared_total_bytes: None,
                temperature_celsius: None,
            };
        }
        self.prepare_device(device);
        let previous = self.gpu_baselines.insert(
            device,
            GpuBaseline {
                engines: counters.engines.clone(),
                at,
            },
        );
        let gap = self.gpu_rebaseline.remove(&device).unwrap_or(false)
            || previous
                .as_ref()
                .is_some_and(|baseline| self.is_gap(Some(baseline.at), at));
        if gap {
            self.record_gpu_none(at, device, SampleQuality::Gap);
            return GpuReading {
                at,
                device,
                quality: SampleQuality::Gap,
                utilization: None,
                dedicated_used_bytes: None,
                dedicated_total_bytes: None,
                shared_used_bytes: None,
                shared_total_bytes: None,
                temperature_celsius: None,
            };
        }
        let Some(previous) = previous else {
            self.record_gpu_none(at, device, SampleQuality::Warmup);
            return GpuReading {
                at,
                device,
                quality: SampleQuality::Warmup,
                utilization: None,
                dedicated_used_bytes: None,
                dedicated_total_bytes: None,
                shared_used_bytes: None,
                shared_total_bytes: None,
                temperature_celsius: None,
            };
        };
        let mut utilization = None;
        let mut rollback = false;
        for current in &counters.engines {
            let Some(before) = previous
                .engines
                .iter()
                .find(|engine| engine.id == current.id)
            else {
                continue;
            };
            if current.busy_ticks < before.busy_ticks || current.total_ticks < before.total_ticks {
                rollback = true;
                break;
            }
            let total_delta = current.total_ticks - before.total_ticks;
            let busy_delta = current.busy_ticks - before.busy_ticks;
            if total_delta > 0 {
                let fraction = (busy_delta as f64 / total_delta as f64).clamp(0.0, 1.0);
                utilization = Some(utilization.unwrap_or(0.0_f64).max(fraction));
            }
        }
        if rollback {
            self.record_gpu_none(at, device, SampleQuality::Gap);
            return GpuReading {
                at,
                device,
                quality: SampleQuality::Gap,
                utilization: None,
                dedicated_used_bytes: None,
                dedicated_total_bytes: None,
                shared_used_bytes: None,
                shared_total_bytes: None,
                temperature_celsius: None,
            };
        }
        let dedicated = valid_capacity(
            counters.dedicated_used_bytes,
            counters.dedicated_total_bytes,
        );
        let shared = valid_capacity(counters.shared_used_bytes, counters.shared_total_bytes);
        let quality = if utilization.is_some() {
            SampleQuality::Valid
        } else {
            SampleQuality::Missing
        };
        self.history.record(
            SeriesKey {
                device,
                metric: MetricKind::GpuUtilization,
            },
            MetricPoint::new(at, utilization, quality, MetricUnit::Fraction),
        );
        self.record_gpu_gauge(
            at,
            device,
            MetricKind::GpuDedicatedUsed,
            counters.dedicated_used_bytes.map(|v| v as f64),
            dedicated.is_some(),
            MetricUnit::Bytes,
        );
        self.record_gpu_gauge(
            at,
            device,
            MetricKind::GpuDedicatedTotal,
            counters.dedicated_total_bytes.map(|v| v as f64),
            dedicated.is_some(),
            MetricUnit::Bytes,
        );
        self.record_gpu_gauge(
            at,
            device,
            MetricKind::GpuSharedUsed,
            counters.shared_used_bytes.map(|v| v as f64),
            shared.is_some(),
            MetricUnit::Bytes,
        );
        self.record_gpu_gauge(
            at,
            device,
            MetricKind::GpuSharedTotal,
            counters.shared_total_bytes.map(|v| v as f64),
            shared.is_some(),
            MetricUnit::Bytes,
        );
        self.record_gpu_gauge(
            at,
            device,
            MetricKind::GpuTemperature,
            counters.temperature_celsius,
            counters.temperature_celsius.is_some(),
            MetricUnit::Celsius,
        );
        GpuReading {
            at,
            device,
            quality,
            utilization,
            dedicated_used_bytes: dedicated.map(|_| counters.dedicated_used_bytes.unwrap()),
            dedicated_total_bytes: dedicated.map(|_| counters.dedicated_total_bytes.unwrap()),
            shared_used_bytes: shared.map(|_| counters.shared_used_bytes.unwrap()),
            shared_total_bytes: shared.map(|_| counters.shared_total_bytes.unwrap()),
            temperature_celsius: counters.temperature_celsius,
        }
    }

    pub fn collect_gpu(
        &mut self,
        device: DeviceIdentity,
        counters: GpuCounterSnapshot,
    ) -> GpuReading {
        self.sample_gpu(device, counters)
    }

    pub fn sample_disk(
        &mut self,
        device: DeviceIdentity,
        counters: DiskCounterSnapshot,
    ) -> DiskReading {
        let at = self.current_time();
        if self.paused {
            return DiskReading {
                at,
                device,
                quality: SampleQuality::Paused,
                read_bytes_per_second: None,
                write_bytes_per_second: None,
                activity_fraction: None,
            };
        }
        self.prepare_device(device);
        let previous = self.disk_baselines.insert(
            device,
            DiskBaseline {
                read_bytes: counters.read_bytes,
                write_bytes: counters.write_bytes,
                idle_ticks: counters.idle_ticks,
                total_ticks: counters.total_ticks,
                at,
            },
        );
        self.record_volumes(at, device.generation, &counters.volumes);
        let gap = self.disk_rebaseline.remove(&device).unwrap_or(false)
            || previous
                .as_ref()
                .is_some_and(|baseline| self.is_gap(Some(baseline.at), at));
        let Some(previous) = previous else {
            self.record_disk_none(at, device, SampleQuality::Warmup);
            return DiskReading {
                at,
                device,
                quality: SampleQuality::Warmup,
                read_bytes_per_second: None,
                write_bytes_per_second: None,
                activity_fraction: None,
            };
        };
        if gap
            || counters.read_bytes < previous.read_bytes
            || counters.write_bytes < previous.write_bytes
            || counters.idle_ticks < previous.idle_ticks
            || counters.total_ticks < previous.total_ticks
        {
            self.record_disk_none(at, device, SampleQuality::Gap);
            return DiskReading {
                at,
                device,
                quality: SampleQuality::Gap,
                read_bytes_per_second: None,
                write_bytes_per_second: None,
                activity_fraction: None,
            };
        }
        let elapsed_ms = at.saturating_duration_since(previous.at);
        if elapsed_ms == 0 {
            self.record_disk_none(at, device, SampleQuality::Missing);
            return DiskReading {
                at,
                device,
                quality: SampleQuality::Missing,
                read_bytes_per_second: None,
                write_bytes_per_second: None,
                activity_fraction: None,
            };
        }
        let seconds = elapsed_ms as f64 / 1_000.0;
        let read = Some((counters.read_bytes - previous.read_bytes) as f64 / seconds);
        let write = Some((counters.write_bytes - previous.write_bytes) as f64 / seconds);
        let total_delta = counters.total_ticks - previous.total_ticks;
        let idle_delta = counters.idle_ticks - previous.idle_ticks;
        let activity = if total_delta == 0 {
            Some(0.0)
        } else if idle_delta <= total_delta {
            Some((1.0 - idle_delta as f64 / total_delta as f64).clamp(0.0, 1.0))
        } else {
            None
        };
        let quality = if activity.is_some() {
            SampleQuality::Valid
        } else {
            SampleQuality::Missing
        };
        self.history.record(
            SeriesKey {
                device,
                metric: MetricKind::DiskReadBytesPerSecond,
            },
            MetricPoint::new(at, read, quality, MetricUnit::BytesPerSecond),
        );
        self.history.record(
            SeriesKey {
                device,
                metric: MetricKind::DiskWriteBytesPerSecond,
            },
            MetricPoint::new(at, write, quality, MetricUnit::BytesPerSecond),
        );
        self.history.record(
            SeriesKey {
                device,
                metric: MetricKind::DiskActivityFraction,
            },
            MetricPoint::new(at, activity, quality, MetricUnit::Fraction),
        );
        DiskReading {
            at,
            device,
            quality,
            read_bytes_per_second: read,
            write_bytes_per_second: write,
            activity_fraction: activity,
        }
    }

    pub fn collect_disk(
        &mut self,
        device: DeviceIdentity,
        counters: DiskCounterSnapshot,
    ) -> DiskReading {
        self.sample_disk(device, counters)
    }

    pub fn sample_network(
        &mut self,
        device: DeviceIdentity,
        counters: NetworkCounterSnapshot,
    ) -> NetworkReading {
        let at = self.current_time();
        if self.paused {
            return NetworkReading {
                at,
                device,
                quality: SampleQuality::Paused,
                receive_bytes_per_second: None,
                transmit_bytes_per_second: None,
            };
        }
        self.prepare_device(device);
        let previous = self.network_baselines.insert(
            device,
            NetworkBaseline {
                received_bytes: counters.received_bytes,
                transmitted_bytes: counters.transmitted_bytes,
                at,
            },
        );
        let gap = self.network_rebaseline.remove(&device).unwrap_or(false)
            || previous
                .as_ref()
                .is_some_and(|baseline| self.is_gap(Some(baseline.at), at));
        let Some(previous) = previous else {
            self.record_network_none(at, device, SampleQuality::Warmup);
            return NetworkReading {
                at,
                device,
                quality: SampleQuality::Warmup,
                receive_bytes_per_second: None,
                transmit_bytes_per_second: None,
            };
        };
        if gap
            || counters.received_bytes < previous.received_bytes
            || counters.transmitted_bytes < previous.transmitted_bytes
        {
            self.record_network_none(at, device, SampleQuality::Gap);
            return NetworkReading {
                at,
                device,
                quality: SampleQuality::Gap,
                receive_bytes_per_second: None,
                transmit_bytes_per_second: None,
            };
        }
        let elapsed_ms = at.saturating_duration_since(previous.at);
        if elapsed_ms == 0 {
            self.record_network_none(at, device, SampleQuality::Missing);
            return NetworkReading {
                at,
                device,
                quality: SampleQuality::Missing,
                receive_bytes_per_second: None,
                transmit_bytes_per_second: None,
            };
        }
        let seconds = elapsed_ms as f64 / 1_000.0;
        let receive = Some((counters.received_bytes - previous.received_bytes) as f64 / seconds);
        let transmit =
            Some((counters.transmitted_bytes - previous.transmitted_bytes) as f64 / seconds);
        self.history.record(
            SeriesKey {
                device,
                metric: MetricKind::NetworkReceiveBytesPerSecond,
            },
            MetricPoint::new(
                at,
                receive,
                SampleQuality::Valid,
                MetricUnit::BytesPerSecond,
            ),
        );
        self.history.record(
            SeriesKey {
                device,
                metric: MetricKind::NetworkTransmitBytesPerSecond,
            },
            MetricPoint::new(
                at,
                transmit,
                SampleQuality::Valid,
                MetricUnit::BytesPerSecond,
            ),
        );
        NetworkReading {
            at,
            device,
            quality: SampleQuality::Valid,
            receive_bytes_per_second: receive,
            transmit_bytes_per_second: transmit,
        }
    }

    pub fn collect_network(
        &mut self,
        device: DeviceIdentity,
        counters: NetworkCounterSnapshot,
    ) -> NetworkReading {
        self.sample_network(device, counters)
    }

    fn record_gpu_none(&mut self, at: MonoTime, device: DeviceIdentity, quality: SampleQuality) {
        for (metric, unit) in [
            (MetricKind::GpuUtilization, MetricUnit::Fraction),
            (MetricKind::GpuDedicatedUsed, MetricUnit::Bytes),
            (MetricKind::GpuDedicatedTotal, MetricUnit::Bytes),
            (MetricKind::GpuSharedUsed, MetricUnit::Bytes),
            (MetricKind::GpuSharedTotal, MetricUnit::Bytes),
            (MetricKind::GpuTemperature, MetricUnit::Celsius),
        ] {
            self.history.record(
                SeriesKey { device, metric },
                MetricPoint::new(at, None, quality, unit),
            );
        }
    }

    fn record_gpu_gauge(
        &mut self,
        at: MonoTime,
        device: DeviceIdentity,
        metric: MetricKind,
        value: Option<f64>,
        valid: bool,
        unit: MetricUnit,
    ) {
        self.history.record(
            SeriesKey { device, metric },
            MetricPoint::new(
                at,
                if valid { value } else { None },
                if valid {
                    SampleQuality::Valid
                } else {
                    SampleQuality::Missing
                },
                unit,
            ),
        );
    }

    fn record_disk_none(&mut self, at: MonoTime, device: DeviceIdentity, quality: SampleQuality) {
        for (metric, unit) in [
            (
                MetricKind::DiskReadBytesPerSecond,
                MetricUnit::BytesPerSecond,
            ),
            (
                MetricKind::DiskWriteBytesPerSecond,
                MetricUnit::BytesPerSecond,
            ),
            (MetricKind::DiskActivityFraction, MetricUnit::Fraction),
        ] {
            self.history.record(
                SeriesKey { device, metric },
                MetricPoint::new(at, None, quality, unit),
            );
        }
    }

    fn record_network_none(
        &mut self,
        at: MonoTime,
        device: DeviceIdentity,
        quality: SampleQuality,
    ) {
        for metric in [
            MetricKind::NetworkReceiveBytesPerSecond,
            MetricKind::NetworkTransmitBytesPerSecond,
        ] {
            self.history.record(
                SeriesKey { device, metric },
                MetricPoint::new(at, None, quality, MetricUnit::BytesPerSecond),
            );
        }
    }

    fn record_volumes(
        &mut self,
        at: MonoTime,
        generation: DeviceGeneration,
        volumes: &[VolumeCounterSnapshot],
    ) {
        for volume in volumes {
            if self.volume_sample_at.get(&volume.id) == Some(&at) {
                continue;
            }
            self.volume_sample_at.insert(volume.id, at);
            let device = DeviceIdentity::volume(volume.id, generation);
            let valid = volume.available_bytes <= volume.total_bytes;
            let quality = if valid {
                SampleQuality::Valid
            } else {
                SampleQuality::Missing
            };
            self.history.record(
                SeriesKey {
                    device,
                    metric: MetricKind::VolumeTotal,
                },
                MetricPoint::new(
                    at,
                    valid.then_some(volume.total_bytes as f64),
                    quality,
                    MetricUnit::Bytes,
                ),
            );
            self.history.record(
                SeriesKey {
                    device,
                    metric: MetricKind::VolumeAvailable,
                },
                MetricPoint::new(
                    at,
                    valid.then_some(volume.available_bytes as f64),
                    quality,
                    MetricUnit::Bytes,
                ),
            );
        }
    }

    pub fn snapshot(&self) -> MetricsSnapshot {
        self.snapshot_at(self.current_time())
    }

    pub fn snapshot_at(&self, at: MonoTime) -> MetricsSnapshot {
        self.history
            .snapshot_at(at, None, self.interval_ms.saturating_mul(2))
    }

    /// Copy the selected history as an immutable value at the requested trigger instant.
    /// Sampling that occurs after `end_time` cannot enter the returned value.
    pub fn freeze_snapshot(&self, request: SnapshotRequest) -> FrozenMetricsSnapshot {
        let live =
            self.history
                .snapshot_at(request.end_time, None, self.interval_ms.saturating_mul(2));
        let snapshot = live.selected(&request.devices, &request.metrics);
        let start = snapshot
            .series()
            .iter()
            .flat_map(|series| {
                series
                    .points()
                    .iter()
                    .filter(|p| p.usable())
                    .map(MetricPoint::at)
            })
            .min();
        FrozenMetricsSnapshot {
            coverage: SnapshotCoverage {
                start,
                end: request.end_time,
            },
            performance_enabled: start.is_some(),
            snapshot,
        }
    }

    pub fn capture_snapshot(&self, request: SnapshotRequest) -> FrozenMetricsSnapshot {
        self.freeze_snapshot(request)
    }

    pub fn freeze_at<D, M>(
        &self,
        end_time: MonoTime,
        devices: D,
        metrics: M,
    ) -> FrozenMetricsSnapshot
    where
        D: IntoIterator<Item = DeviceIdentity>,
        M: IntoIterator<Item = MetricKind>,
    {
        self.freeze_snapshot(SnapshotRequest::new(end_time, devices, metrics))
    }

    pub fn snapshot_for(&self, device: DeviceIdentity) -> MetricsSnapshot {
        self.history.snapshot_at(
            self.current_time(),
            Some(device),
            self.interval_ms.saturating_mul(2),
        )
    }

    pub fn snapshot_for_at(&self, device: DeviceIdentity, at: MonoTime) -> MetricsSnapshot {
        self.history
            .snapshot_at(at, Some(device), self.interval_ms.saturating_mul(2))
    }

    fn prepare_device(&mut self, device: DeviceIdentity) {
        let previous = self
            .cpu_baselines
            .keys()
            .chain(self.memory_last_at.keys())
            .chain(self.gpu_baselines.keys())
            .chain(self.disk_baselines.keys())
            .chain(self.network_baselines.keys())
            .copied()
            .find(|candidate| {
                candidate.kind == device.kind
                    && candidate.id == device.id
                    && candidate.generation != device.generation
            });
        if let Some(previous) = previous {
            self.remove_device(previous);
        }
    }

    pub fn remove_device(&mut self, previous: DeviceIdentity) {
        self.history.clear_device(previous);
        self.cpu_baselines.remove(&previous);
        self.cpu_last_at.remove(&previous);
        self.memory_last_at.remove(&previous);
        self.cpu_rebaseline.remove(&previous);
        self.memory_rebaseline.remove(&previous);
        self.gpu_baselines.remove(&previous);
        self.disk_baselines.remove(&previous);
        self.network_baselines.remove(&previous);
        self.gpu_rebaseline.remove(&previous);
        self.disk_rebaseline.remove(&previous);
        self.network_rebaseline.remove(&previous);
    }

    fn mark_rebaseline_devices(&mut self) {
        let cpu_devices: Vec<_> = self.cpu_baselines.keys().copied().collect();
        for device in cpu_devices {
            self.cpu_rebaseline.insert(device, true);
        }
        let memory_devices: Vec<_> = self.memory_last_at.keys().copied().collect();
        for device in memory_devices {
            self.memory_rebaseline.insert(device, true);
        }
        let gpu_devices: Vec<_> = self.gpu_baselines.keys().copied().collect();
        for device in gpu_devices {
            self.gpu_rebaseline.insert(device, true);
        }
        let disk_devices: Vec<_> = self.disk_baselines.keys().copied().collect();
        for device in disk_devices {
            self.disk_rebaseline.insert(device, true);
        }
        let network_devices: Vec<_> = self.network_baselines.keys().copied().collect();
        for device in network_devices {
            self.network_rebaseline.insert(device, true);
        }
    }

    fn current_time(&self) -> MonoTime {
        let observed = self.clock.now();
        let previous = self.last_now.get();
        let current = if observed < previous {
            previous
        } else {
            observed
        };
        self.last_now.set(current);
        current
    }

    fn is_gap(&self, last: Option<MonoTime>, at: MonoTime) -> bool {
        last.is_some_and(|last| {
            at.saturating_duration_since(last) > self.interval_ms.saturating_mul(2)
        })
    }

    fn record_cpu_none(
        &mut self,
        at: MonoTime,
        device: DeviceIdentity,
        logical_count: usize,
        quality: SampleQuality,
    ) {
        self.history.record(
            SeriesKey {
                device,
                metric: MetricKind::CpuTotal,
            },
            MetricPoint::new(at, None, quality, MetricUnit::Fraction),
        );
        for index in 0..logical_count {
            self.history.record(
                SeriesKey {
                    device,
                    metric: MetricKind::CpuLogical(index as u16),
                },
                MetricPoint::new(at, None, quality, MetricUnit::Fraction),
            );
        }
    }

    fn record_memory_none(&mut self, at: MonoTime, device: DeviceIdentity, quality: SampleQuality) {
        for (metric, unit) in [
            (MetricKind::MemoryTotal, MetricUnit::Bytes),
            (MetricKind::MemoryAvailable, MetricUnit::Bytes),
            (MetricKind::MemoryUsed, MetricUnit::Bytes),
            (MetricKind::MemoryFraction, MetricUnit::Fraction),
        ] {
            self.history.record(
                SeriesKey { device, metric },
                MetricPoint::new(at, None, quality, unit),
            );
        }
    }
}

fn cpu_fraction(
    before_total: u64,
    before_idle: u64,
    after_total: u64,
    after_idle: u64,
) -> Option<f64> {
    let total = after_total.checked_sub(before_total)?;
    let idle = after_idle.checked_sub(before_idle)?;
    if total == 0 || idle > total {
        return None;
    }
    Some((1.0 - idle as f64 / total as f64).clamp(0.0, 1.0))
}

/// Re-export raw counter types at the metrics seam for callers that do not need to name `fb-core`.
pub use fb_core::{
    CpuCounterSnapshot as CpuCounters, LogicalProcessorCounter as LogicalCounter,
    MemoryCounterSnapshot as MemoryCounters,
};

#[cfg(test)]
mod tests {
    use super::*;
    use fb_core::{DeviceGeneration, LogicalProcessorCounter, TestClock};

    fn cpu_device(generation: u64) -> DeviceIdentity {
        DeviceIdentity::cpu(1, DeviceGeneration::new(generation))
    }

    fn memory_device(generation: u64) -> DeviceIdentity {
        DeviceIdentity::memory(1, DeviceGeneration::new(generation))
    }

    fn eight_processors(total: u64, busy: usize) -> CpuCounterSnapshot {
        CpuCounterSnapshot::from_logical(
            (0..8)
                .map(|index| {
                    let idle = if index < busy {
                        total.saturating_sub(100)
                    } else {
                        total
                    };
                    LogicalProcessorCounter::new(total, idle)
                })
                .collect(),
        )
    }

    #[test]
    fn normalizes_one_busy_of_eight_to_twelve_point_five_percent() {
        let clock = TestClock::new(1_000);
        let mut collector = MetricsCollector::new(clock.clone());
        assert_eq!(
            collector
                .sample_cpu(cpu_device(1), eight_processors(100, 0))
                .quality,
            SampleQuality::Warmup
        );
        clock.advance(1_000);
        let reading = collector.sample_cpu(cpu_device(1), eight_processors(200, 1));
        assert_eq!(reading.quality, SampleQuality::Valid);
        assert!((reading.total_fraction.unwrap() - 0.125).abs() < 1e-9);
    }

    #[test]
    fn normalizes_memory_and_preserves_true_zero() {
        let clock = TestClock::new(1_000);
        let mut collector = MetricsCollector::new(clock);
        let reading = collector.sample_memory(
            memory_device(1),
            MemoryCounterSnapshot::new(32_000_000_000, 32_000_000_000),
        );
        assert_eq!(reading.quality, SampleQuality::Valid);
        assert_eq!(reading.used_bytes, Some(0));
        assert_eq!(reading.used_fraction, Some(0.0));
    }

    #[test]
    fn history_is_bounded_to_sixty_seconds_and_snapshot_is_frozen() {
        let clock = TestClock::new(0);
        let mut collector = MetricsCollector::with_interval(clock.clone(), 60_000);
        let device = memory_device(1);
        collector.sample_memory(device, MemoryCounterSnapshot::new(100, 50));
        clock.advance(60_000);
        collector.sample_memory(device, MemoryCounterSnapshot::new(100, 40));
        let snapshot = collector.snapshot();
        assert_eq!(snapshot.points(device, MetricKind::MemoryUsed).len(), 1);
        clock.advance(1_000);
        collector.sample_memory(device, MemoryCounterSnapshot::new(100, 30));
        assert_eq!(snapshot.points(device, MetricKind::MemoryUsed).len(), 1);
        assert_eq!(
            snapshot.points(device, MetricKind::MemoryUsed)[0].value(),
            Some(60.0)
        );
    }

    #[test]
    fn pause_and_sampling_gap_publish_disconnect_markers() {
        let clock = TestClock::new(0);
        let mut collector = MetricsCollector::new(clock.clone());
        let device = memory_device(1);
        collector.sample_memory(device, MemoryCounterSnapshot::new(100, 50));
        collector.pause();
        clock.advance(1_000);
        assert_eq!(
            collector
                .sample_memory(device, MemoryCounterSnapshot::new(100, 40))
                .quality,
            SampleQuality::Paused
        );
        collector.resume();
        let resumed = collector.sample_memory(device, MemoryCounterSnapshot::new(100, 40));
        assert_eq!(resumed.quality, SampleQuality::Gap);
        clock.advance(3_000);
        let delayed = collector.sample_memory(device, MemoryCounterSnapshot::new(100, 30));
        assert_eq!(delayed.quality, SampleQuality::Gap);
        let snapshot = collector.snapshot();
        let latest = snapshot
            .points(device, MetricKind::MemoryUsed)
            .last()
            .unwrap();
        assert_eq!(latest.value(), None);
        assert_eq!(latest.quality(), SampleQuality::Gap);
    }

    #[test]
    fn pause_resume_marks_every_existing_memory_device_as_gap() {
        let clock = TestClock::new(0);
        let mut collector = MetricsCollector::new(clock);
        let first = memory_device(1);
        let second = DeviceIdentity::memory(2, DeviceGeneration::new(1));
        assert_eq!(
            collector
                .sample_memory(first, MemoryCounterSnapshot::new(100, 50))
                .quality,
            SampleQuality::Valid
        );
        assert_eq!(
            collector
                .sample_memory(second, MemoryCounterSnapshot::new(100, 60))
                .quality,
            SampleQuality::Valid
        );

        collector.pause();
        collector.resume();
        assert_eq!(
            collector
                .sample_memory(first, MemoryCounterSnapshot::new(100, 40))
                .quality,
            SampleQuality::Gap
        );
        assert_eq!(
            collector
                .sample_memory(second, MemoryCounterSnapshot::new(100, 50))
                .quality,
            SampleQuality::Gap
        );
    }

    #[test]
    fn pause_resume_marks_every_existing_cpu_device_as_gap() {
        let clock = TestClock::new(0);
        let mut collector = MetricsCollector::new(clock);
        let first = cpu_device(1);
        let second = DeviceIdentity::cpu(2, DeviceGeneration::new(1));
        assert_eq!(
            collector
                .sample_cpu(first, eight_processors(100, 1))
                .quality,
            SampleQuality::Warmup
        );
        assert_eq!(
            collector
                .sample_cpu(second, eight_processors(100, 1))
                .quality,
            SampleQuality::Warmup
        );

        collector.pause();
        collector.resume();
        assert_eq!(
            collector
                .sample_cpu(first, eight_processors(200, 2))
                .quality,
            SampleQuality::Gap
        );
        assert_eq!(
            collector
                .sample_cpu(second, eight_processors(200, 2))
                .quality,
            SampleQuality::Gap
        );
    }

    #[test]
    fn generation_change_does_not_reuse_old_history() {
        let clock = TestClock::new(0);
        let mut collector = MetricsCollector::new(clock);
        let old = memory_device(1);
        let new = memory_device(2);
        collector.sample_memory(old, MemoryCounterSnapshot::new(100, 25));
        collector.sample_memory(new, MemoryCounterSnapshot::new(100, 75));
        assert!(collector.snapshot_for(old).series().is_empty());
        assert_eq!(
            collector
                .snapshot_for(new)
                .points(new, MetricKind::MemoryUsed)[0]
                .value(),
            Some(25.0)
        );
    }

    #[test]
    fn injected_clock_correction_cannot_move_snapshot_backwards() {
        let clock = TestClock::new(10_000);
        let mut collector = MetricsCollector::new(clock.clone());
        let device = memory_device(1);
        collector.sample_memory(device, MemoryCounterSnapshot::new(100, 50));
        clock.set(5_000);
        let snapshot = collector.snapshot();
        assert_eq!(snapshot.at().as_millis(), 10_000);
        assert_eq!(
            snapshot.points(device, MetricKind::MemoryUsed)[0]
                .at()
                .as_millis(),
            10_000
        );
    }
}

#[cfg(test)]
mod snapshot_gap_regression {
    use super::*;
    use fb_core::{DeviceGeneration, MemoryCounterSnapshot, TestClock};

    #[test]
    fn snapshot_marks_unseen_device_gap_after_two_intervals() {
        let clock = TestClock::new(0);
        let mut collector = MetricsCollector::with_interval(clock.clone(), 1_000);
        let first = DeviceIdentity::memory(1, DeviceGeneration::new(1));
        let second = DeviceIdentity::memory(2, DeviceGeneration::new(1));
        collector.sample_memory(first, MemoryCounterSnapshot::new(100, 50));
        collector.sample_memory(second, MemoryCounterSnapshot::new(100, 60));
        clock.set(3_001);
        let snapshot = collector.snapshot_at(MonoTime::from_millis(3_001));
        let latest = snapshot
            .points(second, MetricKind::MemoryUsed)
            .last()
            .expect("stale device remains visible in snapshot");
        assert_eq!(latest.at(), MonoTime::from_millis(3_001));
        assert_eq!(latest.value(), None);
        assert_eq!(latest.quality(), SampleQuality::Gap);
    }
}
