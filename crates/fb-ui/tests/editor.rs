use fb_core::{RectPx, Revision};
use fb_ui::{EditorCommand, EditorSnapshot, EditorTool, PhysicalSelection, editor_overlay_view};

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
        assert!(y <= 664.0, "{key} is clipped at {y}");
        if key == "editor-copy" {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
            assert_eq!(rt.state.take_commands(), vec![EditorCommand::CopyPng]);
        }
    }
}

#[test]
fn frozen_selection_has_eight_adjustable_handles_before_confirm() {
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
    let (x, y) = rt.find("editor-pixel-grid").unwrap();
    rt.pointer_down(x - 64.0, y - 64.0);
    rt.pointer_move(x + 64.0, y + 64.0);
    rt.pointer_up(x + 64.0, y + 64.0);
    rt.frame(0.016);
    assert!(rt.state.take_commands().is_empty());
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
            let ex = gx + (sign * dx * 32) as f32;
            let ey = gy + (sign * dy * 32) as f32;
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
    rt.pointer_down(x + 64.0, y + 64.0);
    rt.pointer_move(x + 96.0, y + 96.0);
    rt.pointer_up(x + 96.0, y + 96.0);
    rt.frame(0.016);
    let (x, y) = rt.find("confirm-crop").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::Select(RectPx::new(30, 30, 50, 50))]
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
    let (x, y) = rt.find("editor-pixel-grid").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 32.0, y + 32.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.take_commands().is_empty());
    rt.pointer_up(x + 32.0, y + 32.0);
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
        "editor-tool-select",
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
fn editor_shows_only_available_curves_and_requires_explicit_text_attachment() {
    let mut state = EditorSnapshot::new(100, 100, Revision::new(3));
    state.set_screenshot_available(true);
    state.set_preview_pixels(vec![255; 40000]);
    state.chart_available[2] = true;
    state.set_original(Revision::new(3), "测试原文");
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    assert!(rt.find("chart-0").is_none());
    assert!(rt.find("editor-original").is_some());
    assert!(rt.state.take_commands().is_empty());
    for (key, command) in [
        ("chart-2", EditorCommand::ToggleChart(2)),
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
