//! Editor snapshots, commands and export at the desktop runtime boundary.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use super::{CaptureRuntime, Runtime};
use fb_core::{RectPx, Revision};
use fb_image::AnnotationKind;
use fb_ui::{EditorCommand, EditorSnapshot, EditorTool, PreviewAnnotation, ShellAction};

pub(super) fn publish_editor_snapshot(
    runtime: &Runtime,
    target: &Mutex<Option<EditorSnapshot>>,
    privacy_epoch: &AtomicU64,
    epoch: u64,
) {
    let snapshot = build_editor_snapshot(runtime);
    // Session lock clears this same slot. A slow pixel copy must not refill it
    // after the UI has already discarded the previous session.
    let mut slot = target.lock().expect("editor snapshot lock poisoned");
    if epoch == privacy_epoch.load(Ordering::Acquire) {
        *slot = Some(snapshot);
    }
}

pub(super) fn build_editor_snapshot(runtime: &Runtime) -> EditorSnapshot {
    if let (Some(frame), Some(receipt)) =
        (&runtime.capture.frozen_frame, &runtime.capture.last_receipt)
    {
        let mut snapshot = EditorSnapshot::new(frame.width, frame.height, receipt.revision);
        snapshot.capture_id = receipt.capture_id;
        snapshot.intent = runtime.capture.capture_intent;
        snapshot.display_id = runtime.capture.display_id;
        snapshot.display_extent = runtime.capture.display_extent;
        snapshot.display_scale_percent = runtime.capture.display_scale_percent;
        snapshot.crop_origin = runtime.capture.crop_origin;
        snapshot.selecting = true;
        snapshot.snap_windows = runtime.capture.snap_windows.clone();
        snapshot.scroll_error = runtime.capture.scroll_error;
        #[cfg(windows)]
        {
            snapshot.can_scroll = !runtime.capture.windows.is_empty()
                && frame.status == fb_image::FrameStatus::Ready
                && snapshot.intent == fb_ui::CaptureIntent::Screenshot;
            snapshot.scrolling = runtime.capture.scrolling.as_ref().map(|s| s.preview);
            snapshot.scroll_viewport = runtime
                .capture
                .scrolling
                .as_ref()
                .and_then(|s| s.viewport());
            snapshot.scroll_permit = runtime.capture.scrolling.as_ref().map(|s| s.permit.clone());
            snapshot.scroll_shield_ready = runtime
                .capture
                .scrolling
                .as_ref()
                .and_then(|s| s.shield_receipt());
            snapshot.scroll_input_blocked = runtime
                .capture
                .scrolling
                .as_ref()
                .is_some_and(|s| s.input_blocked());
        }
        if let Some(crop) = runtime.capture.long_crop {
            snapshot.set_long_crop(crop);
        }
        snapshot.processed_request = runtime.capture.processed_request;
        snapshot.history_completed = runtime.capture.history_completed;
        snapshot.draft_receipt = runtime.capture.draft_receipt;
        snapshot.set_annotation_style(runtime.capture.annotation_style);
        snapshot.set_redaction_mode(runtime.capture.redaction_mode);
        snapshot.set_screenshot_available(true);
        snapshot.set_preview_pixels(frame.rgba8.as_slice());
        return snapshot;
    }
    let Some(editor) = runtime.capture.editor() else {
        return EditorSnapshot::new(0, 0, Revision::new(0));
    };
    let extent = editor.extent();
    let mut snapshot = EditorSnapshot::new(extent.width, extent.height, editor.revision());
    snapshot.processed_request = runtime.capture.processed_request;
    snapshot.history_completed = runtime.capture.history_completed;
    snapshot.draft_receipt = runtime.capture.draft_receipt;
    snapshot.capture_id = runtime.capture.active_capture.expect("active editor");
    snapshot.intent = runtime.capture.capture_intent;
    snapshot.display_id = runtime.capture.display_id;
    snapshot.display_extent = runtime.capture.display_extent;
    snapshot.display_scale_percent = runtime.capture.display_scale_percent;
    snapshot.crop_origin = runtime.capture.crop_origin;
    snapshot.long_image = runtime.capture.long_crop.is_some();
    snapshot.overlay_blocks = runtime.capture.overlay_blocks.clone();
    snapshot.show_translation_overlay = runtime.capture.show_translation_overlay;
    if !runtime.capture.overlay_blocks.is_empty()
        && (runtime.capture.active_block_index.is_some()
            || !runtime.capture.pending_block_translations.is_empty())
    {
        let total = runtime.capture.overlay_blocks.len();
        let done = runtime
            .capture
            .overlay_blocks
            .iter()
            .filter(|b| b.translation.is_some())
            .count();
        snapshot.translation_progress = Some((done, total));
    }
    snapshot.attached_language = runtime.capture.attach_language;
    snapshot.recognizing = runtime.capture_translation_ticket.is_some();
    snapshot.translating = snapshot.recognizing && runtime.capture.original.is_some();
    if let Some((version, text)) = &runtime.capture.original {
        snapshot.set_original(*version, text);
        snapshot.target = runtime.capture.original_target;
    }
    snapshot.unsaved = (runtime.capture.attach_language
        || editor.has_edits()
        || !runtime.capture.text_input.is_empty())
        && runtime.capture.saved_revision != Some(editor.revision());
    snapshot.set_annotation_style(runtime.capture.annotation_style);
    snapshot.set_redaction_mode(runtime.capture.redaction_mode);
    snapshot.redactions_committed = runtime.capture.redactions_committed;
    snapshot.set_screenshot_available(true);
    snapshot.set_status("编辑中");
    snapshot.restore_text(runtime.capture.text_input());
    if let Some(composite) = runtime.capture.last_composite()
        && let Some(background) = editor.preview_background(composite)
    {
        snapshot.set_preview_extent(composite.extent().width, composite.extent().height);
        snapshot.set_preview_pixels(background);
        snapshot.set_redaction_rects(editor.redaction_rects().collect());
    }
    let mut number = 0;
    let annotations = editor
        .annotations()
        .iter()
        .map(|annotation| {
            use fb_ui::PreviewGeometry as G;
            let r = annotation.rect;
            let start = (r.x, r.y);
            let end = (r.x + r.width as i32 - 1, r.y + r.height as i32 - 1);
            let geometry = match &annotation.kind {
                AnnotationKind::Number => {
                    number += 1;
                    G::Number(number)
                }
                AnnotationKind::Rectangle => G::Rectangle,
                AnnotationKind::Ellipse => G::Ellipse,
                AnnotationKind::Text(text) => G::Text(text.clone()),
                AnnotationKind::Arrow => G::Arrow { start, end },
                AnnotationKind::DirectedArrow { start, end } => G::Arrow {
                    start: *start,
                    end: *end,
                },
                AnnotationKind::Brush => G::Brush(vec![start, end]),
                AnnotationKind::Freehand(points) => G::Brush(points.clone()),
            };
            PreviewAnnotation::new(annotation.id, r)
                .with_geometry(geometry)
                .with_style(annotation.style)
        })
        .collect::<Vec<_>>();
    snapshot.set_preview_annotations(annotations);
    if let Some(actual) = runtime.capture.stale_translation_revision() {
        snapshot.mark_stale(actual);
    }
    if let Some(result) = editor.language_result() {
        snapshot.set_translation(result.text());
    }
    snapshot
}

pub(super) struct StickerCopy(pub(super) fb_image::MaskedCrop);
impl fb_ui::StickerSource for StickerCopy {
    fn extent(&self) -> (u32, u32) {
        let size = self.0.extent();
        (size.width, size.height)
    }
    fn rgba(&self) -> &[u8] {
        self.0.rgba8()
    }
    fn export(
        &self,
        path: Option<std::path::PathBuf>,
        allow_replace: bool,
        valid: Arc<AtomicBool>,
    ) -> String {
        let mut protocol = fb_image::SubmissionProtocol::new(self.0.source_revision());
        protocol.authorize_preview(valid);
        if let Some(path) = path {
            return match save_selected(&mut protocol, &self.0, &path, allow_replace) {
                Ok(_) => "贴图已保存",
                Err(fb_image::SubmitError::Cancelled) => "已取消保存贴图",
                Err(_) => "未保存，请换个位置",
            }
            .into();
        }
        #[cfg(windows)]
        {
            let mut sink = fb_win::WindowsClipboard {
                image: &self.0,
                authorization: protocol.clone(),
            };
            if protocol.copy_to_clipboard(&self.0, &mut sink).is_ok() {
                return "已复制贴图到剪贴板".into();
            }
        }
        "未复制贴图，请重试或另存为".into()
    }
}

pub(super) fn save_selected(
    protocol: &mut fb_image::SubmissionProtocol,
    image: &fb_image::MaskedCrop,
    path: &std::path::Path,
    allow_replace: bool,
) -> Result<std::path::PathBuf, fb_image::SubmitError> {
    protocol.begin(image)?;
    let replace = path.try_exists()?;
    if replace && !allow_replace {
        return Err(fb_image::SubmitError::Cancelled);
    }
    #[cfg(windows)]
    {
        protocol.save_with(image, path, |temp, destination| {
            if !cfg!(test) && !fb_win::interactive_session() {
                return Err(std::io::Error::other("当前会话已锁定"));
            }
            fb_win::publish_png(temp, destination, replace)
        })
    }
    #[cfg(not(windows))]
    protocol.save_exact(image, path, replace)
}

fn points_bounds(points: &[(i32, i32)]) -> Option<RectPx> {
    let &(first_x, first_y) = points.first()?;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (first_x, first_y, first_x, first_y);
    for &(x, y) in &points[1..] {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    Some(RectPx::new(
        min_x,
        min_y,
        u32::try_from(max_x.saturating_sub(min_x).saturating_add(1)).unwrap_or(1),
        u32::try_from(max_y.saturating_sub(min_y).saturating_add(1)).unwrap_or(1),
    ))
}

fn apply_directed_arrow(
    capture: &mut CaptureRuntime,
    start: (i32, i32),
    end: (i32, i32),
) -> String {
    let Some(rect) = points_bounds(&[start, end]) else {
        return "标注区域为空".into();
    };
    let style = capture.annotation_style;
    let result = capture
        .editor_mut()
        .ok_or(fb_image::EditError::Cancelled)
        .and_then(|editor| {
            editor.add_annotation_with_style(
                AnnotationKind::DirectedArrow { start, end },
                rect,
                style,
            )?;
            Ok(editor.revision())
        })
        .and_then(|next| {
            capture.rebuild_composite(next)?;
            capture.submit = Some(fb_image::SubmissionProtocol::new(next));
            Ok(())
        });
    match result {
        Ok(()) => "标注已添加".into(),
        Err(fb_image::EditError::StaleRevision { .. }) => "编辑器版本已过期".into(),
        Err(error) => format!("标注失败：{error:?}"),
    }
}

fn apply_brush_stroke(capture: &mut CaptureRuntime, points: Vec<(i32, i32)>) -> String {
    let Some(rect) = points_bounds(&points) else {
        return "标注区域为空".into();
    };
    let style = capture.annotation_style;
    let result = capture
        .editor_mut()
        .ok_or(fb_image::EditError::Cancelled)
        .and_then(|editor| {
            editor.add_annotation_with_style(AnnotationKind::Freehand(points), rect, style)?;
            Ok(editor.revision())
        })
        .and_then(|next| {
            capture.rebuild_composite(next)?;
            capture.submit = Some(fb_image::SubmissionProtocol::new(next));
            Ok(())
        });
    match result {
        Ok(()) => "标注已添加".into(),
        Err(fb_image::EditError::StaleRevision { .. }) => "编辑器版本已过期".into(),
        Err(error) => format!("标注失败：{error:?}"),
    }
}

fn apply_annotation(
    capture: &mut CaptureRuntime,
    revision: Revision,
    tool: EditorTool,
    rect: RectPx,
    text: Option<String>,
) -> String {
    if rect.width == 0 || rect.height == 0 {
        return "标注区域为空".into();
    }
    let kind = match tool {
        EditorTool::Number => Some(AnnotationKind::Number),
        EditorTool::Arrow => Some(AnnotationKind::Arrow),
        EditorTool::Rectangle => Some(AnnotationKind::Rectangle),
        EditorTool::Ellipse => Some(AnnotationKind::Ellipse),
        EditorTool::Brush => Some(AnnotationKind::Brush),
        EditorTool::Text => Some(AnnotationKind::Text(
            text.unwrap_or_else(|| capture.text_input().to_owned()),
        )),
        EditorTool::Occlusion => None,
        EditorTool::Select => return "请先选择标注工具".into(),
    };
    let style = capture.annotation_style;
    let redaction_mode = capture.redaction_mode;
    let result = if let Some(kind) = kind {
        capture
            .editor_mut()
            .ok_or(fb_image::EditError::Cancelled)
            .and_then(|editor| {
                editor.add_annotation_with_style(kind, rect, style)?;
                Ok(editor.revision())
            })
            .and_then(|next| {
                capture.rebuild_composite(next)?;
                capture.submit = Some(fb_image::SubmissionProtocol::new(next));
                Ok(())
            })
    } else {
        capture.add_redaction(revision, rect, redaction_mode)
    };
    match result {
        Ok(()) => "标注已添加".into(),
        Err(fb_image::EditError::StaleRevision { .. }) => "编辑器版本已过期".into(),
        Err(error) => format!("标注失败：{error:?}"),
    }
}

#[cfg(test)]
pub(super) fn handle_editor_command(runtime: &mut Runtime, command: EditorCommand) -> String {
    handle_editor_command_with_auth(runtime, command, None)
}

fn commit_draft(
    capture: &mut CaptureRuntime,
    revision: Revision,
    mut draft: fb_ui::DraftCommit,
) -> Result<Revision, fb_image::EditError> {
    if draft.based_on != revision {
        return Err(fb_image::EditError::StaleRevision {
            expected: draft.based_on,
            actual: revision,
        });
    }
    let deleting = draft.text.trim().is_empty();
    if deleting && draft.mark.is_none() {
        return Err(fb_image::EditError::EmptyText);
    }
    if let Some(crop) = draft.crop {
        if capture.frozen_frame.is_none()
            || draft.mark.is_some()
            || draft.rect.width == 0
            || draft.rect.height == 0
            || draft.rect.x < 0
            || draft.rect.y < 0
            || draft.rect.x as u64 + draft.rect.width as u64 > crop.width as u64
            || draft.rect.y as u64 + draft.rect.height as u64 > crop.height as u64
        {
            return Err(fb_image::EditError::OutOfBounds);
        }
        capture.select(revision, crop)?;
        capture.translate_after_selection = None;
    }
    let editor = capture.editor_mut().ok_or(fb_image::EditError::Cancelled)?;
    if let Some(id) = draft.mark {
        if deleting {
            if !editor
                .annotations()
                .iter()
                .any(|m| m.id == id && matches!(m.kind, AnnotationKind::Text(_)))
            {
                return Err(fb_image::EditError::OutOfBounds);
            }
            editor.remove_annotation(id)?;
        } else {
            editor.edit_text(id, draft.rect, std::mem::take(&mut draft.text), draft.style)?;
        }
    } else {
        editor.add_annotation_with_style(
            AnnotationKind::Text(std::mem::take(&mut draft.text)),
            draft.rect,
            draft.style,
        )?;
    }
    let next = editor.revision();
    capture.annotation_style = draft.style;
    capture.rebuild_composite(next)?;
    capture.submit = Some(fb_image::SubmissionProtocol::new(next));
    Ok(next)
}

pub(super) fn handle_editor_command_with_auth(
    runtime: &mut Runtime,
    command: EditorCommand,
    preview_auth: Option<Arc<AtomicBool>>,
) -> String {
    let Some(revision) = runtime.capture.current_revision() else {
        return "编辑器未打开".into();
    };
    if runtime.capture.frozen_display_changed() {
        runtime.capture.cancel_editor();
        return "显示器已变更，请重新取景".into();
    }
    #[cfg(windows)]
    if runtime.capture.scrolling.is_some()
        && !matches!(command, EditorCommand::Scroll(_) | EditorCommand::Cancel)
    {
        return "请先完成长截图".into();
    }
    if runtime.capture.frozen_frame.is_some()
        && !matches!(
            command,
            EditorCommand::Select(_)
                | EditorCommand::Scroll(_)
                | EditorCommand::CommitDraft(_)
                | EditorCommand::CommitSelection { .. }
                | EditorCommand::Cancel
                | EditorCommand::SetAnnotationStyle(_)
                | EditorCommand::SetRedactionMode(_)
        )
    {
        return "请先框选需要的区域".into();
    }
    match command {
        #[cfg(windows)]
        EditorCommand::Scroll(action) => runtime.capture.scroll_action(action),
        #[cfg(not(windows))]
        EditorCommand::Scroll(_) => "当前平台不支持长截图".into(),
        EditorCommand::CommitDraft(draft) => {
            let token = draft.token;
            let committed = commit_draft(&mut runtime.capture, revision, draft).ok();
            runtime.capture.draft_receipt = Some(fb_ui::DraftReceipt { token, committed });
            if committed.is_some() {
                "文字已应用".into()
            } else {
                "文字未应用，请重试".into()
            }
        }
        EditorCommand::CommitSelection { rect, next } => {
            if runtime.capture.frozen_frame.is_none() {
                return "选区已更改，请核对预览后重试".into();
            }
            if rect.width == 0 || rect.height == 0 {
                return "选区为空".to_owned();
            }
            if let Err(error) = runtime.capture.select(revision, rect) {
                return match error {
                    fb_image::EditError::StaleRevision { .. } => "编辑器版本已过期".to_owned(),
                    other => format!("选区失败：{other:?}"),
                };
            }
            runtime.capture.translate_after_selection = None;
            if let (Some(protocol), Some(valid)) =
                (runtime.capture.submit.as_mut(), preview_auth.clone())
            {
                protocol.authorize_preview(valid);
            }
            match next {
                fb_ui::PostSelectAction::EditTool(tool) => format!("已选择编辑工具：{tool:?}"),
                fb_ui::PostSelectAction::ApplyAnnotation { tool, rect } => {
                    let next_rev = runtime.capture.current_revision().unwrap_or(revision);
                    apply_annotation(&mut runtime.capture, next_rev, tool, rect, None)
                }
                fb_ui::PostSelectAction::ApplyDirectedArrow { start, end } => {
                    apply_directed_arrow(&mut runtime.capture, start, end)
                }
                fb_ui::PostSelectAction::ApplyBrushStroke { points } => {
                    apply_brush_stroke(&mut runtime.capture, points)
                }
                fb_ui::PostSelectAction::AddText { rect, text } => {
                    let next_rev = runtime.capture.current_revision().unwrap_or(revision);
                    apply_annotation(
                        &mut runtime.capture,
                        next_rev,
                        EditorTool::Text,
                        rect,
                        Some(text),
                    )
                }
                fb_ui::PostSelectAction::TranslateOverlay => runtime.extract_text(true),
                fb_ui::PostSelectAction::ExtractText => runtime.extract_text(false),
                fb_ui::PostSelectAction::CopyPng => {
                    handle_editor_command_with_auth(runtime, EditorCommand::CopyPng, preview_auth)
                }
                fb_ui::PostSelectAction::SaveTo { path, replace } => {
                    handle_editor_command_with_auth(
                        runtime,
                        EditorCommand::SaveTo { path, replace },
                        preview_auth,
                    )
                }
                fb_ui::PostSelectAction::CreateSticker => handle_editor_command_with_auth(
                    runtime,
                    EditorCommand::CreateSticker,
                    preview_auth,
                ),
            }
        }
        EditorCommand::TranslateSelection => runtime.extract_text(true),
        EditorCommand::ToggleTranslationOverlay => {
            runtime.capture.show_translation_overlay = !runtime.capture.show_translation_overlay;
            let Some(editor) = runtime.capture.editor_mut() else {
                return "编辑器未打开".into();
            };
            editor.output_options_changed();
            let next = editor.revision();
            let _ = runtime.capture.rebuild_composite(next);
            runtime.capture.submit = Some(fb_image::SubmissionProtocol::new(next));
            if runtime.capture.show_translation_overlay {
                "已显示原位译文".into()
            } else {
                "已切换为原图视图".into()
            }
        }
        EditorCommand::FlipTranslationTarget => runtime.flip_translation_target(),
        EditorCommand::AddText { rect, text } => apply_annotation(
            &mut runtime.capture,
            revision,
            EditorTool::Text,
            rect,
            Some(text),
        ),
        EditorCommand::SetTool(tool) => format!("已选择编辑工具：{tool:?}"),
        EditorCommand::SetAnnotationStyle(style) => {
            runtime.capture.annotation_style = style;
            "已更新标注样式".into()
        }
        EditorCommand::SetRedactionMode(mode) => {
            runtime.capture.redaction_mode = mode;
            format!("已切换安全擦除方式：{}", mode.label())
        }
        EditorCommand::OpenResult(_) | EditorCommand::PinTranslation => {
            "请在编辑器中查看译文".into()
        }
        EditorCommand::UpdateResult {
            revision,
            source,
            target,
            translation,
        } => {
            if runtime.capture.editor().unwrap().language_revision() != revision
                || runtime.capture.original.as_ref().map(|(v, _)| *v) != Some(revision)
            {
                return "截图已更改，译文已丢弃".into();
            }
            runtime.close_language();
            runtime.capture.original_target = target;
            runtime.capture.original = Some((revision, source));
            if let Some(text) = translation {
                runtime.apply_capture_translation(revision, &text);
                "译文已更新，可重新选择附文".into()
            } else {
                "已移除旧译文".into()
            }
        }
        EditorCommand::ExtractText => runtime.extract_text(false),
        EditorCommand::CloseLanguage => {
            runtime.close_language();
            "已关闭文字面板".into()
        }
        EditorCommand::OpenManualText => {
            runtime.close_language();
            runtime.capture.original = Some((
                runtime.capture.editor().unwrap().language_revision(),
                String::new(),
            ));
            "请输入或粘贴原文".into()
        }
        EditorCommand::ToggleLanguage(corrected) => {
            let capture = &mut runtime.capture;
            if capture.original.is_none() && capture.editor().unwrap().language_result().is_none() {
                return "请先提取文字".into();
            }
            if !capture.attach_language
                && let Some((_, text)) = &mut capture.original
            {
                if corrected.trim().is_empty() || corrected.len() > 16384 {
                    return "附文不能为空或超过 16 KiB".into();
                }
                *text = corrected;
            }
            capture.attach_language = !capture.attach_language;
            let editor = capture.editor_mut().unwrap();
            editor.output_options_changed();
            let next = editor.revision();
            if capture.rebuild_composite(next).is_ok() {
                "已更新附加文字".into()
            } else {
                capture.attach_language = false;
                let _ = capture.rebuild_composite(next);
                "无法附加文字，请缩短内容".into()
            }
        }
        EditorCommand::MoveAnnotation(id, _, _)
        | EditorCommand::EditArrow { id, .. }
        | EditorCommand::ResizeAnnotation(id, _)
        | EditorCommand::UpdateAnnotationStyle { id, .. }
        | EditorCommand::DeleteAnnotation(id) => {
            let updated_style = match &command {
                EditorCommand::UpdateAnnotationStyle { style, .. } => Some(*style),
                _ => None,
            };
            let scale = runtime.capture.display_scale_percent;
            let Some(editor) = runtime.capture.editor_mut() else {
                return "编辑器未打开".into();
            };
            let edit = match command {
                EditorCommand::MoveAnnotation(_, x, y) => editor.move_annotation(id, x, y),
                EditorCommand::ResizeAnnotation(_, rect) => editor.resize_annotation(id, rect),
                EditorCommand::EditArrow { start, end, .. } => editor.edit_arrow(id, start, end),
                EditorCommand::UpdateAnnotationStyle { style, .. } => {
                    // The displayed string may predate a queued undo. Measure
                    // only the worker's current text when applying a new font.
                    if let Some(mark) = editor.annotations().iter().find(|m| m.id == id)
                        && let AnnotationKind::Text(value) = &mark.kind
                        && (mark.style.thickness != style.thickness
                            || mark.style.font_family != style.font_family)
                    {
                        let extent = editor.extent();
                        let rect = fb_ui::fit_annotation_text(
                            value,
                            style,
                            scale,
                            mark.rect,
                            RectPx::new(0, 0, extent.width, extent.height),
                        );
                        editor.edit_text(id, rect, value.clone(), style)
                    } else {
                        editor.update_annotation_style_at_scale(id, style, scale)
                    }
                }
                _ => editor.remove_annotation(id),
            };
            let next = editor.revision();
            if edit.is_ok() && runtime.capture.rebuild_composite(next).is_ok() {
                if let Some(style) = updated_style {
                    runtime.capture.annotation_style = style;
                }
                runtime.capture.submit = Some(fb_image::SubmissionProtocol::new(next));
                "标注已更新".into()
            } else {
                "无法调整该标注".into()
            }
        }
        EditorCommand::SetText(text) => match runtime.capture.set_text(revision, text) {
            Ok(()) => "文字输入已更新".to_owned(),
            Err(fb_image::EditError::StaleRevision { .. }) => "编辑器版本已过期".to_owned(),
            Err(error) => format!("文字输入失败：{error:?}"),
        },
        EditorCommand::Select(rect) => {
            if rect.width == 0 || rect.height == 0 {
                "选区为空".to_owned()
            } else {
                match runtime.capture.select(revision, rect) {
                    Ok(()) => {
                        if let Some(ticket) = runtime.capture.translate_after_selection.take() {
                            runtime.handle_capture_action(ShellAction::CaptureTranslation, ticket)
                        } else {
                            format!("已选择 {}×{} 像素区域", rect.width, rect.height)
                        }
                    }
                    Err(fb_image::EditError::StaleRevision { .. }) => "编辑器版本已过期".to_owned(),
                    Err(error) => format!("选区失败：{error:?}"),
                }
            }
        }
        EditorCommand::ApplyAnnotation { tool, rect } => {
            let valid_occlusion = tool == EditorTool::Occlusion
                && rect.width > 0
                && rect.height > 0
                && runtime.capture.editor().is_some_and(|editor| {
                    let extent = editor.extent();
                    rect.x >= 0
                        && rect.y >= 0
                        && rect.x as u64 + rect.width as u64 <= u64::from(extent.width)
                        && rect.y as u64 + rect.height as u64 <= u64::from(extent.height)
                });
            let revision = if valid_occlusion {
                runtime.close_language();
                runtime.capture.current_revision().unwrap_or(revision)
            } else {
                revision
            };
            apply_annotation(&mut runtime.capture, revision, tool, rect, None)
        }
        EditorCommand::ApplyDirectedArrow { start, end } => {
            apply_directed_arrow(&mut runtime.capture, start, end)
        }
        EditorCommand::ApplyBrushStroke { points } => {
            apply_brush_stroke(&mut runtime.capture, points)
        }
        EditorCommand::Undo => run_history_step(runtime, revision, false),
        EditorCommand::Redo => run_history_step(runtime, revision, true),
        EditorCommand::Cancel | EditorCommand::ConfirmDiscard { .. } => {
            runtime.capture.cancel_editor();
            "编辑器已取消".to_owned()
        }
        EditorCommand::FinishOcrCopy => {
            if preview_auth
                .as_ref()
                .is_some_and(|valid| !valid.load(Ordering::Acquire))
            {
                return "画面已更新，请核对识别结果".into();
            }
            runtime.cancel_pending_capture();
            runtime.capture.complete_editor();
            "文字已复制".into()
        }
        EditorCommand::SubmitPng => "请先选择保存位置".into(),
        EditorCommand::SaveTo { path, replace } => {
            match runtime
                .capture
                .export_file_with_replace(revision, path, replace)
            {
                Ok(_) => {
                    runtime.cancel_pending_capture();
                    runtime.capture.complete_editor();
                    "PNG 已保存".to_owned()
                }
                Err(fb_image::SubmitError::Cancelled) => "已取消保存，图片仍在".into(),
                Err(_) => "未保存，请换个位置，图片仍在".into(),
            }
        }
        EditorCommand::CopyPng => match runtime.capture.copy_to_clipboard(revision) {
            Ok(()) => "已复制图片到剪贴板".to_owned(),
            Err(_) => "未复制，图片仍在，请重试或另存为".into(),
        },
        EditorCommand::CreateSticker => match runtime.capture.create_sticker(revision) {
            Ok(id) => format!("贴图已创建：{id}"),
            Err(_) => "贴图暂不可用，图片仍在".into(),
        },
        EditorCommand::CloseSticker(_) => "请从贴图窗口关闭".into(),
    }
}

fn run_history_step(runtime: &mut Runtime, revision: Revision, redo: bool) -> String {
    let before_lang = runtime
        .capture
        .editor()
        .map(fb_image::EditorSession::language_revision);
    let result = if redo {
        runtime.capture.redo(revision)
    } else {
        runtime.capture.undo(revision)
    };
    match result {
        Ok(()) => {
            let after_lang = runtime
                .capture
                .editor()
                .map(fb_image::EditorSession::language_revision);
            if before_lang != after_lang {
                runtime.cancel_pending_capture();
                runtime.capture.purge_language_caches();
            }
            if redo { "已重做" } else { "已撤销" }.to_owned()
        }
        Err(error) => {
            let label = if redo { "重做" } else { "撤销" };
            format!("{label}失败：{error:?}")
        }
    }
}
