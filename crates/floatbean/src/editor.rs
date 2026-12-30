//! Editor snapshots, commands and export at the desktop runtime boundary.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use super::{CaptureRuntime, Runtime, monitor};
use fb_core::{RectPx, Revision};
use fb_image::{AnnotationKind, MaskColor};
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
        snapshot.selecting = true;
        snapshot.set_screenshot_available(true);
        snapshot.set_preview_pixels(frame.rgba8.as_slice());
        return snapshot;
    }
    let Some(editor) = runtime.capture.editor() else {
        return EditorSnapshot::new(0, 0, Revision::new(0));
    };
    let extent = editor.extent();
    let mut snapshot = EditorSnapshot::new(extent.width, extent.height, editor.revision());
    snapshot.capture_id = runtime.capture.active_capture.expect("active editor");
    snapshot.charts = runtime.capture.charts;
    snapshot.attached_language = runtime.capture.attach_language;
    snapshot.recognizing = runtime.capture_translation_ticket.is_some();
    snapshot.translating = snapshot.recognizing && runtime.capture.original.is_some();
    if let Some((version, text)) = &runtime.capture.original {
        snapshot.set_original(*version, text);
        snapshot.target = runtime.capture.original_target;
    }
    if let Some(frozen) = &runtime.capture.performance {
        snapshot.frozen_time = frozen.local_time().map(str::to_owned);
        for series in frozen.series() {
            if let Some(index) = monitor::group(series.metric()) {
                snapshot.chart_available[index] = true
            }
        }
    }
    snapshot.unsaved = (runtime.capture.attach_language
        || runtime.capture.charts.iter().any(|x| *x)
        || editor.has_edits()
        || !runtime.capture.text_input.is_empty())
        && runtime.capture.saved_revision != Some(editor.revision());
    snapshot.set_screenshot_available(true);
    snapshot.set_status("编辑中");
    snapshot.restore_text(runtime.capture.text_input());
    if let Some(composite) = runtime.capture.last_composite() {
        snapshot.set_preview_extent(composite.extent().width, composite.extent().height);
        snapshot.set_preview_pixels(composite.rgba8());
    }
    let annotations = editor
        .masked_crop()
        .map(|crop| {
            crop.annotations()
                .iter()
                .map(|annotation| PreviewAnnotation::new(annotation.id, annotation.rect))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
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
    fn export(&self, path: Option<std::path::PathBuf>, valid: Arc<AtomicBool>) -> String {
        let mut protocol = fb_image::SubmissionProtocol::new(self.0.source_revision());
        protocol.authorize_preview(valid);
        if let Some(path) = path {
            return match save_selected(&mut protocol, &self.0, &path) {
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
) -> Result<std::path::PathBuf, fb_image::SubmitError> {
    protocol.begin(image)?;
    let replace = path.try_exists()?;
    if replace && (cfg!(test) || !fb_win::confirm_replace(path)) {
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
        EditorTool::Arrow => Some(AnnotationKind::Arrow),
        EditorTool::Rectangle => Some(AnnotationKind::Rectangle),
        EditorTool::Brush => Some(AnnotationKind::Brush),
        EditorTool::Text => Some(AnnotationKind::Text(
            text.unwrap_or_else(|| capture.text_input().to_owned()),
        )),
        EditorTool::Occlusion => None,
        EditorTool::Select => return "请先选择标注工具".into(),
    };
    let result = if let Some(kind) = kind {
        capture
            .editor_mut()
            .ok_or(fb_image::EditError::Cancelled)
            .and_then(|editor| {
                editor.add_annotation(kind, rect)?;
                Ok(editor.revision())
            })
            .and_then(|next| capture.rebuild_composite(next))
    } else {
        capture.add_occlusion(revision, rect, MaskColor::new(0, 0, 0))
    };
    match result {
        Ok(()) => "标注已添加".into(),
        Err(fb_image::EditError::StaleRevision { .. }) => "编辑器版本已过期".into(),
        Err(error) => format!("标注失败：{error:?}"),
    }
}

pub(super) fn handle_editor_command(runtime: &mut Runtime, command: EditorCommand) -> String {
    let Some(revision) = runtime.capture.current_revision() else {
        return "编辑器未打开".into();
    };
    if runtime.capture.frozen_display_changed() {
        runtime.capture.cancel_editor();
        return "显示器已变更，请重新取景".into();
    }
    if runtime.capture.frozen_frame.is_some()
        && !matches!(command, EditorCommand::Select(_) | EditorCommand::Cancel)
    {
        return "请先框选需要的区域".into();
    }
    match command {
        EditorCommand::AddText { rect, text } => apply_annotation(
            &mut runtime.capture,
            revision,
            EditorTool::Text,
            rect,
            Some(text),
        ),
        EditorCommand::SetTool(tool) => format!("已选择编辑工具：{tool:?}"),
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
        EditorCommand::ToggleChart(_) | EditorCommand::TogglePerformance => {
            let capture = &mut runtime.capture;
            let available = |index| {
                capture.performance.as_ref().is_some_and(|f| {
                    f.series()
                        .iter()
                        .any(|s| monitor::group(s.metric()) == Some(index))
                })
            };
            if let EditorCommand::ToggleChart(index) = command {
                if index >= 5 || !available(index) {
                    return "没有可用的历史读数".into();
                }
                capture.charts[index] = !capture.charts[index];
            } else if capture.charts.iter().any(|v| *v) {
                capture.charts = [false; 5];
            } else {
                let mut defaults = std::array::from_fn(|i| matches!(i, 0 | 1 | 4) && available(i));
                if !defaults.iter().any(|v| *v) {
                    let Some(index) = (0..5).find(|&i| available(i)) else {
                        return "没有可用的历史读数".into();
                    };
                    defaults[index] = true;
                }
                capture.charts = defaults;
            }
            let editor = capture.editor_mut().unwrap();
            editor.output_options_changed();
            let next = editor.revision();
            if capture.rebuild_composite(next).is_ok() {
                "已更新冻结曲线".into()
            } else {
                "合成失败，请取消附加项".into()
            }
        }
        EditorCommand::MoveAnnotation(id, _, _) | EditorCommand::DeleteAnnotation(id) => {
            let Some(editor) = runtime.capture.editor_mut() else {
                return "编辑器未打开".into();
            };
            let edit = if let EditorCommand::MoveAnnotation(_, x, y) = command {
                editor.move_annotation(id, x, y)
            } else {
                editor.remove_annotation(id)
            };
            let next = editor.revision();
            if edit.is_ok() && runtime.capture.rebuild_composite(next).is_ok() {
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
            apply_annotation(&mut runtime.capture, revision, tool, rect, None)
        }
        EditorCommand::Undo => match runtime.capture.undo(revision) {
            Ok(()) => "已撤销".to_owned(),
            Err(error) => format!("撤销失败：{error:?}"),
        },
        EditorCommand::Redo => match runtime.capture.redo(revision) {
            Ok(()) => "已重做".to_owned(),
            Err(error) => format!("重做失败：{error:?}"),
        },
        EditorCommand::Cancel => {
            runtime.capture.cancel_editor();
            "编辑器已取消".to_owned()
        }
        EditorCommand::SubmitPng => "请先选择保存位置".into(),
        EditorCommand::SaveTo(requested) => {
            match runtime.capture.export_file(revision, requested) {
                Ok(_) => "PNG 已保存".to_owned(),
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
