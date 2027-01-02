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
fn number_styles_and_renumbering_survive_move_delete_history_and_flattening() {
    use fb_core::{AnnotationColor, AnnotationStyle, AnnotationThickness};
    let mut runtime = startup();
    runtime.capture.capture(Revision::new(1)).unwrap();
    for x in [4, 48, 100] {
        handle_editor_command(
            &mut runtime,
            EditorCommand::ApplyAnnotation {
                tool: EditorTool::Number,
                rect: RectPx::new(x, 22, 32, 32),
            },
        );
    }
    let ids: Vec<_> = runtime
        .capture
        .editor()
        .unwrap()
        .annotations()
        .iter()
        .map(|m| m.id)
        .collect();
    let verify = |runtime: &Runtime, number, x: usize| {
        let rendered = runtime.capture.last_composite().unwrap().rgba8();
        let badge = AnnotationStyle::default().number_pixels(number, 32);
        for row in 5..27 {
            let dst = (160 * (row + 22) + x + 5) * 4;
            let src = (row * 32 + 5) * 4;
            assert_eq!(&rendered[dst..dst + 22 * 4], &badge[src..src + 22 * 4]);
        }
    };
    verify(&runtime, 3, 100);
    handle_editor_command(&mut runtime, EditorCommand::DeleteAnnotation(ids[1]));
    verify(&runtime, 2, 100);
    handle_editor_command(&mut runtime, EditorCommand::Undo);
    verify(&runtime, 3, 100);
    handle_editor_command(&mut runtime, EditorCommand::Redo);
    verify(&runtime, 2, 100);
    handle_editor_command(&mut runtime, EditorCommand::MoveAnnotation(ids[2], 111, 22));
    verify(&runtime, 2, 111);
    let style = AnnotationStyle::new(AnnotationColor::BLUE, AnnotationThickness::Large);
    handle_editor_command(
        &mut runtime,
        EditorCommand::UpdateAnnotationStyle { id: ids[2], style },
    );
    let snapshot = build_editor_snapshot(&runtime);
    let mark = &snapshot.preview_annotations()[1];
    assert_eq!(mark.id(), ids[2]);
    assert_eq!(mark.style(), style);
    assert_eq!(mark.rect(), RectPx::new(105, 16, 45, 45));
    let rendered = runtime
        .capture
        .confirmed_output(snapshot.revision())
        .unwrap();
    assert!(
        rendered
            .rgba8()
            .as_chunks::<4>()
            .0
            .contains(&style.color.rgba())
    );
    handle_editor_command(&mut runtime, EditorCommand::Undo);
    verify(&runtime, 2, 111);
}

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
fn ocr_copy_ack_finishes_an_annotated_session_without_a_discard_prompt() {
    let mut runtime = startup();
    runtime.capture.capture(Revision::new(1)).unwrap();
    handle_editor_command(
        &mut runtime,
        EditorCommand::ApplyAnnotation {
            tool: EditorTool::Ellipse,
            rect: RectPx::new(10, 10, 60, 40),
        },
    );
    let preview = build_editor_snapshot(&runtime);
    assert!(preview.unsaved);
    assert_eq!(
        runtime.capture.editor().unwrap().annotations()[0].kind,
        AnnotationKind::Ellipse
    );
    assert_eq!(
        handle_editor_command(&mut runtime, EditorCommand::FinishOcrCopy),
        "文字已复制"
    );
    assert!(!runtime.capture.capture_active());
    assert!(!build_editor_snapshot(&runtime).screenshot_available());
}

#[test]
fn saving_from_selection_publishes_only_the_crop_and_closes_the_editor() {
    let mut runtime = startup();
    runtime.handle_capture_action(ShellAction::CaptureRegion, Ticket::new(1, 1, 7, 1));
    let path = std::env::temp_dir().join(format!(
        "浮豆-crop-{}-{}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let status = handle_editor_command(
        &mut runtime,
        EditorCommand::CommitSelection {
            rect: RectPx::new(10, 10, 110, 60),
            next: fb_ui::PostSelectAction::SaveTo {
                path: path.clone(),
                replace: false,
            },
        },
    );
    assert_eq!(status, "PNG 已保存");
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(&bytes[16..20], &110_u32.to_be_bytes());
    assert_eq!(&bytes[20..24], &60_u32.to_be_bytes());
    assert!(runtime.capture.last_composite().is_none());
    assert!(!runtime.capture.capture_active());
}

#[cfg(windows)]
#[test]
fn text_font_edits_are_rendered_in_the_export_and_undo_history() {
    let mut runtime = startup();
    runtime.capture.capture(Revision::new(1)).unwrap();
    let style = fb_core::AnnotationStyle {
        font_family: Some("Arial"),
        ..Default::default()
    };
    handle_editor_command(&mut runtime, EditorCommand::SetAnnotationStyle(style));
    handle_editor_command(
        &mut runtime,
        EditorCommand::AddText {
            rect: RectPx::new(2, 2, 150, 80),
            text: "Wii 浮豆".into(),
        },
    );
    let first = runtime.capture.last_composite().unwrap().rgba8().to_vec();
    let id = runtime.capture.editor().unwrap().annotations()[0].id;
    let changed = fb_core::AnnotationStyle {
        font_family: Some("Consolas"),
        ..style
    };
    handle_editor_command(
        &mut runtime,
        EditorCommand::UpdateAnnotationStyle { id, style: changed },
    );
    let second = runtime.capture.last_composite().unwrap().rgba8().to_vec();
    assert!(
        first != second,
        "font change must affect the composite pixels"
    );
    handle_editor_command(&mut runtime, EditorCommand::Undo);
    assert_eq!(
        runtime.capture.editor().unwrap().annotations()[0].style,
        style
    );
    assert!(runtime.capture.last_composite().unwrap().rgba8() == first);
    handle_editor_command(&mut runtime, EditorCommand::Redo);
    let preview = runtime.capture.last_composite().unwrap();
    assert!(preview.rgba8() == second);
    let expected = fb_image::encode_png(&preview.as_masked_crop()).unwrap();
    assert!(runtime.capture.submit_png(preview.revision()).unwrap() == expected);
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
    let canvas = build_editor_snapshot(&runtime);
    assert!(
        canvas.preview_pixels() == before,
        "the base must not contain a baked-in arrow"
    );
    assert_eq!(canvas.preview_annotations().len(), 1);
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
fn wheel_burst_and_close_never_require_an_invisible_discard_dialog() {
    let mut handler = RuntimeDesktopHandler::new(startup());
    let (sender, receiver) = mpsc::sync_channel(4);
    let real = handler.commands.replace(sender);
    let capture = CaptureId::new(19);
    let revision = Revision::new(3);
    handler.current_preview = Some((capture, revision, Arc::new(AtomicBool::new(true))));
    for _ in 0..2 {
        assert!(
            handler
                .dispatch_editor(EditorCommand::Scroll(fb_ui::ScrollAction::Step {
                    upward: false
                }))
                .committed
        );
    }
    let (_, RuntimeCommand::Editor { request, .. }) = receiver.try_recv().unwrap() else {
        panic!("expected scroll")
    };
    let mut snapshot = fb_ui::EditorSnapshot::new(160, 160, revision);
    snapshot.capture_id = capture;
    snapshot.selecting = true;
    snapshot.processed_request = request;
    snapshot.set_screenshot_available(true);
    snapshot.scrolling = Some(fb_ui::ScrollPreview {
        crop: RectPx::new(0, 0, 160, 160),
        auto_crop: true,
        automatic: false,
        upward: false,
        status: "滚动",
    });
    *handler.editor_snapshot.lock().unwrap() = Some(snapshot);
    assert!(handler.editor_snapshot().is_none());
    assert!(!handler.has_unsaved_editor());
    assert!(handler.dispatch_editor(EditorCommand::Cancel).committed);
    assert!(handler.current_preview.is_none());
    handler.commands = real;
}

#[test]
fn saturated_worker_never_retries_output_with_a_new_preview() {
    let mut handler = RuntimeDesktopHandler::new(startup());
    let (sender, receiver) = mpsc::sync_channel(1);
    sender
        .try_send((0, RuntimeCommand::Translate(None)))
        .unwrap();
    let real = handler.commands.replace(sender);
    let capture = CaptureId::new(4);
    handler.current_preview = Some((capture, Revision::new(1), Arc::new(AtomicBool::new(true))));
    let response = handler.dispatch_editor(EditorCommand::CopyPng);
    assert!(!response.committed && response.status.contains("重试"));
    let draft = EditorCommand::CommitDraft(fb_ui::DraftCommit {
        token: 23,
        based_on: Revision::new(1),
        mark: None,
        crop: None,
        rect: RectPx::new(1, 2, 40, 40),
        text: "a".into(),
        style: Default::default(),
    });
    let response = handler.dispatch_editor(draft.clone());
    assert!(!response.committed && response.status.contains("重试"));
    let mut updated = fb_ui::EditorSnapshot::new(100, 100, Revision::new(2));
    updated.capture_id = capture;
    updated.set_screenshot_available(true);
    *handler.editor_snapshot.lock().unwrap() = Some(updated);
    assert_eq!(
        handler.editor_snapshot().unwrap().revision(),
        Revision::new(2)
    );
    assert!(receiver.try_recv().is_ok());
    assert!(!handler.dispatch_editor(draft).committed);
    assert!(handler.editor_snapshot().is_none());
    assert!(receiver.try_recv().is_err());
    handler.commands = real;
}

#[test]
fn style_after_undo_measures_the_restored_text_without_replacing_it() {
    let mut runtime = startup();
    runtime.capture.capture(Revision::new(1)).unwrap();
    let rect = RectPx::new(1, 1, 100, 50);
    handle_editor_command(
        &mut runtime,
        EditorCommand::AddText {
            rect,
            text: "A".into(),
        },
    );
    let id = runtime.capture.editor().unwrap().annotations()[0].id;
    let based_on = runtime.capture.current_revision().unwrap();
    handle_editor_command(
        &mut runtime,
        EditorCommand::CommitDraft(fb_ui::DraftCommit {
            token: 1,
            based_on,
            mark: Some(id),
            crop: None,
            rect,
            text: "B".into(),
            style: Default::default(),
        }),
    );
    assert_eq!(
        runtime.capture.editor().unwrap().annotations()[0].kind,
        AnnotationKind::Text("B".into())
    );
    handle_editor_command(&mut runtime, EditorCommand::Undo);
    let style = fb_core::AnnotationStyle {
        thickness: fb_core::AnnotationThickness::Large,
        ..Default::default()
    };
    handle_editor_command(
        &mut runtime,
        EditorCommand::UpdateAnnotationStyle { id, style },
    );
    let mark = &runtime.capture.editor().unwrap().annotations()[0];
    assert_eq!(mark.kind, AnnotationKind::Text("A".into()));
    assert_eq!(
        mark.rect,
        fb_ui::fit_annotation_text("A", style, 100, rect, RectPx::new(0, 0, 160, 96))
    );
}

#[test]
fn rapid_nudges_and_style_edits_are_serialized_by_the_real_desktop_handler() {
    let mut handler = RuntimeDesktopHandler::new(startup());
    let (wake, ready) = mpsc::channel();
    handler.set_waker(Arc::new(move || {
        let _ = wake.send(());
    }));
    let wait = |handler: &mut RuntimeDesktopHandler| {
        let end = std::time::Instant::now() + Duration::from_secs(4);
        loop {
            ready
                .recv_timeout(end.saturating_duration_since(std::time::Instant::now()))
                .expect("worker acknowledgement");
            while handler.poll().is_some() {}
            if let Some(snapshot) = handler.editor_snapshot() {
                return snapshot;
            }
        }
    };
    handler.dispatch(ShellAction::CaptureRegion);
    assert!(wait(&mut handler).selecting);
    handler.dispatch_editor(EditorCommand::CommitSelection {
        rect: RectPx::new(2, 3, 120, 72),
        next: fb_ui::PostSelectAction::ApplyAnnotation {
            tool: EditorTool::Rectangle,
            rect: RectPx::new(5, 5, 48, 30),
        },
    });
    let snapshot = wait(&mut handler);
    let id = snapshot.preview_annotations()[0].id();
    let style = fb_core::AnnotationStyle {
        color: fb_core::AnnotationColor::BLUE,
        ..Default::default()
    };
    let last = fb_core::AnnotationStyle {
        thickness: fb_core::AnnotationThickness::Large,
        ..style
    };
    for cmd in [
        EditorCommand::MoveAnnotation(id, 6, 5),
        EditorCommand::MoveAnnotation(id, 7, 5),
        EditorCommand::UpdateAnnotationStyle { id, style },
        EditorCommand::UpdateAnnotationStyle { id, style: last },
    ] {
        assert!(handler.dispatch_editor(cmd).committed);
    }
    let latest = wait(&mut handler);
    assert_eq!(latest.preview_annotations()[0].rect().x, 7);
    assert_eq!(latest.preview_annotations()[0].style(), last);
    assert_eq!(latest.revision().value(), snapshot.revision().value() + 4);
    handler.dispatch_editor(EditorCommand::Undo);
    let undone = wait(&mut handler);
    assert_eq!(undone.history_completed, 1);
    assert_eq!(undone.preview_annotations()[0].style(), style);
}

#[test]
fn a_confirmed_empty_draft_removes_the_original_and_undo_restores_it() {
    let mut rt = startup();
    rt.capture.capture(Revision::new(1)).unwrap();
    let rect = RectPx::new(2, 3, 120, 50);
    handle_editor_command(
        &mut rt,
        EditorCommand::AddText {
            rect,
            text: "原内容".into(),
        },
    );
    let id = rt.capture.editor().unwrap().annotations()[0].id;
    let based_on = rt.capture.current_revision().unwrap();
    let commit = |mark, token| {
        EditorCommand::CommitDraft(fb_ui::DraftCommit {
            token,
            based_on,
            mark: Some(mark),
            text: String::new(),
            rect,
            crop: None,
            style: Default::default(),
        })
    };
    handle_editor_command(&mut rt, commit(id + 1, 6));
    assert_eq!(
        build_editor_snapshot(&rt).draft_receipt,
        Some(fb_ui::DraftReceipt {
            token: 6,
            committed: None
        })
    );
    handle_editor_command(&mut rt, commit(id, 7));
    let snapshot = build_editor_snapshot(&rt);
    assert_eq!(
        snapshot.draft_receipt,
        Some(fb_ui::DraftReceipt {
            token: 7,
            committed: Some(snapshot.revision())
        })
    );
    assert!(snapshot.preview_annotations().is_empty());
    handle_editor_command(&mut rt, EditorCommand::Undo);
    assert!(
        matches!(&rt.capture.editor().unwrap().annotations()[0].kind,AnnotationKind::Text(text) if text=="原内容")
    );
}

#[test]
fn switching_tools_without_drawing_keeps_the_current_preview_saveable() {
    let mut handler = RuntimeDesktopHandler::new(startup());
    let (wake, ready) = mpsc::channel();
    handler.set_waker(Arc::new(move || {
        let _ = wake.send(());
    }));
    let wait_preview = |handler: &mut RuntimeDesktopHandler| {
        let end = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            ready
                .recv_timeout(end.saturating_duration_since(std::time::Instant::now()))
                .unwrap();
            while handler.poll().is_some() {}
            if let Some(snapshot) = handler.editor_snapshot() {
                return snapshot;
            }
        }
    };
    handler.dispatch(ShellAction::CaptureRegion);
    assert!(wait_preview(&mut handler).selecting);
    handler.dispatch_editor(EditorCommand::Select(RectPx::new(2, 3, 80, 52)));
    assert!(!wait_preview(&mut handler).selecting);
    handler.dispatch_editor(EditorCommand::SetTool(EditorTool::Text));
    let path = std::env::temp_dir().join(format!(
        "floatbean-change-tool-{}-{}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    handler.dispatch_editor(EditorCommand::SaveTo {
        path: path.clone(),
        replace: false,
    });
    assert!(handler.output_in_flight());
    let snapshot = wait_preview(&mut handler);
    assert!(!handler.output_in_flight());
    assert!(!snapshot.screenshot_available());
    let image = std::fs::read(&path).expect("a tool switch must not revoke PNG export");
    std::fs::remove_file(path).unwrap();
    assert_eq!(&image[..8], b"\x89PNG\r\n\x1a\n");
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
