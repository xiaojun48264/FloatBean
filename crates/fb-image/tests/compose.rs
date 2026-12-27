use fb_core::{DeviceGeneration, MemoryCounterSnapshot, MonoTime, MonotonicClock, Revision};
use fb_image::{
    ComposeError, CompositeRequest, EditorSession, MaskColor, PixelExtent, StatusEntry, compose,
};
use fb_metrics::{DeviceIdentity, MetricKind, MetricsCollector, SnapshotRequest};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

#[derive(Clone)]
struct Clock(Arc<AtomicU64>);
impl MonotonicClock for Clock {
    fn now(&self) -> MonoTime {
        MonoTime::from_millis(self.0.load(Ordering::Relaxed))
    }
}

fn crop() -> fb_image::MaskedCrop {
    let mut editor = EditorSession::new(
        PixelExtent::new(4, 2),
        vec![40; 32],
        fb_core::RectPx::new(1, 0, 2, 2),
        Revision::new(5),
    )
    .unwrap();
    editor
        .add_occlusion(fb_core::RectPx::new(1, 0, 1, 1), MaskColor::new(255, 0, 0))
        .unwrap();
    editor.masked_crop().unwrap()
}

fn snapshot() -> fb_metrics::FrozenMetricsSnapshot {
    let now = Arc::new(AtomicU64::new(1_000));
    let clock = Clock(now.clone());
    let mut collector = MetricsCollector::with_interval(clock, 1_000);
    let device = DeviceIdentity::memory(1, DeviceGeneration::new(1));
    collector.sample_memory(device, MemoryCounterSnapshot::new(100, 50));
    now.store(2_000, Ordering::Relaxed);
    collector.sample_memory(device, MemoryCounterSnapshot::new(100, 40));
    collector.freeze_snapshot(SnapshotRequest::new(
        MonoTime::from_millis(2_000),
        [device],
        [MetricKind::MemoryUsed],
    ))
}

#[test]
fn plain_composite_preserves_pixels_and_has_no_panel() {
    let base = crop();
    let image = CompositeRequest::new(base.clone(), Revision::new(6))
        .unwrap()
        .render()
        .unwrap();
    assert_eq!(image.extent(), base.extent());
    assert_eq!(image.rgba8(), base.rgba8());
    assert!(image.attached_metrics().is_empty());
}

#[test]
fn selected_metric_adds_frozen_panel_and_excludes_future_data() {
    let request = CompositeRequest::new(crop(), Revision::new(6))
        .unwrap()
        .with_performance(snapshot())
        .with_metrics([MetricKind::MemoryUsed])
        .unwrap();
    let image = request.render().unwrap();
    assert_eq!(image.extent().height, 2 + fb_image::COMPOSITE_PANEL_HEIGHT);
    assert_eq!(image.attached_metrics(), &[MetricKind::MemoryUsed]);
    assert!(image.coverage().unwrap().end.as_millis() == 2_000);
    assert!(image.rgba8().len() > 32);
}

#[test]
fn no_sample_metric_cannot_be_selected_and_cancel_does_not_render() {
    let err = CompositeRequest::new(crop(), Revision::new(6))
        .unwrap()
        .with_performance(snapshot())
        .with_metrics([MetricKind::GpuUtilization])
        .unwrap_err();
    assert!(matches!(
        err,
        ComposeError::NoSamplesForMetric(MetricKind::GpuUtilization)
    ));
    let request = CompositeRequest::new(crop(), Revision::new(6))
        .unwrap()
        .cancel();
    assert_eq!(request.render(), Err(ComposeError::Cancelled));
}

#[test]
fn status_translation_and_island_are_flattened_without_layers() {
    let request = CompositeRequest::new(crop(), Revision::new(6))
        .unwrap()
        .with_status(StatusEntry::new("CPU", "42%").unwrap())
        .with_translation("译文")
        .unwrap()
        .with_island_summary("GPU 8%")
        .unwrap();
    let image = compose(request).unwrap();
    assert_eq!(image.status_count(), 1);
    assert!(image.has_translation());
    assert!(image.has_island_summary());
    assert_eq!(image.extent().height, 2 + fb_image::COMPOSITE_PANEL_HEIGHT);
}

#[test]
fn stale_base_revision_is_rejected() {
    assert!(matches!(
        CompositeRequest::new(crop(), Revision::new(7)),
        Err(ComposeError::StaleRevision { .. })
    ));
}

#[test]
fn committed_annotations_are_flattened_into_composite_pixels() {
    let mut editor = EditorSession::new(
        PixelExtent::new(12, 8),
        vec![40; 12 * 8 * 4],
        fb_core::RectPx::new(0, 0, 12, 8),
        Revision::new(1),
    )
    .unwrap();
    editor
        .add_annotation(
            fb_image::AnnotationKind::Rectangle,
            fb_core::RectPx::new(1, 1, 6, 4),
        )
        .unwrap();
    editor
        .add_annotation(
            fb_image::AnnotationKind::Text("OK".to_string()),
            fb_core::RectPx::new(2, 2, 8, 5),
        )
        .unwrap();
    let base = editor.masked_crop().unwrap();
    let revision = editor.revision();
    let image = CompositeRequest::new(base.clone(), revision)
        .unwrap()
        .render()
        .unwrap();
    assert_eq!(image.rendered_annotations(), 2);
    assert!(
        image
            .rgba8()
            .chunks_exact(4)
            .zip(base.rgba8().chunks_exact(4))
            .any(|(actual, original)| actual != original)
    );
}

#[test]
fn flattened_panel_contains_status_text_and_snapshot_metadata_pixels() {
    let request = CompositeRequest::new(crop(), Revision::new(6))
        .unwrap()
        .with_performance(snapshot())
        .with_metrics([MetricKind::MemoryUsed])
        .unwrap()
        .with_status(StatusEntry::new("CPU", "42%").unwrap())
        .with_translation("译文")
        .unwrap()
        .with_island_summary("GPU 8%")
        .unwrap();
    let image = request.render().unwrap();
    assert_eq!(image.trigger_time().unwrap().as_millis(), 2_000);
    let panel = &image.rgba8()[16..];
    assert!(
        panel
            .chunks_exact(4)
            .any(|pixel| pixel == [210, 220, 235, 255])
    );
    assert!(
        panel
            .chunks_exact(4)
            .any(|pixel| pixel == [130, 220, 160, 255])
    );
}
