use super::editor::build_editor_snapshot;
use super::*;
use crate::capture::{CaptureRuntime, MemoryCaptureFrames, MemoryCaptureOverlays};
use crate::desktop::RuntimeDesktopHandler;
use crate::editor::{StickerCopy, handle_editor_command, publish_editor_snapshot};
use fb_core::{AutomationSelection, FocusId, RectPx, SelectionFallbackReason};
use fb_image::{
    AnnotationKind, CaptureError, DisplayOutput, FrameStatus, HideReceipt, MaskColor,
    OverlayController, PixelExtent, SurfaceId,
};
use fb_ui::DesktopCommandHandler;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64},
    mpsc,
};
use std::time::Duration;

#[test]
fn startup_exposes_current_contract_without_output() {
    let runtime = startup();
    assert_eq!(runtime.identity, CoreIdentity::current());
    assert_eq!(runtime.protocol_version, fb_wire::PROTOCOL_VERSION);
    assert_eq!(run(runtime), Ok(()));
}

#[test]
fn capture_runtime_materializes_editor_and_composite_in_memory() {
    let mut capture = CaptureRuntime::default();
    let receipt = capture
        .capture(Revision::new(7))
        .expect("memory capture should satisfy the image contracts");
    assert_eq!(receipt.extent, PixelExtent::new(160, 96));
    assert_eq!(capture.last_receipt(), Some(&receipt));
    let composite = capture.last_composite().expect("composite is retained");
    assert_eq!(composite.extent().width, receipt.extent.width);
    assert_eq!(composite.extent().height, receipt.extent.height);
    assert_eq!(composite.status_count(), 0);
    assert!(!composite.has_island_summary());
    assert_eq!(composite.revision(), Revision::new(7));
}

#[test]
fn queued_recognition_is_revoked_by_close_or_mask_but_survives_an_arrow() {
    for change in [
        EditorCommand::CloseLanguage,
        EditorCommand::ApplyAnnotation {
            tool: EditorTool::Occlusion,
            rect: RectPx::new(0, 0, 10, 10),
        },
        EditorCommand::ApplyAnnotation {
            tool: EditorTool::Arrow,
            rect: RectPx::new(0, 0, 10, 10),
        },
    ] {
        let mut runtime = startup();
        runtime.capture.capture(Revision::new(3)).unwrap();
        handle_editor_command(&mut runtime, EditorCommand::ExtractText);
        let keep = matches!(
            change,
            EditorCommand::ApplyAnnotation {
                tool: EditorTool::Arrow,
                ..
            }
        );
        handle_editor_command(&mut runtime, change);
        let events = runtime.poll_language_events();
        assert_eq!(runtime.capture.original.is_some(), keep);
        assert_eq!(events.len(), usize::from(keep));
        assert!(runtime.capture_translation_ticket.is_none());
    }
}
#[test]
fn corrected_translation_detaches_the_old_export_and_cannot_survive_a_mask() {
    let mut runtime = startup();
    runtime.capture.capture(Revision::new(3)).unwrap();
    let base = runtime.capture.last_composite().unwrap().extent();
    handle_editor_command(&mut runtime, EditorCommand::ExtractText);
    runtime.poll_language_events();
    let revision = runtime.capture.original.as_ref().unwrap().0;
    assert!(runtime.apply_capture_translation(revision, "旧译文"));
    handle_editor_command(&mut runtime, EditorCommand::ToggleLanguage("Hello".into()));
    let update = |translation| EditorCommand::UpdateResult {
        revision,
        source: "Retry".into(),
        target: SelectionLanguage::Chinese,
        translation,
    };
    handle_editor_command(&mut runtime, update(None));
    assert!(!runtime.capture.attach_language);
    assert!(
        runtime
            .capture
            .editor()
            .unwrap()
            .language_result()
            .is_none()
    );
    assert_eq!(runtime.capture.last_composite().unwrap().extent(), base);
    handle_editor_command(&mut runtime, update(Some("重试".into())));
    assert_eq!(
        runtime
            .capture
            .editor()
            .unwrap()
            .language_result()
            .unwrap()
            .text(),
        "重试"
    );
    handle_editor_command(
        &mut runtime,
        EditorCommand::ApplyAnnotation {
            tool: EditorTool::Occlusion,
            rect: RectPx::new(0, 0, 4, 4),
        },
    );
    handle_editor_command(&mut runtime, update(Some("过期回包".into())));
    assert!(runtime.capture.original.is_none());
    assert!(
        runtime
            .capture
            .editor()
            .unwrap()
            .language_result()
            .is_none()
    );
}

#[test]
fn extraction_is_separate_from_export_and_a_mask_invalidates_the_result() {
    let mut runtime = startup();
    runtime.capture.capture(Revision::new(3)).unwrap();
    let base = runtime.capture.last_composite().unwrap().extent();
    handle_editor_command(&mut runtime, EditorCommand::ExtractText);
    runtime.poll_language_events();
    assert_eq!(runtime.capture.original.as_ref().unwrap().1, "Hello");
    assert_eq!(runtime.capture.last_composite().unwrap().extent(), base);
    handle_editor_command(&mut runtime, EditorCommand::ToggleLanguage("Hello".into()));
    assert!(runtime.capture.last_composite().unwrap().extent().height > base.height);
    handle_editor_command(
        &mut runtime,
        EditorCommand::ApplyAnnotation {
            tool: EditorTool::Occlusion,
            rect: RectPx::new(0, 0, 4, 4),
        },
    );
    assert!(runtime.capture.original.is_none());
    assert!(!runtime.capture.attach_language);
    assert_eq!(runtime.capture.last_composite().unwrap().extent(), base);
}

#[test]
fn queued_frozen_preview_cannot_reappear_after_session_lock() {
    let mut runtime = startup();
    runtime.handle_capture_action(ShellAction::CaptureRegion, Ticket::new(1, 1, 7, 1));
    let target = Arc::new(Mutex::new(None));
    let privacy_epoch = AtomicU64::new(1);
    publish_editor_snapshot(&runtime, &target, &privacy_epoch, 0);
    assert!(target.lock().unwrap().is_none());
    publish_editor_snapshot(&runtime, &target, &privacy_epoch, 1);
    assert!(target.lock().unwrap().as_ref().unwrap().selecting);
}

#[test]
fn frozen_desktop_is_not_an_exportable_or_translatable_selection() {
    let mut runtime = startup();
    runtime.handle_capture_action(ShellAction::CaptureTranslation, Ticket::new(1, 1, 7, 1));
    assert!(runtime.capture.capture_active());
    assert!(!runtime.capture.active_hidden.is_empty());
    assert!(runtime.capture.editor().is_none());
    assert!(runtime.capture.last_composite().is_none());
    assert!(runtime.capture.submit_png(Revision::new(7)).is_err());
    assert!(runtime.poll_language_events().is_empty());
    handle_editor_command(
        &mut runtime,
        EditorCommand::Select(RectPx::new(12, 12, 6, 6)),
    );
    assert!(runtime.capture.active_hidden.is_empty());
    assert!(runtime.capture.capture_active());
    let crop = runtime.capture.editor().unwrap().masked_crop().unwrap();
    assert_eq!(crop.extent(), PixelExtent::new(6, 6));
    assert_eq!(&crop.rgba8()[..4], &[12, 12, 128, 255]);
}

#[test]
fn masked_frame_shows_notice_without_replacing_the_frozen_pixels() {
    let mut runtime = startup();
    let ticket = Ticket::new(1, 1, 3, 3);
    runtime.handle_capture_action(ShellAction::CaptureRegion, ticket);
    let frame = runtime.capture.frozen_frame.as_mut().unwrap();
    frame.status = FrameStatus::ProtectedContent;
    frame.rgba8[..4].copy_from_slice(&[0, 0, 0, 255]);
    let message = runtime.handle_capture_action(ShellAction::CaptureRegion, ticket);
    assert!(message.contains("系统遮蔽"));
    assert_eq!(
        &build_editor_snapshot(&runtime).preview_pixels()[..4],
        &[0, 0, 0, 255]
    );
}

#[test]
fn reentering_capture_keeps_the_same_masked_editor_and_snapshot() {
    let mut runtime = startup();
    let receipt = runtime.capture.capture(Revision::new(1)).unwrap();
    let frozen = runtime.capture.last_snapshot().unwrap().clone();
    runtime
        .capture
        .add_occlusion(
            receipt.revision,
            RectPx::new(0, 0, 4, 4),
            MaskColor::new(0, 0, 0),
        )
        .unwrap();
    for action in [ShellAction::CaptureRegion, ShellAction::CaptureTranslation] {
        runtime.handle_capture_action(action, Ticket::new(1, 1, 3, 3));
        assert_eq!(runtime.capture.last_receipt(), Some(&receipt));
        assert_eq!(runtime.capture.last_snapshot(), Some(&frozen));
        let crop = runtime.capture.editor().unwrap().masked_crop().unwrap();
        assert_eq!(&crop.rgba8()[..4], &[0, 0, 0, 255]);
    }
}

#[test]
fn cancelled_capture_cannot_accept_a_late_translation_or_retain_pixels() {
    let mut runtime = startup();
    runtime.capture.capture(Revision::new(1)).unwrap();
    runtime.capture.cancel_editor();
    assert!(!runtime.apply_capture_translation(Revision::new(1), "stale"));
    assert!(runtime.capture.last_receipt().is_none());
    assert!(runtime.capture.last_snapshot().is_none());
    assert!(runtime.capture.last_composite().is_none());
}

#[test]
#[cfg(windows)]
fn unavailable_windows_capture_does_not_generate_a_test_frame() {
    let mut runtime = CaptureRuntime::default();
    runtime.backend_status =
        CaptureBackendStatus::WindowsFallback(fb_win::CaptureInitError::DeviceUnavailable);
    assert!(runtime.capture(Revision::new(1)).is_err());
    assert!(runtime.editor().is_none());
}

#[test]
fn capture_runtime_keeps_editor_session_until_cancel_or_submit() {
    let mut capture = CaptureRuntime::default();
    capture.capture(Revision::new(7)).unwrap();
    assert!(capture.capture_active());
    assert!(capture.editor().is_some());
    capture.cancel_editor();
    assert!(!capture.capture_active());
    assert!(capture.editor().is_none());
}

#[test]
fn injected_backend_uses_supplied_display_and_waits_for_selection() {
    let mut runtime = CaptureRuntime::with_adapters(
        MemoryCaptureOverlays::default(),
        MemoryCaptureFrames,
        DisplayOutput::new(42, RectPx::new(-320, 0, 320, 180), 150),
    );
    assert_eq!(runtime.backend_status(), CaptureBackendStatus::Injected);
    let receipt = runtime.capture(Revision::new(1)).unwrap();
    assert_eq!(receipt.extent, PixelExtent::new(320, 180));
    assert!(runtime.editor().is_none());
    runtime.cancel_editor();
}

#[test]
fn capture_runtime_reports_explicit_offline_backend_and_trigger_snapshot() {
    let mut capture = CaptureRuntime::default();
    assert_eq!(
        capture.backend_status(),
        CaptureBackendStatus::OfflineMemory
    );
    capture.capture(Revision::new(7)).unwrap();
    assert_eq!(capture.last_snapshot().unwrap().local_label(), "display-1");
    assert_eq!(capture.last_target().unwrap().output, 1);
}

#[test]
fn injected_overlay_controller_hides_all_surfaces_and_restores_on_cancel() {
    #[derive(Clone, Default)]
    struct SharedOverlays(Arc<Mutex<Vec<(char, SurfaceId)>>>);
    impl OverlayController for SharedOverlays {
        fn surfaces(&mut self) -> Vec<SurfaceId> {
            vec![SurfaceId::new(10), SurfaceId::new(11), SurfaceId::new(12)]
        }
        fn hide(
            &mut self,
            surface: SurfaceId,
            _capture: CaptureId,
        ) -> Result<HideReceipt, CaptureError> {
            self.0.lock().unwrap().push(('h', surface));
            Ok(HideReceipt {
                surface,
                confirmed: true,
            })
        }
        fn restore(&mut self, surface: SurfaceId, _capture: CaptureId) -> Result<(), CaptureError> {
            self.0.lock().unwrap().push(('r', surface));
            Ok(())
        }
    }

    let events = Arc::new(Mutex::new(Vec::new()));
    let mut capture =
        CaptureRuntime::default().with_overlay_controller(SharedOverlays(Arc::clone(&events)));
    capture.capture(Revision::new(1)).unwrap();
    capture.cancel_editor();
    let events = events.lock().unwrap().clone();
    assert_eq!(
        events,
        vec![
            ('h', SurfaceId::new(10)),
            ('h', SurfaceId::new(11)),
            ('h', SurfaceId::new(12)),
            ('r', SurfaceId::new(10)),
            ('r', SurfaceId::new(11)),
            ('r', SurfaceId::new(12)),
        ]
    );
}

#[test]
fn select_command_changes_editor_crop_and_revision() {
    let mut capture = CaptureRuntime::default();
    capture.capture(Revision::new(7)).unwrap();
    let before = capture.editor().unwrap().revision();
    capture
        .select(before, RectPx::new(1, 1, 10, 10))
        .expect("selection should update the owned editor session");
    let editor = capture.editor().unwrap();
    assert_eq!(
        editor.masked_crop().unwrap().extent(),
        PixelExtent::new(10, 10)
    );
    assert!(editor.revision() > before);
}

#[test]
fn editor_preview_rebuilds_owned_composite_after_occlusion_and_history() {
    let mut capture = CaptureRuntime::default();
    capture.capture(Revision::new(7)).unwrap();
    let first = capture.editor().unwrap().revision();
    capture
        .add_occlusion(first, RectPx::new(1, 1, 4, 4), MaskColor::new(0, 0, 0))
        .unwrap();
    let after_occlusion = capture.editor().unwrap().revision();
    assert!(
        capture
            .last_composite()
            .is_some_and(|composite| !composite.rgba8().is_empty())
    );
    capture.undo(after_occlusion).unwrap();
    let after_undo = capture.editor().unwrap().revision();
    assert!(after_undo > after_occlusion);
    assert!(
        capture
            .last_composite()
            .is_some_and(|composite| !composite.rgba8().is_empty())
    );
}

#[test]
fn png_matches_the_plain_annotated_preview_and_saving_preserves_edits() {
    let mut runtime = startup();
    let receipt = runtime.capture.capture(Revision::new(1)).unwrap();
    let before = runtime.capture.last_composite().unwrap().rgba8().to_vec();
    handle_editor_command(
        &mut runtime,
        EditorCommand::ApplyAnnotation {
            tool: EditorTool::Arrow,
            rect: RectPx::new(10, 10, 40, 20),
        },
    );
    let preview = runtime.capture.last_composite().unwrap();
    assert_ne!(preview.revision(), receipt.revision);
    assert!(before != preview.rgba8());
    let expected = fb_image::encode_png(&preview.as_masked_crop()).unwrap();
    let path =
        std::env::temp_dir().join(format!("floatbean-preview-test-{}.png", std::process::id()));
    let saved = runtime
        .capture
        .export_file(preview.revision(), path)
        .unwrap();
    let actual = std::fs::read(&saved).unwrap();
    std::fs::remove_file(saved).unwrap();
    assert!(actual == expected);
    assert!(runtime.capture.capture_active());
}

#[test]
fn sticker_copy_keeps_only_the_masked_composite_and_rejects_revoked_saves() {
    use fb_ui::StickerSource;
    let mut capture = CaptureRuntime::default();
    let receipt = capture.capture(Revision::new(2)).unwrap();
    capture
        .add_occlusion(
            receipt.revision,
            RectPx::new(0, 0, 3, 3),
            MaskColor::new(0, 0, 0),
        )
        .unwrap();
    let revision = capture.current_revision().unwrap();
    let copy = StickerCopy(capture.confirmed_output(revision).unwrap());
    let expected = capture.submit_png(revision).unwrap();
    capture.complete_editor();
    assert_eq!(&copy.rgba()[..4], &[0, 0, 0, 255]);
    let path = std::env::temp_dir().join(format!(
        "floatbean-sticker-{}-{}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    assert_eq!(
        copy.export(Some(path.clone()), false, Arc::new(AtomicBool::new(false))),
        "已取消保存贴图"
    );
    assert!(!path.exists());
    assert_eq!(
        copy.export(Some(path.clone()), false, Arc::new(AtomicBool::new(true))),
        "贴图已保存"
    );
    assert!(std::fs::read(&path).unwrap() == expected);
    // Saving over an existing file without explicit replacement confirmation cancels safely.
    assert_eq!(
        copy.export(Some(path.clone()), false, Arc::new(AtomicBool::new(true))),
        "已取消保存贴图"
    );
    // Explicit replacement confirmation overwrites cleanly.
    assert_eq!(
        copy.export(Some(path.clone()), true, Arc::new(AtomicBool::new(true))),
        "贴图已保存"
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn unavailable_external_outputs_preserve_all_edits() {
    let mut capture = CaptureRuntime::default();
    let receipt = capture.capture(Revision::new(7)).unwrap();
    assert!(capture.copy_to_clipboard(receipt.revision).is_err());
    assert!(capture.create_sticker(receipt.revision).is_err());
    assert_eq!(capture.last_receipt(), Some(&receipt));
    assert!(capture.last_composite().is_some());
    assert!(capture.editor().is_some());
}

#[test]
fn export_failure_keeps_editor_visible_for_retry() {
    let mut capture = CaptureRuntime::default();
    capture.capture(Revision::new(2)).unwrap();
    let revision = capture.editor().unwrap().revision();
    let path = std::env::temp_dir()
        .join(format!("floatbean-missing-parent-{}", std::process::id()))
        .join("capture.png");
    let result = capture.export_file(revision, path);
    assert!(matches!(result, Err(fb_image::SubmitError::Io(_))));
    assert!(capture.capture_active());
    assert!(capture.editor().is_some());
}

#[test]
fn text_annotation_uses_worker_text_input_state() {
    let mut runtime = startup();
    runtime.capture.capture(Revision::new(4)).unwrap();
    let revision = runtime.capture.editor().unwrap().revision();
    assert_eq!(
        handle_editor_command(&mut runtime, EditorCommand::SetText("hello".into())),
        "文字输入已更新"
    );
    let _ = handle_editor_command(
        &mut runtime,
        EditorCommand::ApplyAnnotation {
            tool: EditorTool::Text,
            rect: RectPx::new(0, 0, 8, 8),
        },
    );
    assert!(matches!(
        runtime.capture.editor().unwrap().annotations().first().map(|a| &a.kind),
        Some(AnnotationKind::Text(text)) if text == "hello"
    ));
    assert!(runtime.capture.editor().unwrap().revision() > revision);
}

#[test]
fn runtime_routes_only_selection_shortcut_to_translation_dispatcher() {
    let mut runtime = Runtime {
        identity: CoreIdentity::current(),
        protocol_version: fb_wire::PROTOCOL_VERSION,
        selection: SelectionRuntime::new(WindowsSelectionAutomation::with_adapter(
            fb_win::MemorySelectionAutomation::with_response(AutomationSelection::readable(
                FocusId::new(1),
                "Hello",
            )),
        )),
        language: RuntimeLanguageBridge::default(),
        capture: CaptureRuntime::default(),
        capture_translation_ticket: None,
    };
    let ticket = Ticket::new(1, 2, 3, 4);
    assert!(
        runtime
            .handle_shortcut(ShortcutAction::ToggleIsland, ticket)
            .is_none()
    );
    assert!(
        runtime
            .handle_shortcut(ShortcutAction::TranslateSelection, ticket)
            .is_some()
    );
    assert!(runtime.selection_mut().pending_requests().is_empty());
    let completion = runtime.poll_language();
    assert!(
        matches!(completion.as_slice(), [SelectionCompletion::Accepted { ticket: actual, text, .. }] if *actual == ticket && text == "你好")
    );
}

#[test]
fn chinese_selection_uses_english_target_and_completes_offline() {
    let mut runtime = Runtime {
        identity: CoreIdentity::current(),
        protocol_version: fb_wire::PROTOCOL_VERSION,
        selection: SelectionRuntime::new(WindowsSelectionAutomation::with_adapter(
            fb_win::MemorySelectionAutomation::with_response(AutomationSelection::readable(
                FocusId::new(2),
                "你好",
            )),
        )),
        language: RuntimeLanguageBridge::default(),
        capture: CaptureRuntime::default(),
        capture_translation_ticket: None,
    };
    let ticket = Ticket::new(1, 8, 1, 2);
    let action = runtime
        .handle_shortcut(ShortcutAction::TranslateSelection, ticket)
        .unwrap();
    assert!(matches!(
        action,
        SelectionAction::Translate {
            target: SelectionLanguage::English,
            ..
        }
    ));
    assert!(matches!(
        runtime.poll_language().as_slice(),
        [SelectionCompletion::Accepted { text, .. }] if text == "Hello"
    ));
}

#[test]
fn resource_version_update_restarts_bridge_without_dropping_translation_path() {
    let mut runtime = Runtime {
        identity: CoreIdentity::current(),
        protocol_version: fb_wire::PROTOCOL_VERSION,
        selection: SelectionRuntime::new(WindowsSelectionAutomation::with_adapter(
            fb_win::MemorySelectionAutomation::with_response(AutomationSelection::readable(
                FocusId::new(3),
                "Hello",
            )),
        )),
        language: RuntimeLanguageBridge::default(),
        capture: CaptureRuntime::default(),
        capture_translation_ticket: None,
    };
    runtime.set_resource_version("2.0.0");
    let ticket = Ticket::new(1, 9, 1, 3);
    runtime
        .handle_shortcut(ShortcutAction::TranslateSelection, ticket)
        .expect("selection should dispatch after resource update");
    assert!(matches!(
        runtime.poll_language().as_slice(),
        [SelectionCompletion::Accepted { text, .. }] if text == "你好"
    ));
}

#[test]
fn desktop_handler_routes_shortcut_and_completion_into_statuses() {
    let runtime = Runtime {
        identity: CoreIdentity::current(),
        protocol_version: fb_wire::PROTOCOL_VERSION,
        selection: SelectionRuntime::new(WindowsSelectionAutomation::with_adapter(
            fb_win::MemorySelectionAutomation::with_response(AutomationSelection::readable(
                FocusId::new(4),
                "Hello",
            )),
        )),
        language: RuntimeLanguageBridge::default(),
        capture: CaptureRuntime::default(),
        capture_translation_ticket: None,
    };
    let mut handler = RuntimeDesktopHandler::new(runtime);
    assert_eq!(
        handler.dispatch(ShellAction::TranslateSelection),
        "正在翻译选区"
    );
    let mut statuses = Vec::new();
    for _ in 0..100 {
        if let Some(status) = handler.poll() {
            statuses.push(status);
            if statuses.iter().any(|status| status == "翻译完成") {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(statuses.iter().any(|status| status == "翻译完成"));
}

#[test]
fn focus_change_before_or_after_query_never_dispatches_text() {
    for checks in [[false, true], [true, false]] {
        let mut runtime = startup();
        runtime.selection = SelectionRuntime::new(WindowsSelectionAutomation::from_snapshot(
            AutomationSelection::readable(FocusId::new(4), "Hello"),
        ));
        let mut checks = checks.into_iter();
        let result = runtime.guarded_shortcut(
            ShortcutAction::TranslateSelection,
            Ticket::new(1, 1, 1, 1),
            || checks.next().unwrap(),
        );
        assert!(matches!(
            result,
            Some(SelectionAction::Fallback {
                reason: SelectionFallbackReason::FocusChanged,
                preserve_clipboard: true,
                ..
            })
        ));
        assert!(runtime.selection.pending_requests().is_empty());
        assert!(runtime.language.panel.is_none());
        assert!(runtime.poll_language_events().is_empty());
    }
}

#[test]
fn lock_filters_old_feedback_even_if_sent_after_cleanup() {
    let mut handler = RuntimeDesktopHandler::new(startup());
    let (tx, rx) = mpsc::sync_channel(3);
    handler.results = rx;
    handler.panel.lock().unwrap().model_unavailable = true;
    tx.send((0, Ok("queued".into()))).unwrap();
    handler.session_locked();
    assert!(!handler.translation_available());
    tx.send((0, Ok("late".into()))).unwrap();
    tx.send((1, Ok("new".into()))).unwrap();
    assert_eq!(handler.poll().as_deref(), Some("new"));
    assert_eq!(handler.poll(), None);
}

#[test]
fn manual_translation_is_delivered_once_outside_status() {
    let mut handler = RuntimeDesktopHandler::new(startup());
    let input = fb_ui::TranslationInput {
        id: 7,
        target: SelectionLanguage::Chinese,
        text: "Hello".into(),
    };
    assert!(handler.submit_translation(Some(input.clone())));
    for _ in 0..200 {
        while let Some(status) = handler.poll() {
            assert!(!status.contains("Hello") && !status.contains("你好"));
        }
        if let Some(reply) = handler.take_translation() {
            assert_eq!(reply.input, input);
            assert_eq!(reply.output.as_deref(), Some("你好"));
            assert!(handler.take_translation().is_none());
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("missing translation reply");
}

#[test]
fn desktop_handler_wakes_the_ui_when_worker_publishes() {
    let mut handler = RuntimeDesktopHandler::new(startup());
    let (notify, wakes) = std::sync::mpsc::channel();
    handler.set_waker(std::sync::Arc::new(move || {
        let _ = notify.send(());
    }));
    assert_eq!(
        handler.dispatch(ShellAction::ToggleIsland),
        "正在切换灵动岛"
    );
    // The worker publishes status before invoking the wake callback.
    // Poll only on wake, just like the UI. A metrics wake may arrive first.
    let until = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        wakes
            .recv_timeout(until.saturating_duration_since(std::time::Instant::now()))
            .expect("no wake with a pending desktop result");
        if handler.poll().is_some() {
            break;
        }
    }
}

#[test]
fn production_handler_registers_rune_surface_controller_bridge() {
    let bridge = DesktopSurfaceBridge::new();
    let handler = RuntimeDesktopHandler::new_with_surface_bridge(startup(), bridge);
    assert!(handler.capture_surface_bridge().is_some());
}

#[test]
fn desktop_handler_captures_region_without_platform_hardware() {
    let mut handler = RuntimeDesktopHandler::new(startup());
    assert_eq!(handler.dispatch(ShellAction::CaptureRegion), "正在取景截图");
    let mut statuses = Vec::new();
    for _ in 0..100 {
        if let Some(status) = handler.poll() {
            statuses.push(status);
            if statuses
                .iter()
                .any(|status| status == "请拖动框选需要的区域")
            {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        statuses
            .iter()
            .any(|status| status == "请拖动框选需要的区域")
    );
}

#[test]
fn desktop_handler_exposes_editor_snapshot_and_routes_editor_commands() {
    let mut handler = RuntimeDesktopHandler::new(startup());
    assert_eq!(handler.dispatch(ShellAction::CaptureRegion), "正在取景截图");
    let snapshot = loop {
        let _ = handler.poll();
        if let Some(snapshot) = handler.editor_snapshot() {
            break snapshot;
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(snapshot.extent(), (160, 96));
    assert_eq!(snapshot.preview_extent(), snapshot.extent());
    assert_eq!(
        snapshot.preview_pixels().len(),
        usize::try_from(snapshot.preview_extent().0)
            .unwrap()
            .saturating_mul(usize::try_from(snapshot.preview_extent().1).unwrap())
            .saturating_mul(4)
    );
    let first_revision = snapshot.revision();
    assert!(
        handler
            .dispatch_editor(EditorCommand::Select(RectPx::new(2, 3, 8, 9)))
            .committed
    );
    for _ in 0..100 {
        let _ = handler.poll();
        if let Some(snapshot) = handler.editor_snapshot()
            && snapshot.revision() != first_revision
        {
            assert!(snapshot.screenshot_available());
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("editor annotation did not publish a newer revision");
}

#[test]
fn stale_capture_translation_is_rejected_and_recorded_for_editor_status() {
    let mut runtime = startup();
    runtime.capture.capture(Revision::new(7)).unwrap();
    runtime
        .capture
        .editor_mut()
        .unwrap()
        .add_occlusion(RectPx::new(1, 1, 4, 4), MaskColor::new(0, 0, 0))
        .unwrap();
    assert!(!runtime.apply_capture_translation(Revision::new(7), "late translation"));
    assert_eq!(
        runtime.capture.stale_translation_revision(),
        Some(Revision::new(7))
    );
    assert!(
        runtime
            .capture
            .editor()
            .unwrap()
            .language_result()
            .is_none()
    );
}

#[test]
fn desktop_handler_captures_and_translates_region_through_offline_bridge() {
    let mut handler = RuntimeDesktopHandler::new(startup());
    assert_eq!(
        handler.dispatch(ShellAction::CaptureTranslation),
        "正在截图并翻译"
    );
    let mut statuses = Vec::new();
    for _ in 0..150 {
        if let Some(status) = handler.poll() {
            statuses.push(status);
            if statuses.last().unwrap() == "请拖动框选需要的区域" {
                for _ in 0..100 {
                    if handler.editor_snapshot().is_some() {
                        handler.dispatch_editor(EditorCommand::Select(RectPx::new(0, 0, 8, 8)));
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            if statuses.iter().any(|status| status == "截图翻译完成") {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        statuses
            .iter()
            .any(|status| status == "截图已捕获，正在翻译")
    );
    assert!(statuses.iter().any(|status| status == "截图翻译完成"));
}

#[test]
fn commit_selection_translate_overlays_blocks_in_place_and_preserves_crop_origin() {
    let mut runtime = startup();
    runtime.handle_capture_action(ShellAction::CaptureRegion, Ticket::new(1, 1, 7, 1));
    assert_eq!(
        build_editor_snapshot(&runtime).intent,
        fb_ui::CaptureIntent::Screenshot
    );
    let rect = RectPx::new(0, 0, 24, 16);
    handle_editor_command(
        &mut runtime,
        EditorCommand::CommitSelection {
            rect,
            next: fb_ui::PostSelectAction::TranslateOverlay,
        },
    );
    let events = runtime.poll_language_events();
    assert!(events.iter().any(|e| matches!(
        e,
        RuntimeLanguageEvent::CaptureTranslation { text, .. } if text == "你好"
    )));
    let snap = build_editor_snapshot(&runtime);
    assert!(!snap.selecting);
    assert_eq!(snap.crop_origin, (0, 0));
    assert_eq!(snap.overlay_blocks.len(), 1);
    assert_eq!(snap.overlay_blocks[0].translation.as_deref(), Some("你好"));
    assert_eq!(
        runtime.capture.last_composite().unwrap().extent(),
        PixelExtent::new(24, 16)
    );
    let overlaid_pixels = runtime.capture.last_composite().unwrap().rgba8().to_vec();

    // Toggling in-place overlay restores the clean original pixels without losing blocks
    handle_editor_command(&mut runtime, EditorCommand::ToggleTranslationOverlay);
    assert!(!runtime.capture.show_translation_overlay);
    assert_ne!(
        runtime.capture.last_composite().unwrap().rgba8(),
        overlaid_pixels.as_slice()
    );

    // Adding an occlusion invalidates all overlaid blocks for privacy and succeeds cleanly
    let status = handle_editor_command(
        &mut runtime,
        EditorCommand::ApplyAnnotation {
            tool: EditorTool::Occlusion,
            rect: RectPx::new(0, 0, 6, 6),
        },
    );
    assert_eq!(status, "标注已添加");
    assert!(runtime.capture.overlay_blocks.is_empty());
    assert!(runtime.capture.original.is_none());
    assert!(!runtime.capture.attach_language);
    assert!(runtime.capture.editor().unwrap().has_edits());
    assert!(runtime.capture.editor().unwrap().language_revision() > Revision::new(2));
}

#[test]
fn flip_translation_target_retranslates_all_overlay_blocks() {
    let mut runtime = startup();
    runtime.capture.capture(Revision::new(3)).unwrap();
    handle_editor_command(&mut runtime, EditorCommand::TranslateSelection);
    runtime.poll_language_events();
    assert_eq!(runtime.capture.original_target, SelectionLanguage::Chinese);
    assert_eq!(
        runtime.capture.overlay_blocks[0].translation.as_deref(),
        Some("你好")
    );

    handle_editor_command(&mut runtime, EditorCommand::FlipTranslationTarget);
    assert_eq!(runtime.capture.original_target, SelectionLanguage::English);
    let events = runtime.poll_language_events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, RuntimeLanguageEvent::CaptureTranslation { .. }))
    );
    assert!(runtime.capture.overlay_blocks[0].translation.is_some());
}

#[test]
fn commit_selection_with_directed_arrow_and_freehand_brush_renders_first_mark() {
    let mut runtime = startup();
    runtime.handle_capture_action(ShellAction::CaptureRegion, Ticket::new(1, 1, 7, 1));
    handle_editor_command(
        &mut runtime,
        EditorCommand::CommitSelection {
            rect: RectPx::new(10, 10, 60, 40),
            next: fb_ui::PostSelectAction::ApplyDirectedArrow {
                start: (45, 30),
                end: (5, 5),
            },
        },
    );
    assert_eq!(runtime.capture.editor().unwrap().annotations().len(), 1);
    handle_editor_command(
        &mut runtime,
        EditorCommand::ApplyBrushStroke {
            points: vec![(2, 20), (12, 22), (24, 18)],
        },
    );
    assert_eq!(runtime.capture.editor().unwrap().annotations().len(), 2);
}
