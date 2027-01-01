//! Editor keyboard navigation, loupe color pick, and floating layout unit tests.

use super::*;

fn key(s: &mut EditorSnapshot, key: Key, shift: bool) {
    let event = KeyEvent {
        key,
        mods: rune::Mods {
            shift,
            ..Default::default()
        },
    };
    assert!(editor_key(s, &event, &mut Tx::default()));
}

#[test]
fn translated_portrait_keeps_floating_controls_inside_editor() {
    let mut s = EditorSnapshot::new(240, 640, Revision::new(1));
    s.set_screenshot_available(true);
    s.set_original(Revision::new(1), "Retry.");
    s.set_translation("请重试。".repeat(80));
    s.can_translate = true;
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 2.),
    );
    rt.frame(0.);
    let bounds = |key: &str| rt.presented(key).unwrap().0;
    for key in [
        "editor-pixel-grid",
        "editor-copy",
        "editor-flip-target",
        "editor-toggle-overlay",
        "editor-pin",
        "copy-language",
    ] {
        let [x, y, w, h] = bounds(key);
        assert!(
            x >= 0. && y >= 0. && x + w <= 900. && y + h <= 680.,
            "{key} out of bounds: [{x}, {y}, {w}, {h}]"
        );
    }
}

#[test]
fn screenshot_result_exposes_direct_actions_only_for_valid_pixels() {
    let mut s = EditorSnapshot::new(1920, 1080, Revision::new(1));
    s.set_screenshot_available(true);
    s.set_original(Revision::new(1), "Retry.");
    s.set_translation("请重试。");
    s.can_translate = true;
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    for key in [
        "editor-flip-target",
        "editor-toggle-overlay",
        "editor-toggle-drawer",
        "editor-pin",
        "copy-language",
    ] {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        assert!(x < 900. && y < 680.);
    }
    let (x, y) = rt.find("editor-pin").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(rt.state.take_commands(), [EditorCommand::PinTranslation]);
    rt.state.queue(EditorCommand::Undo);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.032);
    assert_eq!(rt.state.take_commands(), [EditorCommand::Undo]);
}

#[test]
fn correction_field_owns_enter_and_delete_and_escape_only_closes_the_result() {
    let mut s = EditorSnapshot::new(10, 10, Revision::new(1));
    s.set_screenshot_available(true);
    s.set_original(Revision::new(1), "原文");
    s.correction.focused = true;
    for key in [Key::Enter, Key::Delete, Key::Command('s')] {
        assert!(!editor_key(
            &mut s,
            &KeyEvent {
                key,
                mods: Default::default()
            },
            &mut Tx::default()
        ));
    }
    key(&mut s, Key::Escape, false);
    assert_eq!(s.take_commands(), [EditorCommand::CloseLanguage]);
}

#[test]
fn keyboard_shortcuts_and_sticker_limit_do_not_conflict() {
    let mut s = EditorSnapshot::new(20, 20, Revision::new(1));
    s.set_screenshot_available(true);
    key(&mut s, Key::Command('z'), false);
    key(&mut s, Key::Command('y'), false);
    assert_eq!(
        s.take_commands(),
        [EditorCommand::Undo, EditorCommand::Redo]
    );
    s.sticker_choices = vec![1, 3, 4, 7, 9];
    key(&mut s, Key::Enter, false);
    assert!(s.take_commands().is_empty());
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let (x, y) = rt.find("sticker-close-7").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(rt.state.take_commands(), [EditorCommand::CloseSticker(7)]);
}

#[test]
fn keyboard_selection_never_copies_the_frozen_screen_and_commits_on_enter() {
    let mut s = EditorSnapshot::new(100, 50, Revision::new(2));
    s.selecting = true;
    s.set_screenshot_available(true);
    // Enter before any selection must NOT copy or emit anything
    key(&mut s, Key::Enter, false);
    assert!(s.take_commands().is_empty());
    key(&mut s, Key::Right, false);
    key(&mut s, Key::Text(" ".into()), false);
    key(&mut s, Key::Right, true);
    key(&mut s, Key::Down, true);
    key(&mut s, Key::Text(" ".into()), false);
    assert!(s.take_commands().is_empty());
    key(&mut s, Key::Enter, false);
    assert_eq!(
        s.take_commands(),
        [EditorCommand::CommitSelection {
            rect: RectPx::new(1, 0, 10, 10),
            next: PostSelectAction::CopyPng,
        }]
    );
}

#[test]
fn pressing_c_in_selection_mode_copies_hovered_pixel_hex() {
    let mut s = EditorSnapshot::new(4, 4, Revision::new(1));
    s.selecting = true;
    s.set_screenshot_available(true);
    let mut px = vec![0u8; 4 * 4 * 4];
    // Pixel (2, 1) = #12AB34
    let idx = (4 + 2) * 4;
    px[idx..idx + 4].copy_from_slice(&[0x12, 0xAB, 0x34, 0xFF]);
    s.set_preview_pixels(px);
    s.set_pointer_for_preview((2, 1));
    key(&mut s, Key::Text("c".into()), false);
    assert_eq!(s.loupe_copied_hex(), Some("#12AB34"));
}

#[test]
fn enter_commits_a_text_draft_once_and_escape_only_discards_the_draft() {
    let mut s = EditorSnapshot::new(100, 50, Revision::new(2));
    s.set_screenshot_available(true);
    let rect = RectPx::new(1, 2, 12, 14);
    let host = s.clone();
    s.start_text(rect, &mut Tx::default());
    assert!(host.has_draft());
    s.draft.text = "文字".into();
    key(&mut s, Key::Enter, false);
    assert_eq!(
        s.take_commands(),
        [EditorCommand::AddText {
            rect,
            text: "文字".into()
        }]
    );
    s.start_text(rect, &mut Tx::default());
    key(&mut s, Key::Escape, false);
    assert!(!host.has_draft());
    assert!(s.take_commands().is_empty());
    key(&mut s, Key::Enter, false);
    assert_eq!(s.take_commands(), [EditorCommand::CopyPng]);
}

#[test]
fn ocr_only_card_and_stale_notice_fit_within_editor_at_double_scale() {
    let mut s = EditorSnapshot::new(640, 240, Revision::new(3));
    s.set_screenshot_available(true);
    s.can_translate = false;
    s.set_original(Revision::new(3), "Please check network.");
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 2.),
    );
    rt.frame(0.);
    for key in [
        "screenshot-ocr-card",
        "editor-original",
        "attach-language",
        "copy-language",
        "editor-close-language",
        "editor-copy",
    ] {
        let [x, y, w, h] = rt.presented(key).unwrap().0;
        assert!(
            x >= 0. && y >= 0. && x + w <= 900. && y + h <= 680.,
            "{key}"
        );
    }

    let mut stale = EditorSnapshot::new(640, 240, Revision::new(4));
    stale.set_screenshot_available(true);
    stale.mark_stale(Revision::new(4));
    let mut rt = rune::Runtime::new(
        stale,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 2.),
    );
    rt.frame(0.);
    let [_, y, _, h] = rt.presented("editor-stale-reextract").unwrap().0;
    assert!(y + h <= 680.);
}

#[test]
fn cleared_editor_snapshot_renders_transparent_empty_surface() {
    let empty = EditorSnapshot::new(0, 0, Revision::new(0));
    let mut rt = rune::Runtime::new(
        empty,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    assert!(rt.presented("editor-surface").is_some());
    assert!(rt.find("editor-toolbar").is_none());
    assert!(rt.find("editor-pixel-grid").is_none());
    assert!(rt.find("editor-select-hint").is_none());
}

#[test]
fn escape_opens_and_dismisses_discard_modal_while_blocking_other_keys() {
    let mut s = EditorSnapshot::new(200, 120, Revision::new(3));
    s.set_screenshot_available(true);
    s.unsaved = true;

    key(&mut s, Key::Escape, false);
    assert_eq!(s.discard_prompt(), Some(DiscardPrompt::CloseEditor));
    assert!(s.take_commands().is_empty());

    // While the discard modal is open, Enter must not copy or accidentally confirm discard.
    key(&mut s, Key::Enter, false);
    assert_eq!(s.discard_prompt(), Some(DiscardPrompt::CloseEditor));
    assert!(s.take_commands().is_empty());

    // Second Escape dismisses the modal and returns to editing.
    key(&mut s, Key::Escape, false);
    assert_eq!(s.discard_prompt(), None);
    assert!(s.take_commands().is_empty());
}

#[test]
fn style_and_redaction_subbars_update_new_and_selected_annotations() {
    use fb_core::{AnnotationColor, AnnotationStyle, AnnotationThickness, RedactionMode};

    let mut s = EditorSnapshot::new(320, 200, Revision::new(3));
    s.set_screenshot_available(true);
    s.set_tool(EditorTool::Rectangle);
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    assert!(rt.find("editor-style-subbar").is_some());
    assert!(rt.find("editor-redaction-subbar").is_none());

    // Selecting color + thickness updates style for upcoming annotations.
    rt.update(|state, _| {
        state.apply_style_selection(AnnotationStyle::new(
            AnnotationColor::BLUE,
            AnnotationThickness::Large,
        ));
    });
    assert_eq!(
        rt.state.annotation_style(),
        AnnotationStyle::new(AnnotationColor::BLUE, AnnotationThickness::Large)
    );
    assert_eq!(
        rt.state.take_commands(),
        vec![EditorCommand::SetAnnotationStyle(AnnotationStyle::new(
            AnnotationColor::BLUE,
            AnnotationThickness::Large,
        ))]
    );

    // Selecting an existing mark in Select mode reveals the style bar and emits UpdateAnnotationStyle.
    rt.update(|state, _| {
        state.set_tool(EditorTool::Select);
        state.set_preview_annotations(vec![
            PreviewAnnotation::text(7, RectPx::new(10, 10, 80, 32)).with_style(
                AnnotationStyle::new(AnnotationColor::RED, AnnotationThickness::Medium),
            ),
        ]);
        state.selected_mark = Some(7);
    });
    rt.frame(0.);
    assert!(rt.find("editor-style-subbar").is_some());
    rt.update(|state, _| {
        state.apply_style_selection(AnnotationStyle::new(
            AnnotationColor::GREEN,
            AnnotationThickness::Small,
        ));
    });
    let updated = AnnotationStyle::new(AnnotationColor::GREEN, AnnotationThickness::Small);
    assert_eq!(
        rt.state.take_commands(),
        vec![EditorCommand::UpdateAnnotationStyle {
            id: 7,
            style: updated,
        }]
    );
    assert_eq!(rt.state.preview_annotations()[0].style(), updated);

    // Switching away from Select clears selected_mark so drawing-tool style edits never revert.
    rt.update(|state, _| {
        state.set_tool(EditorTool::Rectangle);
    });
    assert_eq!(rt.state.selected_mark, None);

    // Switching to Occlusion displays the strict redaction mode sub-bar.
    rt.update(|state, _| {
        state.selected_mark = None;
        state.set_tool(EditorTool::Occlusion);
    });
    rt.frame(0.);
    assert!(rt.find("editor-style-subbar").is_none());
    assert!(rt.find("editor-redaction-subbar").is_some());
    rt.update(|state, _| {
        state.apply_redaction_mode(RedactionMode::RandomNoise);
    });
    assert_eq!(rt.state.redaction_mode(), RedactionMode::RandomNoise);
    assert_eq!(
        rt.state.take_commands(),
        vec![EditorCommand::SetRedactionMode(RedactionMode::RandomNoise)]
    );
}

#[test]
fn apply_worker_snapshot_syncs_selected_style_and_scrubs_backdrop_on_redaction_commit() {
    use fb_core::{AnnotationColor, AnnotationStyle, AnnotationThickness};
    let mut tx = rune::Tx::default();

    // Selecting -> editing transition masks out the crop region inside frozen_backdrop.
    let mut current = EditorSnapshot::new(10, 10, Revision::new(1));
    current.capture_id = fb_core::CaptureId::new(9);
    current.selecting = true;
    current.set_screenshot_available(true);
    current.set_preview_pixels(vec![200u8; 10 * 10 * 4]);

    let mut editing = EditorSnapshot::new(4, 4, Revision::new(2));
    editing.capture_id = fb_core::CaptureId::new(9);
    editing.crop_origin = (2, 2);
    editing.selecting = false;
    editing.set_screenshot_available(true);
    editing.set_preview_pixels(vec![120u8; 4 * 4 * 4]);
    let old_style = AnnotationStyle::new(AnnotationColor::BLUE, AnnotationThickness::Large);
    let undone_style = AnnotationStyle::new(AnnotationColor::RED, AnnotationThickness::Small);
    editing.set_annotation_style(old_style);
    editing.set_preview_annotations(vec![
        PreviewAnnotation::new(5, RectPx::new(0, 0, 3, 3)).with_style(undone_style),
    ]);

    current.selected_mark = Some(5);
    current.set_tool(EditorTool::Select);
    current.set_annotation_style(old_style);
    current.apply_worker_snapshot(editing, &mut tx);

    // Selected mark style overrides stale pre-undo UI style and queues sync to worker.
    assert_eq!(current.annotation_style(), undone_style);
    assert_eq!(
        current.take_commands(),
        vec![EditorCommand::SetAnnotationStyle(undone_style)]
    );
    // Backdrop keeps outside-crop pixels (0,0) = 200 while blanking crop pixel (3,3) = 0.
    assert!(current.frozen_backdrop().is_some());
    assert_eq!(&current.frozen_backdrop_pixels[0..4], &[200, 200, 200, 200]);
    let crop_idx = (3 * 10 + 3) * 4;
    assert_eq!(
        &current.frozen_backdrop_pixels[crop_idx..crop_idx + 4],
        &[0, 0, 0, 255]
    );

    // Render a live Rune frame so Rune's retained element tree holds clones of `preview_image`
    // and `frozen_backdrop`, then verify destructive redaction commit & exclusive scrub still
    // drop the backing `Arc<[u8]>` strong count to 0 (proving `Arc::get_mut` zeroization ran)
    // and clear OCR text in `correction.text`.
    current.set_original(Revision::new(2), "secret-ocr-line");
    let mut rt = rune::Runtime::new(
        current,
        editor_overlay_view,
        (600., 400.),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    let weak_backdrop = Arc::downgrade(&rt.state.frozen_backdrop_pixels);
    let weak_preview = Arc::downgrade(&rt.state.preview_pixels);
    assert!(weak_backdrop.upgrade().is_some());
    assert!(weak_preview.upgrade().is_some());

    let mut committed = EditorSnapshot::new(4, 4, Revision::new(2));
    committed.capture_id = fb_core::CaptureId::new(9);
    committed.crop_origin = (2, 2);
    committed.redactions_committed = true;
    committed.set_screenshot_available(true);
    committed.set_preview_pixels(vec![80u8; 4 * 4 * 4]);
    rt.update(|state, tx| {
        state.apply_worker_snapshot(committed, tx);
    });
    assert!(rt.state.frozen_backdrop().is_none());
    assert!(rt.state.frozen_backdrop_pixels.is_empty());
    assert!(
        weak_backdrop.upgrade().is_none(),
        "frozen_backdrop Arc must be released even after live Rune render"
    );
    assert!(rt.state.correction.text.is_empty());

    let weak_committed_preview = Arc::downgrade(&rt.state.preview_pixels);
    rt.frame(0.016);
    // Feed an identical-pixel snapshot (triggering `reuse_image`), then verify BOTH the
    // reused Arc and the incoming duplicate Arc are released and zeroized with zero orphans.
    let mut identical = EditorSnapshot::new(4, 4, Revision::new(2));
    identical.capture_id = fb_core::CaptureId::new(9);
    identical.crop_origin = (2, 2);
    identical.redactions_committed = true;
    identical.set_screenshot_available(true);
    identical.set_preview_pixels(vec![80u8; 4 * 4 * 4]);
    let weak_incoming_dup = Arc::downgrade(&identical.preview_pixels);
    rt.update(|state, tx| {
        state.apply_worker_snapshot(identical, tx);
    });
    assert!(
        weak_incoming_dup.upgrade().is_none(),
        "duplicate incoming Arc must be dropped & zeroized immediately on reuse_image"
    );
    assert!(
        Arc::ptr_eq(
            &rt.state.preview_pixels,
            &weak_committed_preview.upgrade().unwrap()
        ),
        "reuse_image must keep preview_pixels and preview_image on the exact same Arc"
    );
    rt.frame(0.016);
    rt.update(|state, _| {
        state.scrub_pixels_exclusive();
    });
    assert!(
        weak_committed_preview.upgrade().is_none(),
        "preview_pixels Arc must be released & zeroized even after reuse_image + live Rune render"
    );
}

#[test]
fn rapid_select_style_edits_survive_intermediate_worker_snapshot() {
    use fb_core::{AnnotationColor, AnnotationStyle, AnnotationThickness};
    let mut tx = rune::Tx::default();
    let mut s = EditorSnapshot::new(10, 10, Revision::new(1));
    s.capture_id = fb_core::CaptureId::new(4);
    s.set_screenshot_available(true);
    s.set_tool(EditorTool::Select);
    let red_med = AnnotationStyle::new(AnnotationColor::RED, AnnotationThickness::Medium);
    let blue_med = AnnotationStyle::new(AnnotationColor::BLUE, AnnotationThickness::Medium);
    let blue_large = AnnotationStyle::new(AnnotationColor::BLUE, AnnotationThickness::Large);
    s.set_preview_annotations(vec![
        PreviewAnnotation::new(7, RectPx::new(1, 1, 5, 5)).with_style(red_med),
    ]);
    s.selected_mark = Some(7);
    s.set_annotation_style(red_med);

    // User rapidly clicks BLUE then Large.
    s.apply_style_selection(blue_med);
    s.apply_style_selection(blue_large);
    assert_eq!(s.annotation_style(), blue_large);

    // Intermediate worker snapshot from click #1 (BLUE/Medium) arrives before click #2 lands.
    let mut intermediate = EditorSnapshot::new(10, 10, Revision::new(2));
    intermediate.capture_id = fb_core::CaptureId::new(4);
    intermediate.set_screenshot_available(true);
    intermediate.set_annotation_style(blue_med);
    intermediate.set_preview_annotations(vec![
        PreviewAnnotation::new(7, RectPx::new(1, 1, 5, 5)).with_style(blue_med),
    ]);
    s.apply_worker_snapshot(intermediate, &mut tx);
    // Must preserve the newer pending `blue_large` style instead of reverting to `blue_med`.
    assert_eq!(s.annotation_style(), blue_large);
    assert_eq!(s.preview_annotations()[0].style(), blue_large);

    // Final worker snapshot for click #2 (BLUE/Large) clears pending_style_edit.
    let mut final_snap = EditorSnapshot::new(10, 10, Revision::new(3));
    final_snap.capture_id = fb_core::CaptureId::new(4);
    final_snap.set_screenshot_available(true);
    final_snap.set_annotation_style(blue_large);
    final_snap.set_preview_annotations(vec![
        PreviewAnnotation::new(7, RectPx::new(1, 1, 5, 5)).with_style(blue_large),
    ]);
    s.apply_worker_snapshot(final_snap, &mut tx);
    assert_eq!(s.annotation_style(), blue_large);
    assert_eq!(s.pending_style_edit, None);
}

#[test]
fn fullscreen_selection_keeps_editing_preview_image_intact_and_zeroizes_selecting_buffer() {
    let pixels = vec![140u8; 8 * 8 * 4];
    let mut selecting = EditorSnapshot::new(8, 8, Revision::new(1));
    selecting.capture_id = fb_core::CaptureId::new(12);
    selecting.selecting = true;
    selecting.set_screenshot_available(true);
    selecting.set_preview_pixels(pixels.clone());

    let mut rt = rune::Runtime::new(
        selecting,
        editor_overlay_view,
        (400., 300.),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    let weak_selecting = Arc::downgrade(&rt.state.preview_pixels);

    // Selecting the entire display produces an editing snapshot with identical extent and bytes.
    let mut editing = EditorSnapshot::new(8, 8, Revision::new(2));
    editing.capture_id = fb_core::CaptureId::new(12);
    editing.crop_origin = (0, 0);
    editing.selecting = false;
    editing.set_screenshot_available(true);
    editing.set_preview_pixels(pixels.clone());
    let weak_editing = Arc::downgrade(&editing.preview_pixels);

    rt.update(|state, tx| {
        state.apply_worker_snapshot(editing, tx);
    });
    rt.frame(0.016);

    assert!(
        weak_selecting.upgrade().is_none(),
        "selecting buffer must be released & zeroized on full-screen selection"
    );
    assert!(
        weak_editing.upgrade().is_some(),
        "editing preview_image must remain intact with non-empty pixels on full-screen selection"
    );
    assert_eq!(rt.state.preview_pixels(), pixels.as_slice());
    assert_eq!(rt.state.preview_extent(), (8, 8));
}
