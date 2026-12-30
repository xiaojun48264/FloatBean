//! Rune screenshot editor surface and the public command/state seam used by the desktop worker.
//!
//! The image adapter owns pixel buffers and revision validation. This module only owns the
//! presentation state, physical-pixel pointer mapping, and commands emitted by the controls.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::theme;
use fb_core::{RectPx, Revision};
use rune::{Color, Cx, El, TextStyle, Tx, col, el, row, text};
use rune::{Key, KeyEvent};

#[cfg(test)]
mod key_tests {
    use super::*;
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
    fn translated_portrait_is_centered_and_keeps_actions_inside_editor() {
        let mut s = EditorSnapshot::new(240, 640, Revision::new(1));
        s.set_screenshot_available(true);
        s.set_original(Revision::new(1), "Retry.");
        s.set_translation("请重试。".repeat(80));
        s.can_translate = true;
        s.chart_available = [true; 5];
        let mut rt = rune::Runtime::new(
            s,
            editor_overlay_view,
            (900., 680.),
            rune::Env::new(false, 2.),
        );
        rt.frame(0.);
        let bounds = |key: &str| rt.presented(key).unwrap().0;
        let [x, y, w, h] = bounds("editor-pixel-grid");
        let [cx, cy, cw, _] = bounds("screenshot-translation-card");
        assert!((x + w / 2. - cx - cw / 2.).abs() < 1.);
        assert!(y + h <= cy);
        let close = bounds("editor-close-language");
        let copy = bounds("copy-language");
        assert!(((close[0] + close[2]) - (copy[0] + copy[2])).abs() < 1.5);
        let [_, top, _, height] = bounds("editor-copy");
        assert!(top + height <= 680.);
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
            "editor-card",
            "editor-pin",
            "copy-language",
            "editor-close-language",
            "attach-language",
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
    fn keyboard_selection_never_copies_the_frozen_screen() {
        let mut s = EditorSnapshot::new(100, 50, Revision::new(2));
        s.selecting = true;
        s.set_screenshot_available(true);
        key(&mut s, Key::Enter, false);
        key(&mut s, Key::Right, false);
        key(&mut s, Key::Text(" ".into()), false);
        key(&mut s, Key::Right, true);
        key(&mut s, Key::Down, true);
        key(&mut s, Key::Text(" ".into()), false);
        assert!(s.take_commands().is_empty());
        key(&mut s, Key::Enter, false);
        assert_eq!(
            s.take_commands(),
            [EditorCommand::Select(RectPx::new(1, 0, 10, 10))]
        );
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
        key(&mut s, Key::Enter, false);
        assert_eq!(
            s.take_commands(),
            [EditorCommand::AddText {
                rect,
                text: "文字".into()
            }]
        );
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
        s.chart_available = [true; 5];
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
}

/// The active drawing tool in the editor toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorTool {
    Select,
    Rectangle,
    Arrow,
    Text,
    Brush,
    Occlusion,
}

/// External actions emitted by the editor surface. The desktop worker translates these into
/// `EditorSession`, `Composite`, and `SubmissionProtocol` operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorCommand {
    ExtractText,
    OpenResult(String),
    PinTranslation,
    UpdateResult {
        revision: Revision,
        source: String,
        target: fb_core::SelectionLanguage,
        translation: Option<String>,
    },
    OpenManualText,
    CloseLanguage,
    TogglePerformance,
    ToggleLanguage(String),
    ToggleChart(usize),
    MoveAnnotation(u64, i32, i32),
    DeleteAnnotation(u64),
    SetTool(EditorTool),
    SetText(String),
    AddText {
        rect: RectPx,
        text: String,
    },
    Select(RectPx),
    ApplyAnnotation {
        tool: EditorTool,
        rect: RectPx,
    },
    Undo,
    Redo,
    Cancel,
    SubmitPng,
    SaveTo(std::path::PathBuf),
    CopyPng,
    CreateSticker,
    CloseSticker(u64),
}

/// A small, UI-owned annotation projection. The image adapter keeps the annotation kind and
/// source pixels, while Rune only needs a stable id and physical rectangle to draw its overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewAnnotation {
    id: u64,
    rect: RectPx,
}

impl PreviewAnnotation {
    pub const fn new(id: u64, rect: RectPx) -> Self {
        Self { id, rect }
    }

    pub const fn id(self) -> u64 {
        self.id
    }

    pub const fn rect(self) -> RectPx {
        self.rect
    }
}

/// A read-only snapshot of the editor state supplied by the runtime worker.
///
/// `screenshot_available` remains explicit even when an offline fallback cannot provide a native
/// frame. The surface still renders the crop dimensions and keeps all editing controls usable.
#[derive(Clone, Default)]
struct CommandWake(Option<crate::DesktopWake>);

impl std::fmt::Debug for CommandWake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CommandWake")
    }
}

#[derive(Debug, Clone)]
pub struct EditorSnapshot {
    original: Option<(Revision, String)>,
    correction: rune::TextEdit,
    pub attached_language: bool,
    pub recognizing: bool,
    pub translating: bool,
    pub can_translate: bool,
    pub target: fb_core::SelectionLanguage,
    text_valid: Arc<AtomicBool>,
    pub charts: [bool; 5],
    pub chart_available: [bool; 5],
    crop: Option<RectPx>,
    grab: Option<(RectPx, i32, i32)>,
    selected_mark: Option<u64>,
    drafting: Arc<AtomicBool>,
    cursor: (i32, i32),
    anchor: Option<(i32, i32)>,
    draft_rect: Option<RectPx>,
    draft: rune::TextEdit,
    pub(crate) sticker_choices: Vec<u64>,
    pub selecting: bool,
    pub unsaved: bool,
    pub frozen_time: Option<String>,
    wake: CommandWake,
    pub capture_id: fb_core::CaptureId,
    extent_width: u32,
    extent_height: u32,
    preview_extent_width: u32,
    preview_extent_height: u32,
    revision: Revision,
    selection: RectPx,
    tool: EditorTool,
    text_input: String,
    preview_pixel: Option<[u8; 4]>,
    preview_pixels: Arc<[u8]>,
    preview_image: rune::Pixels,
    preview_annotations: Vec<PreviewAnnotation>,
    screenshot_available: bool,
    translation: Option<String>,
    stale_revision: Option<Revision>,
    status: String,
    command_queue: Arc<Mutex<VecDeque<EditorCommand>>>,
}

impl EditorSnapshot {
    pub fn new(width: u32, height: u32, revision: Revision) -> Self {
        Self {
            crop: None,
            grab: None,
            selected_mark: None,
            drafting: Default::default(),
            original: None,
            correction: Default::default(),
            attached_language: false,
            recognizing: false,
            translating: false,
            can_translate: false,
            target: fb_core::SelectionLanguage::Chinese,
            text_valid: Arc::new(AtomicBool::new(true)),
            charts: [false; 5],
            chart_available: [false; 5],
            cursor: (0, 0),
            anchor: None,
            draft_rect: None,
            draft: Default::default(),
            sticker_choices: Vec::new(),
            selecting: false,
            unsaved: false,
            frozen_time: None,
            wake: CommandWake::default(),
            capture_id: fb_core::CaptureId::default(),
            extent_width: width,
            extent_height: height,
            preview_extent_width: width,
            preview_extent_height: height,
            revision,
            selection: RectPx::new(0, 0, width, height),
            tool: EditorTool::Select,
            text_input: String::new(),
            preview_pixel: None,
            preview_pixels: Arc::default(),
            preview_image: rune::Pixels::new(),
            preview_annotations: Vec::new(),
            screenshot_available: false,
            translation: None,
            stale_revision: None,
            status: "等待编辑".to_owned(),
            command_queue: Arc::new(Mutex::new(VecDeque::new())),
        }
    }

    pub fn extent(&self) -> (u32, u32) {
        (self.extent_width, self.extent_height)
    }

    pub fn preview_extent(&self) -> (u32, u32) {
        (self.preview_extent_width, self.preview_extent_height)
    }

    pub const fn revision(&self) -> Revision {
        self.revision
    }

    pub const fn selection(&self) -> RectPx {
        self.selection
    }

    pub const fn tool(&self) -> EditorTool {
        self.tool
    }

    pub fn text_input(&self) -> &str {
        &self.text_input
    }

    pub fn preview_pixel(&self) -> Option<[u8; 4]> {
        self.preview_pixel
    }

    /// Owned RGBA pixels copied from the worker's rendered composite. Keeping ownership in the
    /// snapshot lets Rune rebuild its retained cell tree without borrowing worker state.
    pub fn preview_pixels(&self) -> &[u8] {
        &self.preview_pixels
    }

    pub fn preview_annotations(&self) -> &[PreviewAnnotation] {
        &self.preview_annotations
    }

    pub const fn screenshot_available(&self) -> bool {
        self.screenshot_available
    }

    pub fn translation(&self) -> Option<&str> {
        self.translation.as_deref()
    }

    pub fn stale_revision(&self) -> Option<Revision> {
        self.stale_revision
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn set_screenshot_available(&mut self, available: bool) {
        self.screenshot_available = available;
    }

    pub fn set_tool(&mut self, tool: EditorTool) {
        self.tool = tool;
    }

    pub(crate) fn has_draft(&self) -> bool {
        self.drafting.load(Ordering::Acquire)
    }

    fn start_text(&mut self, rect: RectPx, tx: &mut Tx) {
        self.drafting.store(true, Ordering::Release);
        self.draft_rect = Some(rect);
        self.draft = Default::default();
        tx.focus("editor-draft", true);
    }

    fn finish_text(&mut self, apply: bool) {
        self.drafting.store(false, Ordering::Release);
        if let Some(rect) = self.draft_rect.take() {
            let mut draft = std::mem::take(&mut self.draft);
            if apply && !draft.text.trim().is_empty() {
                self.queue(EditorCommand::AddText {
                    rect,
                    text: std::mem::take(&mut draft.text),
                });
            }
        }
    }

    fn apply_rect(&mut self, rect: RectPx, tx: &mut Tx) {
        if rect.width == 0 || rect.height == 0 || self.draft_rect.is_some() {
            return;
        }
        self.anchor = None;
        self.set_selection(rect);
        if self.selecting {
            self.crop = Some(rect);
        } else if self.tool() == EditorTool::Select {
            self.queue(EditorCommand::Select(rect))
        } else if self.tool() == EditorTool::Text {
            self.start_text(rect, tx)
        } else {
            self.queue(EditorCommand::ApplyAnnotation {
                tool: self.tool(),
                rect,
            })
        }
    }

    /// Worker updates are not user input. Do not enqueue them back to the worker.
    pub fn restore_text(&mut self, text: &str) {
        self.text_input = text.to_owned();
    }

    pub fn set_text_input(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.text_input = text.clone();
        self.queue(EditorCommand::SetText(text));
    }

    pub fn set_preview_pixel(&mut self, pixel: Option<[u8; 4]>) {
        self.preview_pixel = pixel;
    }

    pub fn set_preview_pixels(&mut self, pixels: impl Into<Arc<[u8]>>) {
        self.preview_pixels = pixels.into();
        self.preview_image = rune::Pixels::from_shared(
            self.preview_extent_width,
            self.preview_extent_height,
            self.preview_pixels.clone(),
        );
        self.preview_pixel = self
            .preview_pixels
            .get(..4)
            .and_then(|pixel| pixel.try_into().ok());
    }

    pub fn set_preview_extent(&mut self, width: u32, height: u32) {
        self.preview_extent_width = width;
        self.preview_extent_height = height;
        self.preview_image = rune::Pixels::from_shared(width, height, self.preview_pixels.clone());
    }

    pub fn set_preview_annotations(&mut self, annotations: impl Into<Vec<PreviewAnnotation>>) {
        self.preview_annotations = annotations.into();
    }

    pub fn set_revision(&mut self, revision: Revision) {
        self.revision = revision;
        self.stale_revision = None;
    }

    pub fn set_selection(&mut self, selection: RectPx) {
        self.selection = selection;
    }

    #[doc(hidden)]
    pub fn set_crop_for_preview(&mut self, rect: RectPx) {
        self.crop = Some(rect);
    }

    #[doc(hidden)]
    pub fn set_sticker_choices_for_preview(&mut self, ids: Vec<u64>) {
        self.sticker_choices = ids;
    }

    pub(crate) fn original_revision(&self) -> Option<Revision> {
        self.original.as_ref().map(|(r, _)| *r)
    }
    pub fn set_original(&mut self, revision: Revision, text: &str) {
        self.original = Some((revision, text.to_owned()));
        self.correction.text = text.to_owned();
    }

    pub fn set_translation(&mut self, translation: impl Into<String>) {
        self.translation = Some(translation.into());
        self.stale_revision = None;
    }

    pub fn mark_stale(&mut self, actual: Revision) {
        self.stale_revision = Some(actual);
        self.translation = None;
        self.status = "画面遮挡已更新，旧识别与关联译文已安全清除".to_owned();
    }

    pub fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
    }

    /// Drain commands emitted by Rune controls. This is the public seam consumed by the desktop
    /// event thread, so commands never remain trapped inside an overlay-local runtime state.
    pub fn take_commands(&self) -> Vec<EditorCommand> {
        let mut queue = self
            .command_queue
            .lock()
            .expect("editor command queue poisoned");
        queue.drain(..).collect()
    }

    /// Enqueue a command from a host-owned input adapter. Rune controls use the private queue
    /// helper, while native text/input adapters can feed the same event-thread seam explicitly.
    pub fn queue_command(&self, command: EditorCommand) {
        self.queue(command);
    }

    pub(crate) fn set_wake(&mut self, wake: Option<crate::DesktopWake>) {
        self.wake = CommandWake(wake);
    }

    fn queue(&self, command: EditorCommand) {
        if matches!(
            &command,
            EditorCommand::Cancel
                | EditorCommand::CloseLanguage
                | EditorCommand::ExtractText
                | EditorCommand::Undo
                | EditorCommand::Redo
                | EditorCommand::Select(_)
                | EditorCommand::ApplyAnnotation {
                    tool: EditorTool::Occlusion,
                    ..
                }
        ) {
            self.text_valid.store(false, Ordering::Release);
        }
        self.command_queue
            .lock()
            .expect("editor command queue poisoned")
            .push_back(command);
        if let Some(wake) = &self.wake.0 {
            wake();
        }
    }
}

/// A physical-pixel selection produced by a drag in the screenshot canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicalSelection {
    rect: RectPx,
}

impl PhysicalSelection {
    /// Map canvas-local logical points to a clamped, half-open physical-pixel rectangle.
    /// Coordinates at the right or bottom edge map to the exclusive extent boundary.
    pub fn from_drag(
        start: (f32, f32),
        end: (f32, f32),
        source: (u32, u32),
        canvas: (f32, f32),
    ) -> Self {
        let (source_width, source_height) = source;
        let (canvas_width, canvas_height) = canvas;
        if source_width == 0
            || source_height == 0
            || !canvas_width.is_finite()
            || !canvas_height.is_finite()
            || canvas_width <= 0.0
            || canvas_height <= 0.0
        {
            return Self {
                rect: RectPx::new(0, 0, 0, 0),
            };
        }
        let clamp_x = |point: f32| point.clamp(0.0, canvas_width);
        let clamp_y = |point: f32| point.clamp(0.0, canvas_height);
        let sx = clamp_x(start.0).mul_add(source_width as f32 / canvas_width, 0.0);
        let sy = clamp_y(start.1).mul_add(source_height as f32 / canvas_height, 0.0);
        let ex = clamp_x(end.0).mul_add(source_width as f32 / canvas_width, 0.0);
        let ey = clamp_y(end.1).mul_add(source_height as f32 / canvas_height, 0.0);
        let left = sx.min(ex).floor().clamp(0.0, source_width as f32) as i32;
        let top = sy.min(ey).floor().clamp(0.0, source_height as f32) as i32;
        let right = sx.max(ex).ceil().clamp(0.0, source_width as f32) as i32;
        let bottom = sy.max(ey).ceil().clamp(0.0, source_height as f32) as i32;
        Self {
            rect: RectPx::new(
                left,
                top,
                u32::try_from(right.saturating_sub(left)).unwrap_or(0),
                u32::try_from(bottom.saturating_sub(top)).unwrap_or(0),
            ),
        }
    }

    pub const fn rect(self) -> RectPx {
        self.rect
    }
}

/// Rune overlay state. It intentionally aliases the public snapshot so tests can exercise the
/// complete view without creating a native desktop window.
pub type EditorOverlayState = EditorSnapshot;

/// Rune-backed editor overlay. The native handle is created once by the desktop host and all
/// later updates reuse it, matching the island surface lifetime policy.
pub struct RuneEditorSurface {
    handle: rune::OverlayHandle<EditorOverlayState>,
    snapshot: EditorSnapshot,
    visible: bool,
    hidden: Arc<AtomicBool>,
}

impl RuneEditorSurface {
    pub(crate) fn hide_confirmed(&mut self, done: impl FnOnce() + Send + 'static) {
        if self.hidden.load(Ordering::Acquire) {
            done();
            return;
        }
        self.hide();
        self.handle.after_hidden(move |_, _| done());
    }

    pub fn new(handle: rune::OverlayHandle<EditorOverlayState>, snapshot: EditorSnapshot) -> Self {
        Self {
            handle,
            snapshot,
            visible: false,
            hidden: Arc::new(AtomicBool::new(true)),
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn snapshot(&self) -> &EditorSnapshot {
        &self.snapshot
    }

    pub fn show(&mut self) {
        // A late acknowledgement from a previous presentation must not clear this one.
        self.hidden = Arc::new(AtomicBool::new(false));
        self.handle.show();
        self.handle.request_keys();
        self.visible = true;
    }

    pub fn hide(&mut self) {
        if self.visible {
            self.handle.hide();
            let hidden = self.hidden.clone();
            self.handle
                .after_hidden(move |_, _| hidden.store(true, Ordering::Release));
            self.visible = false;
        }
    }

    pub fn set_status(&mut self, status: String) {
        self.snapshot.set_status(status.clone());
        self.handle.update(move |s, _| s.set_status(status));
    }

    pub(crate) fn choose_sticker_to_close(&mut self, ids: Vec<u64>) {
        self.snapshot.sticker_choices = ids.clone();
        self.handle.update(move |s, _| s.sticker_choices = ids);
    }

    pub fn clear(&mut self) {
        self.hide();
        self.update_snapshot(EditorSnapshot::new(0, 0, Revision::new(0)));
    }

    pub fn update_snapshot(&mut self, snapshot: EditorSnapshot) {
        self.snapshot = snapshot.clone();
        self.handle.update(move |state, _| {
            let tool = state.tool();
            let mark = state.selected_mark;
            let same = state.capture_id == snapshot.capture_id && snapshot.screenshot_available();
            let mut snapshot = snapshot;
            if same && snapshot.original.is_some() && snapshot.original == state.original {
                snapshot.correction = std::mem::take(&mut state.correction);
            }
            if same && snapshot.revision() == state.revision() {
                snapshot.crop = state.crop;
                snapshot.selection = state.selection;
                snapshot.draft = std::mem::take(&mut state.draft);
                snapshot.draft_rect = state.draft_rect;
                snapshot
                    .drafting
                    .store(state.has_draft(), Ordering::Release);
                snapshot.anchor = state.anchor;
                snapshot.cursor = state.cursor;
            }
            *state = snapshot;
            if same {
                state.selected_mark =
                    mark.filter(|id| state.preview_annotations.iter().any(|m| m.id == *id));
                if let Some(mark) = state
                    .preview_annotations
                    .iter()
                    .find(|m| Some(m.id) == state.selected_mark)
                {
                    state.selection = mark.rect;
                }
                if state.selecting {
                    return;
                }
                state.set_tool(tool);
            }
        });
    }

    pub fn take_commands(&self) -> Vec<EditorCommand> {
        self.snapshot.take_commands()
    }
}

#[derive(Clone, Copy)]
enum HudStyle {
    Primary,
    Elevated,
    Ghost,
    ActiveAccent,
    Danger,
}

fn hud_button(
    key: &'static str,
    title: &str,
    width: f32,
    height: f32,
    icon: Option<&'static str>,
    style: HudStyle,
) -> El {
    let (bg, hover, ink, weight, border) = match style {
        HudStyle::Primary => (
            theme::hud_mint(),
            theme::hud_mint_hover(),
            Color::BLACK,
            650.,
            None,
        ),
        HudStyle::Elevated => (
            theme::hud_elevated(),
            theme::hud_elevated_hover(),
            theme::hud_ink_primary(),
            550.,
            Some(Color::WHITE.alpha(0.10)),
        ),
        HudStyle::Ghost => (
            Color::WHITE.alpha(0.06),
            Color::WHITE.alpha(0.12),
            theme::hud_ink_secondary(),
            500.,
            None,
        ),
        HudStyle::ActiveAccent => (
            theme::hud_mint().alpha(0.16),
            theme::hud_mint().alpha(0.24),
            theme::hud_mint(),
            600.,
            Some(theme::hud_mint().alpha(0.42)),
        ),
        HudStyle::Danger => (
            theme::hud_danger().alpha(0.14),
            theme::hud_danger().alpha(0.24),
            theme::hud_danger(),
            550.,
            Some(theme::hud_danger().alpha(0.42)),
        ),
    };
    let mut inner = row().center_y().gap(5.);
    if let Some(d) = icon {
        inner = inner.child(theme::stroke_icon(d, ink, 14.5));
    }
    inner = inner.child(theme::label(title, 12., weight, ink));
    let mut btn = el()
        .key(key)
        .role("button")
        .label(title.to_owned())
        .size(width, height)
        .radius(height / 2.)
        .center()
        .fill(bg)
        .hover_fill(hover)
        .hit()
        .child(inner);
    if let Some(c) = border {
        btn = btn.border(1., c);
    }
    btn
}

fn tool_button(
    current: EditorTool,
    key: &'static str,
    title: &'static str,
    icon: &'static str,
    tool: EditorTool,
) -> El {
    let active = current == tool;
    let ink = if active {
        Color::BLACK
    } else {
        theme::hud_ink_tool()
    };
    el().key(key)
        .role("button")
        .label(if active {
            format!("{title}，已选中")
        } else {
            title.to_owned()
        })
        .size(64., 30.)
        .radius(15.)
        .center()
        .fill(if active {
            theme::hud_mint()
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(if active {
            theme::hud_mint_hover()
        } else {
            Color::WHITE.alpha(0.09)
        })
        .hit()
        .child(
            row()
                .center_y()
                .gap(4.5)
                .child(theme::stroke_icon(icon, ink, 15.))
                .child(theme::label(
                    title,
                    12.,
                    if active { 650. } else { 500. },
                    ink,
                )),
        )
        .on_press(move |state: &mut EditorOverlayState, _tx: &mut Tx| {
            state.set_tool(tool);
            state.queue(EditorCommand::SetTool(tool));
        })
}

fn history_icon_button(
    key: &'static str,
    title: &'static str,
    icon: &'static str,
    command: EditorCommand,
) -> El {
    el().key(key)
        .role("button")
        .label(title)
        .size(30., 30.)
        .radius(15.)
        .center()
        .hover_fill(Color::WHITE.alpha(0.09))
        .hit()
        .child(theme::stroke_icon(icon, theme::hud_ink_secondary(), 15.))
        .on_press(move |state: &mut EditorOverlayState, tx: &mut Tx| {
            perform(state, command.clone(), tx);
        })
}

fn perform(state: &mut EditorSnapshot, command: EditorCommand, tx: &mut Tx) {
    if state.selecting && command != EditorCommand::Cancel {
        return;
    }
    if command == EditorCommand::SubmitPng {
        if !state.screenshot_available() {
            return;
        }
        let owner = (state.capture_id, state.revision());
        let opening = Arc::downgrade(&state.command_queue);
        let options = rune::FileDialogOptions::new()
            .filter("PNG", &["png"])
            .add_to_recent(false);
        tx.save_file(options, move |s: &mut EditorOverlayState, result, _| {
            if owner != (s.capture_id, s.revision())
                || !s.screenshot_available()
                || !opening.ptr_eq(&Arc::downgrade(&s.command_queue))
            {
                return;
            }
            match result {
                Ok(Some(mut path)) => {
                    path.set_extension("png");
                    s.queue(EditorCommand::SaveTo(path));
                }
                Ok(None) => {}
                Err(_) => s.set_status("无法打开保存对话框，图片仍在"),
            }
        });
        return;
    }
    state.queue(command);
}

pub(crate) fn editor_key(s: &mut EditorSnapshot, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !s.screenshot_available() {
        return false;
    }
    if s.draft_rect.is_some() {
        match event.key {
            Key::Enter => s.finish_text(true),
            Key::Escape => s.finish_text(false),
            _ => return false,
        }
        return true;
    }
    if s.original.is_some()
        && !s.attached_language
        && s.correction.focused
        && event.key != Key::Escape
    {
        return false;
    }
    if !s.sticker_choices.is_empty() {
        if event.key == Key::Escape {
            s.sticker_choices.clear()
        }
        return true;
    }
    let step = if event.mods.shift { 10 } else { 1 };
    let (x, y) = s.cursor;
    match &event.key {
        Key::Escape if s.original.is_some() || s.recognizing => {
            s.queue(EditorCommand::CloseLanguage)
        }
        Key::Escape if s.crop.take().is_some() => {
            s.set_status("已取消选区");
            s.selection = RectPx::new(0, 0, 0, 0);
        }
        Key::Enter if s.crop.is_some() => s.queue(EditorCommand::Select(s.crop.unwrap())),
        Key::Delete if s.selected_mark.is_some() => {
            let id = s.selected_mark.take().unwrap();
            s.queue(EditorCommand::DeleteAnnotation(id))
        }
        Key::Escape if s.anchor.take().is_some() => s.set_status("已取消定点"),
        Key::Escape => s.queue(EditorCommand::Cancel),
        Key::Enter if s.anchor.is_none() => perform(s, EditorCommand::CopyPng, tx),
        Key::Enter => return true,
        Key::Command('s') if s.anchor.is_none() => perform(s, EditorCommand::SubmitPng, tx),
        Key::Command('z') => perform(s, EditorCommand::Undo, tx),
        Key::Command('y') => perform(s, EditorCommand::Redo, tx),
        Key::Text(value) if value == " " => {
            if let Some((a, b)) = s.anchor {
                s.apply_rect(
                    RectPx::new(x.min(a), y.min(b), x.abs_diff(a), y.abs_diff(b)),
                    tx,
                );
            } else {
                s.anchor = Some(s.cursor);
                s.set_status(format!("起点 ({x}, {y})，移动后按空格确认"));
            }
        }
        Key::Left | Key::Right | Key::Up | Key::Down => {
            let (dx, dy) = match event.key {
                Key::Left => (-step, 0),
                Key::Right => (step, 0),
                Key::Up => (0, -step),
                _ => (0, step),
            };
            let (width, height) = s.extent();
            if let Some(rect) = s.crop {
                let rect = shift_rect(rect, dx, dy, (width, height));
                s.crop = Some(rect);
                s.selection = rect;
                return true;
            }
            let (x, y) = (
                (x + dx).clamp(0, width as i32),
                (y + dy).clamp(0, height as i32),
            );
            s.cursor = (x, y);
            if let Some((a, b)) = s.anchor {
                s.set_selection(RectPx::new(
                    x.min(a),
                    y.min(b),
                    x.abs_diff(a),
                    y.abs_diff(b),
                ));
            }
            s.set_status(format!("光标 ({x}, {y})，空格定点"));
        }
        _ => return false,
    }
    true
}

fn action_button(
    key: &'static str,
    title: &str,
    width: f32,
    icon: Option<&'static str>,
    style: HudStyle,
    command: EditorCommand,
) -> El {
    hud_button(key, title, width, 34., icon, style).on_press(
        move |state: &mut EditorOverlayState, tx: &mut Tx| {
            perform(state, command.clone(), tx);
        },
    )
}

fn shift_rect(r: RectPx, dx: i32, dy: i32, size: (u32, u32)) -> RectPx {
    RectPx::new(
        (r.x + dx).clamp(0, size.0.saturating_sub(r.width) as i32),
        (r.y + dy).clamp(0, size.1.saturating_sub(r.height) as i32),
        r.width,
        r.height,
    )
}
fn contains(r: RectPx, x: i32, y: i32) -> bool {
    x >= r.x && x < r.x + r.width as i32 && y >= r.y && y < r.y + r.height as i32
}
const GRIPS: [(i32, i32); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
];

#[derive(Clone, Copy)]
enum LightStyle {
    Primary,
    Soft,
    Ghost,
}

fn light_card_button(
    key: &'static str,
    title: &str,
    width: f32,
    icon: Option<&'static str>,
    style: LightStyle,
    action: fn(&mut EditorSnapshot, &mut Tx),
) -> El {
    let (bg, hover, ink, weight) = match style {
        LightStyle::Primary => (
            theme::brand_primary(),
            theme::brand_primary_hover(),
            Color::WHITE,
            600.,
        ),
        LightStyle::Soft => (
            theme::brand_soft(),
            theme::brand_soft_hover(),
            theme::brand_accent_ink(),
            550.,
        ),
        LightStyle::Ghost => (
            Color::BLACK.alpha(0.045),
            Color::BLACK.alpha(0.085),
            theme::card_ink_primary(),
            500.,
        ),
    };
    let mut inner = row().center_y().gap(5.);
    if let Some(d) = icon {
        inner = inner.child(theme::stroke_icon(d, ink, 13.5));
    }
    inner = inner.child(theme::label(title, 12., weight, ink));
    el().key(key)
        .role("button")
        .label(title.to_owned())
        .size(width, 30.)
        .radius(9.)
        .center()
        .fill(bg)
        .hover_fill(hover)
        .hit()
        .child(inner)
        .on_press(move |s: &mut EditorSnapshot, tx: &mut Tx| action(s, tx))
}

fn card_close_button(key: &'static str) -> El {
    el().key(key)
        .role("button")
        .label("关闭")
        .size(28., 28.)
        .radius(8.)
        .center()
        .hover_fill(Color::BLACK.alpha(0.06))
        .hit()
        .child(theme::stroke_icon(
            theme::ICON_CLOSE,
            theme::card_ink_muted(),
            14.5,
        ))
        .on_press(|s: &mut EditorSnapshot, _: &mut Tx| s.queue(EditorCommand::CloseLanguage))
}

fn language_card_header(badge: &str, right: El) -> El {
    row()
        .w_full()
        .h(38.)
        .center_y()
        .border_sides([0., 0., 1., 0.], theme::card_divider())
        .child(el().w(14.))
        .child(theme::logo_tinted(18., theme::brand_primary()))
        .child(el().w(7.))
        .child(theme::label("浮豆", 13., 650., theme::card_ink_primary()))
        .child(el().w(8.))
        .child(el().size(1., 13.).fill(theme::card_border()))
        .child(el().w(8.))
        .child(
            el().h(22.)
                .radius(6.)
                .fill(theme::brand_soft())
                .center_y()
                .child(
                    row()
                        .child(el().w(8.))
                        .child(theme::label(badge, 12., 550., theme::brand_accent_ink()))
                        .child(el().w(8.)),
                ),
        )
        .child(el().grow(1.))
        .child(right)
        .child(el().w(12.))
}

fn screenshot_translation(state: &EditorSnapshot, value: &str) -> El {
    let direction = if state.target == fb_core::SelectionLanguage::English {
        "中文 → 英文"
    } else {
        "英文 → 简体中文"
    };
    col()
        .key("screenshot-translation-card")
        .w(668.)
        .radius(15.)
        .fill(theme::card_surface())
        .border(1., theme::card_border())
        .shadow(10., 26., Color::BLACK.alpha(0.32))
        .child(language_card_header(
            direction,
            card_close_button("editor-close-language"),
        ))
        .child(
            col()
                .w_full()
                .h(54.)
                .padding(12.)
                .scroll(rune::ScrollSpec::default())
                .child(
                    text(value)
                        .key("editor-language-result")
                        .font(TextStyle::new(15.5, 500.))
                        .wrap()
                        .w_full()
                        .color(theme::card_ink_primary()),
                ),
        )
        .child(
            row()
                .w_full()
                .h(44.)
                .center_y()
                .fill(theme::card_surface_footer())
                .border_sides([1., 0., 0., 0.], theme::card_divider())
                .child(el().w(14.))
                .child(light_card_button(
                    "editor-card",
                    "编辑原文",
                    82.,
                    None,
                    LightStyle::Ghost,
                    |s, _| {
                        if s.text_valid.load(Ordering::Acquire) && s.translation().is_some() {
                            s.queue(EditorCommand::OpenResult(s.correction.text.clone()));
                        }
                    },
                ))
                .child(el().w(8.))
                .child(light_card_button(
                    "attach-language",
                    if state.attached_language {
                        "✓ 已附加译文"
                    } else {
                        "附加译文"
                    },
                    if state.attached_language { 104. } else { 82. },
                    None,
                    if state.attached_language {
                        LightStyle::Soft
                    } else {
                        LightStyle::Ghost
                    },
                    |s, _| {
                        if s.text_valid.load(Ordering::Acquire) && s.translation().is_some() {
                            s.queue(EditorCommand::ToggleLanguage(s.correction.text.clone()));
                        }
                    },
                ))
                .child(el().grow(1.))
                .child(light_card_button(
                    "editor-pin",
                    "钉住",
                    72.,
                    Some(theme::ICON_PIN),
                    LightStyle::Soft,
                    |s, _| {
                        if s.text_valid.load(Ordering::Acquire) && s.translation().is_some() {
                            s.queue(EditorCommand::PinTranslation);
                        }
                    },
                ))
                .child(el().w(8.))
                .child(light_card_button(
                    "copy-language",
                    "复制译文",
                    96.,
                    Some(theme::ICON_COPY),
                    LightStyle::Primary,
                    |s, tx| {
                        if s.text_valid.load(Ordering::Acquire)
                            && let Some(val) = s.translation()
                        {
                            tx.copy(val.to_owned());
                        }
                    },
                ))
                .child(el().w(12.)),
        )
}

fn ocr_only_card(state: &EditorSnapshot) -> El {
    let body = if state.attached_language {
        col()
            .w_full()
            .h(54.)
            .padding(12.)
            .scroll(rune::ScrollSpec::default())
            .child(
                text(&state.correction.text)
                    .key("editor-language-result")
                    .font(TextStyle::new(14., 450.))
                    .wrap()
                    .w_full()
                    .color(theme::card_ink_primary()),
            )
    } else {
        el().w_full().h(56.).padding(10.).child(
            rune::text_input(&state.correction, TextStyle::new(14., 450.))
                .key("editor-original")
                .label("提取的原文")
                .w_full()
                .h(36.)
                .padding(8.)
                .radius(10.)
                .fill(theme::card_surface_subtle())
                .border(1., theme::brand_primary().alpha(0.48))
                .color(theme::card_ink_primary())
                .on_edit(|s: &mut EditorSnapshot| &mut s.correction),
        )
    };
    let mut footer = row()
        .w_full()
        .h(44.)
        .center_y()
        .fill(theme::card_surface_footer())
        .border_sides([1., 0., 0., 0.], theme::card_divider())
        .child(el().w(14.))
        .child(theme::label(
            "可直接点击上方文本框修正识别结果",
            12.,
            450.,
            theme::card_ink_muted(),
        ))
        .child(el().grow(1.));
    if state.can_translate {
        footer = footer
            .child(light_card_button(
                "editor-card",
                "结果卡",
                70.,
                None,
                LightStyle::Ghost,
                |s, _| {
                    if s.text_valid.load(Ordering::Acquire) {
                        s.queue(EditorCommand::OpenResult(s.correction.text.clone()));
                    }
                },
            ))
            .child(el().w(8.));
    }
    footer = footer
        .child(light_card_button(
            "attach-language",
            if state.attached_language {
                "✓ 已附加文字"
            } else {
                "附加文字"
            },
            if state.attached_language { 104. } else { 82. },
            None,
            LightStyle::Soft,
            |s, _| s.queue(EditorCommand::ToggleLanguage(s.correction.text.clone())),
        ))
        .child(el().w(8.))
        .child(light_card_button(
            "copy-language",
            "复制文字",
            96.,
            Some(theme::ICON_COPY),
            LightStyle::Primary,
            |s, tx| {
                if s.text_valid.load(Ordering::Acquire) && s.original.is_some() {
                    tx.copy(s.correction.text.clone());
                }
            },
        ))
        .child(el().w(12.));
    col()
        .key("screenshot-ocr-card")
        .w(668.)
        .radius(15.)
        .fill(theme::card_surface())
        .border(1., theme::card_border())
        .shadow(10., 26., Color::BLACK.alpha(0.32))
        .child(language_card_header(
            "离线提取文字",
            card_close_button("editor-close-language"),
        ))
        .child(body)
        .child(footer)
}

fn recognizing_card(state: &EditorSnapshot) -> El {
    let badge = if state.translating || state.can_translate {
        "正在本地识别并翻译…"
    } else {
        "正在本地提取文字…"
    };
    col()
        .key("screenshot-loading-card")
        .w(668.)
        .radius(15.)
        .fill(theme::card_surface())
        .border(1., theme::card_border())
        .shadow(10., 26., Color::BLACK.alpha(0.32))
        .child(language_card_header(
            badge,
            light_card_button(
                "editor-stop",
                "取消识别",
                78.,
                None,
                LightStyle::Ghost,
                |s, _| s.queue(EditorCommand::CloseLanguage),
            ),
        ))
        .child(
            col()
                .w_full()
                .h(56.)
                .padding(14.)
                .gap(8.)
                .child(el().w(440.).h(10.).radius(5.).fill(Color::srgb(0xE6F1EC)))
                .child(el().w(280.).h(10.).radius(5.).fill(Color::srgb(0xEFF6F3))),
        )
}

fn has_language_card(state: &EditorSnapshot) -> bool {
    if state.selecting {
        return false;
    }
    let valid = state.text_valid.load(Ordering::Acquire);
    (state.translation().is_some() && state.can_translate && valid)
        || (state.original.is_some() && state.translation().is_none() && valid)
        || state.recognizing
}

fn preview_grid(state: &EditorSnapshot) -> El {
    let (width, height) = state.preview_extent();
    // Keep exact 320px/180px fit budgets so drag-to-physical-pixel mapping stays deterministic
    // and never crowds the translation card or bottom action bar inside 900x680.
    let max_height = if has_language_card(state) { 180. } else { 320. };
    let max_width = if state.selecting { 820.0 } else { 668.0 };
    let scale = (max_width / width.max(1) as f32).min(max_height / height.max(1) as f32);
    let source = state.extent();
    let mut grid = el()
        .key("editor-pixel-grid")
        .size(width as f32 * scale, height as f32 * scale)
        .pixels(&state.preview_image)
        .hit()
        .on_drag(move |s: &mut EditorOverlayState, drag, tx: &mut Tx| {
            if !s.screenshot_available() || s.draft_rect.is_some() {
                return;
            }
            if drag.cancelled() {
                if let Some((old, _, _)) = s.grab.take() {
                    s.crop = Some(old);
                    s.selection = old;
                }
                return;
            }
            let sx = drag.w / width.max(1) as f32;
            let sy = drag.h / height.max(1) as f32;
            let (x, y) = (
                (drag.start_x / sx).floor() as i32 - (width.saturating_sub(source.0) / 2) as i32,
                (drag.start_y / sy).floor() as i32,
            );
            let (dx, dy) = ((drag.dx / sx).round() as i32, (drag.dy / sy).round() as i32);
            if matches!(drag.phase, rune::Phase::Down) {
                s.grab = None;
                if let Some(r) = s.crop {
                    let grip = GRIPS.into_iter().find(|&(a, b)| {
                        let gx = (r.x as f32 + r.width as f32 * (a + 1) as f32 / 2.0) * sx;
                        let gy = (r.y as f32 + r.height as f32 * (b + 1) as f32 / 2.0) * sy;
                        (drag.start_x - gx).abs() <= 6.0 && (drag.start_y - gy).abs() <= 6.0
                    });
                    if let Some((a, b)) = grip.or_else(|| contains(r, x, y).then_some((0, 0))) {
                        s.grab = Some((r, a, b))
                    }
                }
                if !s.selecting && s.tool() == EditorTool::Select {
                    s.selected_mark = s
                        .preview_annotations
                        .iter()
                        .rev()
                        .find(|m| contains(m.rect, x, y))
                        .map(|m| m.id);
                    if let Some(mark) = s
                        .preview_annotations
                        .iter()
                        .find(|m| Some(m.id) == s.selected_mark)
                    {
                        s.selection = mark.rect;
                    }
                }
                return;
            }
            if let Some((r, a, b)) = s.grab {
                let axis = |origin: i32, len: u32, step: i32, dir: i32, max: u32| {
                    let end = origin + len as i32;
                    let left = if dir < 0 {
                        (origin + step).clamp(0, end - 1)
                    } else {
                        origin
                    };
                    let right = if dir > 0 {
                        (end + step).clamp(origin + 1, max as i32)
                    } else {
                        end
                    };
                    (left, (right - left) as u32)
                };
                let (left, w) = axis(r.x, r.width, dx, a, source.0);
                let (top, h) = axis(r.y, r.height, dy, b, source.1);
                let rect = if a == 0 && b == 0 {
                    shift_rect(r, dx, dy, source)
                } else {
                    RectPx::new(left, top, w, h)
                };
                s.selection = rect;
                s.crop = Some(rect);
                if matches!(drag.phase, rune::Phase::Up) {
                    s.grab = None;
                }
                return;
            }
            if let Some(mark) = s
                .preview_annotations
                .iter()
                .copied()
                .find(|m| Some(m.id) == s.selected_mark)
                && s.tool() == EditorTool::Select
            {
                let rect = shift_rect(mark.rect, dx, dy, source);
                s.selection = rect;
                s.set_status("已选中标注，拖动移动，按 Delete 删除");
                if matches!(drag.phase, rune::Phase::Up) && rect != mark.rect {
                    s.queue(EditorCommand::MoveAnnotation(mark.id, rect.x, rect.y))
                }
                return;
            }
            let mut rect = PhysicalSelection::from_drag(
                (drag.start_x, drag.start_y),
                (drag.x, drag.y),
                (width, height),
                (drag.w, drag.h),
            )
            .rect();
            rect.x -= (width.saturating_sub(source.0) / 2) as i32;
            if rect.x < 0
                || rect.y < 0
                || rect.x as u32 + rect.width > source.0
                || rect.y as u32 + rect.height > source.1
            {
                return;
            }
            if s.selecting || matches!(drag.phase, rune::Phase::Up) {
                s.apply_rect(rect, tx)
            }
        });
    if !state.selecting && state.tool() == EditorTool::Select && state.selected_mark.is_some() {
        let r = state.selection;
        let x = (r.x as f32 + (width.saturating_sub(source.0) / 2) as f32) * scale;
        let y = r.y as f32 * scale;
        let (w, h) = (r.width as f32 * scale, r.height as f32 * scale);
        for (left, top, a, b) in [
            (x, y, w, 2.),
            (x, y + h - 2., w, 2.),
            (x, y, 2., h),
            (x + w - 2., y, 2., h),
        ] {
            grid = grid.child(el().absolute(left, top).size(a, b).fill(theme::hud_mint()));
        }
    }
    if let Some(r) = state.crop {
        let (x, y, w, h) = (
            r.x as f32 * scale,
            r.y as f32 * scale,
            r.width as f32 * scale,
            r.height as f32 * scale,
        );
        let (right, bottom) = (width as f32 * scale, height as f32 * scale);
        for (l, t, a, b) in [
            (0.0, 0.0, right, y),
            (0.0, y + h, right, bottom - y - h),
            (0.0, y, x, h),
            (x + w, y, right - x - w, h),
        ] {
            if a > 0.0 && b > 0.0 {
                grid = grid.child(el().absolute(l, t).size(a, b).fill(theme::hud_scrim()));
            }
        }
        let stroke = theme::hud_crop_stroke();
        for (left, top, bw, bh) in [
            (x, y, w, 2.0),
            (x, y + h - 2.0, w, 2.0),
            (x, y, 2.0, h),
            (x + w - 2.0, y, 2.0, h),
        ] {
            grid = grid.child(el().absolute(left, top).size(bw, bh).fill(stroke));
        }
        for (i, (a, b)) in GRIPS.iter().enumerate() {
            grid = grid.child(
                el().key(format!("crop-grip-{i}"))
                    .absolute(
                        x + w * (a + 1) as f32 / 2.0 - 4.5,
                        y + h * (b + 1) as f32 / 2.0 - 4.5,
                    )
                    .size(9.0, 9.0)
                    .radius(2.)
                    .fill(Color::WHITE)
                    .border(1.5, stroke),
            );
        }
        let badge_y = if y >= 28. { y - 26. } else { y + 6. };
        let badge_x = x.clamp(4., (right - 104.).max(4.));
        grid = grid.child(
            el().absolute(badge_x, badge_y)
                .h(22.)
                .radius(11.)
                .fill(theme::hud_surface().alpha(0.9))
                .border(1., Color::WHITE.alpha(0.16))
                .center_y()
                .child(
                    row()
                        .child(el().w(8.))
                        .child(theme::tnum_label(
                            format!("{} × {} px", r.width, r.height),
                            11.5,
                            550.,
                            Color::WHITE,
                        ))
                        .child(el().w(8.)),
                ),
        );
    }
    grid
}

fn editor_mode_label(state: &EditorSnapshot) -> &'static str {
    if state.selecting {
        "· 框选区域"
    } else if state.charts.iter().any(|v| *v) {
        "· 带状态截图预览"
    } else if state.translation().is_some() && state.can_translate {
        "· 截图翻译"
    } else if state.original.is_some() {
        "· 截图提取文字"
    } else {
        "· 截图编辑"
    }
}

/// Stable Rune editor view (`900 x 680` centered standalone window).
/// Unified Dark HUD chrome with FloatBean Green (`#239B71` / `#98F6A1`) accents and
/// high-readability Light Card overlays for translation and OCR results.
pub fn editor_overlay_view(state: &EditorOverlayState, _: &mut Cx<EditorOverlayState>) -> El {
    let source_extent = state.extent();
    let has_charts = state.chart_available.iter().any(|v| *v);
    let charts_active = state.charts.iter().any(|v| *v);
    let valid_text = state.text_valid.load(Ordering::Acquire);
    let show_translation =
        !state.selecting && state.translation().is_some() && state.can_translate && valid_text;
    let show_ocr =
        !state.selecting && state.original.is_some() && state.translation().is_none() && valid_text;
    let show_loading = !state.selecting && state.recognizing && !show_translation && !show_ocr;
    let show_stale_notice = !state.selecting
        && state.stale_revision().is_some()
        && !show_translation
        && !show_ocr
        && !show_loading;

    // 1. Top Header (48px)
    let size_text = if let Some(r) = state.crop {
        format!("{} × {} px", r.width, r.height)
    } else {
        format!("{} × {} px", source_extent.0, source_extent.1)
    };
    let freeze_text = match &state.frozen_time {
        Some(t) if !t.is_empty() => format!("快照已冻结 · {t}"),
        _ => "快照已冻结".to_owned(),
    };
    let header = row()
        .key("editor-title")
        .w_full()
        .h(48.)
        .center_y()
        .fill(theme::hud_surface().alpha(0.76))
        .border_sides([0., 0., 1., 0.], theme::hud_divider())
        .child(el().w(18.))
        .child(theme::logo_tinted(20., theme::hud_mint()))
        .child(el().w(8.))
        .child(theme::label("浮豆", 15., 650., theme::hud_ink_primary()))
        .child(el().w(6.))
        .child(theme::label(
            editor_mode_label(state),
            13.,
            450.,
            theme::hud_ink_secondary(),
        ))
        .child(el().w(10.))
        .child(
            el().h(24.)
                .radius(12.)
                .fill(theme::hud_elevated())
                .border(1., Color::WHITE.alpha(0.10))
                .center_y()
                .child(
                    row()
                        .child(el().w(10.))
                        .child(theme::tnum_label(size_text, 12., 500., theme::brand_soft()))
                        .child(el().w(10.)),
                ),
        )
        .child(el().grow(1.))
        .child(
            el().h(24.)
                .radius(12.)
                .fill(Color::WHITE.alpha(0.06))
                .center_y()
                .child(
                    row()
                        .child(el().w(10.))
                        .child(theme::tnum_label(
                            freeze_text,
                            12.,
                            450.,
                            theme::hud_ink_secondary(),
                        ))
                        .child(el().w(10.)),
                ),
        )
        .child(el().w(8.))
        .child(
            el().role("button")
                .label("关闭编辑器")
                .size(30., 30.)
                .radius(9.)
                .center()
                .hover_fill(Color::WHITE.alpha(0.10))
                .hit()
                .child(theme::stroke_icon(
                    theme::ICON_CLOSE,
                    theme::hud_ink_secondary(),
                    16.,
                ))
                .on_press(|s: &mut EditorSnapshot, tx: &mut Tx| {
                    perform(s, EditorCommand::Cancel, tx);
                }),
        )
        .child(el().w(14.));

    // 2. Contextual Toolbar (46px)
    let toolbar_bar =
        if state.selecting {
            row()
                .w_full()
                .h(46.)
                .center_y()
                .fill(theme::hud_bar())
                .border_sides([0., 0., 1., 0.], theme::hud_divider_soft())
                .child(el().w(18.))
                .child(theme::label(
                    "拖动框选目标区域 · 方向键微调 1px，Shift + 方向键微调 10px，空格键盘定点",
                    12.,
                    450.,
                    theme::hud_ink_secondary(),
                ))
                .child(el().grow(1.))
                .child(
                    el().h(26.)
                        .radius(13.)
                        .fill(theme::hud_elevated())
                        .center_y()
                        .child(
                            row()
                                .child(el().w(10.))
                                .child(theme::label("Enter 确认选区", 12., 550., theme::hud_mint()))
                                .child(el().w(10.)),
                        ),
                )
                .child(el().w(18.))
        } else {
            let tool_capsule = row()
                .key("editor-toolbar")
                .h(38.)
                .radius(19.)
                .fill(theme::hud_surface())
                .border(1., Color::WHITE.alpha(0.10))
                .center_y()
                .child(el().w(4.))
                .child(tool_button(
                    state.tool(),
                    "editor-tool-select",
                    "选择",
                    theme::ICON_SELECT,
                    EditorTool::Select,
                ))
                .child(el().w(2.))
                .child(tool_button(
                    state.tool(),
                    "editor-tool-rectangle",
                    "矩形",
                    theme::ICON_RECT,
                    EditorTool::Rectangle,
                ))
                .child(el().w(2.))
                .child(tool_button(
                    state.tool(),
                    "editor-tool-arrow",
                    "箭头",
                    theme::ICON_ARROW,
                    EditorTool::Arrow,
                ))
                .child(el().w(2.))
                .child(tool_button(
                    state.tool(),
                    "editor-tool-text",
                    "文字",
                    theme::ICON_TEXT,
                    EditorTool::Text,
                ))
                .child(el().w(2.))
                .child(tool_button(
                    state.tool(),
                    "editor-tool-brush",
                    "画笔",
                    theme::ICON_BRUSH,
                    EditorTool::Brush,
                ))
                .child(el().w(2.))
                .child(tool_button(
                    state.tool(),
                    "editor-tool-occlusion",
                    "遮挡",
                    theme::ICON_OCCLUDE,
                    EditorTool::Occlusion,
                ))
                .child(el().w(5.))
                .child(el().size(1., 15.).fill(Color::WHITE.alpha(0.16)))
                .child(el().w(4.))
                .child(history_icon_button(
                    "editor-undo",
                    "撤销",
                    theme::ICON_UNDO,
                    EditorCommand::Undo,
                ))
                .child(el().w(2.))
                .child(history_icon_button(
                    "editor-redo",
                    "重做",
                    theme::ICON_REDO,
                    EditorCommand::Redo,
                ))
                .child(el().w(4.));

            let mut right_group = row().key("editor-translation").center_y().gap(6.).child(
                hud_button(
                    "editor-extract",
                    if state.can_translate {
                        "截图翻译"
                    } else {
                        "提取文字"
                    },
                    96.,
                    32.,
                    Some(theme::ICON_TRANSLATE),
                    if show_translation || show_ocr || show_loading {
                        HudStyle::ActiveAccent
                    } else {
                        HudStyle::Elevated
                    },
                )
                .on_press(|s: &mut EditorOverlayState, tx: &mut Tx| {
                    perform(s, EditorCommand::ExtractText, tx);
                }),
            );
            if !state.recognizing && state.original.is_none() {
                right_group = right_group.child(
                    hud_button("editor-manual", "手动输入", 74., 32., None, HudStyle::Ghost)
                        .on_press(|s: &mut EditorOverlayState, tx: &mut Tx| {
                            perform(s, EditorCommand::OpenManualText, tx);
                        }),
                );
            }
            if has_charts && state.draft_rect.is_none() {
                right_group = right_group.child(
                    hud_button(
                        "performance-toggle",
                        if charts_active {
                            "移除性能"
                        } else {
                            "附上性能"
                        },
                        94.,
                        32.,
                        Some(theme::ICON_PERF),
                        if charts_active {
                            HudStyle::ActiveAccent
                        } else {
                            HudStyle::Elevated
                        },
                    )
                    .on_press(|s: &mut EditorOverlayState, tx: &mut Tx| {
                        perform(s, EditorCommand::TogglePerformance, tx);
                    }),
                );
            }

            let mut bar = row()
                .w_full()
                .h(46.)
                .center_y()
                .fill(theme::hud_bar())
                .border_sides([0., 0., 1., 0.], theme::hud_divider_soft())
                .child(el().w(16.))
                .child(tool_capsule);
            if let Some(id) = state
                .selected_mark
                .filter(|_| state.tool() == EditorTool::Select)
            {
                bar = bar.child(el().w(8.)).child(
                    hud_button("delete-mark", "删除标注", 72., 30., None, HudStyle::Danger)
                        .on_press(move |s: &mut EditorOverlayState, tx: &mut Tx| {
                            perform(s, EditorCommand::DeleteAnnotation(id), tx);
                        }),
                );
            }
            bar.child(el().grow(1.))
                .child(right_group)
                .child(el().w(16.))
        };

    // 3. Optional Performance Metric Chip Subbar (36px)
    let perf_subbar = if !state.selecting && state.draft_rect.is_none() && has_charts {
        let mut chips = row()
            .w_full()
            .h(36.)
            .center_y()
            .fill(theme::hud_subbar())
            .border_sides([0., 0., 1., 0.], theme::hud_divider_soft())
            .child(el().w(18.))
            .child(theme::label(
                "附加指标：",
                12.,
                500.,
                theme::hud_ink_secondary(),
            ))
            .child(el().w(4.));
        for (index, name) in crate::METRIC_LABELS.iter().enumerate() {
            if state.chart_available[index] {
                let on = state.charts[index];
                let tint = theme::metric_tint(index);
                let title = format!("{} {name}", if on { "✓" } else { "○" });
                chips = chips
                    .child(
                        el().key(format!("chart-{index}"))
                            .role("button")
                            .label(format!(
                                "{name}曲线，{}",
                                if on { "已附加" } else { "未附加" }
                            ))
                            .size(66., 24.)
                            .radius(12.)
                            .center()
                            .fill(if on {
                                tint.alpha(0.16)
                            } else {
                                theme::hud_elevated()
                            })
                            .hover_fill(if on {
                                tint.alpha(0.24)
                            } else {
                                theme::hud_elevated_hover()
                            })
                            .border(
                                1.,
                                if on {
                                    tint.alpha(0.42)
                                } else {
                                    Color::WHITE.alpha(0.10)
                                },
                            )
                            .hit()
                            .child(theme::label(
                                title,
                                12.,
                                if on { 600. } else { 500. },
                                if on { tint } else { theme::hud_ink_secondary() },
                            ))
                            .on_press(move |s: &mut EditorSnapshot, _: &mut Tx| {
                                s.queue(EditorCommand::ToggleChart(index));
                            }),
                    )
                    .child(el().w(6.));
            }
        }
        let coverage = match &state.frozen_time {
            Some(t) if !t.is_empty() => format!("已冻结 {t}（最近 60 秒）"),
            _ => "已冻结触发前 60 秒性能快照".to_owned(),
        };
        chips
            .child(el().grow(1.))
            .child(theme::tnum_label(
                coverage,
                12.,
                450.,
                theme::hud_ink_secondary(),
            ))
            .child(el().w(18.))
    } else {
        el()
    };

    // 4. Main Dark Studio Canvas (grow(1.))
    let preview_frame = el()
        .key("editor-screenshot")
        .radius(10.)
        .fill(theme::hud_surface())
        .border(
            1.,
            if state.selecting {
                Color::WHITE.alpha(0.14)
            } else {
                theme::hud_metric_gpu().alpha(0.55)
            },
        )
        .shadow(10., 28., Color::BLACK.alpha(0.42))
        .child(preview_grid(state));

    let draft_bar = if state.draft_rect.is_some() {
        row()
            .h(40.)
            .radius(20.)
            .fill(theme::hud_surface())
            .border(1., theme::hud_mint().alpha(0.58))
            .shadow(10., 24., Color::BLACK.alpha(0.46))
            .center_y()
            .child(el().w(14.))
            .child(theme::label("文字", 12., 600., theme::hud_mint()))
            .child(el().w(8.))
            .child(el().size(1., 14.).fill(Color::WHITE.alpha(0.16)))
            .child(el().w(8.))
            .child(
                rune::text_input(&state.draft, TextStyle::new(13.5, 450.))
                    .key("editor-draft")
                    .label("标注文字")
                    .single_line()
                    .w(300.)
                    .h(28.)
                    .padding(4.)
                    .radius(7.)
                    .fill(Color::WHITE.alpha(0.10))
                    .border(1., Color::WHITE.alpha(0.18))
                    .color(Color::WHITE)
                    .on_edit(|s: &mut EditorSnapshot| &mut s.draft)
                    .on_submit(|s: &mut EditorSnapshot, _| s.finish_text(true)),
            )
            .child(el().w(8.))
            .child(
                hud_button(
                    "editor-draft-apply",
                    "添加",
                    56.,
                    28.,
                    None,
                    HudStyle::Primary,
                )
                .on_press(|s: &mut EditorSnapshot, _: &mut Tx| s.finish_text(true)),
            )
            .child(el().w(6.))
            .child(
                hud_button(
                    "editor-draft-cancel",
                    "取消",
                    54.,
                    28.,
                    None,
                    HudStyle::Ghost,
                )
                .on_press(|s: &mut EditorSnapshot, _: &mut Tx| s.finish_text(false)),
            )
            .child(el().w(8.))
    } else {
        el()
    };

    let language_overlay = if show_translation {
        screenshot_translation(state, state.translation().unwrap())
    } else if show_ocr {
        ocr_only_card(state)
    } else if show_loading {
        recognizing_card(state)
    } else {
        el()
    };

    let stale_notice = if show_stale_notice {
        row()
            .key("editor-stale")
            .w(668.)
            .h(46.)
            .radius(13.)
            .fill(theme::hud_notice_bg())
            .border(1., theme::hud_metric_disk().alpha(0.38))
            .center_y()
            .child(el().w(14.))
            .child(el().size(8., 8.).radius(4.).fill(theme::hud_metric_disk()))
            .child(el().w(10.))
            .child(theme::label(
                "画面遮挡已更新，旧识别与关联译文已安全清除。",
                12.5,
                500.,
                Color::WHITE,
            ))
            .child(el().grow(1.))
            .child(
                hud_button(
                    "editor-stale-reextract",
                    "重新提取文字",
                    104.,
                    28.,
                    None,
                    HudStyle::Primary,
                )
                .on_press(|s: &mut EditorOverlayState, tx: &mut Tx| {
                    perform(s, EditorCommand::ExtractText, tx);
                }),
            )
            .child(el().w(12.))
    } else {
        el().key("editor-stale").size(1., 1.)
    };

    let mut canvas_col = col()
        .key("editor-canvas")
        .w_full()
        .grow(1.)
        .padding(14.)
        .gap(12.)
        .center()
        .fill(theme::hud_window())
        .child(preview_frame);
    if state.draft_rect.is_some() {
        canvas_col = canvas_col.child(draft_bar);
    }
    if show_translation || show_ocr || show_loading {
        canvas_col = canvas_col.child(language_overlay);
    }
    canvas_col = canvas_col.child(stale_notice);

    // 5. Bottom Footer (54px)
    let footer = if state.selecting {
        let mut right = row().center_y().gap(8.).child(action_button(
            "editor-cancel",
            "取消（Esc）",
            96.,
            None,
            HudStyle::Ghost,
            EditorCommand::Cancel,
        ));
        if let Some(rect) = state.crop {
            right = right.child(
                hud_button(
                    "confirm-crop",
                    "确认选区（Enter）",
                    136.,
                    34.,
                    None,
                    HudStyle::Primary,
                )
                .on_press(move |s: &mut EditorSnapshot, _: &mut Tx| {
                    s.queue(EditorCommand::Select(rect));
                }),
            );
        }
        row()
            .w_full()
            .h(54.)
            .center_y()
            .fill(theme::hud_surface().alpha(0.84))
            .border_sides([1., 0., 0., 0.], theme::hud_divider())
            .child(el().w(18.))
            .child(
                theme::label(
                    "框选仅限当前屏幕，跨边界自动夹紧",
                    12.,
                    450.,
                    theme::hud_ink_secondary(),
                )
                .key("editor-revision"),
            )
            .child(el().grow(1.))
            .child(right)
            .child(el().w(18.))
    } else if !state.sticker_choices.is_empty() {
        let mut choices = row().center_y().gap(6.);
        for &id in &state.sticker_choices {
            choices = choices.child(
                el().key(format!("sticker-close-{id}"))
                    .role("button")
                    .label(format!("关闭贴图 #{id}"))
                    .size(58., 32.)
                    .radius(16.)
                    .center()
                    .fill(theme::hud_elevated())
                    .hover_fill(theme::hud_elevated_hover())
                    .border(1., Color::WHITE.alpha(0.10))
                    .hit()
                    .child(theme::tnum_label(
                        format!("#{id} ×"),
                        12.,
                        550.,
                        Color::WHITE,
                    ))
                    .on_press(move |s: &mut EditorSnapshot, _: &mut Tx| {
                        s.sticker_choices.clear();
                        s.queue(EditorCommand::CloseSticker(id));
                    }),
            );
        }
        choices = choices.child(
            hud_button(
                "sticker-limit-back",
                "返回",
                66.,
                32.,
                None,
                HudStyle::Ghost,
            )
            .on_press(|s: &mut EditorSnapshot, _: &mut Tx| s.sticker_choices.clear()),
        );
        row()
            .w_full()
            .h(54.)
            .center_y()
            .fill(theme::hud_surface().alpha(0.9))
            .border_sides([1., 0., 0., 0.], theme::hud_divider())
            .child(el().w(18.))
            .child(el().size(8., 8.).radius(4.).fill(theme::hud_metric_disk()))
            .child(el().w(8.))
            .child(
                theme::label(
                    "贴图已达 5 张上限，请选择要关闭的贴图：",
                    12.,
                    550.,
                    theme::hud_metric_disk(),
                )
                .key("editor-revision"),
            )
            .child(el().grow(1.))
            .child(choices)
            .child(el().w(18.))
    } else {
        let status_copy = if state.draft_rect.is_some() {
            "按 Enter 确认文字草稿，Esc 取消输入".to_owned()
        } else if charts_active {
            "预览与复制/保存共用同一展平合成图，不含用户名或进程名".to_owned()
        } else if !state.status().is_empty() {
            state.status().to_owned()
        } else {
            "Enter 复制图片 · Ctrl+S 保存 PNG · Esc 退出".to_owned()
        };
        let copy_title = if charts_active {
            "复制带状态截图"
        } else {
            "复制到剪贴板"
        };
        let copy_width = if charts_active { 134. } else { 122. };
        let submit = row()
            .key("editor-submit")
            .center_y()
            .gap(8.)
            .child(action_button(
                "editor-sticker",
                "贴图",
                64.,
                None,
                HudStyle::Elevated,
                EditorCommand::CreateSticker,
            ))
            .child(action_button(
                "editor-submit-png",
                "保存 PNG",
                88.,
                None,
                HudStyle::Elevated,
                EditorCommand::SubmitPng,
            ))
            .child(action_button(
                "editor-cancel",
                "取消",
                64.,
                None,
                HudStyle::Ghost,
                EditorCommand::Cancel,
            ))
            .child(action_button(
                "editor-copy",
                copy_title,
                copy_width,
                Some(theme::ICON_COPY),
                HudStyle::Primary,
                EditorCommand::CopyPng,
            ));
        row()
            .w_full()
            .h(54.)
            .center_y()
            .fill(theme::hud_surface().alpha(0.84))
            .border_sides([1., 0., 0., 0.], theme::hud_divider())
            .child(el().w(18.))
            .child(el().size(7., 7.).radius(3.5).fill(theme::hud_mint()))
            .child(el().w(8.))
            .child(
                theme::label(status_copy, 12., 450., theme::hud_ink_secondary())
                    .key("editor-revision")
                    .truncate(),
            )
            .child(el().grow(1.))
            .child(submit)
            .child(el().w(18.))
    };

    col()
        .key("editor-surface")
        .w_full()
        .h_full()
        .fill(theme::hud_window())
        .child(header)
        .child(toolbar_bar)
        .child(perf_subbar)
        .child(canvas_col)
        .child(footer)
}
