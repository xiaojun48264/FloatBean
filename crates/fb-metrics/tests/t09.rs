use fb_core::{DeviceGeneration, MemoryCounterSnapshot, MonoTime, TestClock};
use fb_metrics::{DeviceIdentity, MetricKind, MetricsCollector, SnapshotRequest, SnapshotSession};

fn memory(id: u64) -> DeviceIdentity {
    DeviceIdentity::memory(id, DeviceGeneration::new(1))
}

#[test]
fn freeze_stops_at_trigger_and_excludes_later_peak() {
    let clock = TestClock::new(0);
    let mut collector = MetricsCollector::new(clock.clone());
    let device = memory(1);
    collector.sample_memory(device, MemoryCounterSnapshot::new(100, 90));
    clock.set(1_000);
    collector.sample_memory(device, MemoryCounterSnapshot::new(100, 50));
    let request = SnapshotRequest::new(
        MonoTime::from_millis(1_000),
        [device],
        [MetricKind::MemoryUsed],
    );
    let frozen = collector.freeze_snapshot(request);
    clock.set(2_000);
    collector.sample_memory(device, MemoryCounterSnapshot::new(100, 0));
    assert_eq!(frozen.end_time(), MonoTime::from_millis(1_000));
    assert!(
        frozen
            .points(device, MetricKind::MemoryUsed)
            .iter()
            .all(|p| p.at() <= MonoTime::from_millis(1_000))
    );
    assert_eq!(
        frozen
            .points(device, MetricKind::MemoryUsed)
            .last()
            .unwrap()
            .value(),
        Some(50.0)
    );
}

#[test]
fn eighteen_seconds_of_history_reports_actual_coverage_and_open_closed_window() {
    let clock = TestClock::new(1_000);
    let mut collector = MetricsCollector::new(clock.clone());
    let device = memory(1);
    collector.sample_memory(device, MemoryCounterSnapshot::new(100, 90));
    clock.set(19_000);
    collector.sample_memory(device, MemoryCounterSnapshot::new(100, 80));
    let frozen = collector.freeze_snapshot(SnapshotRequest::new(
        MonoTime::from_millis(19_000),
        [device],
        [MetricKind::MemoryUsed],
    ));
    assert_eq!(frozen.coverage().start, Some(MonoTime::from_millis(1_000)));
    assert_eq!(frozen.coverage().end, MonoTime::from_millis(19_000));
    assert_eq!(frozen.coverage().duration_ms(), 18_000);
}

#[test]
fn session_device_switch_and_retry_keep_original_snapshot_time() {
    let clock = TestClock::new(0);
    let mut collector = MetricsCollector::new(clock.clone());
    let first = memory(1);
    let second = memory(2);
    collector.sample_memory(first, MemoryCounterSnapshot::new(100, 90));
    collector.sample_memory(second, MemoryCounterSnapshot::new(100, 80));
    clock.set(1_000);
    collector.sample_memory(first, MemoryCounterSnapshot::new(100, 70));
    let mut session = SnapshotSession::begin(
        &collector,
        SnapshotRequest::new(
            MonoTime::from_millis(1_000),
            [first, second],
            [MetricKind::MemoryUsed],
        ),
    );
    clock.set(2_000);
    collector.sample_memory(second, MemoryCounterSnapshot::new(100, 0));
    session.select_device(second);
    let retry = session.retry();
    assert_eq!(retry.end_time(), MonoTime::from_millis(1_000));
    assert!(
        retry
            .points(second, MetricKind::MemoryUsed)
            .iter()
            .all(|p| p.at() <= MonoTime::from_millis(1_000))
    );
}

#[test]
fn empty_history_and_cancelled_last_metric_disable_attachment() {
    let clock = TestClock::new(0);
    let collector = MetricsCollector::new(clock);
    let device = memory(1);
    let mut session = SnapshotSession::begin(
        &collector,
        SnapshotRequest::new(MonoTime::from_millis(0), [device], [MetricKind::MemoryUsed]),
    );
    assert!(!session.performance_enabled());
    assert!(session.cancel_metric(MetricKind::MemoryUsed));
    assert!(!session.performance_enabled());
}
