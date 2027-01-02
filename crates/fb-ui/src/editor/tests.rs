//! Editor keyboard navigation, loupe color pick, and floating layout unit tests.

use super::*;

#[test]
fn loupe_hover_and_press_use_the_same_pixel_and_keyboard_cannot_sample_past_last_pixel() {
    let mut s = EditorSnapshot::new(1920, 480, Revision::new(1));
    s.set_screenshot_available(true);
    s.selecting = true;
    let control = RectPx::new(63, 100, 80, 30);
    s.snap_windows = Arc::from([SnapWindow::new(control, Vec::new)]);
    let mut pixels = vec![0; 1920 * 480 * 4];
    let index = (1920 * 110 + 63) * 4;
    pixels[index..index + 4].copy_from_slice(&[1, 2, 3, 255]);
    s.set_preview_pixels(pixels);
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (1920., 480.),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    rt.pointer_move(63., 110.);
    rt.frame(0.016);
    assert_eq!(rt.state.pointer_px, Some((63, 110)));
    assert_eq!(rt.state.sample_rgb(63, 110), Some([1, 2, 3]));
    assert_eq!(rt.state.hover_rect(), Some(control));
    press_at(&mut rt, 63., 110.);
    assert_eq!(rt.state.crop, Some(control));
    key(&mut rt.state, Key::Escape, false);
    rt.state.cursor = (1919, 479);
    key(&mut rt.state, Key::Right, false);
    key(&mut rt.state, Key::Down, false);
    assert_eq!(rt.state.pointer_px, Some((1919, 479)));
    key(&mut rt.state, Key::Text(" ".into()), false);
    key(&mut rt.state, Key::Right, false);
    key(&mut rt.state, Key::Down, false);
    assert_eq!(rt.state.pointer_px, Some((1919, 479)));
    key(&mut rt.state, Key::Text(" ".into()), false);
    assert_eq!(rt.state.crop, Some(RectPx::new(1919, 479, 1, 1)));
}

#[test]
fn wheel_follows_the_hovered_branch_skipping_siblings_and_duplicate_wrappers() {
    use fb_core::ControlBounds;
    let mut rt = crop_runtime();
    let root = RectPx::new(150, 150, 1300, 900);
    let parent = RectPx::new(230, 260, 800, 400);
    let button = RectPx::new(320, 320, 280, 120);
    let sibling = RectPx::new(700, 320, 220, 120);
    rt.update(|s, tx| {
        s.crop = None;
        s.snap_windows = Arc::from([SnapWindow::new(root, move || {
            vec![
                ControlBounds {
                    rect: parent,
                    parent: None,
                },
                ControlBounds {
                    rect: parent,
                    parent: Some(0),
                },
                ControlBounds {
                    rect: RectPx::new(300, 300, 340, 170),
                    parent: None,
                },
                ControlBounds {
                    rect: button,
                    parent: Some(1),
                },
                ControlBounds {
                    rect: sibling,
                    parent: Some(1),
                },
            ]
        })]);
        s.pointer_px = Some((360, 340));
        s.probe_hover(tx);
        tx.settle();
    });
    for _ in 0..100 {
        if snap::poll(&mut rt.state, 0., &mut Tx::default()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    rt.frame(0.016);
    let wheel = |rt: &mut rune::Runtime<EditorSnapshot>, x, dy| {
        rt.pointer_move(x, 170.);
        rt.wheel_event(rune::WheelEvent::new(0., dy).at(x, 170.));
        rt.frame(0.016);
        rt.state.hover_rect().unwrap()
    };
    assert_eq!(rt.state.hover_rect(), Some(button));
    assert_eq!(wheel(&mut rt, 180., 90.), parent);
    assert_eq!(wheel(&mut rt, 180., 90.), root);
    assert_eq!(wheel(&mut rt, 180., 90.), root);
    assert_eq!(wheel(&mut rt, 180., -90.), parent);
    assert_eq!(wheel(&mut rt, 360., -90.), sibling);
    assert_eq!(wheel(&mut rt, 360., 90.), parent);
    assert!(rt.state.crop.is_none() && rt.state.take_commands().is_empty());
    press_at(&mut rt, 360., 170.);
    assert_eq!(rt.state.crop, Some(parent));
    rt.wheel_event(rune::WheelEvent::new(0., 90.).at(360., 170.));
    rt.frame(0.016);
    assert_eq!(rt.state.crop, Some(parent));
}

#[test]
fn smart_hover_prefers_foreground_control_tab_picks_window_drag_stays_manual() {
    let front = RectPx::new(80, 80, 1200, 870);
    let button = RectPx::new(280, 310, 200, 72);
    for mode in 0..4 {
        let mut rt = crop_runtime();
        rt.update(|s, tx| {
            s.crop = None;
            s.snap_windows = Arc::from([
                SnapWindow::new(front, move || {
                    vec![
                        fb_core::ControlBounds {
                            rect: RectPx::new(110, 110, 800, 380),
                            parent: None,
                        },
                        fb_core::ControlBounds {
                            rect: button,
                            parent: Some(0),
                        },
                    ]
                }),
                SnapWindow::new(RectPx::new(359, 339, 10, 10), Vec::new),
            ]);
            s.set_preview_pixels(vec![0xab; 1800 * 1360 * 4]);
            s.pointer_px = Some((360, 340));
            s.probe_hover(tx);
            tx.settle();
        });
        for _ in 0..100 {
            snap::poll(&mut rt.state, 0., &mut Tx::default());
            if rt.state.hover_rect() == Some(button) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        rt.frame(0.016);
        assert_eq!(rt.state.hover_rect(), Some(button));
        assert!(rt.find("loupe-rgb").is_some());
        assert!(rt.find("editor-toolbar").is_none());
        if mode == 1 {
            key(&mut rt.state, Key::Tab, false);
            assert_eq!(rt.state.hover_rect(), Some(front));
        }
        if mode == 2 {
            rt.pointer_move(180., 170.);
            rt.pointer_down(180., 170.);
            rt.pointer_move(260., 215.);
            rt.pointer_up(260., 215.);
            rt.frame(0.016);
            assert_eq!(rt.state.crop, Some(RectPx::new(360, 340, 160, 90)));
        } else if mode == 3 {
            key(&mut rt.state, Key::Command('a'), false);
            assert_eq!(rt.state.crop, Some(RectPx::new(0, 0, 1800, 1360)));
        } else {
            press_at(&mut rt, 180., 170.);
            assert_eq!(rt.state.crop, Some(if mode == 0 { button } else { front }));
        }
    }
}

#[test]
fn number_tap_uses_crop_coordinates_and_badges_move_without_distortion() {
    let mut rt = crop_runtime();
    click_editor(&mut rt, "editor-tool-number");
    press_at(&mut rt, 220., 190.);
    let expected = AnnotationStyle::default().number_rect(
        (240, 180),
        RectPx::new(0, 0, 1040, 480),
        rt.state.display_scale_percent,
    );
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::CommitSelection {
            rect: rt.state.crop.unwrap(),
            next: PostSelectAction::ApplyAnnotation {
                tool: EditorTool::Number,
                rect: expected
            }
        }]
    );
    let mut rt = edit_runtime(vec![
        PreviewAnnotation::new(5, RectPx::new(20, 40, 32, 32))
            .with_geometry(PreviewGeometry::Number(1)),
    ]);
    rt.pointer_down(116., 136.);
    rt.pointer_move(196., 176.);
    rt.pointer_up(196., 176.);
    rt.frame(0.016);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::MoveAnnotation(5, 100, 80)]
    );
    assert_eq!(rt.state.tool(), EditorTool::Number);
    assert!(rt.find("number-ring-5").is_some());
    key(&mut rt.state, Key::Delete, false);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::DeleteAnnotation(5)]
    );
    rt.state.cursor = (638, 395);
    key(&mut rt.state, Key::Text(" ".into()), false);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::ApplyAnnotation {
            tool: EditorTool::Number,
            rect: RectPx::new(608, 368, 32, 32)
        }]
    );
}

#[test]
fn detail_view_keeps_the_first_number_in_place_when_the_crop_is_committed() {
    let mut s = EditorSnapshot::new(640, 15960, Revision::new(1));
    s.selecting = true;
    s.set_screenshot_available(true);
    s.set_long_crop(RectPx::new(0, 4000, 640, 11960));
    s.long_position = Some(7980.);
    let layout = preview::compute_layout(&s, (900., 680.));
    let source_y = 260. - layout.grid_y;
    let mut committed = EditorSnapshot::new(640, 11960, Revision::new(2));
    committed.long_image = true;
    committed.crop_origin = (0, 4000);
    committed.set_screenshot_available(true);
    s.apply_worker_snapshot(committed, &mut Tx::default());
    let next = preview::compute_layout(&s, (900., 680.));
    assert_eq!(next.grid_y + source_y - 4000., 260.);
}

#[test]
fn tall_page_is_tiled_and_detail_scrolling_keeps_source_coordinates() {
    let mut s = EditorSnapshot::new(160, 15960, Revision::new(1));
    s.selecting = true;
    s.set_screenshot_available(true);
    s.set_long_crop(RectPx::new(0, 0, 160, 15960));
    s.set_preview_pixels(vec![166; 160 * 15960 * 4]);
    assert_eq!(s.preview_tiles.len(), 4);
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    click_editor(&mut rt, "long-view-toggle");
    rt.wheel_event(rune::WheelEvent::new(0., -11000.).at(450., 320.));
    rt.frame(0.016);
    let layout = preview::compute_layout(&rt.state, (900., 680.));
    assert_eq!(layout.scale, 1.);
    assert!(layout.grid_y < -10000.);
    click_editor(&mut rt, "editor-tool-number");
    press_at(&mut rt, 450., 260.);
    let [
        EditorCommand::CommitSelection {
            next: PostSelectAction::ApplyAnnotation { rect, .. },
            ..
        },
    ] = rt.state.take_commands()[..]
    else {
        panic!("missing long-page annotation");
    };
    assert_eq!(rect.x, 64);
    assert_eq!(rect.y, (260. - layout.grid_y).floor() as i32 - 16);
    rt.state.scrub_pixels_exclusive();
    assert!(rt.state.preview_tiles.is_empty());
}

#[test]
fn bottom_scroll_region_stays_clear_of_the_controls() {
    let mut s = EditorSnapshot::new(384, 42, Revision::new(1));
    s.set_screenshot_available(true);
    s.selecting = true;
    let source = RectPx::new(720, 990, 384, 42);
    s.scroll_viewport = Some((source, (1920, 1080)));
    s.scrolling = Some(ScrollPreview {
        crop: source,
        auto_crop: true,
        automatic: false,
        upward: false,
        status: "滚动",
    });
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (1280., 720.),
        rune::Env::new(false, 1.5),
    );
    rt.frame(0.);
    assert!(rt.find("scroll-finish").unwrap().1 < 660.);
    assert!(
        !rt.hit_regions()
            .iter()
            .any(|&[l, t, r, b]| l < 736. && t < 688. && r > 480. && b > 660.)
    );
}

#[test]
fn live_scroll_exposes_only_the_source_and_restores_input_on_auto_or_finish() {
    let mut s = EditorSnapshot::new(480, 360, Revision::new(1));
    s.set_screenshot_available(true);
    s.selecting = true;
    s.scroll_viewport = Some((RectPx::new(180, 180, 480, 360), (1350, 1020)));
    s.scrolling = Some(ScrollPreview {
        crop: RectPx::new(0, 0, 480, 360),
        auto_crop: true,
        automatic: false,
        upward: false,
        status: "手动",
    });
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 1.5),
    );
    rt.frame(0.);
    let hit = |rt: &rune::Runtime<EditorSnapshot>, x, y| {
        rt.hit_regions()
            .iter()
            .any(|&[l, t, r, b]| x >= l && x < r && y >= t && y < b)
    };
    assert!(rt.state.passes_scroll_input());
    assert!(!hit(&rt, 200., 220.), "{:?}", rt.hit_regions());
    for (x, y) in [(80., 200.), (470., 240.), (200., 90.), (200., 400.)] {
        assert!(hit(&rt, x, y));
    }
    rt.wheel_event(rune::WheelEvent::new(0., -90.).at(200., 220.));
    rt.frame(0.016);
    assert!(rt.state.take_commands().is_empty());
    rt.wheel_ended();
    rt.frame(0.4);
    rt.update(|s, tx| {
        s.scroll_input_blocked = true;
        tx.settle();
    });
    rt.frame(0.016);
    assert!(!rt.state.passes_scroll_input());
    assert!(hit(&rt, 200., 220.));
    rt.update(|s, tx| {
        s.scroll_input_blocked = false;
        s.scrolling.as_mut().unwrap().automatic = true;
        tx.settle();
    });
    rt.frame(0.016);
    assert!(!rt.state.passes_scroll_input());
    assert!(hit(&rt, 200., 220.));
    rt.wheel_event(rune::WheelEvent::new(0., -90.).at(200., 220.));
    rt.frame(0.016);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::Scroll(ScrollAction::SetAutomatic(false))]
    );
    rt.update(|s, tx| {
        s.scrolling = None;
        s.scroll_viewport = None;
        s.set_long_crop(RectPx::new(0, 0, 480, 360));
        tx.settle();
    });
    rt.frame(0.016);
    assert!(!rt.state.passes_scroll_input());
    assert!(rt.find("editor-pixel-grid").is_some());
}

#[test]
fn scroll_toolbar_wheel_crop_finish_and_number_work_on_scaled_canvas() {
    let mut rt = crop_runtime();
    rt.update(|s, tx| {
        s.can_scroll = true;
        tx.settle();
    });
    rt.frame(0.016);
    click_editor(&mut rt, "editor-long-capture");
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::Scroll(ScrollAction::Start(
            rt.state.crop.unwrap()
        ))]
    );
    let make = |revision| {
        let mut s = EditorSnapshot::new(400, 2400, Revision::new(revision));
        s.set_screenshot_available(true);
        s.selecting = true;
        s.set_preview_pixels(vec![100; 400 * 2400 * 4]);
        s
    };
    let mut active = make(4);
    let permit = Arc::new(AtomicBool::new(true));
    active.scroll_permit = Some(permit.clone());
    let crop = RectPx::new(0, 60, 400, 2300);
    active.scrolling = Some(ScrollPreview {
        crop,
        auto_crop: true,
        automatic: false,
        upward: false,
        status: "滚动",
    });
    rt.update(|s, tx| s.apply_worker_snapshot(active, tx));
    rt.frame(0.016);
    assert!(rt.find("scroll-preview").is_some());
    rt.wheel_event(rune::WheelEvent::new(0., -90.).at(450., 320.));
    rt.frame(0.016);
    click_editor(&mut rt, "scroll-crop");
    // The headless runtime has no overlay key hook. Space must not trigger
    // the crop button again before that hook has a chance to handle it.
    rt.key(KeyEvent {
        key: Key::Text(" ".into()),
        mods: Default::default(),
    });
    rt.frame(0.016);
    click_editor(&mut rt, "scroll-auto");
    assert!(permit.load(Ordering::Acquire));
    click_editor(&mut rt, "scroll-finish");
    assert!(!permit.load(Ordering::Acquire));
    assert_eq!(
        rt.state.take_commands(),
        [
            ScrollAction::Step { upward: false },
            ScrollAction::ToggleCrop,
            ScrollAction::SetAutomatic(true),
            ScrollAction::Finish
        ]
        .map(EditorCommand::Scroll)
    );
    let mut done = make(5);
    done.set_long_crop(crop);
    rt.update(|s, tx| s.apply_worker_snapshot(done, tx));
    rt.frame(0.016);
    assert_eq!(rt.state.crop_rect(), Some(crop));
    assert!(rt.find("editor-long-capture").is_none());
    let (x, y) = rt.find("crop-grip-1").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x, y + 10.);
    rt.pointer_up(x, y + 10.);
    rt.frame(0.016);
    let adjusted = rt.state.crop.unwrap();
    assert!(adjusted.height < crop.height && adjusted.y > crop.y);
    click_editor(&mut rt, "editor-tool-number");
    press_at(&mut rt, 450., 300.);
    assert!(
        matches!(rt.state.take_commands().as_slice(),[EditorCommand::CommitSelection{rect,next:PostSelectAction::ApplyAnnotation{tool:EditorTool::Number,..}}] if *rect==adjusted)
    );
}

fn edit_runtime(marks: Vec<PreviewAnnotation>) -> rune::Runtime<EditorSnapshot> {
    let mut s = EditorSnapshot::new(640, 400, Revision::new(2));
    s.set_screenshot_available(true);
    s.display_extent = (900, 680);
    s.crop_origin = (80, 80);
    s.set_preview_annotations(marks);
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    rt
}

fn press_at(rt: &mut rune::Runtime<EditorSnapshot>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
}

#[test]
fn output_holds_canvas_until_failure_or_completion() {
    let mut rt = edit_runtime(vec![]);
    click_editor(&mut rt, "editor-tool-text");
    rt.state.take_commands();
    rt.update(|s, _| s.queue_save_confirmed("test.png".into(), None, false));
    rt.frame(0.016);
    assert!(rt.find("editor-output-pending").is_some());
    assert!(matches!(
        rt.state.take_commands().as_slice(),
        [EditorCommand::SaveTo { .. }]
    ));
    press_at(&mut rt, 180., 160.);
    assert!(rt.state.draft_rect.is_none());
    assert!(rt.state.take_commands().is_empty());
    let mut failed = EditorSnapshot::new(640, 400, rt.state.revision());
    failed.crop_origin = rt.state.crop_origin;
    failed.display_extent = rt.state.display_extent;
    failed.set_screenshot_available(true);
    failed.processed_request = 1;
    rt.update(|s, tx| s.apply_worker_snapshot(failed, tx));
    rt.frame(0.016);
    assert!(!rt.state.output_pending);
    press_at(&mut rt, 230., 160.);
    assert!(rt.state.draft_rect.is_some());
}

#[test]
fn stale_selection_and_output_are_dropped_without_locking_the_canvas() {
    for select in [true, false] {
        let mut rt = edit_runtime(vec![]);
        if select {
            rt.state.submit_selection(RectPx::new(1, 1, 12, 12));
        } else {
            rt.state.request_output(Output::Copy, &mut Tx::default());
        }
        assert!(rt.state.selection_pending || rt.state.output_pending);
        let mut fresh = EditorSnapshot::new(640, 400, rt.state.revision().next());
        fresh.crop_origin = rt.state.crop_origin;
        fresh.display_extent = rt.state.display_extent;
        fresh.set_screenshot_available(true);
        fresh.command_queue = rt.state.command_queue.clone();
        rt.update(|s, tx| s.apply_worker_snapshot(fresh, tx));
        assert!(rt.state.take_commands().is_empty());
        assert!(!rt.state.selection_pending && !rt.state.output_pending);
        key(&mut rt.state, Key::Enter, false);
        assert_eq!(rt.state.take_commands(), [EditorCommand::CopyPng]);
    }
}

#[test]
fn focused_text_escape_cancels_before_rune_blurs_and_blank_press_cannot_commit() {
    for replacement in ["", "修改"] {
        let mut rt = edit_runtime(vec![
            PreviewAnnotation::text(3, RectPx::new(60, 60, 160, 48))
                .with_geometry(PreviewGeometry::Text("原文".into())),
        ]);
        for _ in 0..2 {
            press_at(&mut rt, 180., 160.);
        }
        rt.frame(0.016);
        assert!(rt.state.draft.focused);
        let input = |rt: &mut rune::Runtime<EditorSnapshot>, key| {
            rt.key(KeyEvent {
                key,
                mods: Default::default(),
            });
            rt.frame(0.016);
        };
        rt.update(|s, _| s.draft.set_selection(0, s.draft.text.len()));
        rt.frame(0.016);
        if replacement.is_empty() {
            input(&mut rt, Key::Backspace);
        } else {
            input(&mut rt, Key::Text(replacement.into()));
        }
        assert_eq!(rt.state.draft.text, replacement);
        input(&mut rt, Key::Escape);
        assert!(rt.state.draft_rect.is_none() && rt.state.editing_text.is_none());
        press_at(&mut rt, 400., 300.);
        assert!(rt.state.take_commands().is_empty());
        assert_eq!(
            rt.state.preview_annotations[0].geometry,
            PreviewGeometry::Text("原文".into())
        );
    }
}

#[test]
fn focused_new_text_handles_escape_and_save_through_the_input() {
    let mut rt = edit_runtime(vec![]);
    click_editor(&mut rt, "editor-tool-text");
    rt.state.take_commands();
    for key in [Key::Escape, Key::Command('s')] {
        press_at(&mut rt, 240., 190.);
        rt.key(KeyEvent {
            key: Key::Text("临时文字".into()),
            mods: Default::default(),
        });
        rt.frame(0.016);
        assert_eq!(rt.state.draft.text, "临时文字");
        let save = key != Key::Escape;
        rt.key(KeyEvent {
            key,
            mods: Default::default(),
        });
        rt.frame(0.016);
        if save {
            assert!(
                matches!(rt.state.take_commands().as_slice(),[EditorCommand::CommitDraft(d)] if d.text=="临时文字")
            );
        } else {
            assert!(rt.state.draft_rect.is_none() && rt.state.take_commands().is_empty());
        }
    }
}

#[test]
fn undo_prevents_reopening_stale_text_until_history_ack() {
    let mark = |text: &str| {
        PreviewAnnotation::text(3, RectPx::new(60, 60, 160, 48))
            .with_geometry(PreviewGeometry::Text(text.into()))
    };
    let mut rt = edit_runtime(vec![mark("B")]);
    press_at(&mut rt, 180., 160.);
    key(&mut rt.state, Key::Command('z'), false);
    key(&mut rt.state, Key::Right, false);
    key(&mut rt.state, Key::Delete, false);
    for _ in 0..2 {
        press_at(&mut rt, 180., 160.);
    }
    assert!(rt.state.draft_rect.is_none());
    assert_eq!(rt.state.take_commands(), [EditorCommand::Undo]);
    let mut snapshot = EditorSnapshot::new(640, 400, rt.state.revision().next());
    snapshot.display_extent = rt.state.display_extent;
    snapshot.crop_origin = rt.state.crop_origin;
    snapshot.set_screenshot_available(true);
    snapshot.set_preview_annotations(vec![mark("A")]);
    rt.update(|s, tx| s.apply_worker_snapshot(snapshot.clone(), tx));
    assert_eq!(rt.state.history_pending, 1);
    snapshot.processed_request = 1;
    snapshot.history_completed = 1;
    rt.update(|s, tx| s.apply_worker_snapshot(snapshot, tx));
    rt.frame(0.016);
    for _ in 0..2 {
        press_at(&mut rt, 200., 160.);
    }
    assert_eq!(rt.state.draft.text, "A");
    key(&mut rt.state, Key::Enter, false);
    assert!(rt.state.take_commands().is_empty());
}

#[test]
fn intermediate_ack_cannot_unlock_a_second_undo() {
    let mark = PreviewAnnotation::text(1, RectPx::new(60, 60, 160, 48))
        .with_geometry(PreviewGeometry::Text("B".into()));
    let mut rt = edit_runtime(vec![mark.clone()]);
    key(&mut rt.state, Key::Command('z'), false);
    click_editor(&mut rt, "editor-tool-arrow");
    click_editor(&mut rt, "editor-tool-text");
    key(&mut rt.state, Key::Command('z'), false);
    assert_eq!(rt.state.history_pending, 2);
    let mut snap = EditorSnapshot::new(640, 400, Revision::new(3));
    snap.set_screenshot_available(true);
    snap.crop_origin = rt.state.crop_origin;
    snap.display_extent = rt.state.display_extent;
    snap.set_preview_annotations(vec![mark]);
    snap.history_completed = 1;
    for request in [1, 3] {
        snap.processed_request = request;
        rt.update(|s, tx| s.apply_worker_snapshot(snap.clone(), tx));
        rt.frame(0.016);
        for _ in 0..2 {
            press_at(&mut rt, 180., 160.);
        }
        assert_eq!(rt.state.history_pending, 1);
        assert!(rt.state.draft_rect.is_none());
    }
    snap.processed_request = 4;
    snap.history_completed = 2;
    rt.update(|s, tx| s.apply_worker_snapshot(snap, tx));
    assert_eq!(rt.state.history_pending, 0);
}

#[test]
fn pending_translation_selection_cannot_be_replayed_in_crop_coordinates() {
    let mut rt = crop_runtime();
    rt.update(|s, _| {
        s.intent = CaptureIntent::Translate;
        s.crop = None;
    });
    rt.frame(0.016);
    for (x, y, w, h) in [(230., 170., 310., 200.), (50., 50., 100., 50.)] {
        rt.pointer_down(x, y);
        rt.pointer_move(x + w, y + h);
        rt.pointer_up(x + w, y + h);
        rt.frame(0.016);
    }
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::Select(RectPx::new(460, 340, 620, 400))]
    );
    assert!(rt.state.selection_pending);
    assert_eq!(rt.state.crop, Some(RectPx::new(460, 340, 620, 400)));
}

#[test]
fn delete_during_drag_and_removed_target_cannot_latch_the_gesture() {
    let mut rt = edit_runtime(vec![PreviewAnnotation::new(
        1,
        RectPx::new(60, 60, 160, 90),
    )]);
    rt.pointer_down(200., 140.);
    rt.pointer_move(230., 150.);
    rt.frame(0.016);
    assert!(rt.state.gesture_active());
    key(&mut rt.state, Key::Delete, false);
    assert!(rt.state.take_commands().is_empty());
    let mut snap = EditorSnapshot::new(640, 400, rt.state.revision().next());
    snap.set_screenshot_available(true);
    snap.crop_origin = rt.state.crop_origin;
    snap.display_extent = rt.state.display_extent;
    rt.update(|s, tx| s.apply_worker_snapshot(snap, tx));
    rt.pointer_up(230., 150.);
    rt.frame(0.016);
    assert!(!rt.state.gesture_active());
    key(&mut rt.state, Key::Enter, false);
    assert_eq!(rt.state.take_commands(), [EditorCommand::CopyPng]);
}

#[test]
fn text_size_change_never_sends_the_optimistic_string_back_to_the_worker() {
    let mut rt = edit_runtime(vec![
        PreviewAnnotation::text(3, RectPx::new(60, 60, 160, 48))
            .with_geometry(PreviewGeometry::Text("旧快照".into())),
    ]);
    press_at(&mut rt, 180., 160.);
    key(&mut rt.state, Key::Command('z'), false);
    click_editor(&mut rt, "editor-thickness-2");
    let (x, y) = rt.find("selected-text-handle-2").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 40., y + 20.);
    rt.pointer_up(x + 40., y + 20.);
    rt.frame(0.016);
    assert_eq!(rt.state.selection(), RectPx::new(60, 60, 160, 48));
    assert_eq!(rt.state.annotation_style(), AnnotationStyle::default());
    assert_eq!(rt.state.take_commands(), [EditorCommand::Undo]);
}

#[test]
fn ocr_copy_does_not_write_until_the_pending_mark_is_acknowledged() {
    let board = rune::clipboard::memory();
    let mut s = EditorSnapshot::new(640, 240, Revision::new(2));
    s.set_screenshot_available(true);
    s.set_original(Revision::new(2), "待复制");
    let mark = LiveAnnotation::Rectangle {
        rect: RectPx::new(20, 20, 80, 50),
        style: Default::default(),
    };
    s.pending_live_marks.push((s.revision(), mark));
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 1.),
    );
    rt.use_clipboard(&board);
    rt.frame(0.);
    click_editor(&mut rt, "copy-language");
    rt.frame(0.016);
    assert!(board.content().is_none());
    assert!(rt.state.take_commands().is_empty());
    let mut ack = EditorSnapshot::new(640, 240, Revision::new(3));
    ack.processed_request = 1;
    ack.set_original(Revision::new(2), "待复制");
    ack.set_screenshot_available(true);
    rt.update(|s, tx| s.apply_worker_snapshot(ack, tx));
    rt.frame(0.016);
    click_editor(&mut rt, "copy-language");
    rt.frame(0.016);
    assert_eq!(board.content().unwrap().text(), "待复制");
    assert_eq!(rt.state.take_commands(), [EditorCommand::FinishOcrCopy]);
}

#[test]
fn first_redaction_holds_the_selection_until_the_crop_has_been_applied() {
    let mut rt = crop_runtime();
    click_editor(&mut rt, "editor-tool-occlusion");
    rt.state.take_commands();
    let draw = |rt: &mut rune::Runtime<EditorSnapshot>, x| {
        rt.pointer_down(x, 180.);
        rt.pointer_move(x + 65., 230.);
        rt.frame(0.016);
        rt.pointer_up(x + 65., 230.);
        rt.frame(0.016);
    };
    draw(&mut rt, 180.);
    assert!(matches!(
        rt.state.take_commands().as_slice(),
        [EditorCommand::CommitSelection {
            next: PostSelectAction::ApplyAnnotation {
                tool: EditorTool::Occlusion,
                ..
            },
            ..
        }]
    ));
    draw(&mut rt, 360.);
    assert!(rt.state.take_commands().is_empty());
    assert_eq!(rt.state.pending_live_marks.len(), 1);
    assert!(!rt.state.drawing_annotation && rt.state.live_draft.is_none());
    rt.update(|s, tx| {
        let crop = s.crop.unwrap();
        let mut snap = EditorSnapshot::new(crop.width, crop.height, s.revision().next());
        snap.display_extent = s.extent();
        snap.crop_origin = (crop.x, crop.y);
        snap.processed_request = 1;
        snap.set_screenshot_available(true);
        s.apply_worker_snapshot(snap, tx);
    });
    rt.frame(0.016);
    draw(&mut rt, 360.);
    assert!(matches!(
        rt.state.take_commands().as_slice(),
        [EditorCommand::ApplyAnnotation {
            tool: EditorTool::Occlusion,
            ..
        }]
    ));
}

#[test]
fn history_cannot_remove_a_draft_target_and_a_missing_target_never_exports() {
    let mut rt = edit_runtime(vec![
        PreviewAnnotation::text(3, RectPx::new(60, 60, 160, 48))
            .with_geometry(PreviewGeometry::Text("原文".into())),
    ]);
    for _ in 0..2 {
        press_at(&mut rt, 180., 160.);
    }
    rt.state.draft.text = "新内容".into();
    click_editor(&mut rt, "editor-undo");
    click_editor(&mut rt, "editor-redo");
    assert!(rt.state.take_commands().is_empty());
    rt.state.preview_annotations.clear();
    for output in [Output::Copy, Output::Sticker, Output::Save] {
        rt.state.request_output(output, &mut Tx::default());
        assert!(rt.state.take_commands().is_empty());
        assert_eq!(rt.state.draft.text, "新内容");
        assert!(rt.state.save_dialog.is_none());
    }
}

#[test]
fn blank_press_commit_does_not_consume_the_next_gesture() {
    let mut rt = edit_runtime(vec![]);
    click_editor(&mut rt, "editor-tool-text");
    rt.state.take_commands();
    press_at(&mut rt, 180., 160.);
    rt.state.draft.text = "输入内容".into();
    press_at(&mut rt, 360., 240.);
    let commands = rt.state.take_commands();
    let [EditorCommand::CommitDraft(d)] = commands.as_slice() else {
        panic!("missing edit")
    };
    assert!(!rt.state.dismissed_draft_on_down);
    rt.update(|s, tx| {
        let mut ack = EditorSnapshot::new(640, 400, s.revision().next());
        ack.display_extent = s.display_extent;
        ack.crop_origin = s.crop_origin;
        ack.draft_receipt = Some(DraftReceipt {
            token: d.token,
            committed: Some(ack.revision()),
        });
        ack.set_screenshot_available(true);
        s.apply_worker_snapshot(ack, tx);
    });
    rt.frame(0.016);
    press_at(&mut rt, 420., 305.);
    assert!(rt.state.draft_rect.is_some());
}

#[test]
fn unfinished_gestures_block_all_output_including_keyboard_save() {
    for selecting in [false, true] {
        let mut rt = if selecting {
            crop_runtime()
        } else {
            edit_runtime(vec![])
        };
        click_editor(&mut rt, "editor-tool-occlusion");
        rt.state.take_commands();
        rt.pointer_down(200., 190.);
        rt.pointer_move(320., 260.);
        rt.frame(0.016);
        assert!(rt.state.drawing_annotation);
        key(&mut rt.state, Key::Command('s'), false);
        key(&mut rt.state, Key::Enter, false);
        for output in [
            EditorCommand::SubmitPng,
            EditorCommand::CopyPng,
            EditorCommand::CreateSticker,
        ] {
            perform(&mut rt.state, output, &mut Tx::default());
        }
        assert!(rt.state.take_commands().is_empty() && !rt.state.has_modal());
        rt.pointer_up(320., 260.);
        rt.frame(0.016);
        assert_eq!(rt.state.take_commands().len(), 1);
        key(&mut rt.state, Key::Command('s'), false);
        assert!(!rt.state.has_modal());
    }
}

#[test]
fn output_waits_for_the_exact_text_receipt_even_across_translation_snapshots() {
    let rect = RectPx::new(60, 60, 160, 48);
    for button in ["editor-copy", "editor-sticker", "editor-submit-png"] {
        for success in [false, true] {
            let mark = PreviewAnnotation::text(1, rect)
                .with_geometry(PreviewGeometry::Text("原文".into()));
            let mut rt = edit_runtime(vec![mark.clone()]);
            for _ in 0..2 {
                press_at(&mut rt, 180., 160.);
            }
            rt.update(|s, _| s.draft = rune::TextEdit::new("新文字"));
            rt.frame(0.016);
            click_editor(&mut rt, button);
            let queued = rt.state.take_commands();
            let [EditorCommand::CommitDraft(d)] = queued.as_slice() else {
                panic!("expected one text submission");
            };
            assert_eq!(d.text, "新文字");
            let mut translation = EditorSnapshot::new(640, 400, Revision::new(3));
            translation.crop_origin = rt.state.crop_origin;
            translation.display_extent = rt.state.display_extent;
            translation.set_screenshot_available(true);
            translation.set_preview_annotations(vec![mark]);
            translation.draft_receipt = Some(DraftReceipt {
                token: d.token + 1,
                committed: Some(translation.revision()),
            });
            rt.update(|s, tx| s.apply_worker_snapshot(translation.clone(), tx));
            rt.frame(0.016);
            assert!(rt.state.pending_draft.is_some() && rt.state.save_dialog.is_none());
            assert!(rt.state.take_commands().is_empty());
            assert_eq!(rt.state.draft.text, "新文字");
            translation.draft_receipt = Some(DraftReceipt {
                token: d.token,
                committed: success.then_some(translation.revision()),
            });
            if success {
                translation.set_preview_annotations(vec![
                    PreviewAnnotation::text(1, d.rect)
                        .with_geometry(PreviewGeometry::Text(d.text.clone())),
                ]);
            }
            rt.update(|s, tx| s.apply_worker_snapshot(translation, tx));
            rt.frame(0.016);
            assert!(rt.state.pending_draft.is_none());
            if !success {
                assert!(rt.state.save_dialog.is_none() && rt.state.take_commands().is_empty());
                assert_eq!(rt.state.draft.text, "新文字");
            } else {
                assert!(rt.state.draft_rect.is_none());
                match button {
                    "editor-copy" => assert_eq!(rt.state.take_commands(), [EditorCommand::CopyPng]),
                    "editor-sticker" => {
                        assert_eq!(rt.state.take_commands(), [EditorCommand::CreateSticker])
                    }
                    _ => assert!(rt.state.save_dialog.is_some()),
                }
            }
        }
    }
}

#[test]
fn blank_existing_text_requests_deletion_while_a_blank_new_draft_is_discarded() {
    let mut rt = edit_runtime(vec![
        PreviewAnnotation::text(1, RectPx::new(60, 60, 160, 48))
            .with_geometry(PreviewGeometry::Text("私密".into())),
    ]);
    for _ in 0..2 {
        press_at(&mut rt, 180., 160.);
    }
    rt.state.draft.text.clear();
    key(&mut rt.state, Key::Command('s'), false);
    assert!(
        matches!(rt.state.take_commands().as_slice(),[EditorCommand::CommitDraft(d)] if d.mark==Some(1)&&d.text.is_empty())
    );
    assert!(rt.state.save_dialog.is_none());
    let mut rt = edit_runtime(Vec::new());
    rt.state
        .start_text(RectPx::new(1, 1, 0, 0), &mut Tx::default());
    key(&mut rt.state, Key::Enter, false);
    assert!(rt.state.take_commands().is_empty() && rt.state.draft_rect.is_none());
}

#[test]
fn a_closed_brush_stroke_after_selecting_another_stroke_is_not_a_blank_click() {
    let mut rt = edit_runtime(vec![
        PreviewAnnotation::new(1, RectPx::new(40, 50, 100, 1))
            .with_geometry(PreviewGeometry::Brush(vec![(40, 50), (139, 50)])),
    ]);
    press_at(&mut rt, 160., 130.);
    assert_eq!(rt.state.selected_mark, Some(1));
    rt.pointer_down(300., 210.);
    for (x, y) in [(340., 240.), (300., 270.), (260., 240.), (300., 210.)] {
        rt.pointer_move(x, y);
        rt.frame(0.016);
    }
    rt.pointer_up(300., 210.);
    rt.frame(0.016);
    let commands = rt.state.take_commands();
    assert!(
        matches!(commands.as_slice(),[EditorCommand::ApplyBrushStroke{points}] if points.len()>=5 && points.first()==points.last())
    );
}

#[test]
fn brush_taps_and_one_pixel_lines_are_committed_and_strokes_are_clipped() {
    let mut rt = edit_runtime(Vec::new());
    click_editor(&mut rt, "editor-tool-brush");
    rt.state.take_commands();
    press_at(&mut rt, 180., 160.);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::ApplyBrushStroke {
            points: vec![(100, 80)]
        }]
    );
    rt.pointer_down(200., 160.);
    rt.pointer_up(201., 160.);
    rt.frame(0.016);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::ApplyBrushStroke {
            points: vec![(120, 80), (121, 80)]
        }]
    );
    let mut state = EditorSnapshot::new(160, 80, Revision::new(1));
    state.display_extent = (900, 680);
    state.crop_origin = (200, 100);
    state.set_screenshot_available(true);
    state.set_preview_extent(480, 224);
    state.set_preview_pixels([20, 30, 40, 255u8].repeat(480 * 224));
    state.set_preview_annotations(vec![
        PreviewAnnotation::new(1, RectPx::new(0, 79, 160, 1))
            .with_geometry(PreviewGeometry::Brush(vec![(0, 79), (159, 79)]))
            .with_style(AnnotationStyle {
                thickness: fb_core::AnnotationThickness::Large,
                ..Default::default()
            }),
    ]);
    let mut rt = rune::Runtime::new(
        state,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    let pixels = rt.capture_subtree_pixels("editor-pixel-grid").unwrap();
    let rgba = pixels.rgba();
    let red = |x: usize, y: usize| rgba[(y * 480 + x) * 4];
    assert!(red(200, 79) > 150 && red(200, 80) < 60 && red(159, 79) < 60 && red(320, 79) < 60);
}

#[test]
fn selection_boxes_use_stroke_centers_and_only_arrows_get_endpoint_guides() {
    let style = AnnotationStyle {
        thickness: fb_core::AnnotationThickness::Large,
        ..Default::default()
    };
    let mut rt = edit_runtime(vec![
        PreviewAnnotation::new(1, RectPx::new(40, 40, 200, 100)).with_style(style),
        PreviewAnnotation::new(2, RectPx::new(330, 40, 200, 100))
            .with_geometry(PreviewGeometry::Ellipse)
            .with_style(style),
        PreviewAnnotation::new(3, RectPx::new(40, 190, 201, 151))
            .with_geometry(PreviewGeometry::Arrow {
                start: (40, 190),
                end: (240, 340),
            })
            .with_style(style),
        PreviewAnnotation::new(4, RectPx::new(330, 190, 201, 151))
            .with_geometry(PreviewGeometry::Brush(vec![
                (330, 190),
                (430, 310),
                (530, 230),
            ]))
            .with_style(style),
    ]);
    rt.update(|s, tx| {
        tx.instant();
        s.set_preview_pixels([40, 50, 65, 255u8].repeat(640 * 400));
    });
    rt.frame(0.016);
    for (id, x, y) in [
        (1, 140., 42.),
        (2, 430., 42.),
        (3, 140., 265.),
        (4, 430., 310.),
    ] {
        rt.pointer_move(x + 80., y + 80.);
        rt.frame(0.016);
        assert!(rt.presented("mark-hover").is_none());
        press_at(&mut rt, x + 80., y + 80.);
        assert_eq!(rt.state.selected_mark, Some(id));
        assert_eq!(rt.presented("mark-selection-path").is_some(), id != 4);
        assert!(
            rt.presented("mark-selection-frame").is_none()
                && rt.presented("selected-stroke").is_none()
        );
        let pixels = rt.capture_subtree_pixels("editor-pixel-grid").unwrap();
        let rgba = pixels.rgba();
        // A light dash increases the green channel of these red strokes.
        let bright = |x: usize, y: usize| rgba[(y * 640 + x) * 4 + 1] > 125;
        match id {
            1 => {
                // Sample the line on both sides of the top midpoint grip.
                let mut edge = (60..130).chain(150..220);
                let count = edge.clone().filter(|&x| bright(x, 42)).count();
                assert!(
                    (30..130).contains(&count),
                    "expected alternating dashes: {count}"
                );
                assert!(edge.all(|x| !bright(x, 39) && !bright(x, 40) && !bright(x, 44)));
            }
            2 => {
                // The 5px stroke has centerlines at 42.5, 137.5, 332.5 and 527.5.
                // Check the straight segments well away from the ellipse tangents.
                for y in [42, 137] {
                    assert!((345..390).any(|x| bright(x, y)));
                    assert!((345..390).all(|x| !bright(x, y - 2) && !bright(x, y + 2)));
                }
                for x in [332, 527] {
                    assert!((55..78).any(|y| bright(x, y)));
                    assert!((55..78).all(|y| !bright(x - 2, y) && !bright(x + 2, y)));
                }
                let (hx, hy) = rt.find("selected-shape-handle-2").unwrap();
                assert!((hx - 607.5).abs() < 1. && (hy - 217.5).abs() < 1.);
                rt.pointer_move(hx, hy);
                rt.frame(0.016);
                assert_eq!(rt.cursor(), Cursor::ResizeNwse);
                rt.pointer_down(hx, hy);
                rt.pointer_move(hx + 30., hy + 15.);
                rt.pointer_up(hx + 30., hy + 15.);
                rt.frame(0.016);
                assert_eq!(rt.state.selection(), RectPx::new(330, 40, 230, 115));
            }
            3 => {
                assert!((12..40).any(|t| bright(40 + 4 * t, 190 + 3 * t)));
                assert!((60..220).all(|x| !bright(x, 190)));
            }
            4 => assert!(!rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[1] > 125)),
            _ => unreachable!(),
        }
    }
}

#[test]
fn live_and_pending_mosaic_stay_below_the_existing_annotation() {
    let mut rt = edit_runtime(vec![PreviewAnnotation::new(
        1,
        RectPx::new(50, 60, 160, 90),
    )]);
    rt.update(|s, tx| {
        tx.instant();
        s.set_preview_pixels([230, 230, 230, 255u8].repeat(640 * 400));
        s.set_tool(EditorTool::Occlusion);
        s.set_redaction_mode(RedactionMode::Mosaic(fb_core::MosaicSize::Medium));
    });
    rt.frame(0.016);
    rt.pointer_down(160., 110.);
    rt.pointer_move(250., 200.);
    for release in [false, true] {
        if release {
            rt.pointer_up(250., 200.);
        }
        rt.frame(0.016);
        let pixels = rt.capture_subtree_pixels("editor-pixel-grid").unwrap();
        let rgba = pixels.rgba();
        let red = |y| rgba[(y * 640usize + 110) * 4];
        assert!(
            red(61) > 220 && red(80) < 190,
            "release={release}, border={} tile={}",
            red(61),
            red(80)
        );
    }
}

#[test]
fn drag_replaces_the_mark_before_release_and_keeps_it_above_redactions() {
    let mut rt = edit_runtime(vec![PreviewAnnotation::new(
        2,
        RectPx::new(40, 50, 120, 70),
    )]);
    rt.update(|s, tx| {
        tx.instant();
        let mut base = [28, 40, 60, 255u8].repeat(640 * 400);
        for y in 40..80 {
            base[(y * 640 + 260) * 4..(y * 640 + 300) * 4]
                .as_chunks_mut::<4>()
                .0
                .fill([8, 10, 12, 255]);
        }
        s.set_preview_pixels(base);
        s.set_redaction_rects(vec![RectPx::new(260, 40, 40, 40)]);
    });
    rt.frame(0.016);
    let line = |rt: &mut rune::Runtime<EditorSnapshot>| {
        let pixels = rt.capture_subtree_pixels("editor-pixel-grid").unwrap();
        let rgba = pixels.rgba();
        let red = |x: usize| rgba[(51 * 640 + x) * 4];
        (red(100), red(250), red(280))
    };
    let (old, new, masked) = line(&mut rt);
    assert!(
        old > 200 && new < 60 && masked == 8,
        "before: {old},{new},{masked}"
    );
    rt.pointer_down(180., 131.);
    rt.pointer_move(380., 131.);
    rt.frame(0.016);
    let (old, new, masked) = line(&mut rt);
    assert!(
        old < 60 && new > 180 && masked > 180,
        "dragging: {old},{new},{masked}"
    );
    assert!(rt.state.take_commands().is_empty());
    rt.pointer_up(380., 131.);
    rt.frame(0.016);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::MoveAnnotation(2, 240, 50)]
    );
    assert!(line(&mut rt).0 < 60 && line(&mut rt).2 > 180);
}

#[test]
fn text_frame_tracks_typing_deletion_line_breaks_and_size_then_commits_that_box() {
    let mut rt = edit_runtime(vec![]);
    click_editor(&mut rt, "editor-tool-text");
    rt.state.take_commands();
    press_at(&mut rt, 160., 160.);
    let frame = |rt: &rune::Runtime<EditorSnapshot>| rt.presented("editor-draft-box").unwrap().0;
    let blank = frame(&rt);
    assert!(blank[2] < 24., "only caret padding: {blank:?}");
    let input = |rt: &mut rune::Runtime<EditorSnapshot>, key| {
        rt.key(KeyEvent {
            key,
            mods: Default::default(),
        });
        rt.frame(0.016);
    };
    input(&mut rt, Key::Text("浮豆".into()));
    let short = frame(&rt);
    input(&mut rt, Key::Text("实时标注".into()));
    let long = frame(&rt);
    assert!(
        long[2] > short[2] && short[2] > blank[2],
        "{blank:?} {short:?} {long:?}"
    );
    input(&mut rt, Key::Backspace);
    assert!(frame(&rt)[2] < long[2]);
    rt.update(|s, _| s.draft = rune::TextEdit::new("浮豆\n标注"));
    rt.frame(0.016);
    let multi = frame(&rt);
    assert!(multi[2] <= short[2] + 1. && multi[3] > short[3]);
    click_editor(&mut rt, "editor-thickness-2");
    let large = frame(&rt);
    assert!(large[2] > multi[2] && large[3] > multi[3]);
    rt.state.take_commands();
    key(&mut rt.state, Key::Enter, false);
    assert!(
        matches!(rt.state.take_commands().as_slice(),[EditorCommand::CommitDraft(d)]
        if d.rect.width==large[2] as u32 && d.rect.height==large[3] as u32)
    );
}

#[test]
fn ime_draft_replaces_committed_text_without_changing_it_on_cancel() {
    let mut rt = edit_runtime(vec![
        PreviewAnnotation::text(5, RectPx::new(50, 60, 54, 37))
            .with_geometry(PreviewGeometry::Text("原文".to_owned())),
    ]);
    assert!(rt.presented("editor-mark-5").is_some());
    for _ in 0..2 {
        press_at(&mut rt, 155., 158.);
    }
    assert!(rt.presented("editor-mark-5").is_none());
    let initial = rt.presented("editor-draft-box").unwrap().0;
    rt.ime(rune::Ime::Preedit(
        "shurufa".into(),
        Some((7, 7)),
        Vec::new(),
    ));
    rt.frame(0.016);
    let composing = rt.presented("editor-draft-box").unwrap().0;
    assert!(composing[2] > initial[2], "{composing:?} vs {initial:?}");
    rt.ime(rune::Ime::Commit("输入法".into()));
    rt.frame(0.016);
    assert!(rt.state.draft.text.contains("输入法"));
    rt.update(|s, tx| {
        editor_key(
            s,
            &KeyEvent {
                key: Key::Escape,
                mods: Default::default(),
            },
            tx,
        );
    });
    rt.frame(0.016);
    assert!(rt.presented("editor-draft-box").is_none());
    assert!(rt.presented("editor-mark-5").is_some());
    assert!(rt.state.take_commands().is_empty());
}

#[test]
fn arrow_tip_tracks_pointer_with_no_ghost_or_early_commit() {
    let mut rt = edit_runtime(vec![
        PreviewAnnotation::new(5, RectPx::new(60, 60, 201, 1)).with_geometry(
            PreviewGeometry::Arrow {
                start: (60, 60),
                end: (260, 60),
            },
        ),
    ]);
    rt.update(|s, tx| {
        tx.instant();
        s.set_preview_pixels([20, 25, 30, 255u8].repeat(640 * 400));
    });
    rt.frame(0.016);
    press_at(&mut rt, 220., 140.);
    rt.pointer_down(340., 140.);
    rt.pointer_move(140., 340.);
    rt.frame(0.016);
    let pixels = rt.capture_subtree_pixels("editor-pixel-grid").unwrap();
    let rgba = pixels.rgba();
    assert!(rgba[(60 * 640 + 210) * 4] < 60, "old shaft still visible");
    assert!(rgba[(210 * 640 + 60) * 4] > 180, "new shaft missing");
    assert!(rt.state.take_commands().is_empty());
    rt.pointer_up(140., 340.);
    rt.frame(0.016);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::EditArrow {
            id: 5,
            start: (60, 60),
            end: (60, 260)
        }]
    );
}

#[test]
fn multiline_draft_wraps_inside_crop_and_commits_in_crop_coordinates() {
    let mut rt = crop_runtime();
    click_editor(&mut rt, "editor-tool-text");
    press_at(&mut rt, 560., 310.);
    rt.update(|s, _| s.draft = rune::TextEdit::new("很长的一段中文和没有空格的abcdefghijklmnop"));
    rt.frame(0.016);
    let crop = rt.state.crop.unwrap();
    let fitted = rt.state.fitted_draft().unwrap();
    assert!(fitted.height > 50);
    assert!(fitted.x + fitted.width as i32 <= crop.x + crop.width as i32);
    assert!(fitted.y + fitted.height as i32 <= crop.y + crop.height as i32);
    key(&mut rt.state, Key::Enter, false);
    assert!(
        matches!(rt.state.take_commands().as_slice(),[EditorCommand::CommitDraft(d)]
        if d.crop==Some(crop) && d.rect==RectPx::new(fitted.x-crop.x,fitted.y-crop.y,fitted.width,fitted.height))
    );
}

#[test]
fn offline_copy_only_finishes_on_clipboard_ack() {
    for denied in [true, false] {
        let board = rune::clipboard::memory();
        if denied {
            board.fail_writes(Some("busy"));
        }
        let mut s = EditorSnapshot::new(640, 240, Revision::new(2));
        s.set_screenshot_available(true);
        s.set_original(Revision::new(2), "识别结果");
        s.correction.text = "修正文字".into();
        let mut rt = rune::Runtime::new(
            s,
            editor_overlay_view,
            (900., 680.),
            rune::Env::new(false, 1.),
        );
        rt.use_clipboard(&board);
        rt.frame(0.);
        click_editor(&mut rt, "copy-language");
        rt.frame(0.016);
        if denied {
            assert!(rt.state.take_commands().is_empty());
            assert!(rt.state.status().contains("未复制"));
        } else {
            assert_eq!(board.content().unwrap().text(), "修正文字");
            assert_eq!(rt.state.take_commands(), [EditorCommand::FinishOcrCopy]);
        }
    }
}

#[test]
fn pick_through_a_rectangle_and_edit_text_in_place() {
    let rect = RectPx::new(60, 60, 160, 48);
    let mut rt = edit_runtime(vec![
        PreviewAnnotation::text(1, rect).with_geometry(PreviewGeometry::Text("原标注".into())),
        PreviewAnnotation::new(2, RectPx::new(30, 30, 260, 140)),
    ]);
    assert!(rt.find("editor-tool-select").is_none());
    click_editor(&mut rt, "editor-tool-brush");
    rt.state.take_commands();
    press_at(&mut rt, 180., 160.);
    assert_eq!(rt.state.tool(), EditorTool::Text);
    assert_eq!(rt.state.selected_mark, Some(1));
    assert!(rt.state.draft_rect.is_none());
    press_at(&mut rt, 180., 160.);
    assert_eq!(rt.state.draft.text, "原标注");
    assert!(rt.state.take_commands().is_empty());
    rt.state.draft.text = "修正".into();
    let fitted = rt.state.fitted_draft().unwrap();
    assert!(fitted.width < rect.width);
    assert_eq!((fitted.x, fitted.y), (rect.x, rect.y));
    key(&mut rt.state, Key::Enter, false);
    assert!(
        matches!(rt.state.take_commands().as_slice(),[EditorCommand::CommitDraft(d)] if d.mark==Some(1) && d.rect==fitted && d.text=="修正" && d.style==AnnotationStyle::default())
    );
}

#[test]
fn editing_text_escape_restores_the_original_and_unchanged_save_does_not_wait() {
    let mut rt = edit_runtime(vec![
        PreviewAnnotation::text(3, RectPx::new(60, 60, 160, 48))
            .with_geometry(PreviewGeometry::Text("原文".into())),
    ]);
    for _ in 0..2 {
        press_at(&mut rt, 180., 160.);
    }
    rt.state.draft.text = "更改".into();
    rt.state.apply_style_selection(AnnotationStyle {
        font_family: Some("Arial"),
        ..Default::default()
    });
    key(&mut rt.state, Key::Escape, false);
    assert_eq!(rt.state.annotation_style(), AnnotationStyle::default());
    assert!(rt.state.take_commands().is_empty());
    assert_eq!(
        rt.state.preview_annotations[0].geometry,
        PreviewGeometry::Text("原文".into())
    );
    rt.update(|s, tx| {
        s.start_text(s.selection, tx);
        s.editing_text = Some(3);
        s.draft = rune::TextEdit::new("原文");
    });
    rt.frame(0.016);
    click_editor(&mut rt, "editor-submit-png");
    assert!(rt.state.save_dialog.is_some() && rt.state.pending_draft.is_none());
    assert!(rt.state.take_commands().is_empty());
}

#[test]
fn ellipse_and_freehand_pick_only_visible_strokes_and_switch_tools() {
    let mut rt = edit_runtime(vec![
        PreviewAnnotation::new(1, RectPx::new(60, 60, 160, 100))
            .with_geometry(PreviewGeometry::Ellipse),
        PreviewAnnotation::new(2, RectPx::new(60, 60, 161, 101)).with_geometry(
            PreviewGeometry::Brush(vec![(60, 60), (220, 60), (220, 160)]),
        ),
    ]);
    press_at(&mut rt, 220., 190.);
    assert!(rt.state.selected_mark.is_none());
    press_at(&mut rt, 220., 239.);
    assert_eq!(rt.state.tool(), EditorTool::Ellipse);
    assert_eq!(rt.state.selected_mark, Some(1));
    // The right midpoint belongs to the selected ellipse even where the
    // brush crosses it. Pick the same brush farther down its vertical stroke.
    rt.pointer_move(300., 190.);
    rt.frame(0.016);
    assert_eq!(rt.cursor(), Cursor::ResizeEw);
    let pixels = rt.capture_subtree_pixels("editor-pixel-grid").unwrap();
    assert!(pixels.rgba()[(110 * 640 + 219) * 4 + 1] > 180);
    press_at(&mut rt, 300., 215.);
    assert_eq!(rt.state.tool(), EditorTool::Brush);
    assert_eq!(rt.state.selected_mark, Some(2));
    press_at(&mut rt, 220., 190.);
    assert_eq!(rt.state.selected_mark, None);
    assert!(rt.state.take_commands().is_empty());
}

#[test]
fn shape_midpoints_resize_only_their_edge_and_commit_once() {
    let original = RectPx::new(60, 60, 201, 101);
    for geometry in [PreviewGeometry::Rectangle, PreviewGeometry::Ellipse] {
        for (index, cursor, center, expected) in [
            (
                4,
                Cursor::ResizeNs,
                (240.5, 141.5),
                RectPx::new(60, 72, 201, 89),
            ),
            (
                5,
                Cursor::ResizeEw,
                (339.5, 190.5),
                RectPx::new(60, 60, 224, 101),
            ),
            (
                6,
                Cursor::ResizeNs,
                (240.5, 239.5),
                RectPx::new(60, 60, 201, 113),
            ),
            (
                7,
                Cursor::ResizeEw,
                (141.5, 190.5),
                RectPx::new(83, 60, 178, 101),
            ),
        ] {
            let mut rt = edit_runtime(vec![
                PreviewAnnotation::new(8, original).with_geometry(geometry.clone()),
            ]);
            let (x, y) = center;
            // An unselected outline still moves the whole mark. Its new grips
            // only intercept a press once the selection box is visible.
            rt.pointer_move(x, y);
            rt.frame(0.016);
            assert_eq!(rt.cursor(), Cursor::Move);
            press_at(&mut rt, x, y);
            for i in 0..8 {
                assert!(rt.find(&format!("selected-shape-handle-{i}")).is_some());
            }
            let (hx, hy) = rt.find(&format!("selected-shape-handle-{index}")).unwrap();
            assert!((hx - x).abs() < 1. && (hy - y).abs() < 1.);
            rt.pointer_move(hx, hy);
            rt.frame(0.016);
            assert_eq!(rt.cursor(), cursor);
            rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods {
                shift: true,
                ..Default::default()
            }));
            rt.pointer_down(hx, hy);
            rt.pointer_move(hx + 23., hy + 12.);
            rt.frame(0.016);
            assert_eq!(rt.state.selection(), expected);
            assert_eq!(rt.cursor(), cursor);
            assert!(rt.state.take_commands().is_empty());
            rt.pointer_up(hx + 23., hy + 12.);
            rt.frame(0.016);
            assert_eq!(
                rt.state.take_commands(),
                [EditorCommand::ResizeAnnotation(8, expected)]
            );
        }
    }
}

#[test]
fn rectangle_drag_commits_once_and_keyboard_uses_physical_pixels() {
    let r = RectPx::new(60, 60, 160, 90);
    let mut rt = edit_runtime(vec![PreviewAnnotation::new(7, r)]);
    rt.pointer_move(200., 140.);
    rt.frame(0.016);
    assert_eq!(rt.cursor(), Cursor::Move);
    rt.pointer_down(200., 140.);
    for i in 1..=3 {
        rt.pointer_move(200. + i as f32 * 10., 140.);
        rt.frame(0.016);
        assert!(rt.state.take_commands().is_empty());
    }
    rt.pointer_up(230., 140.);
    rt.frame(0.016);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::MoveAnnotation(7, 90, 60)]
    );
    assert_eq!(rt.state.tool(), EditorTool::Rectangle);
    key(&mut rt.state, Key::Down, true);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::MoveAnnotation(7, 90, 70)]
    );
    let mut rt = edit_runtime(vec![PreviewAnnotation::new(7, r)]);
    rt.pointer_move(300., 230.);
    rt.frame(0.016);
    assert_eq!(rt.cursor(), Cursor::ResizeNwse);
    rt.pointer_down(300., 230.);
    rt.pointer_move(330., 240.);
    rt.pointer_up(330., 240.);
    rt.frame(0.016);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::ResizeAnnotation(
            7,
            RectPx::new(60, 60, 190, 100)
        )]
    );
}

#[test]
fn arrow_endpoints_move_independently_and_snap_diagonally() {
    let mut rt = edit_runtime(vec![
        PreviewAnnotation::new(4, RectPx::new(40, 40, 161, 161)).with_geometry(
            PreviewGeometry::Arrow {
                start: (40, 40),
                end: (200, 200),
            },
        ),
    ]);
    press_at(&mut rt, 120., 270.);
    assert_eq!(rt.state.selected_mark, None);
    press_at(&mut rt, 200., 200.);
    assert_eq!(rt.state.tool(), EditorTool::Arrow);
    for idx in 0..=1 {
        assert!(rt.find(&format!("selected-arrow-handle-{idx}")).is_some());
    }
    rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods {
        shift: true,
        ..Default::default()
    }));
    rt.pointer_down(280., 280.);
    rt.pointer_move(310., 260.);
    rt.pointer_up(310., 260.);
    rt.frame(0.016);
    assert!(
        matches!(rt.state.take_commands().as_slice(),[EditorCommand::EditArrow{id:4,start:(40,40),end:(x,y)}] if x==y && *x>200)
    );
}

#[test]
fn shift_constrains_first_ellipse_and_subsequent_rectangle() {
    let mut rt = crop_runtime();
    click_editor(&mut rt, "editor-tool-ellipse");
    rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods {
        shift: true,
        ..Default::default()
    }));
    rt.pointer_down(200., 150.);
    rt.pointer_move(258., 233.);
    rt.pointer_up(258., 233.);
    rt.frame(0.016);
    assert!(
        matches!(rt.state.take_commands().as_slice(),[EditorCommand::CommitSelection{next:PostSelectAction::ApplyAnnotation{tool:EditorTool::Ellipse,rect},..}] if rect.width==rect.height && rect.width>100)
    );
    let mut rt = edit_runtime(vec![]);
    click_editor(&mut rt, "editor-tool-rectangle");
    rt.state.take_commands();
    rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods {
        shift: true,
        ..Default::default()
    }));
    rt.pointer_down(240., 220.);
    rt.pointer_move(114., 160.);
    rt.pointer_up(114., 160.);
    rt.frame(0.016);
    assert!(
        matches!(rt.state.take_commands().as_slice(),[EditorCommand::ApplyAnnotation{tool:EditorTool::Rectangle,rect}] if rect.width==rect.height && rect.width>100)
    );
}

pub(super) fn crop_runtime() -> rune::Runtime<EditorSnapshot> {
    let mut s = EditorSnapshot::new(1800, 1360, Revision::new(3));
    s.set_screenshot_available(true);
    s.selecting = true;
    s.crop = Some(RectPx::new(200, 200, 1040, 480));
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 2.),
    );
    rt.frame(0.);
    rt
}

pub(super) fn click_editor(rt: &mut rune::Runtime<EditorSnapshot>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
}

#[test]
fn crop_hover_matches_drag_direction_at_double_scale() {
    let mut rt = crop_runtime();
    for (i, expected) in [
        Cursor::ResizeNwse,
        Cursor::ResizeNs,
        Cursor::ResizeNesw,
        Cursor::ResizeEw,
        Cursor::ResizeNwse,
        Cursor::ResizeNs,
        Cursor::ResizeNesw,
        Cursor::ResizeEw,
    ]
    .into_iter()
    .enumerate()
    {
        let (x, y) = rt.find(&format!("crop-grip-{i}")).unwrap();
        rt.pointer_move(x + 5., y);
        rt.frame(0.016);
        assert_eq!(rt.cursor(), expected, "grip {i}");
    }
    rt.pointer_move(300., 220.);
    rt.frame(0.016);
    assert_eq!(rt.cursor(), Cursor::Move);
    rt.pointer_down(100., 100.);
    rt.pointer_move(260., 210.);
    rt.frame(0.016);
    assert_eq!(rt.cursor(), Cursor::ResizeNwse);
    rt.pointer_up(260., 210.);
    rt.pointer_move(50., 50.);
    rt.frame(0.016);
    assert_eq!(rt.cursor(), Cursor::Crosshair);
}

#[test]
fn toolbar_help_is_delayed_and_names_tools_and_shortcuts() {
    let mut rt = crop_runtime();
    for (id, expected) in [
        ("editor-tool-arrow", "箭头"),
        ("editor-submit-png", "Ctrl+S"),
    ] {
        let (x, y) = rt.find(id).unwrap();
        rt.pointer_move(x, y);
        if id == "editor-tool-arrow" {
            assert!(rt.help_tooltip().is_none());
        }
        for _ in 0..40 {
            rt.frame(0.016);
        }
        let (label, _) = rt.help_tooltip().expect("visible help");
        assert!(label.contains(expected), "{label}");
    }
    rt.pointer_move(30., 30.);
    rt.frame(0.016);
    assert!(rt.help_tooltip().is_none());
}

#[test]
fn font_menu_updates_text_without_committing_a_draft() {
    let mut rt = crop_runtime();
    click_editor(&mut rt, "editor-tool-text");
    rt.update(|s, tx| {
        s.start_text(RectPx::new(250, 250, 300, 60), tx);
        s.draft = rune::TextEdit::new("测试 ABC");
    });
    rt.frame(0.016);
    click_editor(&mut rt, "editor-font");
    assert!(rt.find("editor-font-search").is_some());
    click_editor(&mut rt, "editor-font-option-1");
    assert!(rt.state.font_query.is_none());
    assert!(rt.state.annotation_style().font_family.is_some());
    assert_eq!(rt.state.draft.text, "测试 ABC");
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::SetAnnotationStyle(
            rt.state.annotation_style()
        )]
    );
}

#[test]
fn existing_text_can_switch_back_to_default_font_without_changing_other_marks() {
    let mut s = EditorSnapshot::new(440, 250, Revision::new(5));
    s.set_screenshot_available(true);
    let style = AnnotationStyle {
        font_family: Some("Arial"),
        ..Default::default()
    };
    s.set_annotation_style(style);
    s.set_preview_annotations(vec![
        PreviewAnnotation::text(10, RectPx::new(20, 20, 120, 48)).with_style(style),
        PreviewAnnotation::text(11, RectPx::new(20, 80, 120, 48)).with_style(style),
    ]);
    s.selected_mark = Some(11);
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    click_editor(&mut rt, "editor-font");
    click_editor(&mut rt, "editor-font-option-0");
    assert_eq!(rt.state.preview_annotations()[0].style(), style);
    assert_eq!(
        rt.state.take_commands(),
        [EditorCommand::UpdateAnnotationStyle {
            id: 11,
            style: AnnotationStyle::default()
        }]
    );
}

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
    let fitted = s.fitted_draft().unwrap();
    assert!(fitted.width > rect.width && fitted.height > rect.height);
    key(&mut s, Key::Enter, false);
    let commands = s.take_commands();
    let [EditorCommand::CommitDraft(d)] = commands.as_slice() else {
        panic!("missing text edit")
    };
    assert!(d.mark.is_none() && d.rect == fitted && d.text == "文字");
    let mut next = EditorSnapshot::new(100, 50, s.revision().next());
    next.set_screenshot_available(true);
    next.draft_receipt = Some(DraftReceipt {
        token: d.token,
        committed: Some(next.revision()),
    });
    s.apply_worker_snapshot(next, &mut Tx::default());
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
    let mosaic = RedactionMode::Mosaic(fb_core::MosaicSize::Medium);
    click_editor(&mut rt, "editor-redaction-mosaic");
    assert_eq!(rt.state.redaction_mode(), mosaic);
    assert_eq!(
        rt.state.take_commands(),
        vec![EditorCommand::SetRedactionMode(mosaic)]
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
