use fb_core::{DeviceGeneration, MonoTime, Revision};
use fb_image::{
    ComposeError, CompositeRequest, DeviceIdentity, DeviceKind, EditorSession,
    FrozenMetricsSnapshot, MaskColor, MetricKind, MetricPoint, MetricSeriesSnapshot, MetricUnit,
    PixelExtent, StatusEntry, compose,
};
#[test]
fn plot_connects_samples_but_leaves_missing_intervals_empty() {
    let render = |middle| {
        let points = [Some(0.25), middle, Some(0.75)]
            .into_iter()
            .enumerate()
            .map(|(i, v)| {
                MetricPoint::new(
                    MonoTime::from_millis(i as u64 * 1000),
                    v,
                    MetricUnit::Fraction,
                )
            })
            .collect();
        let series = MetricSeriesSnapshot::new(
            DeviceIdentity::new(DeviceKind::Cpu, 1, DeviceGeneration::new(1)),
            MetricKind::CpuTotal,
            points,
        );
        let c = crop();
        CompositeRequest::new(c.clone(), c.source_revision())
            .unwrap()
            .with_performance(FrozenMetricsSnapshot::new(
                MonoTime::from_millis(2000),
                vec![series],
            ))
            .select_metric(MetricKind::CpuTotal)
            .unwrap()
            .render()
            .unwrap()
    };
    let crosses = |c: &fb_image::Composite| {
        let w = c.extent().width as usize;
        c.rgba8()
            .chunks_exact(w * 4)
            // The bottom 44 px are the plot. Its legend also uses the line color.
            .rev()
            .take(44)
            .any(|row| row[w..w + 4] == [64, 180, 220, 255])
    };
    assert!(crosses(&render(Some(0.5))));
    assert!(!crosses(&render(None)));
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
fn narrow_image_keeps_opaque_masks_and_wraps_a_long_translation() {
    let mut editor = fb_image::EditorSession::new(
        fb_image::PixelExtent::new(3, 2),
        vec![255; 24],
        fb_core::RectPx::new(0, 0, 3, 2),
        Revision::new(1),
    )
    .unwrap();
    editor
        .add_occlusion(
            fb_core::RectPx::new(1, 1, 1, 1),
            fb_image::MaskColor::new(0, 0, 0),
        )
        .unwrap();
    let image = CompositeRequest::new(editor.masked_crop().unwrap(), editor.revision())
        .unwrap()
        .with_translation("浮豆测试文字".repeat(50))
        .unwrap()
        .render()
        .unwrap();
    assert!(image.extent().width >= 320);
    assert!(image.extent().height > fb_image::COMPOSITE_PANEL_HEIGHT + 2);
    let p = (image.extent().width as usize + (image.extent().width as usize - 3) / 2 + 1) * 4;
    assert_eq!(&image.rgba8()[p..p + 4], &[0, 0, 0, 255]);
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
            .as_chunks::<4>()
            .0
            .iter()
            .zip(base.rgba8().as_chunks::<4>().0.iter())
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
    assert!(panel.as_chunks::<4>().0.contains(&[210, 220, 235, 255]));
    assert!(panel.as_chunks::<4>().0.contains(&[130, 220, 160, 255]));
}

#[test]
fn overlay_blocks_paint_in_place_without_changing_dimensions() {
    let extent = PixelExtent::new(120, 60);
    let bg_base = [30u8, 34, 42, 255];
    let mut pixels = Vec::with_capacity(120 * 60 * 4);
    for _ in 0..(120 * 60) {
        pixels.extend_from_slice(&bg_base);
    }

    let editor = EditorSession::new(
        extent,
        pixels,
        fb_core::RectPx::new(0, 0, 120, 60),
        Revision::new(10),
    )
    .unwrap();
    let base = editor.masked_crop().unwrap();
    let revision = editor.revision();

    let translated = fb_core::TextBlock::new(fb_core::RectPx::new(14, 16, 84, 22), "Original")
        .with_colors([240, 242, 246, 255], [20, 24, 28, 255])
        .with_translation("已翻译文本");
    let untranslated = fb_core::TextBlock::new(fb_core::RectPx::new(10, 46, 40, 10), "Skip me")
        .with_colors([255, 0, 0, 255], [0, 0, 0, 255]);

    let image = CompositeRequest::new(base.clone(), revision)
        .unwrap()
        .with_overlay_blocks(vec![translated, untranslated])
        .render()
        .unwrap();

    // Dimensions stay identical to the base crop (unlike bottom-appended with_translation).
    assert_eq!(image.extent(), extent);
    assert!(image.has_translation());

    let pixel_at = |x: usize, y: usize| -> [u8; 4] {
        let idx = (y * 120 + x) * 4;
        image.rgba8()[idx..idx + 4].try_into().unwrap()
    };

    // Corners outside any translated block remain untouched.
    assert_eq!(pixel_at(0, 0), bg_base);
    assert_eq!(pixel_at(119, 59), bg_base);
    // Untranslated block area also remains untouched.
    assert_eq!(pixel_at(20, 50), bg_base);

    // Inside the translated block rect, both overlay background and foreground ink appear.
    let mut saw_overlay_bg = false;
    let mut saw_overlay_fg = false;
    for y in 16..38 {
        for x in 14..98 {
            let px = pixel_at(x, y);
            if px == [240, 242, 246, 255] {
                saw_overlay_bg = true;
            }
            if px == [20, 24, 28, 255] {
                saw_overlay_fg = true;
            }
        }
    }
    assert!(
        saw_overlay_bg,
        "expected overlay background fill inside block rect"
    );
    assert!(
        saw_overlay_fg,
        "expected overlay ink pixels inside block rect"
    );
}

#[test]
fn occlusion_masks_seal_over_overlaid_translation_blocks() {
    let extent = PixelExtent::new(120, 60);
    let mut editor = EditorSession::new(
        extent,
        vec![220; 120 * 60 * 4],
        fb_core::RectPx::new(0, 0, 120, 60),
        Revision::new(11),
    )
    .unwrap();
    let mask_rect = fb_core::RectPx::new(24, 18, 24, 16);
    editor
        .add_occlusion(mask_rect, MaskColor::new(255, 0, 128))
        .unwrap();

    let base = editor.masked_crop().unwrap();
    let revision = editor.revision();

    let block = fb_core::TextBlock::new(fb_core::RectPx::new(10, 14, 90, 24), "Sensitive source")
        .with_colors([24, 28, 36, 255], [245, 247, 250, 255])
        .with_translation("Sensitive translated overlay text");

    let image = CompositeRequest::new(base, revision)
        .unwrap()
        .with_overlay_blocks(vec![block])
        .render()
        .unwrap();

    assert_eq!(image.extent(), extent);

    let pixel_at = |x: usize, y: usize| -> [u8; 4] {
        let idx = (y * 120 + x) * 4;
        image.rgba8()[idx..idx + 4].try_into().unwrap()
    };

    // Every single pixel inside the occlusion mask MUST remain sealed.
    for y in 18..34 {
        for x in 24..48 {
            assert_eq!(
                pixel_at(x, y),
                [255, 0, 128, 255],
                "mask pixel ({x}, {y}) must seal over overlay block"
            );
        }
    }

    // Outside the occlusion mask but inside the overlay block, overlay pixels still rendered.
    let mut saw_overlay_outside_mask = false;
    for y in 14..38 {
        for x in 52..96 {
            let px = pixel_at(x, y);
            if px == [24, 28, 36, 255] || px == [245, 247, 250, 255] {
                saw_overlay_outside_mask = true;
                break;
            }
        }
    }
    assert!(saw_overlay_outside_mask);
}

#[test]
fn directed_arrow_and_freehand_brush_rasterize_and_shift_cleanly() {
    let extent = PixelExtent::new(80, 60);
    let mut editor = EditorSession::new(
        extent,
        vec![255; 80 * 60 * 4],
        fb_core::RectPx::new(0, 0, 80, 60),
        Revision::new(1),
    )
    .unwrap();
    let arrow_id = editor
        .add_annotation(
            fb_image::AnnotationKind::DirectedArrow {
                start: (50, 40),
                end: (10, 10),
            },
            fb_core::RectPx::new(10, 10, 41, 31),
        )
        .unwrap();
    let brush_id = editor
        .add_annotation(
            fb_image::AnnotationKind::Freehand(vec![(5, 50), (20, 45), (35, 52)]),
            fb_core::RectPx::new(5, 45, 31, 8),
        )
        .unwrap();
    editor.move_annotation(arrow_id, 15, 12).unwrap();
    editor.move_annotation(brush_id, 10, 45).unwrap();

    let crop = editor.masked_crop().unwrap();
    let rendered = CompositeRequest::new(crop, editor.revision())
        .unwrap()
        .render()
        .unwrap();
    let px = |x: usize, y: usize| -> [u8; 4] {
        let i = (y * 80 + x) * 4;
        rendered.rgba8()[i..i + 4].try_into().unwrap()
    };
    // Shifted tapered arrow tip at (15, 12) is anti-aliased red, arrowhead interior at (21, 17)
    // is solid red, and shifted brush midpoint at (25, 45) is solid red.
    let tip = px(15, 12);
    assert!(
        tip[0] == 255 && tip[1] < 180 && tip[2] < 180 && tip[3] == 255,
        "expected anti-aliased red arrow tip at (15, 12), got {tip:?}"
    );
    assert_eq!(px(21, 17), [255, 71, 65, 255]);
    assert_eq!(px(25, 45), [255, 71, 65, 255]);
}
