use crate::*;
use fb_core::{CpuCounterSnapshot, MemoryCounterSnapshot, MonoTime};

mod collector_tests {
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
