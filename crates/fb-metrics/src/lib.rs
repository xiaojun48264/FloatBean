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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MetricKind {
    CpuTotal,
    CpuLogical(u16),
    MemoryUsed,
    MemoryAvailable,
    MemoryTotal,
    MemoryFraction,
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
}

#[derive(Debug, Clone, PartialEq)]
pub struct MetricPoint {
    at: MonoTime,
    value: Option<f64>,
    quality: SampleQuality,
    unit: MetricUnit,
}

impl MetricPoint {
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
}

pub type HistorySnapshot = MetricsSnapshot;
pub type MetricSnapshot = MetricsSnapshot;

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
                                    | MetricKind::MemoryFraction => MetricUnit::Fraction,
                                    MetricKind::MemoryUsed
                                    | MetricKind::MemoryAvailable
                                    | MetricKind::MemoryTotal => MetricUnit::Bytes,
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
    cpu_resume_gap: bool,
    memory_resume_gap: bool,
    paused: bool,
    last_now: Cell<MonoTime>,
}

pub type MetricsHistory<C> = MetricsCollector<C>;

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

    pub fn snapshot(&self) -> MetricsSnapshot {
        self.snapshot_at(self.current_time())
    }

    pub fn snapshot_at(&self, at: MonoTime) -> MetricsSnapshot {
        self.history
            .snapshot_at(at, None, self.interval_ms.saturating_mul(2))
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
            .copied()
            .find(|candidate| {
                candidate.kind == device.kind
                    && candidate.id == device.id
                    && candidate.generation != device.generation
            });
        if let Some(previous) = previous {
            self.history.clear_device(previous);
            self.cpu_baselines.remove(&previous);
            self.cpu_last_at.remove(&previous);
            self.memory_last_at.remove(&previous);
            self.cpu_rebaseline.remove(&previous);
            self.memory_rebaseline.remove(&previous);
        }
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
