//! GPU, Disk, Volume, and Network counter delta collection.

use fb_core::{
    DeviceGeneration, DiskCounterSnapshot, GpuCounterSnapshot, MonoTime, MonotonicClock,
    NetworkCounterSnapshot, VolumeCounterSnapshot,
};

use crate::{
    collector::{DiskBaseline, GpuBaseline, MetricsCollector, NetworkBaseline, valid_capacity},
    history::SeriesKey,
    model::*,
};

impl<C: MonotonicClock> MetricsCollector<C> {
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

    pub(crate) fn record_gpu_none(
        &mut self,
        at: MonoTime,
        device: DeviceIdentity,
        quality: SampleQuality,
    ) {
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

    pub(crate) fn record_gpu_gauge(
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

    pub(crate) fn record_disk_none(
        &mut self,
        at: MonoTime,
        device: DeviceIdentity,
        quality: SampleQuality,
    ) {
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

    pub(crate) fn record_network_none(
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

    pub(crate) fn record_volumes(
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
}
