use fb_core::{RectPx, Revision};
use fb_image::{
    AnnotationKind, EditError, EditorSession, InvalidationReason, MaskColor, PixelExtent,
};

fn session() -> EditorSession {
    let pixels = vec![
        10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255,
    ];
    EditorSession::new(
        PixelExtent::new(2, 2),
        pixels,
        RectPx::new(0, 0, 2, 2),
        Revision::new(3),
    )
    .unwrap()
}

#[test]
fn selecting_inside_an_annotated_crop_preserves_visible_marks_and_masks() {
    let mut editor = EditorSession::new(
        PixelExtent::new(24, 24),
        vec![255; 24 * 24 * 4],
        RectPx::new(0, 0, 24, 24),
        Revision::new(1),
    )
    .unwrap();
    editor
        .add_annotation(AnnotationKind::Arrow, RectPx::new(2, 2, 16, 16))
        .unwrap();
    editor
        .add_occlusion(RectPx::new(16, 16, 4, 4), MaskColor::new(0, 0, 0))
        .unwrap();
    editor.select_crop(RectPx::new(1, 1, 20, 20)).unwrap();
    let crop = editor.masked_crop().unwrap();
    assert!(
        crop.rgba8()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| *p != [255; 4] && *p != [0, 0, 0, 255])
    );
    let pixels = crop.rgba8().as_chunks::<4>().0;
    assert!(
        pixels[15 * 20 + 15][0] > 0,
        "arrow remains visible over the mask"
    );
    assert_eq!(pixels[18 * 20 + 18], [0, 0, 0, 255]);
    assert!(editor.has_edits());
}

#[test]
fn offset_crop_masks_local_pixels_and_rejects_outside_coordinates() {
    let mut editor = EditorSession::new(
        PixelExtent::new(24, 24),
        vec![255; 24 * 24 * 4],
        RectPx::new(0, 0, 24, 24),
        Revision::new(1),
    )
    .unwrap();
    editor.select_crop(RectPx::new(12, 12, 6, 6)).unwrap();
    let black = MaskColor::new(0, 0, 0);
    editor
        .add_occlusion(RectPx::new(0, 0, 6, 6), black)
        .unwrap();
    assert_eq!(
        editor.masked_crop().unwrap().rgba8(),
        [0, 0, 0, 255].repeat(36)
    );
    assert_eq!(editor.extent(), PixelExtent::new(6, 6));
    assert!(matches!(
        editor.add_occlusion(RectPx::new(6, 0, 1, 1), black),
        Err(EditError::OutOfBounds)
    ));
    editor.undo().unwrap();
    assert_eq!(editor.masked_crop().unwrap().rgba8(), vec![255; 6 * 6 * 4]);
    editor.redo().unwrap();
    assert_eq!(
        editor.masked_crop().unwrap().rgba8(),
        [0, 0, 0, 255].repeat(36)
    );
}

#[test]
fn selecting_a_crop_replaces_the_active_pixels_and_bumps_revision() {
    let mut editor = session();
    let before = editor.revision();
    editor
        .select_crop(RectPx::new(1, 1, 1, 1))
        .expect("selection should be applied to the owned pixels");
    assert_eq!(editor.crop(), RectPx::new(1, 1, 1, 1));
    assert_eq!(
        editor.masked_crop().unwrap().extent(),
        PixelExtent::new(1, 1)
    );
    assert!(editor.revision() > before);
}

#[test]
fn occlusion_is_flat_opaque_and_masked_crop_is_compact() {
    let mut editor = session();
    let revision = editor.revision();
    editor
        .add_occlusion(RectPx::new(0, 0, 1, 1), MaskColor::new(1, 2, 3))
        .unwrap();
    let masked = editor.masked_crop().unwrap();
    assert_eq!(masked.extent(), PixelExtent::new(2, 2));
    assert_eq!(&masked.rgba8()[..4], &[1, 2, 3, 255]);
    assert_ne!(editor.revision(), revision);
    assert!(editor.language_result().is_none());
}

#[test]
fn moving_an_annotation_keeps_its_id_and_undo_history() {
    let mut editor = session();
    let id = editor
        .add_annotation(AnnotationKind::Rectangle, RectPx::new(0, 0, 1, 1))
        .unwrap();
    assert!(editor.move_annotation(id, 2, 0).is_err());
    editor.move_annotation(id, 1, 1).unwrap();
    assert_eq!(editor.annotations()[0].rect, RectPx::new(1, 1, 1, 1));
    editor.remove_annotation(id).unwrap();
    editor.undo().unwrap();
    assert_eq!(editor.annotations()[0].id, id);
    editor.undo().unwrap();
    assert_eq!(editor.annotations()[0].rect.x, 0);
}

#[test]
fn editing_background_preserves_panel_insets_and_masks_without_baking_marks() {
    let mut editor = EditorSession::new(
        PixelExtent::new(51, 24),
        [140, 150, 160, 255u8].repeat(51 * 24),
        RectPx::new(0, 0, 51, 24),
        Revision::new(1),
    )
    .unwrap();
    editor
        .add_annotation(AnnotationKind::Rectangle, RectPx::new(0, 0, 40, 15))
        .unwrap();
    editor
        .add_occlusion(RectPx::new(45, 20, 6, 4), MaskColor::new(1, 2, 3))
        .unwrap();
    let result = fb_image::CompositeRequest::new(editor.masked_crop().unwrap(), editor.revision())
        .unwrap()
        .with_translation("attachment")
        .unwrap()
        .render()
        .unwrap();
    let pixels = editor.preview_background(&result).unwrap();
    let width = result.extent().width as usize;
    let x = (width - 51) / 2;
    assert!(x > 0);
    assert_eq!(&pixels[x * 4..][..4], &[140, 150, 160, 255]);
    assert_ne!(&pixels[x * 4..][..4], &result.rgba8()[x * 4..][..4]);
    assert_eq!(&pixels[(23 * width + x + 50) * 4..][..4], &[1, 2, 3, 255]);
    assert_eq!(&pixels[24 * width * 4..], &result.rgba8()[24 * width * 4..]);
}

#[test]
fn changing_arrow_direction_and_text_keeps_ids_and_one_step_per_edit() {
    let mut editor = session();
    let r = RectPx::new(0, 0, 2, 2);
    let arrow = editor
        .add_annotation(
            AnnotationKind::DirectedArrow {
                start: (0, 0),
                end: (1, 1),
            },
            r,
        )
        .unwrap();
    let text = editor
        .add_annotation(AnnotationKind::Text("旧文字".into()), r)
        .unwrap();
    let before = editor.annotations().to_vec();
    assert!(editor.edit_arrow(arrow, (0, 0), (2, 2)).is_err());
    assert!(editor.edit_arrow(text, (0, 0), (1, 1)).is_err());
    editor.edit_arrow(arrow, (1, 0), (1, 1)).unwrap();
    let moved = editor.annotations().to_vec();
    assert_eq!(moved[0].rect, RectPx::new(1, 0, 1, 2));
    assert_eq!(moved[0].id, arrow);
    let style = fb_core::AnnotationStyle {
        font_family: Some("Arial"),
        ..Default::default()
    };
    editor
        .edit_text(text, RectPx::new(1, 0, 1, 2), "新文字".into(), style)
        .unwrap();
    let after = editor.annotations().to_vec();
    assert_eq!(after[1].id, text);
    assert_eq!(after[1].style, style);
    assert_eq!(after[1].kind, AnnotationKind::Text("新文字".into()));
    editor.undo().unwrap();
    assert_eq!(editor.annotations(), moved);
    editor.undo().unwrap();
    assert_eq!(editor.annotations(), before);
    editor.redo().unwrap();
    editor.redo().unwrap();
    assert_eq!(editor.annotations(), after);
}

#[test]
fn every_mosaic_size_hides_all_source_channels_including_partial_tiles() {
    use fb_core::{MosaicSize, RedactionMode};
    let r = RectPx::new(0, 0, 43, 27);
    for size in [MosaicSize::Small, MosaicSize::Medium, MosaicSize::Large] {
        let mask = |v| {
            let mut editor = EditorSession::new(
                PixelExtent::new(43, 27),
                vec![v; 43 * 27 * 4],
                r,
                Revision::new(1),
            )
            .unwrap();
            editor
                .add_redaction(r, RedactionMode::Mosaic(size))
                .unwrap();
            editor.masked_crop().unwrap()
        };
        let a = mask(0);
        assert_eq!(a.rgba8(), mask(255).rgba8());
        for (i, px) in a.rgba8().as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(
                *px,
                MosaicSize::tile(
                    (i as u32 % 43) / size.pixels(),
                    (i as u32 / 43) / size.pixels()
                )
            );
        }
    }
}

#[test]
fn shapes_text_and_history_are_versioned() {
    let mut editor = session();
    let first = editor.add_annotation(AnnotationKind::Rectangle, RectPx::new(0, 0, 1, 1));
    let second = editor.add_annotation(
        AnnotationKind::Text("hello".into()),
        RectPx::new(0, 0, 1, 1),
    );
    assert!(first.is_ok() && second.is_ok());
    assert_eq!(editor.annotations().len(), 2);
    editor.undo().unwrap();
    assert_eq!(editor.annotations().len(), 1);
    editor.redo().unwrap();
    assert_eq!(editor.annotations().len(), 2);
    assert!(
        editor
            .add_annotation(AnnotationKind::Arrow, RectPx::new(0, 0, 1, 1))
            .is_ok()
    );
    assert!(editor.redo().is_err());
}

#[test]
fn annotation_history_keeps_translation_but_mask_history_never_reuses_it() {
    let mut editor = session();
    let input = editor.revision();
    editor.accept_language_result(input, "current").unwrap();
    editor
        .add_annotation(AnnotationKind::Arrow, RectPx::new(0, 0, 2, 2))
        .unwrap();
    assert_ne!(editor.revision(), input);
    assert_eq!(editor.language_result().unwrap().text(), "current");
    editor.undo().unwrap();
    editor.redo().unwrap();
    assert_eq!(editor.language_result().unwrap().source_revision(), input);
    editor
        .accept_language_result(input, "still current")
        .unwrap();
    editor
        .add_occlusion(RectPx::new(1, 1, 1, 1), MaskColor::new(0, 0, 0))
        .unwrap();
    let masked = editor.revision();
    editor.accept_language_result(masked, "masked").unwrap();
    editor.undo().unwrap();
    assert!(editor.language_result().is_none());
    assert!(editor.accept_language_result(input, "old").is_err());
    editor.redo().unwrap();
    assert!(editor.accept_language_result(masked, "late").is_err());
}

#[test]
fn old_language_result_cannot_commit_after_edit() {
    let mut editor = session();
    let token = editor.revision();
    editor.accept_language_result(token, "old").unwrap();
    assert_eq!(editor.language_result().unwrap().text(), "old");
    editor
        .add_occlusion(RectPx::new(0, 0, 1, 1), MaskColor::new(0, 0, 0))
        .unwrap();
    assert!(matches!(
        editor.accept_language_result(token, "late"),
        Err(EditError::StaleRevision { .. })
    ));
    assert!(editor.language_result().is_none());
}

#[test]
fn zero_area_and_cancel_clear_editable_pixels() {
    let editor = EditorSession::new(
        PixelExtent::new(2, 2),
        vec![0; 16],
        RectPx::new(0, 0, 0, 2),
        Revision::new(1),
    );
    assert!(matches!(editor, Err(EditError::ZeroAreaSelection)));
    let mut editor = session();
    editor.cancel(InvalidationReason::UserCancelled);
    assert!(matches!(editor.masked_crop(), Err(EditError::Cancelled)));
}

#[test]
fn editor_reduces_source_to_selected_crop() {
    let editor = EditorSession::new(
        PixelExtent::new(2, 2),
        vec![
            10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255,
        ],
        RectPx::new(1, 1, 1, 1),
        Revision::new(4),
    )
    .unwrap();
    let masked = editor.masked_crop().unwrap();
    assert_eq!(masked.extent(), PixelExtent::new(1, 1));
    assert_eq!(masked.rgba8(), &[100, 110, 120, 255]);
}

#[test]
fn annotation_style_color_thickness_and_selected_update_render_and_undo() {
    use fb_core::{AnnotationColor, AnnotationStyle, AnnotationThickness};
    use fb_image::CompositeRequest;

    let mut editor = EditorSession::new(
        PixelExtent::new(40, 40),
        vec![255; 40 * 40 * 4],
        RectPx::new(0, 0, 40, 40),
        Revision::new(1),
    )
    .unwrap();
    let blue_small = AnnotationStyle::new(AnnotationColor::BLUE, AnnotationThickness::Small);
    let id = editor
        .add_annotation_with_style(
            AnnotationKind::Rectangle,
            RectPx::new(4, 4, 24, 24),
            blue_small,
        )
        .unwrap();
    assert_eq!(editor.annotations()[0].style, blue_small);

    let comp1 = CompositeRequest::new(editor.masked_crop().unwrap(), editor.revision())
        .unwrap()
        .render()
        .unwrap();
    // Top border at (10, 4) is BLUE, while inset row y = 8 is still white (Small border = 2px).
    fn px(buf: &[u8], x: usize, y: usize) -> &[u8] {
        &buf[(y * 40 + x) * 4..(y * 40 + x) * 4 + 4]
    }
    assert_eq!(px(comp1.rgba8(), 10, 4), AnnotationColor::BLUE.rgba());
    assert_eq!(px(comp1.rgba8(), 10, 8), [255, 255, 255, 255]);

    // Update the existing annotation in-place to GREEN + Large (5px border).
    let green_large = AnnotationStyle::new(AnnotationColor::GREEN, AnnotationThickness::Large);
    editor.update_annotation_style(id, green_large).unwrap();
    assert_eq!(editor.annotations()[0].style, green_large);
    let comp2 = CompositeRequest::new(editor.masked_crop().unwrap(), editor.revision())
        .unwrap()
        .render()
        .unwrap();
    assert_eq!(px(comp2.rgba8(), 10, 4), AnnotationColor::GREEN.rgba());
    assert_eq!(px(comp2.rgba8(), 10, 8), AnnotationColor::GREEN.rgba());

    // Undo restores the previous BLUE + Small style.
    editor.undo().unwrap();
    assert_eq!(editor.annotations()[0].style, blue_small);
}

#[test]
fn strict_redaction_background_fill_has_zero_interior_leakage_and_destructive_commit_blocks_undo() {
    use fb_core::RedactionMode;
    use fb_image::{encode_png, zeroize_bytes, zeroize_string};

    // Build two 24x24 images with identical exterior background (30, 120, 200)
    // and completely different secret pixels inside rect (6, 6, 10, 10).
    let make_buf = |secret: [u8; 4]| {
        let mut buf = vec![0u8; 24 * 24 * 4];
        for y in 0..24 {
            for x in 0..24 {
                let idx = (y * 24 + x) * 4;
                let px = if (6..16).contains(&x) && (6..16).contains(&y) {
                    secret
                } else {
                    [30, 120, 200, 255]
                };
                buf[idx..idx + 4].copy_from_slice(&px);
            }
        }
        buf
    };

    let mut ed_a = EditorSession::new(
        PixelExtent::new(24, 24),
        make_buf([250, 10, 10, 255]),
        RectPx::new(0, 0, 24, 24),
        Revision::new(1),
    )
    .unwrap();
    let mut ed_b = EditorSession::new(
        PixelExtent::new(24, 24),
        make_buf([10, 250, 90, 255]),
        RectPx::new(0, 0, 24, 24),
        Revision::new(1),
    )
    .unwrap();

    ed_a.add_redaction(RectPx::new(6, 6, 10, 10), RedactionMode::BackgroundFill)
        .unwrap();
    ed_b.add_redaction(RectPx::new(6, 6, 10, 10), RedactionMode::BackgroundFill)
        .unwrap();

    // Both redacted outputs must be bit-for-bit identical and equal to exterior background colour.
    let crop_a = ed_a.masked_crop().unwrap();
    let crop_b = ed_b.masked_crop().unwrap();
    assert_eq!(crop_a.rgba8(), crop_b.rgba8());
    let sample = &crop_a.rgba8()[(8 * 24 + 8) * 4..(8 * 24 + 8) * 4 + 4];
    assert_eq!(sample, &[30, 120, 200, 255]);

    // Editable undo works BEFORE destructive export commit.
    ed_a.undo().unwrap();
    assert_eq!(
        &ed_a.masked_crop().unwrap().rgba8()[(8 * 24 + 8) * 4..(8 * 24 + 8) * 4 + 4],
        &[250, 10, 10, 255]
    );
    ed_a.redo().unwrap();

    // Destructive commit permanently bakes redaction into backing pixels and removes pre-redaction undo.
    ed_a.commit_redactions_destructively();
    assert!(matches!(ed_a.undo(), Err(EditError::NoUndo)));
    assert_eq!(
        &ed_a.masked_crop().unwrap().rgba8()[(8 * 24 + 8) * 4..(8 * 24 + 8) * 4 + 4],
        &[30, 120, 200, 255]
    );

    // The four 6px tiles cover the entire secret, including alpha.
    let mut mosaic = EditorSession::new(
        PixelExtent::new(24, 24),
        make_buf([255, 0, 255, 128]),
        RectPx::new(0, 0, 24, 24),
        Revision::new(1),
    )
    .unwrap();
    mosaic
        .add_redaction(
            RectPx::new(6, 6, 12, 12),
            RedactionMode::Mosaic(fb_core::MosaicSize::Small),
        )
        .unwrap();
    let mosaic_crop = mosaic.masked_crop().unwrap();
    let mut distinct = std::collections::BTreeSet::new();
    for y in 6..18 {
        for x in 6..18 {
            let idx = (y * 24 + x) * 4;
            let px = &mosaic_crop.rgba8()[idx..idx + 4];
            assert_eq!(
                px,
                fb_core::MosaicSize::tile((x as u32 - 6) / 6, (y as u32 - 6) / 6)
            );
            distinct.insert([px[0], px[1], px[2]]);
        }
    }
    assert!(distinct.len() > 2, "mosaic should contain varied cells");

    // Exported PNG contains strictly IHDR, IDAT, IEND chunks (zero metadata/ancillary chunks).
    let png = encode_png(&mosaic_crop).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let mut pos = 8usize;
    let mut chunks = Vec::new();
    while pos < png.len() {
        let len = u32::from_be_bytes(png[pos..pos + 4].try_into().unwrap()) as usize;
        let kind = std::str::from_utf8(&png[pos + 4..pos + 8])
            .unwrap()
            .to_owned();
        chunks.push(kind);
        pos += 12 + len;
    }
    assert_eq!(pos, png.len(), "no trailing data after IEND");
    assert_eq!(chunks, vec!["IHDR", "IDAT", "IEND"]);

    // Verify volatile zeroization helpers scrub bytes & strings cleanly.
    let mut secret_buf = vec![0xAAu8; 32];
    zeroize_bytes(&mut secret_buf);
    assert!(secret_buf.iter().all(|&b| b == 0));
    let mut secret_text = "sensitive-token-123".to_owned();
    zeroize_string(&mut secret_text);
    assert!(secret_text.is_empty());
}
