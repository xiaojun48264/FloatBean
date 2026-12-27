use fb_core::{DeviceGeneration, MonoTime, Revision};
use fb_image::{
    ComposeError, CompositeRequest, DeviceIdentity, DeviceKind, EditorSession,
    FrozenMetricsSnapshot, MaskColor, MetricKind, MetricPoint, MetricSeriesSnapshot, MetricUnit,
    PixelExtent, StatusEntry, compose,
};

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

fn snapshot() -> FrozenMetricsSnapshot {
    let device = DeviceIdentity::new(DeviceKind::Memory, 1, DeviceGeneration::new(1));
    FrozenMetricsSnapshot::new(
        MonoTime::from_millis(2_000),
        vec![MetricSeriesSnapshot::new(
            device,
            MetricKind::MemoryUsed,
            vec![
                MetricPoint::new(MonoTime::from_millis(1_000), Some(50.0), MetricUnit::Bytes),
                MetricPoint::new(MonoTime::from_millis(2_000), Some(60.0), MetricUnit::Bytes),
            ],
        )],
    )
}

fn snapshot_with_future_sample() -> FrozenMetricsSnapshot {
    let device = DeviceIdentity::new(DeviceKind::Memory, 1, DeviceGeneration::new(1));
    FrozenMetricsSnapshot::new(
        MonoTime::from_millis(2_000),
        vec![MetricSeriesSnapshot::new(
            device,
            MetricKind::MemoryUsed,
            vec![
                MetricPoint::new(MonoTime::from_millis(1_000), Some(50.0), MetricUnit::Bytes),
                MetricPoint::new(MonoTime::from_millis(2_000), Some(60.0), MetricUnit::Bytes),
                MetricPoint::new(
                    MonoTime::from_millis(2_001),
                    Some(9_999.0),
                    MetricUnit::Bytes,
                ),
            ],
        )],
    )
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
    assert_eq!(image.coverage().unwrap().start.unwrap().as_millis(), 1_000);
    assert!(image.rgba8().len() > 32);
}

#[test]
fn samples_after_trigger_are_excluded_from_coverage_and_pixels() {
    let baseline = CompositeRequest::new(crop(), Revision::new(6))
        .unwrap()
        .with_performance(snapshot())
        .with_metrics([MetricKind::MemoryUsed])
        .unwrap()
        .render()
        .unwrap();
    let with_future_sample = CompositeRequest::new(crop(), Revision::new(6))
        .unwrap()
        .with_performance(snapshot_with_future_sample())
        .with_metrics([MetricKind::MemoryUsed])
        .unwrap()
        .render()
        .unwrap();

    assert_eq!(with_future_sample.coverage(), baseline.coverage());
    assert_eq!(with_future_sample.rgba8(), baseline.rgba8());
}

#[test]
fn metric_with_only_samples_after_trigger_is_not_selectable() {
    let device = DeviceIdentity::new(DeviceKind::Memory, 1, DeviceGeneration::new(1));
    let future_only = FrozenMetricsSnapshot::new(
        MonoTime::from_millis(2_000),
        vec![MetricSeriesSnapshot::new(
            device,
            MetricKind::MemoryUsed,
            vec![MetricPoint::new(
                MonoTime::from_millis(2_001),
                Some(60.0),
                MetricUnit::Bytes,
            )],
        )],
    );
    let err = CompositeRequest::new(crop(), Revision::new(6))
        .unwrap()
        .with_performance(future_only)
        .with_metrics([MetricKind::MemoryUsed])
        .unwrap_err();
    assert_eq!(
        err,
        ComposeError::NoSamplesForMetric(MetricKind::MemoryUsed)
    );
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
