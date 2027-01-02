use std::sync::{atomic::AtomicBool, mpsc};
use std::thread;

use super::tray::reopen_state;
use super::views::desktop_view;
use super::*;
use crate::sticker::StickerSource;

#[derive(Default)]
struct FakeHandler {
    fallback: Option<&'static str>,
    return_to_editing: bool,
    shortcut: Option<ShellAction>,
    actions: Vec<ShellAction>,
    editor_commands: Vec<EditorCommand>,
    polls: u32,
}

#[test]
fn unreadable_selection_opens_an_empty_manual_form() {
    let mut state = DesktopAppState::new(FakeHandler {
        fallback: Some("无法获取此区域，请手动输入或框选"),
        ..Default::default()
    });
    state.hide();
    state.panel.edit.text = "previous".into();
    state.enqueue(ShellAction::TranslateSelection);
    state.drain_commands();
    assert!(state.is_visible() && state.panel.open);
    assert!(state.panel.edit.text.is_empty());
    assert!(!state.selection_pending);
    assert!(state.panel.message.contains("手动输入"));
}

impl DesktopCommandHandler for FakeHandler {
    fn poll_shortcut(&mut self) -> Option<ShellAction> {
        self.shortcut.take()
    }

    fn take_selection_fallback(&mut self) -> Option<&'static str> {
        self.fallback.take()
    }
    fn has_unsaved_editor(&self) -> bool {
        self.return_to_editing
    }
    fn dispatch(&mut self, action: ShellAction) -> String {
        self.actions.push(action);
        format!("handled:{action:?}")
    }

    fn poll(&mut self) -> Option<String> {
        self.polls += 1;
        None
    }

    fn dispatch_editor(&mut self, command: EditorCommand) -> DesktopDispatch {
        self.editor_commands.push(command);
        DesktopDispatch {
            status: "编辑器已更新".to_owned(),
            committed: true,
        }
    }
}

#[test]
fn monitor_hover_obeys_both_deadlines_and_reentry_cancels_dismissal() {
    use crate::MonitorAction::Hover;
    let mut s = DesktopAppState::new(FakeHandler::default());
    let mut tx = Tx::default();
    let (_, handle) = rune::OverlayHandle::<IslandOverlayState>::pending();
    let mut surface =
        RuneIslandSurface::new(handle, IslandPlacement::new(1, RectPx::new(0, 0, 460, 92)));
    surface.show();
    s.attach_island(surface);
    let t = std::time::Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    s.monitor_event(1, Hover(true), t, &mut tx);
    for (ms, expanded) in [(99, false), (100, true)] {
        s.tick_islands(at(ms), &mut tx);
        assert_eq!(s.islands.windows[0].motion.expanded(), expanded);
    }
    s.monitor_event(1, Hover(false), at(120), &mut tx);
    s.monitor_event(1, Hover(true), at(269), &mut tx);
    s.tick_islands(at(270), &mut tx);
    assert!(s.islands.windows[0].motion.expanded());
    s.monitor_event(1, Hover(false), at(300), &mut tx);
    for (ms, expanded) in [(449, true), (450, false)] {
        s.tick_islands(at(ms), &mut tx);
        assert_eq!(s.islands.windows[0].motion.expanded(), expanded);
    }
}

#[test]
fn translation_card_can_switch_retry_pin_and_close_without_leaking_to_status() {
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.panel.receive(crate::TranslationReply {
        input: crate::TranslationInput {
            id: 0,
            text: "Hello".into(),
            target: fb_core::SelectionLanguage::Chinese,
        },
        output: Some("秘密译文".into()),
    });
    assert!(!state.panel.open);
    assert!(!state.status().contains("秘密译文"));
    state.panel.open = true;
    let mut rt = rune::Runtime::new(
        state,
        desktop_view::<FakeHandler>,
        (480., 320.),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    for key in [
        "card-copy",
        "card-pin",
        "card-close",
        "card-input",
        "card-output",
        "card-submit",
    ] {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        assert!(x < 480. && y < 320., "clipped {key}");
    }
    for key in ["card-direction", "card-close"] {
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert!(rt.state.panel.output().is_none());
    }
    assert!(rt.state.panel.edit.text.is_empty());
    assert!(!rt.state.panel.open);
}
#[test]
fn registered_hotkeys_are_recorded_instead_of_dispatched_only_while_listening() {
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.restore();
    let mut rt = rune::Runtime::new(
        state,
        desktop_view::<FakeHandler>,
        (480., 640.),
        rune::Env::new(false, 1.),
    );
    rt.on_key = Some(views::desktop_on_key);
    rt.window_focus(true);
    rt.frame(0.);
    let click = |rt: &mut rune::Runtime<DesktopAppState<FakeHandler>>, key| {
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    };
    let hotkey = |rt: &mut rune::Runtime<DesktopAppState<FakeHandler>>, action| {
        rt.update(move |s, tx| {
            s.handler.shortcut = Some(action);
            assert!(views::desktop_poll(s, 0., tx));
        });
        rt.frame(0.016);
    };
    click(&mut rt, "island-hotkeys");
    click(&mut rt, "island-shortcut-record-2");
    hotkey(&mut rt, ShellAction::CaptureRegion);
    assert!(rt.state.handler.actions.is_empty());
    assert!(rt.find("island-draft-2").is_some());
    rt.key(rune::Key::Enter.into());
    rt.frame(0.016);
    assert!(rt.find("island-error-2").is_some());
    hotkey(&mut rt, ShellAction::ToggleIsland);
    assert!(rt.state.handler.actions.is_empty());
    rt.key(rune::Key::Escape.into());
    rt.frame(0.016);
    assert!(rt.find("shortcut-list").is_some());
    assert!(rt.find("island-draft-2").is_none());
    click(&mut rt, "island-shortcut-record-2");
    rt.window_focus(false);
    rt.frame(0.016);
    assert!(rt.find("island-recording-2").is_none());
    hotkey(&mut rt, ShellAction::CaptureRegion);
    assert_eq!(rt.state.handler.actions, [ShellAction::CaptureRegion]);
}

#[test]
fn shell_reduces_queued_actions_through_the_handler() {
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.enqueue(ShellAction::ToggleIsland);
    assert!(state.drain_commands());
    assert_eq!(state.status(), "handled:ToggleIsland");
    assert_eq!(state.handler.actions, [ShellAction::ToggleIsland]);
    assert_eq!(state.handler.polls, 1);
}

#[test]
fn failed_dispatch_does_not_toggle_island_surface() {
    #[derive(Default)]
    struct Failing;
    impl DesktopCommandHandler for Failing {
        fn dispatch(&mut self, _action: ShellAction) -> String {
            "failed".to_owned()
        }
        fn dispatch_with_effect(&mut self, action: ShellAction) -> DesktopDispatch {
            DesktopDispatch {
                status: self.dispatch(action),
                committed: false,
            }
        }
        fn poll(&mut self) -> Option<String> {
            None
        }
    }
    let (_, handle) = rune::OverlayHandle::<IslandOverlayState>::pending();
    let mut state = DesktopAppState::new(Failing);
    state.attach_island(RuneIslandSurface::new(
        handle,
        IslandPlacement::new(1, RectPx::new(0, 0, 460, 92)),
    ));
    state.enqueue(ShellAction::ToggleIsland);
    state.drain_commands();
    assert!(!state.island_visible());
}

#[test]
fn tray_and_reopen_show_settings_without_a_launcher_or_status_page() {
    let mut rt = rune::Runtime::new(
        DesktopAppState::new(FakeHandler::default()),
        desktop_view::<FakeHandler>,
        (520., 660.),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.);
    assert!(!rt.state.is_visible());
    for token in [false, true] {
        rt.update(|s, tx| {
            if token {
                assert!(s.prepare_activation());
            } else {
                reopen_state(s);
            }
            tx.settle();
        });
        rt.frame(0.016);
        assert!(rt.state.is_visible() && rt.state.preferences.open);
        assert!(rt.find("settings-caption").is_some());
        assert!(rt.find("island-hotkeys").is_some());
        for old in [
            "open-editor",
            "open-preferences",
            "open-translation",
            "ticks",
            "status",
        ] {
            assert!(rt.find(old).is_none(), "unexpected {old}");
        }
        let (x, y) = rt.find("island-settings-close").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert!(!rt.state.is_visible() && !rt.state.preferences.open);
        assert!(!rt.state.take_quit_requested());
    }
}

#[test]
fn system_close_drops_main_window_restore_intent_and_private_translation() {
    for translation in [false, true] {
        let mut s = DesktopAppState::new(FakeHandler::default());
        if translation {
            s.view_result();
            s.panel.edit.text = "private".into();
        } else {
            s.restore();
        }
        assert!(s.is_visible());
        assert!(matches!(
            views::desktop_on_close(&mut s, &mut Tx::default()),
            rune::CloseResponse::Defer
        ));
        assert!(!s.is_visible() && !s.has_main_content() && !s.take_quit_requested());
        assert!(s.panel.edit.text.is_empty());
        for visible in [false, true] {
            s.apply_surface_request(DesktopSurfaceRequest {
                capture: fb_core::CaptureId::new(1),
                surface: DesktopSurface::MainWindow,
                visible,
                reply: mpsc::sync_channel(1).0,
            });
        }
        assert!(!s.is_visible());
    }
}

#[test]
fn a_hidden_host_does_not_get_reopened_by_a_late_capture_restore() {
    let mut s = DesktopAppState::new(FakeHandler::default());
    let bridge = DesktopSurfaceBridge::new();
    *bridge.main_visible.lock().unwrap() = Some(Arc::new(|| false));
    s.attach_surface_bridge(bridge);
    s.restore();
    for visible in [false, true] {
        s.apply_surface_request(DesktopSurfaceRequest {
            capture: fb_core::CaptureId::new(1),
            surface: DesktopSurface::MainWindow,
            visible,
            reply: mpsc::sync_channel(1).0,
        });
    }
    assert!(!s.is_visible());
}

#[test]
fn editor_result_temporarily_borrows_the_settings_window() {
    // Include settings that were already hidden and settings intentionally
    // left on screen by the capture preference.
    for (settings_open, on_screen, include) in [
        (false, false, false),
        (true, false, false),
        (true, true, false),
        (true, true, true),
    ] {
        let mut s = DesktopAppState::new(FakeHandler::default());
        if settings_open {
            s.restore();
        }
        let bridge = DesktopSurfaceBridge::new();
        *bridge.main_visible.lock().unwrap() = Some(Arc::new(move || on_screen));
        s.attach_surface_bridge(bridge);
        s.preferences.value.capture.hide_windows_during_capture = !include;
        let main = |visible| DesktopSurfaceRequest {
            capture: fb_core::CaptureId::new(2),
            surface: DesktopSurface::MainWindow,
            visible,
            reply: mpsc::sync_channel(1).0,
        };
        s.apply_surface_request(main(false));
        let mut snap = EditorSnapshot::new(1, 1, fb_core::Revision::new(1));
        snap.set_screenshot_available(true);
        snap.set_original(fb_core::Revision::new(1), "Hello");
        s.attach_editor(RuneEditorSurface::new(
            rune::OverlayHandle::pending().1,
            snap,
        ));
        s.show_editor();
        s.apply_surface_request(main(true));
        s.editor_snapshot()
            .unwrap()
            .queue_command(EditorCommand::OpenResult("Hello".into()));
        s.drain_commands();
        assert!(s.is_visible() && s.panel.open && !views::showing_preferences(&s));
        assert!(views::desktop_on_key(
            &mut s,
            &rune::Key::Escape.into(),
            &mut Tx::default()
        ));
        assert!(!s.is_visible() && !s.panel.open && s.editor_visible());
        s.close_editor();
        assert_eq!(s.is_visible(), on_screen);
        assert_eq!(views::showing_preferences(&s), on_screen);
    }
}

#[test]
fn capture_failure_back_and_escape_return_only_to_the_original_view() {
    for previous in [None, Some("island-settings"), Some("translation-panel")] {
        for keyboard in [false, true] {
            let mut s = DesktopAppState::new(FakeHandler::default());
            match previous {
                Some("island-settings") => s.restore(),
                Some(_) => s.view_result(),
                None => {}
            }
            s.report_capture_failure(CaptureFailure {
                action: ShellAction::CaptureRegion,
                message: "截图超时".into(),
            });
            let mut rt = rune::Runtime::new(
                s,
                desktop_view::<FakeHandler>,
                (520., 660.),
                rune::Env::new(false, 1.),
            );
            rt.on_key = Some(views::desktop_on_key);
            rt.frame(0.);
            let (x, y) = rt.find("capture-dismiss").unwrap();
            if keyboard {
                rt.key(rune::Key::Escape.into());
            } else {
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
            }
            rt.frame(0.016);
            assert!(rt.state.capture_failure.is_none());
            assert_eq!(rt.state.is_visible(), previous.is_some());
            if let Some(key) = previous {
                assert!(rt.find(key).is_some(), "missing {key}");
            }
            assert!(rt.find("open-editor").is_none());
        }
    }
}

#[test]
fn desktop_bridge_waits_for_presentation_and_keeps_a_committed_copy_across_capture() {
    struct Image;
    impl StickerSource for Image {
        fn extent(&self) -> (u32, u32) {
            (1, 1)
        }
        fn rgba(&self) -> &[u8] {
            &[1, 2, 3, 255]
        }
        fn export(&self, _: Option<std::path::PathBuf>, _: bool, _: Arc<AtomicBool>) -> String {
            unreachable!()
        }
    }
    let bridge = DesktopSurfaceBridge::new();
    let (signal, wake) = mpsc::channel();
    bridge.set_waker(Arc::new(move || {
        let _ = signal.send(());
    }));
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.stickers = Board::new(vec![rune::OverlayHandle::pending().1]);
    state.attach_surface_bridge(bridge.clone());
    let worker = bridge.clone();
    let join = thread::spawn(move || {
        worker.present_sticker(Arc::new(Image), Arc::new(AtomicBool::new(true)))
    });
    wake.recv_timeout(Duration::from_secs(2)).unwrap();
    state.drain_commands();
    assert!(!join.is_finished());
    assert!(state.stickers.export(1, None, false).is_none());
    bridge.sticker_event(Event::Presented(1, true));
    state.drain_commands();
    assert_eq!(join.join().unwrap(), Some(1));
    assert!(state.stickers.export(1, None, false).is_some());
    state.session_changed(false);
    state.session_changed(true);
    state.stickers.resume_after_capture();
    assert!(state.stickers.export(1, None, false).is_none());
    state.stickers.restore();
    assert!(state.stickers.export(1, None, false).is_some());
    bridge.sticker_event(Event::Close(1));
    state.drain_commands();
    assert_eq!(state.stickers.count(), 0);
}

#[test]
fn lock_drops_private_ui_and_unlock_requires_explicit_restore() {
    let (_, handle) = rune::OverlayHandle::<EditorSnapshot>::pending();
    let mut state = DesktopAppState::new(FakeHandler::default());
    let mut snapshot = EditorSnapshot::new(1, 1, fb_core::Revision::new(2));
    snapshot.set_screenshot_available(true);
    snapshot.set_preview_pixels(vec![10, 20, 30, 255]);
    snapshot.set_translation("private");
    state.attach_editor(RuneEditorSurface::new(handle, snapshot));
    state.show_editor();
    state.session_changed(false);
    assert!(!state.editor_visible());
    assert!(state.editor_snapshot().unwrap().preview_pixels().is_empty());
    state.session_changed(true);
    assert!(!state.editor_visible());
    assert!(state.editor_snapshot().unwrap().translation().is_none());
}

#[test]
fn capture_hides_settings_immediately_unless_explicitly_included() {
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.restore();
    let bridge = DesktopSurfaceBridge::new();
    state.attach_surface_bridge(bridge.clone());
    let (wake, ready) = mpsc::channel();
    bridge.set_waker(Arc::new(move || wake.send(()).unwrap()));
    let (send, events) = mpsc::channel();
    let native_visible = Arc::new(AtomicBool::new(true));
    let probe = native_visible.clone();
    *bridge.main_visible.lock().unwrap() = Some(Arc::new(move || {
        probe.load(std::sync::atomic::Ordering::Acquire)
    }));
    let event = |name| -> DesktopWake {
        let send = send.clone();
        let visible = native_visible.clone();
        Arc::new(move || {
            visible.store(name == "show", std::sync::atomic::Ordering::Release);
            send.send(name).unwrap();
        })
    };
    state.set_hide_callback(event("hide"));
    state.capture_hide_callback = Some(event("hide_now"));
    state.set_show_callback(event("show"));
    let request = |state: &mut DesktopAppState<FakeHandler>, surface, visible| {
        let worker = bridge.clone();
        let handle = thread::spawn(move || worker.request(surface, visible));
        ready.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(state.drain_surface_requests());
        handle.join().unwrap().unwrap();
    };

    request(&mut state, DesktopSurface::MainWindow, false);
    assert_eq!(events.try_recv().unwrap(), "hide_now");
    assert!(!state.is_visible());
    request(&mut state, DesktopSurface::MainWindow, true);
    assert_eq!(events.try_recv().unwrap(), "show");
    assert!(state.is_visible() && state.preferences.open);

    state.preferences.value.capture.hide_windows_during_capture = false;
    request(&mut state, DesktopSurface::MainWindow, false);
    request(&mut state, DesktopSurface::Island, false);
    assert!(state.is_visible());
    request(&mut state, DesktopSurface::Island, true);
    request(&mut state, DesktopSurface::MainWindow, true);
    assert!(events.try_recv().is_err());
    assert!(state.hidden.is_empty());

    // Other views sharing the same window must still be excluded.
    state.confirm = Some(DesktopConfirm::ExitStickers { count: 1 });
    request(&mut state, DesktopSurface::MainWindow, false);
    assert_eq!(events.try_recv().unwrap(), "hide_now");
    request(&mut state, DesktopSurface::MainWindow, true);
    assert_eq!(events.try_recv().unwrap(), "show");
    state.hide();
    assert_eq!(events.try_recv().unwrap(), "hide");
}

#[test]
fn only_the_owning_capture_can_restore_a_previously_visible_surface() {
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.restore();
    let request = |id, visible| DesktopSurfaceRequest {
        capture: fb_core::CaptureId::new(id),
        surface: DesktopSurface::MainWindow,
        visible,
        reply: mpsc::sync_channel(1).0,
    };
    state.apply_surface_request(request(2, false));
    state.apply_surface_request(request(1, true));
    assert!(!state.is_visible());
    state.apply_surface_request(request(2, true));
    assert!(state.is_visible());
    state.hide();
    state.apply_surface_request(request(3, false));
    state.apply_surface_request(request(3, true));
    assert!(!state.is_visible());
    state.restore();
    state.apply_surface_request(request(4, false));
    state.session_changed(false);
    state.session_changed(true);
    state.apply_surface_request(request(4, true));
    assert!(
        !state.is_visible(),
        "late restore must respect session lock"
    );
}

#[test]
fn declining_discard_preserves_the_editor_and_does_not_send_cancel() {
    let (_, handle) = rune::OverlayHandle::<EditorSnapshot>::pending();
    let mut state = DesktopAppState::new(FakeHandler {
        return_to_editing: true,
        ..Default::default()
    });
    let mut snapshot = EditorSnapshot::new(1, 1, fb_core::Revision::new(2));
    snapshot.set_screenshot_available(true);
    snapshot.set_preview_pixels(vec![1, 2, 3, 255]);
    state.attach_editor(RuneEditorSurface::new(handle, snapshot));
    state.show_editor();
    state.close_editor();
    assert!(state.editor_visible());
    assert_eq!(
        state.editor_snapshot().unwrap().discard_prompt(),
        Some(crate::DiscardPrompt::CloseEditor)
    );
    assert_eq!(
        state.editor_snapshot().unwrap().preview_pixels(),
        &[1, 2, 3, 255]
    );
    assert!(state.handler.editor_commands.is_empty());

    // Confirming via the self-drawn dialog closes the editor and dispatches Cancel.
    state
        .editor_snapshot()
        .unwrap()
        .queue_command(EditorCommand::ConfirmDiscard { exit: false });
    state.drain_commands();
    assert!(!state.editor_visible());
    assert_eq!(state.handler.editor_commands, [EditorCommand::Cancel]);
}

#[test]
fn cancel_drops_the_ui_copy_of_pixels_and_private_text() {
    let (_, handle) = rune::OverlayHandle::<EditorSnapshot>::pending();
    let mut state = DesktopAppState::new(FakeHandler::default());
    let mut snapshot = EditorSnapshot::new(1, 1, fb_core::Revision::new(2));
    snapshot.set_screenshot_available(true);
    snapshot.set_preview_pixels(vec![1, 2, 3, 255]);
    snapshot.set_translation("private");
    snapshot.set_text_input("private");
    state.attach_editor(RuneEditorSurface::new(handle, snapshot));
    state.show_editor();
    state.close_editor();
    let cleared = state.editor_snapshot().unwrap();
    assert!(cleared.preview_pixels().is_empty());
    assert!(cleared.translation().is_none());
    assert!(cleared.text_input().is_empty());
    assert!(cleared.take_commands().is_empty());
}

#[test]
fn editor_cancel_closes_only_editor_surface_and_dispatches_public_command() {
    let (_, handle) = rune::OverlayHandle::<EditorSnapshot>::pending();
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.restore();
    state.attach_editor(RuneEditorSurface::new(
        handle,
        EditorSnapshot::new(640, 480, fb_core::Revision::new(2)),
    ));
    state.show_editor();
    assert!(state.editor_visible());
    state.close_editor();
    assert!(!state.editor_visible());
    assert!(state.is_visible() && state.preferences.open);
    assert_eq!(state.handler.editor_commands, [EditorCommand::Cancel]);
}

#[test]
fn cancelling_a_background_capture_cannot_reveal_the_main_window() {
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.set_show_callback(Arc::new(|| panic!("unexpected main window")));
    state.attach_editor(RuneEditorSurface::new(
        rune::OverlayHandle::pending().1,
        EditorSnapshot::new(120, 80, fb_core::Revision::new(1)),
    ));
    let main = |visible| DesktopSurfaceRequest {
        capture: fb_core::CaptureId::new(4),
        surface: DesktopSurface::MainWindow,
        visible,
        reply: mpsc::sync_channel(1).0,
    };
    state.apply_surface_request(main(false));
    state.show_editor();
    state.apply_surface_request(main(true));
    assert!(tray::desktop_on_reopen(
        &mut state,
        true,
        &mut Tx::default()
    ));
    assert!(!state.prepare_activation());
    state.close_editor();
    assert!(!state.editor_visible() && !state.is_visible() && !state.preferences.open);
    assert!(
        state
            .handler
            .editor_commands
            .contains(&EditorCommand::Cancel)
    );
}

#[test]
fn stickers_wait_for_editor_exit_and_lock_cancels_restoration() {
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.attach_editor(RuneEditorSurface::new(
        rune::OverlayHandle::pending().1,
        EditorSnapshot::new(100, 100, fb_core::Revision::new(1)),
    ));
    state.show_editor();
    state.resume_stickers = true;
    state.resume_stickers_if_idle();
    assert!(state.resume_stickers);
    state.close_editor();
    assert!(!state.resume_stickers);
    state.resume_stickers = true;
    state.session_changed(false);
    assert!(!state.resume_stickers);
}

#[test]
fn saving_waits_for_the_completed_session_before_closing() {
    #[derive(Default)]
    struct SubmitHandler {
        next_status: Option<String>,
        completed: bool,
    }
    impl DesktopCommandHandler for SubmitHandler {
        fn editor_snapshot(&mut self) -> Option<EditorSnapshot> {
            std::mem::take(&mut self.completed)
                .then(|| EditorSnapshot::new(0, 0, fb_core::Revision::new(0)))
        }
        fn dispatch(&mut self, _action: ShellAction) -> String {
            String::new()
        }
        fn poll(&mut self) -> Option<String> {
            self.next_status.take()
        }
        fn dispatch_editor(&mut self, _command: EditorCommand) -> DesktopDispatch {
            DesktopDispatch {
                status: "正在更新截图编辑器".to_owned(),
                committed: false,
            }
        }
    }

    let (_, handle) = rune::OverlayHandle::<EditorSnapshot>::pending();
    let mut state = DesktopAppState::new(SubmitHandler::default());
    state.attach_editor(RuneEditorSurface::new(
        handle,
        EditorSnapshot::new(640, 480, fb_core::Revision::new(2)),
    ));
    state.show_editor();
    state
        .editor
        .as_ref()
        .unwrap()
        .snapshot()
        .queue_command(EditorCommand::SubmitPng);
    state.drain_commands();
    assert!(state.editor_visible());

    state.handler.next_status = Some("PNG 保存失败：Io(\"denied\")".to_owned());
    state.drain_commands();
    assert!(state.editor_visible());

    state.show_editor();
    state
        .editor
        .as_ref()
        .unwrap()
        .snapshot()
        .queue_command(EditorCommand::SubmitPng);
    state.drain_commands();
    state.handler.next_status = Some("PNG 已保存".to_owned());
    state.drain_commands();
    assert!(state.editor_visible());
    state.handler.completed = true;
    state.drain_commands();
    assert!(!state.editor_visible());
}

#[test]
fn island_capture_failure_opens_hidden_shell_and_retry_preserves_action() {
    for extract in [false, true] {
        let mut s = DesktopAppState::new(FakeHandler::default());
        let (_, handle) = rune::OverlayHandle::<IslandOverlayState>::pending();
        let mut surface =
            RuneIslandSurface::new(handle, IslandPlacement::new(1, RectPx::new(0, 0, 460, 92)));
        surface.show();
        s.attach_island(surface);
        s.hide();
        s.monitor_event(
            1,
            crate::MonitorAction::Capture(extract),
            std::time::Instant::now(),
            &mut Tx::default(),
        );
        s.drain_commands();
        let action = if extract {
            ShellAction::CaptureTranslation
        } else {
            ShellAction::CaptureRegion
        };
        assert_eq!(s.handler.actions, [action]);
        s.report_capture_failure(CaptureFailure {
            action,
            message: "截图超时".into(),
        });
        assert!(s.is_visible());
        let mut rt = rune::Runtime::new(
            s,
            desktop_view::<FakeHandler>,
            (480., 320.),
            rune::Env::new(false, 1.),
        );
        rt.frame(0.);
        let (x, y) = rt.find("capture-retry").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        rt.state.drain_commands();
        assert_eq!(rt.state.handler.actions, [action, action]);
        assert!(rt.state.capture_failure.is_none());
        assert!(!rt.state.is_visible());
    }
}

#[test]
fn retry_preserves_a_shell_that_was_already_visible() {
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.restore();
    let action = ShellAction::CaptureRegion;
    state.report_capture_failure(CaptureFailure {
        action,
        message: "超时".into(),
    });
    state.enqueue(action);
    state.drain_commands();
    assert!(state.is_visible());
    assert!(state.capture_failure.is_none());
}

#[test]
fn shell_applies_backpressure_to_pending_commands() {
    let mut state = DesktopAppState::new(FakeHandler::default());
    assert!(state.enqueue(ShellAction::ToggleIsland));
    assert!(state.enqueue(ShellAction::CaptureRegion));
    assert!(!state.enqueue(ShellAction::CaptureTranslation));
    assert_eq!(state.status(), "操作繁忙，请稍后再试");
    assert!(state.capture_failure.is_some());
    state.session_changed(false);
    assert!(state.capture_failure.is_none());
    assert!(!state.is_visible());
}

#[test]
fn toggle_action_drives_the_attached_rune_island_surface() {
    let (_, handle) = rune::OverlayHandle::<IslandOverlayState>::pending();
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.attach_island(RuneIslandSurface::new(
        handle,
        IslandPlacement::new(1, RectPx::new(0, 0, 460, 92)),
    ));

    assert!(state.enqueue(ShellAction::ToggleIsland));
    assert!(state.drain_commands());
    assert!(state.island_visible());
    assert!(state.enqueue(ShellAction::ToggleIsland));
    assert!(state.drain_commands());
    assert!(!state.island_visible());
}

#[test]
fn island_stays_visible_during_capture_unless_hide_during_capture_is_enabled() {
    let (_, handle) = rune::OverlayHandle::<IslandOverlayState>::pending();
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.attach_island(RuneIslandSurface::new(
        handle,
        IslandPlacement::new(1, RectPx::new(0, 0, 460, 92)),
    ));
    assert!(state.enqueue(ShellAction::ToggleIsland));
    assert!(state.drain_commands());
    assert!(state.island_visible());
    assert!(!state.preferences.value.island.hide_during_capture);

    let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel(1);
    state.apply_surface_request(DesktopSurfaceRequest {
        capture: fb_core::CaptureId::new(1),
        surface: DesktopSurface::Island,
        visible: false,
        reply: reply_tx,
    });
    assert_eq!(reply_rx.recv().unwrap(), Ok(surface::SurfaceAck::Applied));
    assert!(
        state.island_visible(),
        "island must remain visible by default during capture"
    );

    state.preferences.value.island.hide_during_capture = true;
    let (reply_tx, _reply_rx) = std::sync::mpsc::sync_channel(1);
    state.apply_surface_request(DesktopSurfaceRequest {
        capture: fb_core::CaptureId::new(2),
        surface: DesktopSurface::Island,
        visible: false,
        reply: reply_tx,
    });
    assert!(
        !state.island_visible(),
        "island must hide during capture when hide_during_capture is enabled"
    );
}

#[test]
fn tray_restore_reveals_and_focuses_the_shell() {
    let shown = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let shown_counter = std::sync::Arc::clone(&shown);
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.set_show_callback(std::sync::Arc::new(move || {
        shown_counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }));

    state.hide();
    assert!(!state.is_visible());
    state.restore();

    assert!(state.is_visible());
    assert!(state.shell.has_focus());
    assert_eq!(shown.load(std::sync::atomic::Ordering::Relaxed), 1);
}

#[test]
fn shortcut_failure_is_visible_and_preserves_tray_fallback_message() {
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.report_shortcut_error("Alt+Shift+T is already occupied");
    assert_eq!(
        state.status(),
        "快捷键不可用，请从托盘执行：Alt+Shift+T is already occupied"
    );
}

#[test]
fn a_secondary_launch_is_forwarded_and_can_exit_successfully() {
    assert_eq!(
        single_instance_outcome(false),
        SingleInstanceOutcome::Forwarded
    );
    assert_eq!(
        single_instance_outcome(true),
        SingleInstanceOutcome::Primary
    );
}

#[test]
fn instance_reopen_restores_shell_and_requests_native_visibility() {
    let shown = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let shown_counter = std::sync::Arc::clone(&shown);
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.set_show_callback(std::sync::Arc::new(move || {
        shown_counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }));
    state.hide();

    reopen_state(&mut state);

    assert!(state.is_visible());
    assert!(state.shell.has_focus());
    assert_eq!(shown.load(std::sync::atomic::Ordering::Relaxed), 1);
}
#[test]
fn capture_surface_bridge_round_trips_worker_request_on_ui_thread() {
    let bridge = DesktopSurfaceBridge::new();
    let worker_bridge = bridge.clone();
    let worker = std::thread::spawn(move || {
        worker_bridge
            .request(DesktopSurface::Editor, false)
            .expect("UI should acknowledge editor hide");
    });
    let request = loop {
        if let Some(request) = bridge.take_requests().pop() {
            break request;
        }
        std::thread::yield_now();
    };
    assert_eq!(request.surface(), DesktopSurface::Editor);
    assert!(!request.visible());
    request.respond(Ok(()));
    worker
        .join()
        .expect("capture worker should receive acknowledgement");
}

#[test]
fn sticker_exit_and_replace_use_self_drawn_desktop_confirm_dialogs() {
    type ExportLog = Arc<std::sync::Mutex<Vec<(Option<std::path::PathBuf>, bool)>>>;
    struct ExportImage {
        exported: ExportLog,
    }
    impl StickerSource for ExportImage {
        fn extent(&self) -> (u32, u32) {
            (1, 1)
        }
        fn rgba(&self) -> &[u8] {
            &[1, 2, 3, 255]
        }
        fn export(
            &self,
            path: Option<std::path::PathBuf>,
            allow_replace: bool,
            _: Arc<AtomicBool>,
        ) -> String {
            self.exported.lock().unwrap().push((path, allow_replace));
            "贴图已保存".into()
        }
    }

    #[derive(Default)]
    struct ExportHandler {
        locked: bool,
        exports: Vec<StickerExport>,
    }
    impl DesktopCommandHandler for ExportHandler {
        fn session_locked(&mut self) {
            self.locked = true;
        }
        fn export_sticker(&mut self, export: StickerExport) -> bool {
            self.exports.push(export);
            true
        }
        fn dispatch(&mut self, _: ShellAction) -> String {
            String::new()
        }
        fn poll(&mut self) -> Option<String> {
            None
        }
    }

    let exported = Arc::new(std::sync::Mutex::new(Vec::new()));
    let bridge = DesktopSurfaceBridge::new();
    let mut state = DesktopAppState::new(ExportHandler::default());
    state.attach_surface_bridge(bridge.clone());
    state.stickers = Board::new(vec![rune::OverlayHandle::pending().1]);
    state.hide();

    // Open and present one sticker.
    let (reply, rx) = mpsc::sync_channel(1);
    bridge.sticker_event(Event::Open(crate::sticker::Request {
        image: Arc::new(ExportImage {
            exported: Arc::clone(&exported),
        }),
        valid: Arc::new(AtomicBool::new(true)),
        reply,
    }));
    bridge.sticker_event(Event::Presented(1, true));
    state.drain_commands();
    assert_eq!(rx.try_recv().unwrap(), 1);
    assert_eq!(state.stickers.count(), 1);

    // 1. Exiting with an active sticker opens the self-drawn confirmation card instead of quitting.
    let mut tx = Tx::default();
    state.request_exit(&mut tx);
    assert!(state.is_visible());
    assert_eq!(
        state.confirm,
        Some(DesktopConfirm::ExitStickers { count: 1 })
    );
    assert!(!state.handler.locked);

    // Render and click "取消" inside the self-drawn desktop confirmation card.
    let mut rt = rune::Runtime::new(
        state,
        desktop_view::<ExportHandler>,
        (520.0, 420.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);
    assert!(rt.find("desktop-confirm-dialog").is_some());
    let (cx, cy) = rt.find("confirm-cancel").unwrap();
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    rt.frame(0.016);
    assert!(rt.state.confirm.is_none());
    assert!(!rt.state.is_visible());
    assert!(!rt.state.handler.locked);

    // 2. Saving a sticker over an existing PNG opens the self-drawn replace card.
    let existing = std::env::temp_dir().join(format!(
        "floatbean-sticker-replace-{}.png",
        std::process::id()
    ));
    std::fs::write(&existing, b"old").unwrap();
    bridge.sticker_event(Event::Export(1, Some(existing.clone())));
    rt.update(|s, _| {
        s.drain_commands();
    });
    rt.frame(0.016);
    assert_eq!(
        rt.state.confirm,
        Some(DesktopConfirm::ReplaceStickerPng {
            id: 1,
            path: existing.clone(),
        })
    );
    assert!(rt.state.handler.exports.is_empty());

    // Clicking "替换文件" submits the export with allow_replace = true.
    let (ax, ay) = rt.find("confirm-accept").unwrap();
    rt.pointer_down(ax, ay);
    rt.pointer_up(ax, ay);
    rt.frame(0.016);
    assert!(rt.state.confirm.is_none());
    assert_eq!(rt.state.handler.exports.len(), 1);
    rt.state.handler.exports.pop().unwrap().execute();
    assert_eq!(
        *exported.lock().unwrap(),
        vec![(Some(existing.clone()), true)]
    );
    let _ = std::fs::remove_file(existing);

    // 3. Requesting exit again and clicking "退出并清除" locks stickers & session.
    rt.update(|s, tx| s.request_exit(tx));
    rt.frame(0.016);
    let (ax, ay) = rt.find("confirm-accept").unwrap();
    rt.pointer_down(ax, ay);
    rt.pointer_up(ax, ay);
    rt.frame(0.016);
    assert!(rt.state.confirm.is_none());
    assert!(rt.state.handler.locked);
}

#[test]
fn restoring_capture_surfaces_while_editor_is_visible_defers_main_window_and_hidden_island() {
    let mut state = DesktopAppState::new(FakeHandler::default());
    state.restore();
    let (_, editor_handle) = rune::OverlayHandle::<EditorSnapshot>::pending();
    state.attach_editor(RuneEditorSurface::new(
        editor_handle,
        EditorSnapshot::new(100, 80, fb_core::Revision::new(1)),
    ));
    let (_, island_handle) = rune::OverlayHandle::<IslandOverlayState>::pending();
    let mut island = RuneIslandSurface::new(
        island_handle,
        IslandPlacement::new(1, RectPx::new(0, 0, 460, 92)),
    );
    island.show();
    state.attach_island(island);
    state.preferences.value.island.hide_during_capture = true;
    assert!(state.is_visible());
    assert!(state.island_visible());

    let capture = fb_core::CaptureId::new(42);
    let make_req = |surface, visible| {
        let (reply, rx) = mpsc::sync_channel(1);
        (
            DesktopSurfaceRequest {
                capture,
                surface,
                visible,
                reply,
            },
            rx,
        )
    };

    // Hide MainWindow for capture and record Island as hidden by this capture.
    let (req, rx) = make_req(DesktopSurface::MainWindow, false);
    state.apply_surface_request(req);
    assert!(rx.try_recv().unwrap().is_ok());
    state.islands.suspend();
    state.hidden.insert(DesktopSurface::Island, (capture, true));
    assert!(!state.is_visible());
    assert!(!state.island_visible());

    // Open the fullscreen editor overlay.
    state.show_editor();
    assert!(state.editor_visible());

    // Worker calls restore_capture_surfaces() on the first stroke (CommitSelection -> select).
    // MainWindow and hidden Island MUST remain deferred while the fullscreen editor is open
    // so they never steal focus or flash over the editor.
    let (req, rx) = make_req(DesktopSurface::MainWindow, true);
    state.apply_surface_request(req);
    assert!(rx.try_recv().unwrap().is_ok());
    let (req, rx) = make_req(DesktopSurface::Island, true);
    state.apply_surface_request(req);
    assert!(rx.try_recv().unwrap().is_ok());
    assert!(!state.is_visible());
    assert!(state.resume_main_window);
    assert!(state.resume_islands);

    // Closing the editor resumes the deferred MainWindow cleanly.
    state.close_editor();
    assert!(!state.editor_visible());
    assert!(state.is_visible());
    assert!(!state.resume_main_window);
    assert!(!state.resume_islands);
}
