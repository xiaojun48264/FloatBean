//! All image outputs must reflect the same, confirmed edit the user sees.
use super::*;
use std::sync::atomic::AtomicU64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftCommit {
    pub token: u64,
    /// Revision actually visible when the user submitted this text. Never
    /// substitute the revision current at dispatch or retry time.
    pub based_on: Revision,
    pub crop: Option<RectPx>,
    pub mark: Option<u64>,
    pub rect: RectPx,
    pub style: AnnotationStyle,
    pub text: String,
}

impl Drop for DraftCommit {
    fn drop(&mut self) {
        fb_core::zeroize_string(&mut self.text);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DraftReceipt {
    pub token: u64,
    pub committed: Option<Revision>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Output {
    Save,
    Copy,
    Sticker,
}

impl Output {
    pub(super) fn from_command(command: &EditorCommand) -> Option<Self> {
        match command {
            EditorCommand::SubmitPng => Some(Self::Save),
            EditorCommand::CopyPng => Some(Self::Copy),
            EditorCommand::CreateSticker => Some(Self::Sticker),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PendingDraft {
    token: u64,
    output: Option<Output>,
}

impl EditorCommand {
    pub fn is_output(&self) -> bool {
        matches!(
            self,
            Self::SubmitPng
                | Self::FinishOcrCopy
                | Self::SaveTo { .. }
                | Self::CopyPng
                | Self::CreateSticker
                | Self::CommitSelection {
                    next: PostSelectAction::CopyPng
                        | PostSelectAction::SaveTo { .. }
                        | PostSelectAction::CreateSticker,
                    ..
                }
        )
    }
}

impl EditorSnapshot {
    pub(super) fn canvas_locked(&self) -> bool {
        self.has_modal()
            || self.history_pending != 0
            || self.selection_pending
            || (self.selecting && !self.pending_live_marks.is_empty())
    }

    pub(super) fn output_ready(&self) -> bool {
        !self.output_pending
            && !self.gesture_active()
            && self.draft_rect.is_none()
            && self.pending_draft.is_none()
            && self.pending_live_marks.is_empty()
            && self.pending_style_edit.is_none()
            && self.history_pending == 0
            && !self.selection_pending
    }

    pub(super) fn queue_output(&mut self, command: EditorCommand) {
        if !self.output_ready() {
            return;
        }
        self.queue(command);
        self.output_pending = true;
    }
    pub(super) fn gesture_active(&self) -> bool {
        self.dragging_selection
            || self.grab.is_some()
            || self.drawing_annotation
            || self.mark_drag.is_some()
            || self.text_resize_origin.is_some()
            || self.live_draft.is_some()
            || self.anchor.is_some()
    }

    pub(super) fn request_output(&mut self, output: Output, tx: &mut Tx) {
        if !self.screenshot_available()
            || self.history_pending != 0
            || self.selection_pending
            || self.has_modal()
            || self.gesture_active()
            || (self.selecting && self.crop.is_none())
        {
            return;
        }
        if !self.pending_live_marks.is_empty() || self.pending_style_edit.is_some() {
            self.set_status("标注正在应用，请稍后重试");
            return;
        }
        if self.draft.is_composing() {
            self.set_status("请先确认输入法中的文字");
            return;
        }
        if self.draft_changed() {
            self.submit_draft(Some(output));
            tx.blur();
            return;
        }
        if self.draft_rect.is_some() {
            self.finish_text(false);
        }
        match (output, self.crop.filter(|_| self.selecting)) {
            (Output::Save, _) => save::open(self, tx),
            (Output::Copy, None) => self.queue_output(EditorCommand::CopyPng),
            (Output::Sticker, None) => self.queue_output(EditorCommand::CreateSticker),
            (Output::Copy, Some(rect)) => self.queue_output(EditorCommand::CommitSelection {
                rect,
                next: PostSelectAction::CopyPng,
            }),
            (Output::Sticker, Some(rect)) => self.queue_output(EditorCommand::CommitSelection {
                rect,
                next: PostSelectAction::CreateSticker,
            }),
        }
    }

    pub(super) fn submit_draft(&mut self, output: Option<Output>) {
        if let Some(id) = self.editing_text
            && !self
                .preview_annotations
                .iter()
                .any(|m| m.id == id && m.is_text())
        {
            self.set_status("原标注已失效，请保留文字或按 Esc 退出编辑");
            return;
        }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut rect = self.fitted_draft().expect("changed draft has a rectangle");
        if let Some(crop) = self.draft_crop {
            rect.x -= crop.x;
            rect.y -= crop.y;
        }
        self.pending_draft = Some(PendingDraft { token, output });
        self.queue(EditorCommand::CommitDraft(DraftCommit {
            token,
            based_on: self.revision(),
            crop: self.draft_crop,
            mark: self.editing_text,
            rect,
            style: self.annotation_style,
            text: self.draft.text.clone(),
        }));
    }

    pub(super) fn cancel_pending_output(&mut self) {
        if let Some(pending) = &mut self.pending_draft {
            pending.output = None;
        }
    }

    pub(super) fn reject_draft(&mut self, token: u64, tx: &mut Tx) {
        if self
            .pending_draft
            .is_some_and(|pending| pending.token == token)
        {
            self.pending_draft = None;
            self.dismissed_draft_on_down = false;
            self.set_status("文字未应用，请核对后重试");
            tx.focus("editor-draft", true);
        }
    }

    pub(super) fn resolve_draft(&mut self, pending: Option<PendingDraft>, tx: &mut Tx) {
        let Some(pending) = pending else {
            return;
        };
        let Some(receipt) = self.draft_receipt.filter(|r| r.token == pending.token) else {
            self.pending_draft = Some(pending);
            return;
        };
        self.dismissed_draft_on_down = false;
        let Some(revision) = receipt.committed else {
            self.set_status("文字未应用，请核对后重试");
            if self.draft_rect.is_some() {
                tx.focus("editor-draft", true);
            }
            return;
        };
        self.finish_text(false);
        if self.revision() != revision {
            self.set_status("截图已更改，请核对预览后重试");
        } else if let Some(output) = pending.output {
            self.request_output(output, tx);
        }
    }
}
