use super::*;
use crate::editor::{build_editor_snapshot, handle_editor_command};
use fb_ui::{EditorCommand, EditorTool, PostSelectAction};

#[test]
fn continuous_identical_browser_paints_allow_automatic_scroll_handoff() {
    let frame = DesktopFrame::new(
        160,
        140,
        vec![255; 160 * 140 * 4],
        MonoTime::from_millis(0),
        1,
        FrameStatus::Ready,
    );
    let mut s = ScrollSession::new(None, ScrollStitch::new(frame.clone()).unwrap());
    s.preview.automatic = true;
    let start = Instant::now();
    s.manual_until = Some(start + Duration::from_millis(120));
    for ms in (0..=240).step_by(40) {
        if !s.watching_manual() {
            break;
        }
        assert!(!s.drain_manual(Some(frame.clone()), start + Duration::from_millis(ms)));
    }
    assert!(s.preview.automatic && !s.watching_manual() && !s.stitch.has_scroll());
}

#[test]
fn browser_viewport_uses_center_window_even_with_an_island_at_the_top_and_taskbar_below() {
    let screen = RectPx::new(0, 0, 3840, 2160);
    let browser = RectPx::new(0, 0, 3840, 2088);
    let island = RectPx::new(1600, 0, 640, 73);
    let taskbar = RectPx::new(0, 2088, 3840, 72);
    let tip = RectPx::new(2080, 414, 360, 35);
    let bounds = [island, taskbar, tip, browser];
    assert_eq!(scroll_region(screen, bounds.into_iter()), Ok((3, browser)));
    let lower = RectPx::new(0, 360, 1920, 720);
    let edge = [
        RectPx::new(0, 1008, 1920, 72),
        RectPx::new(0, 0, 1920, 1008),
    ];
    assert_eq!(
        scroll_region(lower, edge.into_iter()),
        Ok((1, RectPx::new(0, 360, 1920, 648)))
    );
    let body = RectPx::new(800, 237, 1570, 1460);
    assert_eq!(scroll_region(body, bounds.into_iter()), Ok((3, body)));
    let front = RectPx::new(900, 500, 940, 810);
    assert!(scroll_region(body, [front, browser].into_iter()).is_err());
    let full = RectPx::new(0, 0, 1200, 800);
    let obstruction = RectPx::new(0, 0, 590, 800);
    assert!(scroll_region(full, [obstruction, full].into_iter()).is_err());
    assert!(
        scroll_region(
            full,
            [
                RectPx::new(0, 0, 90, 800),
                RectPx::new(1110, 0, 90, 800),
                full
            ]
            .into_iter()
        )
        .is_err()
    );
    assert!(scroll_region(body, [island, tip].into_iter()).is_err());
    assert!(scroll_region(RectPx::new(0, 0, 1, 1), bounds.into_iter()).is_err());
}

#[test]
fn handoff_reads_deadline_frame_and_never_inverts_a_queued_step() {
    let page = |start: usize| {
        let pixels = (start..start + 120)
            .flat_map(|y| (0..40).flat_map(move |_| [y as u8, 0, 0, 255]))
            .collect();
        DesktopFrame::new(
            40,
            120,
            pixels,
            MonoTime::from_millis(1),
            1,
            FrameStatus::Ready,
        )
    };
    let start = Instant::now();
    let t = |ms| start + Duration::from_millis(ms);
    for conflict in [false, true] {
        let mut session = ScrollSession::new(None, ScrollStitch::new(page(40)).unwrap());
        session.queued = 1;
        session.queued_upward = !conflict;
        session.manual_until = Some(t(120));
        for ms in [0, 40, 80] {
            assert!(session.watching_manual());
            assert!(!session.drain_manual(None, t(ms)));
        }
        assert!(session.watching_manual());
        assert!(!session.drain_manual(Some(page(0)), t(120)));
        assert!(session.watching_manual());
        assert!(session.drain_manual(None, t(200)));
        assert!(session.preview.upward);
        assert_eq!(session.stitch.image().height, 160);
        assert_eq!(session.queued, if conflict { 0 } else { 1 });
        assert!(!session.drain_manual(None, t(240)));
        assert_eq!(session.watching_manual(), conflict);
    }
}

#[test]
fn ambiguous_passive_frame_cancels_queued_automatic_input_until_realigned() {
    let periodic = |start: usize| {
        let pixels = (start..start + 120)
            .flat_map(|y| (0..40).flat_map(move |_| [(y % 60) as u8, 0, 0, 255]))
            .collect();
        DesktopFrame::new(
            40,
            120,
            pixels,
            MonoTime::from_millis(1),
            1,
            FrameStatus::Ready,
        )
    };
    let mut session = ScrollSession::new(None, ScrollStitch::new(periodic(0)).unwrap());
    let now = Instant::now();
    session.preview.automatic = true;
    session.manual_until = Some(now);
    session.queued = 2;
    let old = session.permit.clone();
    assert!(session.watching_manual());
    assert!(!session.drain_manual(Some(periodic(84)), now));
    assert!(session.drain_manual(None, now + Duration::from_millis(80)));
    assert!(!session.aligned && !session.preview.automatic && session.queued == 0);
    assert!(!old.load(Ordering::Acquire));
    let mut r = CaptureRuntime::default();
    r.scrolling = Some(session);
    assert!(
        r.scroll_action(ScrollAction::SetAutomatic(true))
            .contains("未能对齐")
    );
    assert!(
        r.scroll_action(ScrollAction::Step { upward: false })
            .contains("未能对齐")
    );
    let s = r.scrolling.as_mut().unwrap();
    assert!(!s.observe(Some(periodic(0)), now + Duration::from_millis(160)));
    assert!(s.observe(None, now + Duration::from_millis(240)));
    assert!(s.aligned && !s.preview.automatic && !s.stitch.has_scroll());
}

#[test]
fn manual_scroll_refreshes_pixels_even_when_removing_a_footer_offsets_growth() {
    let page = |dy: u8| {
        let pixels = (0..120u8)
            .flat_map(|y| {
                (0..80u8).flat_map(move |x| [x, if y < 96 { y + dy } else { 249 }, 126, 255])
            })
            .collect();
        DesktopFrame::new(
            80,
            120,
            pixels,
            MonoTime::from_millis(1),
            1,
            FrameStatus::Ready,
        )
    };
    let mut session = ScrollSession::new(None, ScrollStitch::new(page(0)).unwrap());
    let begin = Instant::now();
    for dy in [24, 48] {
        let now = begin + Duration::from_millis(dy as u64 * 10);
        assert!(!session.observe(Some(page(dy)), now));
        assert!(session.observe(None, now + Duration::from_millis(100)));
        assert_eq!(session.preview.crop.height, 144);
        assert!(session.input.is_none() && session.queued == 0);
    }
    let thumbnail = session.thumbnail();
    assert_eq!(thumbnail.rgba8[thumbnail.rgba8.len() - 3], 143);
}

#[test]
fn delayed_provider_cancellation_never_flips_the_requested_automatic_state() {
    for ack_first in [false, true] {
        let mut runtime = CaptureRuntime::default();
        runtime.begin_capture(Revision::new(1), true).unwrap();
        let mut session = ScrollSession::new(
            None,
            ScrollStitch::new(runtime.frozen_frame.as_ref().unwrap().clone()).unwrap(),
        );
        session.preview.automatic = true;
        let (tx, result) = mpsc::channel();
        session.input = Some(PendingInput {
            issued: Instant::now(),
            permit: session.permit.clone(),
            result,
        });
        session.permit.store(false, Ordering::Release);
        runtime.scrolling = Some(session);
        tx.send(None).unwrap();
        if ack_first {
            assert!(runtime.tick_scroll());
        }
        runtime.scroll_action(ScrollAction::SetAutomatic(false));
        assert!(!runtime.scrolling.as_ref().unwrap().preview.automatic);
        if !ack_first {
            runtime.scrolling.as_mut().unwrap().preview.automatic = true;
            assert!(runtime.tick_scroll());
            assert!(runtime.scrolling.as_ref().unwrap().preview.automatic);
        }
        assert!(runtime.scrolling.as_ref().unwrap().input.is_none());
    }
}

#[test]
fn programmatic_input_owns_the_viewport_until_the_last_frame_or_cancellation() {
    let mut r = CaptureRuntime::default();
    r.begin_capture(Revision::new(1), true).unwrap();
    let mut session = ScrollSession::new(
        None,
        ScrollStitch::new(r.frozen_frame.as_ref().unwrap().clone()).unwrap(),
    );
    assert!(!session.input_blocked());
    session.queued = 1;
    assert!(session.input_blocked());
    session.queued = 0;
    let (tx, result) = mpsc::channel();
    session.input = Some(PendingInput {
        issued: Instant::now(),
        permit: session.permit.clone(),
        result,
    });
    assert!(session.input_blocked());
    session.preview.automatic = true;
    session.pause("暂停");
    assert!(session.input_blocked());
    tx.send(None).unwrap();
    r.scrolling = Some(session);
    assert!(r.tick_scroll());
    let s = r.scrolling.as_mut().unwrap();
    assert!(!s.input_blocked());
    s.sent_at = Some(Instant::now());
    s.pause("等待最后一帧");
    assert!(s.input_blocked());
    s.sent_at = None;
    assert!(!s.input_blocked());
}

#[test]
fn pause_and_cancel_revoke_the_outstanding_control_query() {
    let mut r = CaptureRuntime::default();
    r.begin_capture(Revision::new(1), true).unwrap();
    let first = r.frozen_frame.as_ref().unwrap().clone();
    let mut s = ScrollSession::new(None, ScrollStitch::new(first).unwrap());
    let original = s.permit.clone();
    s.preview.automatic = true;
    s.queued = 3;
    r.scrolling = Some(s);
    r.scroll_action(ScrollAction::SetAutomatic(false));
    assert!(!original.load(Ordering::Acquire));
    let paused = r.scrolling.as_ref().unwrap();
    assert_eq!(paused.queued, 0);
    assert!(!paused.preview.automatic);
    let next = paused.permit.clone();
    r.cancel_editor();
    assert!(!next.load(Ordering::Acquire));
    assert!(r.frozen_frame.is_none() && r.scrolling.is_none());
}

#[test]
fn scroll_review_crop_number_and_export_use_only_the_selected_pixels() {
    let mut runtime = crate::startup();
    runtime
        .capture
        .begin_capture(Revision::new(2), true)
        .unwrap();
    let page = |dy: u8| {
        let pixels = (0..96u8)
            .flat_map(|y| {
                (0..160u8).flat_map(move |x| {
                    [x, if !(8..92).contains(&y) { y } else { y + dy }, 128, 255]
                })
            })
            .collect();
        DesktopFrame::new(
            160,
            96,
            pixels,
            MonoTime::from_millis(1),
            1,
            FrameStatus::Ready,
        )
    };
    let mut sc = ScrollSession::new(None, ScrollStitch::new(page(0)).unwrap());
    for dy in [32, 58] {
        let result = sc.stitch.append(&page(dy), false);
        assert!(sc.accept(result));
    }
    let crop = RectPx::new(0, 8, 160, 142);
    assert_eq!(sc.preview.crop, crop);
    runtime.capture.replace_frozen(sc.thumbnail());
    runtime.capture.scrolling = Some(sc);
    let step =
        |r: &mut crate::Runtime, action| handle_editor_command(r, EditorCommand::Scroll(action));
    step(&mut runtime, ScrollAction::ToggleCrop);
    assert_eq!(build_editor_snapshot(&runtime).extent(), (160, 154));
    step(&mut runtime, ScrollAction::ToggleCrop);
    assert_eq!(build_editor_snapshot(&runtime).extent(), (160, 142));
    assert!(handle_editor_command(&mut runtime, EditorCommand::CopyPng).contains("先完成"));
    step(&mut runtime, ScrollAction::Finish);
    let preview = build_editor_snapshot(&runtime);
    assert!(preview.long_image && preview.scrolling.is_none());
    assert_eq!(preview.crop_rect(), Some(crop));
    let adjusted = RectPx::new(1, 10, 158, 138);
    handle_editor_command(
        &mut runtime,
        EditorCommand::CommitSelection {
            rect: adjusted,
            next: PostSelectAction::ApplyAnnotation {
                tool: EditorTool::Number,
                rect: RectPx::new(30, 101, 32, 32),
            },
        },
    );
    let preview = build_editor_snapshot(&runtime);
    assert!(preview.long_image && !preview.selecting);
    assert_eq!(preview.preview_annotations().len(), 1);
    let confirmed = runtime
        .capture
        .confirmed_output(preview.revision())
        .unwrap();
    assert_eq!(confirmed.extent(), PixelExtent::new(158, 138));
    assert_eq!(&confirmed.rgba8()[..4], &[1, 10, 128, 255]);
    assert_eq!(
        &confirmed.rgba8()[confirmed.rgba8().len() - 4..],
        &[158, 147, 128, 255]
    );
    assert!(
        confirmed
            .rgba8()
            .as_chunks::<4>()
            .0
            .contains(&[255, 71, 65, 255])
    );
    let png = runtime.capture.submit_png(preview.revision()).unwrap();
    assert_eq!(&png[16..24], &[0, 0, 0, 158, 0, 0, 0, 138]);
    struct Clipboard(Vec<u8>);
    impl fb_image::ClipboardSink for Clipboard {
        fn set_png(&mut self, png: &[u8]) -> Result<(), fb_image::ClipboardError> {
            self.0.extend_from_slice(png);
            Ok(())
        }
    }
    let mut clipboard = Clipboard(Vec::new());
    fb_image::SubmissionProtocol::new(preview.revision())
        .copy_to_clipboard(&confirmed, &mut clipboard)
        .unwrap();
    let path = std::env::temp_dir().join(format!("floatbean-long-crop-{}.png", std::process::id()));
    let saved = runtime
        .capture
        .export_file(preview.revision(), &path)
        .unwrap();
    let bytes = std::fs::read(&saved).unwrap();
    std::fs::remove_file(saved).unwrap();
    assert!(bytes == clipboard.0 && bytes == png);
    runtime.capture.cancel_editor();
    assert!(runtime.capture.long_crop.is_none() && runtime.capture.scrolling.is_none());
}

#[test]
#[ignore = "requires a dedicated visible test app with a centered scroll area and UIA controls; never stores pixels"]
fn live_scroll_window_and_controls() {
    let pid: u32 = std::env::var("FLOATBEAN_TEST_SCROLL_PID")
        .expect("fixture process ID")
        .parse()
        .unwrap();
    let mut r = CaptureRuntime::with_windows_capture().unwrap();
    r.begin_capture(Revision::new(1), true).unwrap();
    let app = r
        .windows
        .iter()
        .filter(|w| w.belongs_to(pid))
        .max_by_key(|w| w.bounds.width * w.bounds.height)
        .expect("fixture on the pointer monitor");
    let b = app.bounds;
    let elements = app.controls();
    println!("window {b:?}, {} UIA elements", elements.len());
    assert!(
        elements
            .iter()
            .any(|r| r.rect.width < b.width && r.rect.height < b.height / 4)
    );
    let crop = RectPx::new(b.x + 30, b.y + 50, b.width - 85, b.height - 75);
    let (index, selected) = scroll_region(crop, r.windows.iter().map(|w| w.bounds)).unwrap();
    assert_eq!(selected, crop);
    assert!(r.windows[index].belongs_to(pid));
    let desktop = r.frozen_frame.as_ref().unwrap();
    let desktop_col = |dy: i32| {
        let i = (((crop.y + dy) as u32 * desktop.width + crop.x as u32) * 4) as usize;
        &desktop.rgba8[i..i + 4]
    };
    println!(
        "fixture rendered on desktop: {}",
        (0..crop.height as i32).any(|dy| desktop_col(dy) != desktop_col(0))
    );
    let status = r.scroll_action(ScrollAction::Start(crop));
    assert!(r.scrolling.is_some(), "{status}");
    let pixels = &r.scrolling.as_ref().unwrap().stitch.image().rgba8;
    assert!(
        pixels.as_chunks::<4>().0.iter().any(|p| p != &pixels[..4]),
        "fixture not rendered; black={}, transparent={}",
        pixels[..3] == [0; 3],
        pixels[3] == 0
    );
    for action in [
        ScrollAction::Step { upward: false },
        ScrollAction::SetAutomatic(true),
    ] {
        r.scroll_action(action);
        // This source-only test has no Rune overlay. A real session receives
        // the acknowledgement from Rune after the input shield is visible.
        let ready = r.scrolling.as_ref().unwrap().shield_receipt().unwrap();
        assert!(!r.tick_scroll());
        assert!(r.scrolling.as_ref().unwrap().input.is_none());
        ready.store(true, Ordering::Release);
        let steps = if action == ScrollAction::SetAutomatic(true) {
            10
        } else {
            1
        };
        for _ in 0..steps {
            let before = r.scrolling.as_ref().unwrap().stitch.image().height;
            let start = Instant::now();
            while !r.tick_scroll() {
                assert!(start.elapsed() < Duration::from_secs(3));
                std::thread::sleep(Duration::from_millis(10));
            }
            let s = r.scrolling.as_ref().unwrap();
            let after = s.stitch.image().height;
            println!(
                "{action:?}: {before} -> {after}, preview {:?}, {}",
                s.preview.crop, s.preview.status
            );
            assert!(after > before);
        }
    }
    r.scroll_action(ScrollAction::Finish);
    let deadline = Instant::now() + Duration::from_secs(3);
    while r.scrolling.is_some() {
        assert!(Instant::now() < deadline);
        r.tick_scroll();
        std::thread::sleep(Duration::from_millis(10));
    }
    let selected = r.long_crop.unwrap();
    assert!(selected.height > crop.height);
    r.select(r.current_revision().unwrap(), selected).unwrap();
    let png = r.submit_png(r.current_revision().unwrap()).unwrap();
    assert_eq!(&png[20..24], &selected.height.to_be_bytes());
    r.cancel_editor();
}
