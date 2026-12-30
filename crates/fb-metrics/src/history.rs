//! Bounded 60-second sliding-window history buffer per device metric.

use std::collections::{BTreeMap, VecDeque};

use fb_core::MonoTime;

use crate::HISTORY_WINDOW_MS;
use crate::model::{
    DeviceIdentity, MetricKind, MetricPoint, MetricSeriesSnapshot, MetricUnit, MetricsSnapshot,
    SampleQuality,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct SeriesKey {
    pub(crate) device: DeviceIdentity,
    pub(crate) metric: MetricKind,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct MetricHistory {
    pub(crate) series: BTreeMap<SeriesKey, VecDeque<MetricPoint>>,
}

impl MetricHistory {
    pub(crate) fn record(&mut self, key: SeriesKey, point: MetricPoint) {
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

    pub(crate) fn clear_device(&mut self, device: DeviceIdentity) {
        self.series.retain(|key, _| key.device != device);
    }

    pub(crate) fn snapshot_at(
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
