use fb_core::{CaptureId, RectPx, Revision, TextBlock};
use fb_ui::{
    CaptureIntent, DiscardPrompt, EditorCommand, EditorSnapshot, EditorTool, PhysicalSelection,
    PostSelectAction, editor_overlay_view,
};

#[test]
fn physical_drag_is_clamped_and_uses_half_open_pixels() {
    let selection =
        PhysicalSelection::from_drag((100.0, 50.0), (420.0, 290.0), (640, 480), (320.0, 240.0));
    assert_eq!(selection.rect(), RectPx::new(200, 100, 440, 380));

    let reverse =
        PhysicalSelection::from_drag((420.0, 290.0), (100.0, 50.0), (640, 480), (320.0, 240.0));
    assert_eq!(reverse.rect(), RectPx::new(200, 100, 440, 380));
}

#[test]
fn selecting_a_display_does_not_offer_outputs_or_annotation_tools() {
    let mut state = EditorSnapshot::new(10, 10, Revision::new(1));
    state.selecting = true;
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![255; 400]);
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);
    for key in [
        "editor-submit-png",
        "editor-copy",
        "editor-sticker",
        "editor-tool-occlusion",
    ] {
        assert!(rt.find(key).is_none(), "{key} exposed before selection");
    }
    assert!(rt.find("editor-cancel").is_some());
}

#[test]
fn screenshot_outputs_are_reachable_with_a_full_height_preview() {
    let mut state = EditorSnapshot::new(100, 100, Revision::new(1));
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![255; 100 * 100 * 4]);
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);
    for key in ["editor-cancel", "editor-copy", "editor-submit-png"] {
        let (x, y) = rt.find(key).unwrap();
        assert!(y <= 672.0, "{key} is clipped at {y}");
        if key == "editor-copy" {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
            assert_eq!(rt.state.take_commands(), vec![EditorCommand::CopyPng]);
        }
    }
}

#[test]
fn frozen_selection_has_eight_adjustable_handles_and_pixpin_floating_toolbar() {
    let mut state = EditorSnapshot::new(100, 100, Revision::new(1));
    state.selecting = true;
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![128; 40000]);
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let [gx0, gy0, gw, gh] = rt.presented("editor-pixel-grid").unwrap().0;
    let cx = gx0 + gw * 0.5;
    let cy = gy0 + gh * 0.5;
    let scale = gw / 100.0;
    // Drag a 40x40 selection centered at (50, 50) => [30..70, 30..70]
    rt.pointer_down(cx - 20.0 * scale, cy - 20.0 * scale);
    rt.pointer_move(cx + 20.0 * scale, cy + 20.0 * scale);
    rt.pointer_up(cx + 20.0 * scale, cy + 20.0 * scale);
    rt.frame(0.016);
    assert!(rt.state.take_commands().is_empty());
    assert_eq!(rt.state.selection(), RectPx::new(30, 30, 40, 40));

    // All 8 grips resize smoothly in physical pixels
    for (i, (dx, dy)) in [
        (-1, -1),
        (0, -1),
        (1, -1),
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
    ]
    .into_iter()
    .enumerate()
    {
        let key = format!("crop-grip-{i}");
        for sign in [1, -1] {
            let (gx, gy) = rt.find(&key).unwrap();
            let ex = gx + (sign * dx * 10) as f32 * scale;
            let ey = gy + (sign * dy * 10) as f32 * scale;
            rt.pointer_down(gx, gy);
            rt.pointer_move(ex, ey);
            rt.pointer_up(ex, ey);
            rt.frame(0.016);
            let step = if sign == 1 { 10 } else { 0 };
            assert_eq!(
                rt.state.selection(),
                RectPx::new(
                    if dx < 0 { 30 - step } else { 30 },
                    if dy < 0 { 30 - step } else { 30 },
                    if dx == 0 { 40 } else { 40 + step as u32 },
                    if dy == 0 { 40 } else { 40 + step as u32 },
                ),
                "grip {i}"
            );
        }
    }

    // PixPin floating toolbar is immediately anchored and clicking Copy commits + copies in 1 step
    let (copy_x, copy_y) = rt.find("editor-copy").unwrap();
    assert!(copy_x < 900.0 && copy_y < 680.0);
    rt.pointer_down(copy_x, copy_y);
    rt.pointer_up(copy_x, copy_y);
    rt.frame(0.016);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::CommitSelection {
            rect: RectPx::new(30, 30, 40, 40),
            next: PostSelectAction::CopyPng,
        }]
    );
}

#[test]
fn right_click_clears_selection_first_and_cancels_on_second_click() {
    let mut state = EditorSnapshot::new(100, 100, Revision::new(1));
    state.selecting = true;
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![128; 40000]);
    state.set_crop_for_preview(RectPx::new(20, 20, 40, 40));
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let (x, y) = rt.find("editor-pixel-grid").unwrap();
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.016);
    assert!(rt.state.crop_rect().is_none());
    assert!(rt.state.take_commands().is_empty());

    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.016);
    assert_eq!(rt.state.take_commands(), [EditorCommand::Cancel]);
}

#[test]
fn translate_intent_drag_release_commits_selection_immediately() {
    let mut state = EditorSnapshot::new(100, 100, Revision::new(1));
    state.selecting = true;
    state.intent = CaptureIntent::Translate;
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![128; 40000]);
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let [gx0, gy0, gw, _gh] = rt.presented("editor-pixel-grid").unwrap().0;
    let scale = gw / 100.0;
    rt.pointer_down(gx0 + 10.0 * scale, gy0 + 20.0 * scale);
    rt.pointer_move(gx0 + 60.0 * scale, gy0 + 50.0 * scale);
    rt.pointer_up(gx0 + 60.0 * scale, gy0 + 50.0 * scale);
    rt.frame(0.016);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::Select(RectPx::new(10, 20, 50, 30))]
    );
}

#[test]
fn in_place_translation_blocks_render_over_crop_and_toggle_cleanly() {
    let mut state = EditorSnapshot::new(400, 200, Revision::new(2));
    state.set_screenshot_available(true);
    state.can_translate = true;
    state.set_preview_pixels(vec![240; 400 * 200 * 4]);
    state.overlay_blocks = vec![
        TextBlock::new(RectPx::new(20, 24, 180, 28), "Request timed out.")
            .with_translation("请求超时。"),
        TextBlock::new(RectPx::new(20, 90, 220, 32), "Please try again later.")
            .with_translation("请稍后重试。"),
    ];
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let grid = rt.presented("editor-pixel-grid").unwrap().0;
    let b0 = rt.presented("translation-overlay-0").unwrap().0;
    let b1 = rt.presented("translation-overlay-1").unwrap().0;
    assert!(b0[0] >= grid[0] && b0[1] >= grid[1] && b0[1] < b1[1]);
    assert!(b1[0] + b1[2] <= grid[0] + grid[2] + 1.0);
    assert!(rt.find("editor-flip-target").is_some());
    assert!(rt.find("editor-toggle-overlay").is_some());

    // Toggling in-place overlay hides the overlaid blocks and emits ToggleTranslationOverlay
    let (tx, ty) = rt.find("editor-toggle-overlay").unwrap();
    rt.pointer_down(tx, ty);
    rt.pointer_up(tx, ty);
    rt.frame(0.016);
    assert!(!rt.state.show_translation_overlay);
    assert!(rt.find("translation-overlay-0").is_none());
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::ToggleTranslationOverlay]
    );
}

#[test]
fn drag_on_the_image_emits_one_local_mask_only_on_release() {
    let mut state = EditorSnapshot::new(100, 100, Revision::new(2));
    state.set_tool(EditorTool::Occlusion);
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![255; 100 * 100 * 4]);
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let [gx0, gy0, gw, _gh] = rt.presented("editor-pixel-grid").unwrap().0;
    let scale = gw / 100.0;
    let sx = gx0 + 50.0 * scale;
    let sy = gy0 + 50.0 * scale;
    rt.pointer_down(sx, sy);
    rt.pointer_move(sx + 10.0 * scale, sy + 10.0 * scale);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.take_commands().is_empty());
    rt.pointer_up(sx + 10.0 * scale, sy + 10.0 * scale);
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.take_commands(),
        vec![EditorCommand::ApplyAnnotation {
            tool: EditorTool::Occlusion,
            rect: RectPx::new(50, 50, 10, 10)
        }]
    );
}

#[test]
fn editor_view_exposes_tools_history_submission_and_status() {
    let state = EditorSnapshot::new(640, 480, Revision::new(7));
    let mut runtime = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    runtime.frame(0.0);
    for key in [
        "editor-surface",
        "editor-canvas",
        "editor-toolbar",
        "editor-tool-ellipse",
        "editor-tool-arrow",
        "editor-tool-text",
        "editor-tool-brush",
        "editor-tool-occlusion",
        "editor-undo",
        "editor-redo",
        "editor-cancel",
        "editor-submit-png",
        "editor-copy",
        "editor-sticker",
        "editor-revision",
        "editor-translation",
        "editor-stale",
    ] {
        assert!(runtime.find(key).is_some(), "missing {key}");
    }
}

#[test]
fn editor_omits_performance_overlay_controls_and_requires_explicit_text_attachment() {
    let mut state = EditorSnapshot::new(100, 100, Revision::new(3));
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![255; 40000]);
    state.set_original(Revision::new(3), "测试原文");
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    assert!(rt.find("performance-toggle").is_none());
    assert!(rt.find("editor-perf-bar").is_none());
    assert!(rt.find("chart-0").is_none());
    assert!(rt.find("editor-original").is_some());
    assert!(rt.state.take_commands().is_empty());
    for (key, command) in [
        (
            "attach-language",
            EditorCommand::ToggleLanguage("测试原文".into()),
        ),
        ("editor-extract", EditorCommand::ExtractText),
    ] {
        let (x, y) = rt.find(key).unwrap();
        assert!(x < 900. && y < 680.);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
        assert_eq!(rt.state.take_commands(), [command]);
    }
}

#[test]
fn editor_buttons_queue_public_commands_and_tool_selection() {
    let state = EditorSnapshot::new(32, 16, Revision::new(1));
    let mut runtime = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    runtime.frame(0.0);
    let (x, y) = runtime.find("editor-tool-occlusion").unwrap();
    runtime.pointer_down(x, y);
    runtime.pointer_up(x, y);
    for _ in 0..20 {
        runtime.frame(1.0 / 60.0);
    }
    assert_eq!(runtime.state.tool(), EditorTool::Occlusion);
    assert_eq!(
        runtime.state.take_commands(),
        vec![EditorCommand::SetTool(EditorTool::Occlusion)]
    );
}

#[test]
fn editor_snapshot_keeps_text_input_state_for_text_annotations() {
    let mut state = EditorSnapshot::new(32, 16, Revision::new(1));
    state.set_text_input("hello");
    assert_eq!(state.text_input(), "hello");
    assert_eq!(
        state.take_commands(),
        vec![EditorCommand::SetText("hello".into())]
    );
}

#[test]
fn editor_snapshot_exposes_owned_pixel_preview() {
    let mut state = EditorSnapshot::new(32, 16, Revision::new(1));
    state.set_preview_pixel(Some([1, 2, 3, 255]));
    assert_eq!(state.preview_pixel(), Some([1, 2, 3, 255]));
    let mut runtime = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    runtime.frame(0.0);
    assert_eq!(runtime.state.preview_pixel(), Some([1, 2, 3, 255]));
    assert!(runtime.find("editor-pixel-preview").is_none());
}

#[test]
fn editor_snapshot_exposes_owned_pixels_and_annotations_for_preview() {
    let mut state = EditorSnapshot::new(2, 2, Revision::new(9));
    state.set_preview_pixels(vec![
        255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
    ]);
    state.set_preview_annotations(vec![fb_ui::PreviewAnnotation::new(
        3,
        RectPx::new(0, 0, 1, 1),
    )]);
    assert_eq!(state.preview_pixels().len(), 16);
    assert_eq!(state.preview_annotations().len(), 1);
    assert_eq!(state.preview_annotations()[0].id(), 3);
}

#[test]
fn editor_canvas_retains_full_resolution_color_data() {
    let mut state = EditorSnapshot::new(2, 2, Revision::new(9));
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![
        255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
    ]);
    let mut runtime = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    runtime.frame(0.0);
    assert!(runtime.find("editor-pixel-grid").is_some());
    assert_eq!(runtime.state.preview_extent(), (2, 2));
    assert_eq!(
        &runtime.state.preview_pixels()[..8],
        &[255, 0, 0, 255, 0, 255, 0, 255]
    );
}

#[test]
fn single_click_before_selection_captures_full_screen() {
    // Screenshot intent: single click selects full screen and exposes floating toolbar
    let mut state = EditorSnapshot::new(100, 80, Revision::new(1));
    state.selecting = true;
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![128; 100 * 80 * 4]);
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let (x, y) = rt.find("editor-pixel-grid").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(rt.state.crop_rect(), Some(RectPx::new(0, 0, 100, 80)));
    assert!(rt.find("editor-copy").is_some());
    assert!(rt.state.take_commands().is_empty());

    // Translate intent: single click immediately commits full screen for translation
    let mut tr = EditorSnapshot::new(100, 80, Revision::new(1));
    tr.selecting = true;
    tr.intent = CaptureIntent::Translate;
    tr.set_screenshot_available(true);
    tr.set_preview_pixels(vec![128; 100 * 80 * 4]);
    let mut rt = rune::Runtime::new(
        tr,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let (x, y) = rt.find("editor-pixel-grid").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::Select(RectPx::new(0, 0, 100, 80))]
    );
}

#[test]
fn clicking_tool_during_selection_does_not_reload_and_draws_live_before_release() {
    let mut state = EditorSnapshot::new(100, 100, Revision::new(1));
    state.selecting = true;
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![200; 100 * 100 * 4]);
    state.set_crop_for_preview(RectPx::new(10, 10, 80, 80));
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);

    // Clicking Rectangle tool switches tool locally with ZERO command / image reload
    let (tx, ty) = rt.find("editor-tool-rectangle").unwrap();
    rt.pointer_down(tx, ty);
    rt.pointer_up(tx, ty);
    rt.frame(0.016);
    assert_eq!(rt.state.tool(), EditorTool::Rectangle);
    assert!(rt.state.take_commands().is_empty());

    // Dragging inside the selection shows live preview BEFORE release
    let [gx0, gy0, gw, _gh] = rt.presented("editor-pixel-grid").unwrap().0;
    let scale = gw / 100.0;
    rt.pointer_down(gx0 + 20.0 * scale, gy0 + 20.0 * scale);
    rt.pointer_move(gx0 + 50.0 * scale, gy0 + 40.0 * scale);
    rt.frame(0.016);
    assert!(rt.find("live-annotation-draft").is_some());
    assert!(rt.state.take_commands().is_empty());

    // Releasing commits selection + local rectangle atomically and retains pending overlay
    rt.pointer_up(gx0 + 50.0 * scale, gy0 + 40.0 * scale);
    rt.frame(0.016);
    assert!(rt.state.pending_live_marks_len() == 1);
    assert!(rt.find("pending-annotation-0").is_some());
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::CommitSelection {
            rect: RectPx::new(10, 10, 80, 80),
            next: PostSelectAction::ApplyAnnotation {
                tool: EditorTool::Rectangle,
                rect: RectPx::new(10, 10, 30, 20),
            },
        }]
    );
}

#[test]
fn text_tool_opens_inline_input_directly_on_canvas_at_click_point() {
    let mut state = EditorSnapshot::new(200, 120, Revision::new(2));
    state.set_tool(EditorTool::Text);
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![240; 200 * 120 * 4]);
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let [gx0, gy0, gw, gh] = rt.presented("editor-pixel-grid").unwrap().0;
    let click_x = gx0 + gw * 0.25;
    let click_y = gy0 + gh * 0.30;
    rt.pointer_down(click_x, click_y);
    rt.pointer_up(click_x, click_y);
    rt.frame(0.016);
    let [dx, dy, dw, dh] = rt.presented("editor-draft").unwrap().0;
    assert!(dx >= gx0 && dx + dw <= gx0 + gw);
    assert!(dy >= gy0 && dy + dh <= gy0 + gh);
    assert!((dx - click_x).abs() < 12.0 && (dy - click_y).abs() < 12.0);
}

#[test]
fn first_annotation_commit_snaps_canvas_without_spring_redraw_and_keeps_frozen_backdrop() {
    let mut state = EditorSnapshot::new(1000, 600, Revision::new(1));
    state.capture_id = CaptureId::new(7);
    state.display_extent = (1000, 600);
    state.selecting = true;
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![180; 1000 * 600 * 4]);
    state.set_crop_for_preview(RectPx::new(200, 120, 400, 240));
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (1000.0, 600.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);

    let full_rect = rt.presented("editor-pixel-grid").unwrap().0;
    assert_eq!(full_rect, [0.0, 0.0, 1000.0, 600.0]);
    assert_eq!(rt.presented("editor-frozen-backdrop").unwrap().0, full_rect);
    let toolbar_before = rt.presented("editor-toolbar").unwrap().0;

    // Select Rectangle tool and draw the first stroke inside the crop.
    let (tx, ty) = rt.find("editor-tool-rectangle").unwrap();
    rt.pointer_down(tx, ty);
    rt.pointer_up(tx, ty);
    rt.frame(0.016);
    rt.pointer_down(250.0, 160.0);
    rt.pointer_move(420.0, 280.0);
    rt.frame(0.016);
    let (_, live_opacity) = rt.presented("live-annotation-draft").unwrap();
    assert!(
        live_opacity >= 0.99,
        "live first stroke must render at full opacity immediately (got {live_opacity})"
    );
    rt.pointer_up(420.0, 280.0);
    rt.frame(0.016);
    assert_eq!(rt.state.pending_live_marks_len(), 1);
    let (_, pending_opacity) = rt.presented("pending-annotation-0").unwrap();
    assert!(
        pending_opacity >= 0.99,
        "pending handoff after first stroke release must stay at full opacity without fade-in flicker (got {pending_opacity})"
    );
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::CommitSelection {
            rect: RectPx::new(200, 120, 400, 240),
            next: PostSelectAction::ApplyAnnotation {
                tool: EditorTool::Rectangle,
                rect: RectPx::new(50, 40, 170, 120),
            },
        }]
    );

    // Worker returns the cropped composite with the first annotation rasterized.
    let mut committed = EditorSnapshot::new(400, 240, Revision::new(3));
    committed.capture_id = CaptureId::new(7);
    committed.display_extent = (1000, 600);
    committed.crop_origin = (200, 120);
    committed.selecting = false;
    committed.set_screenshot_available(true);
    committed.set_preview_pixels(vec![190; 400 * 240 * 4]);
    rt.update(|s, tx| s.apply_worker_snapshot(committed, tx));

    // On the very first frame after commit, the canvas must snap immediately to the exact crop
    // rect (no spring zoom/shrink redraw from full screen), while keeping the frozen backdrop
    // across the full screen and keeping the floating toolbar at the exact same bounds.
    rt.frame(0.016);
    let ([gx, gy, gw, gh], grid_opacity) = rt.presented("editor-pixel-grid").unwrap();
    assert!(
        (gx - 200.0).abs() < 0.5
            && (gy - 120.0).abs() < 0.5
            && (gw - 400.0).abs() < 0.5
            && (gh - 240.0).abs() < 0.5
            && grid_opacity >= 0.99,
        "expected immediate full-opacity snap to crop rect [200, 120, 400, 240], got [{gx}, {gy}, {gw}, {gh}] opacity={grid_opacity}"
    );
    let (backdrop_rect, backdrop_opacity) = rt.presented("editor-frozen-backdrop").unwrap();
    assert_eq!(backdrop_rect, full_rect);
    assert!(backdrop_opacity >= 0.99);
    let toolbar_after = rt.presented("editor-toolbar").unwrap().0;
    assert_eq!(toolbar_after, toolbar_before);
    assert_eq!(rt.state.pending_live_marks_len(), 0);
    assert_eq!(rt.state.tool(), EditorTool::Rectangle);

    // Starting a new capture must replace the backdrop cleanly and drop it when cleared.
    let mut next_capture = EditorSnapshot::new(1000, 600, Revision::new(4));
    next_capture.capture_id = CaptureId::new(8);
    next_capture.display_extent = (1000, 600);
    next_capture.selecting = true;
    next_capture.set_screenshot_available(true);
    next_capture.set_preview_pixels(vec![120; 1000 * 600 * 4]);
    rt.update(|s, tx| s.apply_worker_snapshot(next_capture, tx));
    rt.frame(0.016);
    assert_eq!(rt.presented("editor-frozen-backdrop").unwrap().0, full_rect);
    rt.update(|s, tx| s.apply_worker_snapshot(EditorSnapshot::new(0, 0, Revision::new(0)), tx));
    rt.frame(0.016);
    assert!(rt.presented("editor-frozen-backdrop").is_none());
}

#[test]
fn unsaved_editor_cancel_opens_self_drawn_discard_dialog_and_handles_cancel_or_confirm() {
    let mut state = EditorSnapshot::new(400, 240, Revision::new(3));
    state.capture_id = CaptureId::new(9);
    state.display_extent = (1000, 600);
    state.crop_origin = (200, 120);
    state.unsaved = true;
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![200; 400 * 240 * 4]);
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (1000.0, 600.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);
    assert!(rt.find("editor-discard-dialog").is_none());

    // Clicking Cancel when unsaved opens the self-drawn modal instead of closing immediately.
    let (cx, cy) = rt.find("editor-cancel").unwrap();
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    rt.frame(0.016);
    assert_eq!(rt.state.discard_prompt(), Some(DiscardPrompt::CloseEditor));
    assert!(rt.find("editor-discard-dialog").is_some());
    assert!(rt.state.take_commands().is_empty());

    // Clicking "继续编辑" dismisses the modal without discarding.
    let (kx, ky) = rt.find("editor-discard-cancel").unwrap();
    rt.pointer_down(kx, ky);
    rt.pointer_up(kx, ky);
    rt.frame(0.016);
    assert_eq!(rt.state.discard_prompt(), None);
    assert!(rt.find("editor-discard-dialog").is_none());
    assert!(rt.state.take_commands().is_empty());

    // Reopen and click "放弃编辑" -> emits ConfirmDiscard { exit: false }.
    let (cx, cy) = rt.find("editor-cancel").unwrap();
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    rt.frame(0.016);
    let (dx, dy) = rt.find("editor-discard-confirm").unwrap();
    rt.pointer_down(dx, dy);
    rt.pointer_up(dx, dy);
    rt.frame(0.016);
    assert_eq!(rt.state.discard_prompt(), None);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::ConfirmDiscard { exit: false }]
    );
}

#[test]
fn existing_png_save_opens_self_drawn_replace_modal_and_handles_cancel_or_confirm() {
    let existing = std::env::temp_dir().join(format!(
        "floatbean-editor-replace-{}.png",
        std::process::id()
    ));
    std::fs::write(&existing, b"existing").unwrap();

    let mut state = EditorSnapshot::new(400, 240, Revision::new(3));
    state.capture_id = CaptureId::new(10);
    state.display_extent = (1000, 600);
    state.crop_origin = (200, 120);
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![200; 400 * 240 * 4]);
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (1000.0, 600.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);

    // Selecting an existing path opens the self-drawn replace confirmation dialog.
    rt.update(|s, _| s.queue_save_path(existing.clone(), None));
    rt.frame(0.016);
    assert_eq!(rt.state.replace_prompt_path(), Some(existing.as_path()));
    assert!(rt.find("editor-replace-dialog").is_some());
    assert!(rt.state.take_commands().is_empty());

    // Clicking "保留原文件" dismisses the modal without overwriting.
    let (cx, cy) = rt.find("editor-replace-cancel").unwrap();
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    rt.frame(0.016);
    assert!(rt.state.replace_prompt_path().is_none());
    assert!(rt.state.take_commands().is_empty());

    // Triggering again and clicking "替换文件" emits SaveTo with replace = true.
    rt.update(|s, _| s.queue_save_path(existing.clone(), None));
    rt.frame(0.016);
    let (ax, ay) = rt.find("editor-replace-confirm").unwrap();
    rt.pointer_down(ax, ay);
    rt.pointer_up(ax, ay);
    rt.frame(0.016);
    assert!(rt.state.replace_prompt_path().is_none());
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::SaveTo {
            path: existing.clone(),
            replace: true,
        }]
    );

    let _ = std::fs::remove_file(existing);
}

#[test]
fn ocr_card_clips_long_text_inside_scroll_viewport_and_shows_draggable_scrollbar() {
    let mut state = EditorSnapshot::new(600, 260, Revision::new(3));
    state.capture_id = CaptureId::new(11);
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![220; 600 * 260 * 4]);
    let long_ocr = (1..=18)
        .map(|i| format!("第 {i} 行离线识别文本内容用于验证滚动区域裁剪与滚动条显示"))
        .collect::<Vec<_>>()
        .join("\n");
    state.set_original(Revision::new(3), &long_ocr);

    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);
    // Second frame applies the reported scroll metrics from the first layout pass.
    rt.frame(0.016);

    let [card_x, card_y, card_w, card_h] = rt.presented("screenshot-ocr-card").unwrap().0;
    let [scroll_x, scroll_y, scroll_w, scroll_h] = rt.presented("editor-ocr-scroll").unwrap().0;
    assert!(
        scroll_x >= card_x
            && scroll_y >= card_y
            && scroll_x + scroll_w <= card_x + card_w + 0.5
            && scroll_y + scroll_h <= card_y + card_h + 0.5,
        "scroll viewport [{scroll_x}, {scroll_y}, {scroll_w}, {scroll_h}] must stay inside card [{card_x}, {card_y}, {card_w}, {card_h}]"
    );
    let [bar_x, bar_y, bar_w, bar_h] = rt
        .presented("editor-ocr-scrollbar")
        .expect("overflowing OCR text must show vertical scrollbar")
        .0;
    let [thumb_x, thumb_y_before, thumb_w, thumb_h] = rt
        .presented("editor-ocr-scrollbar-thumb")
        .expect("scrollbar thumb must be rendered")
        .0;
    assert!(thumb_w > 0.0 && thumb_h >= 24.0 && thumb_h < bar_h);
    assert!(thumb_x >= bar_x && thumb_x + thumb_w <= bar_x + bar_w + 0.5);

    // Dragging the scrollbar thumb down scrolls the OCR text smoothly.
    let drag_x = bar_x + bar_w * 0.5;
    rt.pointer_down(drag_x, bar_y + 10.0);
    rt.pointer_move(drag_x, bar_y + bar_h - 10.0);
    rt.pointer_up(drag_x, bar_y + bar_h - 10.0);
    for _ in 0..4 {
        rt.frame(0.016);
    }
    let [_, thumb_y_after, _, _] = rt.presented("editor-ocr-scrollbar-thumb").unwrap().0;
    assert!(
        thumb_y_after > thumb_y_before + 10.0,
        "expected thumb to move down on drag ({thumb_y_before} -> {thumb_y_after})"
    );
}

#[test]
fn text_annotation_shows_dashed_resizable_box_only_while_drafting_or_selected() {
    let mut state = EditorSnapshot::new(400, 260, Revision::new(2));
    state.capture_id = CaptureId::new(12);
    state.set_tool(EditorTool::Text);
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![30; 400 * 260 * 4]);
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);

    // 1. Click to start inline text editing -> shows dashed border + 4 corner handles.
    let [gx0, gy0, _, _] = rt.presented("editor-pixel-grid").unwrap().0;
    rt.pointer_down(gx0 + 60.0, gy0 + 50.0);
    rt.pointer_up(gx0 + 60.0, gy0 + 50.0);
    rt.frame(0.016);
    assert!(rt.presented("editor-draft-border").is_some());
    assert!(rt.find("editor-draft-apply").is_none());
    assert!(rt.find("editor-draft-cancel").is_none());
    for i in 0..4 {
        assert!(rt.find(&format!("editor-draft-handle-{i}")).is_some());
    }
    let [_, _, w_before, h_before] = rt.presented("editor-draft-box").unwrap().0;

    // 2. Dragging the bottom-right corner handle (index 2) resizes the draft text box.
    let (hx, hy) = rt.find("editor-draft-handle-2").unwrap();
    rt.pointer_down(hx, hy);
    rt.pointer_move(hx + 80.0, hy + 50.0);
    rt.pointer_up(hx + 80.0, hy + 50.0);
    rt.frame(0.016);
    let [_, _, w_after, h_after] = rt.presented("editor-draft-box").unwrap().0;
    assert!(
        w_after > w_before + 40.0 && h_after > h_before + 25.0,
        "expected corner handle drag to enlarge text box: ({w_before}, {h_before}) -> ({w_after}, {h_after})"
    );

    // 3. Clicking outside the empty draft closes it and removes dashed border and handles.
    let [gx0, gy0, _, _] = rt.presented("editor-pixel-grid").unwrap().0;
    rt.pointer_down(gx0 + 10.0, gy0 + 10.0);
    rt.pointer_up(gx0 + 10.0, gy0 + 10.0);
    rt.frame(0.016);
    assert!(rt.presented("editor-draft-border").is_none());
    assert!(rt.find("editor-draft-handle-0").is_none());

    // 4. Selecting a committed text annotation shows dashed border + 4 corner resize handles,
    //    and dragging corner handle 2 emits EditorCommand::ResizeAnnotation.
    rt.update(|s, _| {
        s.set_tool(EditorTool::Select);
        s.set_preview_annotations(vec![fb_ui::PreviewAnnotation::text(
            7,
            RectPx::new(40, 40, 120, 48),
        )]);
    });
    rt.frame(0.016);
    assert!(rt.presented("selected-text-border").is_none());
    let [gx0, gy0, gw, gh] = rt.presented("editor-pixel-grid").unwrap().0;
    let sx = gw / 400.0;
    let sy = gh / 260.0;
    rt.pointer_down(gx0 + 80.0 * sx, gy0 + 60.0 * sy);
    rt.pointer_up(gx0 + 80.0 * sx, gy0 + 60.0 * sy);
    rt.frame(0.016);
    assert!(rt.presented("selected-text-border").is_some());
    let (shx, shy) = rt.find("selected-text-handle-2").unwrap();
    rt.pointer_down(shx, shy);
    rt.pointer_move(shx + 60.0 * sx, shy + 40.0 * sy);
    rt.pointer_up(shx + 60.0 * sx, shy + 40.0 * sy);
    rt.frame(0.016);
    let cmds = rt.state.take_commands();
    assert!(
        matches!(
            cmds.as_slice(),
            [EditorCommand::ResizeAnnotation(7, rect)] if rect.width > 140 && rect.height > 65
        ),
        "expected ResizeAnnotation with larger rect, got {cmds:?}"
    );
}
