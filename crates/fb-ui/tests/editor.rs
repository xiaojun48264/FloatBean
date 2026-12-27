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
    assert!(runtime.find("editor-pixel-preview").is_some());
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
fn editor_canvas_renders_multiple_owned_pixel_colors_with_stable_cells() {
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
    let first = runtime
        .find("editor-pixel-r0-c0")
        .expect("first sampled pixel");
    let second = runtime
        .find("editor-pixel-r0-c1")
        .expect("second sampled pixel");
    assert!(first.0 < second.0);
    assert!(first.1 >= 0.0);
    assert!(runtime.find("editor-pixel-grid").is_some());
    let fills = runtime.instances();
    assert!(
        fills
            .iter()
            .any(|instance| instance.fill[0] > 0.9 && instance.fill[1] < 0.1)
    );
    assert!(
        fills
            .iter()
            .any(|instance| instance.fill[1] > 0.9 && instance.fill[0] < 0.1)
    );
}
