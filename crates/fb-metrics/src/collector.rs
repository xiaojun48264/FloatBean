//! Core MetricsCollector lifecycle, CPU/Memory sampling, and snapshot freezing.

use std::cell::Cell;
use std::collections::BTreeMap;

use fb_core::{
    CpuCounterSnapshot, GpuEngineCounter, MemoryCounterSnapshot, MonoTime, MonotonicClock,
};

use crate::{
    DEFAULT_SAMPLE_INTERVAL_MS,
    history::{MetricHistory, SeriesKey},
    model::*,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GpuBaseline {
    pub(crate) engines: Vec<GpuEngineCounter>,
    pub(crate) at: MonoTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DiskBaseline {
    pub(crate) read_bytes: u64,
    pub(crate) write_bytes: u64,
    pub(crate) idle_ticks: u64,
    pub(crate) total_ticks: u64,
    pub(crate) at: MonoTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NetworkBaseline {
    pub(crate) received_bytes: u64,
    pub(crate) transmitted_bytes: u64,
    pub(crate) at: MonoTime,
}

/// Normalize CPU and memory counters and publish a 60-second immutable history.
#[derive(Debug, Clone)]
pub struct MetricsCollector<C> {
    pub(crate) clock: C,
    pub(crate) interval_ms: u64,
    pub(crate) history: MetricHistory,
    pub(crate) cpu_baselines: BTreeMap<DeviceIdentity, CpuCounterSnapshot>,
    pub(crate) cpu_last_at: BTreeMap<DeviceIdentity, MonoTime>,
    pub(crate) memory_last_at: BTreeMap<DeviceIdentity, MonoTime>,
    pub(crate) cpu_rebaseline: BTreeMap<DeviceIdentity, bool>,
    pub(crate) memory_rebaseline: BTreeMap<DeviceIdentity, bool>,
    pub(crate) gpu_baselines: BTreeMap<DeviceIdentity, GpuBaseline>,
    pub(crate) disk_baselines: BTreeMap<DeviceIdentity, DiskBaseline>,
    pub(crate) network_baselines: BTreeMap<DeviceIdentity, NetworkBaseline>,
    pub(crate) gpu_rebaseline: BTreeMap<DeviceIdentity, bool>,
    pub(crate) disk_rebaseline: BTreeMap<DeviceIdentity, bool>,
    pub(crate) network_rebaseline: BTreeMap<DeviceIdentity, bool>,
    pub(crate) volume_sample_at: BTreeMap<u64, MonoTime>,
    pub(crate) cpu_resume_gap: bool,
    pub(crate) memory_resume_gap: bool,
    pub(crate) paused: bool,
    pub(crate) last_now: Cell<MonoTime>,
}

pub(crate) fn valid_capacity(used: Option<u64>, total: Option<u64>) -> Option<()> {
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

    pub(crate) fn prepare_device(&mut self, device: DeviceIdentity) {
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

    pub(crate) fn mark_rebaseline_devices(&mut self) {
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

    pub(crate) fn current_time(&self) -> MonoTime {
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

    pub(crate) fn is_gap(&self, last: Option<MonoTime>, at: MonoTime) -> bool {
        last.is_some_and(|last| {
            at.saturating_duration_since(last) > self.interval_ms.saturating_mul(2)
        })
    }

    pub(crate) fn record_cpu_none(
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

    pub(crate) fn record_memory_none(
        &mut self,
        at: MonoTime,
        device: DeviceIdentity,
        quality: SampleQuality,
    ) {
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
