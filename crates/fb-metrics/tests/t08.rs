use fb_core::{DeviceGeneration, TestClock};
use fb_metrics::{
    DeviceIdentity, DeviceKind, DiskCounterSnapshot, GpuCounterSnapshot, GpuEngineCounter,
    MetricKind, MetricsCollector, NetworkCounterSnapshot, SampleQuality, VolumeCounterSnapshot,
};

fn gpu(id: u64) -> DeviceIdentity {
    DeviceIdentity::gpu(id, DeviceGeneration::new(1))
}
fn disk(id: u64) -> DeviceIdentity {
    DeviceIdentity::disk(id, DeviceGeneration::new(1))
}
fn network(id: u64) -> DeviceIdentity {
    DeviceIdentity::network(id, DeviceGeneration::new(1))
}

#[test]
fn gpu_uses_busiest_engine_and_keeps_missing_temperature_unavailable() {
    let clock = TestClock::new(0);
    let mut collector = MetricsCollector::new(clock.clone());
    collector.sample_gpu(
        gpu(1),
        GpuCounterSnapshot::new(
            vec![
                GpuEngineCounter::new(0, 0, 0),
                GpuEngineCounter::new(1, 0, 0),
            ],
            Some(0),
            Some(8_000),
            Some(0),
            Some(16_000),
            None,
        ),
    );
    clock.advance(1_000);
    let reading = collector.sample_gpu(
        gpu(1),
        GpuCounterSnapshot::new(
            vec![
                GpuEngineCounter::new(0, 640, 1_000),
                GpuEngineCounter::new(1, 320, 1_000),
            ],
            Some(3_100),
            Some(8_000),
            Some(4_000),
            Some(16_000),
            None,
        ),
    );
    assert_eq!(reading.quality, SampleQuality::Valid);
    assert_eq!(reading.utilization, Some(0.64));
    assert_eq!(reading.temperature_celsius, None);
    assert_eq!(
        collector
            .snapshot()
            .points(gpu(1), MetricKind::GpuUtilization)
            .last()
            .unwrap()
            .value(),
        Some(0.64)
    );
}

#[test]
fn disk_rates_use_actual_elapsed_time_and_cross_disk_volume_is_listed_once() {
    let clock = TestClock::new(0);
    let mut collector = MetricsCollector::new(clock.clone());
    let volume = VolumeCounterSnapshot::new(7, 1_000, 700);
    collector.sample_disk(
        disk(0),
        DiskCounterSnapshot::new(0, 0, 0, 0, vec![volume.clone()]),
    );
    collector.sample_disk(
        disk(1),
        DiskCounterSnapshot::new(0, 0, 0, 0, vec![volume.clone()]),
    );
    clock.advance(2_000);
    let reading = collector.sample_disk(
        disk(0),
        DiskCounterSnapshot::new(24_000_000, 6_000_000, 500, 2_000, vec![volume.clone()]),
    );
    collector.sample_disk(
        disk(1),
        DiskCounterSnapshot::new(2_000_000, 1_000_000, 500, 2_000, vec![volume]),
    );
    assert_eq!(reading.quality, SampleQuality::Valid);
    assert_eq!(reading.read_bytes_per_second, Some(12_000_000.0));
    assert_eq!(reading.write_bytes_per_second, Some(3_000_000.0));
    assert_eq!(reading.activity_fraction, Some(0.75));
    let snapshot = collector.snapshot();
    assert_eq!(
        snapshot
            .series()
            .iter()
            .filter(|series| {
                series.device() == DeviceIdentity::volume(7, DeviceGeneration::new(1))
                    && series.metric() == MetricKind::VolumeTotal
            })
            .count(),
        1
    );
}

#[test]
fn network_counter_rollback_breaks_history_then_rebaselines() {
    let clock = TestClock::new(0);
    let mut collector = MetricsCollector::new(clock.clone());
    let device = network(3);
    collector.sample_network(device, NetworkCounterSnapshot::new(10_000, 20_000));
    clock.advance(1_500);
    let valid =
        collector.sample_network(device, NetworkCounterSnapshot::new(3_010_000, 20_020_000));
    assert_eq!(valid.receive_bytes_per_second, Some(2_000_000.0));
    clock.advance(1_500);
    let reset = collector.sample_network(device, NetworkCounterSnapshot::new(100, 200));
    assert_eq!(reset.quality, SampleQuality::Gap);
    assert_eq!(reset.receive_bytes_per_second, None);
    clock.advance(1_500);
    let resumed =
        collector.sample_network(device, NetworkCounterSnapshot::new(1_500_100, 3_000_200));
    assert_eq!(resumed.quality, SampleQuality::Valid);
    assert_eq!(resumed.receive_bytes_per_second, Some(1_000_000.0));
}

#[test]
fn device_generation_switch_starts_a_new_peripheral_history() {
    let clock = TestClock::new(0);
    let mut collector = MetricsCollector::new(clock.clone());
    let old = DeviceIdentity::network(4, DeviceGeneration::new(1));
    collector.sample_network(old, NetworkCounterSnapshot::new(0, 0));
    clock.advance(1_000);
    collector.sample_network(old, NetworkCounterSnapshot::new(1_000, 1_000));
    let new = DeviceIdentity::network(4, DeviceGeneration::new(2));
    clock.advance(1_000);
    let reading = collector.sample_network(new, NetworkCounterSnapshot::new(5_000, 6_000));
    assert_eq!(reading.quality, SampleQuality::Warmup);
    assert!(
        collector
            .snapshot()
            .points(old, MetricKind::NetworkReceiveBytesPerSecond)
            .is_empty()
    );
}

#[test]
fn device_kind_contains_peripheral_categories() {
    assert_ne!(DeviceKind::Gpu, DeviceKind::Disk);
}
