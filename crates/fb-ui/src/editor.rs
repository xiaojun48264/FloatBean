//! Rune screenshot editor surface and the public command/state seam used by the desktop worker.
//!
//! The image adapter owns pixel buffers and revision validation. This module only owns the
//! presentation state, physical-pixel pointer mapping, and commands emitted by the controls.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use fb_core::{RectPx, Revision};
use rune::{Color, Cx, El, Tx, col, el, row, text};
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
        assert_eq!(
            bounds("editor-close-language")[0],
            bounds("copy-language")[0]
        );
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
        self.status = format!("译文已过期（当前版本 {}）", actual.value());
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

fn editor_button(key: &'static str, label: &str, width: f32, active: bool) -> El {
    el().key(key)
        .role("button")
        .label(label.to_owned())
        .size(width, 32.)
        .radius(8.)
        .center()
        .fill(Color::srgb(if active { 0x98f6a1 } else { 0x414b58 }))
        .hit()
        .child(text(label.to_owned()).color(if active { Color::BLACK } else { Color::WHITE }))
}

fn tool_button(
    current: EditorTool,
    key: &'static str,
    label: &'static str,
    tool: EditorTool,
) -> El {
    let active = current == tool;
    let title = if active {
        format!("✓ {label}")
    } else {
        label.to_owned()
    };
    editor_button(key, &title, 81., active).on_press(
        move |state: &mut EditorOverlayState, _tx: &mut Tx| {
            state.set_tool(tool);
            state.queue(EditorCommand::SetTool(tool));
        },
    )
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

fn text_el(value: &str) -> El {
    text(value.chars().take(28).collect::<String>())
        .key("editor-language-result")
        .w(320.0)
        .h(32.0)
}

fn action_button(key: &'static str, label: &'static str, command: EditorCommand) -> El {
    editor_button(key, label, 100., command == EditorCommand::CopyPng).on_press(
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

fn screenshot_translation(state: &EditorSnapshot, value: &str) -> El {
    let direction = if state.target == fb_core::SelectionLanguage::English {
        "中文 → 英文"
    } else {
        "英文 → 中文"
    };
    let blue = Color::srgb(0x1555b6);
    let button =
        |key: &'static str, title: &'static str, action: fn(&mut EditorSnapshot, &mut Tx)| {
            let primary = key == "copy-language";
            el().key(key)
                .role("button")
                .label(title)
                .w(96.)
                .h(30.)
                .hit()
                .radius(6.)
                .center()
                .fill(if primary { blue } else { blue.alpha(0.08) })
                .child(text(title).color(if primary { Color::WHITE } else { blue }))
                .on_press(move |s: &mut EditorSnapshot, tx: &mut Tx| {
                    if s.text_valid.load(Ordering::Acquire) && s.translation().is_some() {
                        action(s, tx)
                    }
                })
        };
    col()
        .key("screenshot-translation-card")
        .w(668.)
        .h(136.)
        .padding(10.)
        .gap(4.)
        .fill(Color::WHITE)
        .radius(12.)
        .child(
            row()
                .gap(8.)
                .center_y()
                .child(text("●  浮豆").w(108.).color(blue))
                .child(text(direction).w(424.).color(Color::BLACK))
                .child(button("editor-close-language", "关闭", |s, _| {
                    s.queue(EditorCommand::CloseLanguage)
                })),
        )
        .child(
            col()
                .w_full()
                .h(46.)
                .scroll(rune::ScrollSpec::default())
                .child(
                    text(value)
                        .key("editor-language-result")
                        .wrap()
                        .w_full()
                        .color(Color::BLACK),
                ),
        )
        .child(
            row()
                .gap(8.)
                .child(button("editor-card", "编辑原文", |s, _| {
                    s.queue(EditorCommand::OpenResult(s.correction.text.clone()))
                }))
                .child(button(
                    "attach-language",
                    if state.attached_language {
                        "移除附文"
                    } else {
                        "附加译文"
                    },
                    |s, _| s.queue(EditorCommand::ToggleLanguage(s.correction.text.clone())),
                ))
                .child(el().w(228.))
                .child(button("editor-pin", "钉住", |s, _| {
                    s.queue(EditorCommand::PinTranslation)
                }))
                .child(button("copy-language", "复制译文", |s, tx| {
                    tx.copy(s.translation().unwrap().to_owned())
                })),
        )
}

fn preview_grid(state: &EditorSnapshot) -> El {
    let (width, height) = state.preview_extent();
    // Reserve room below the crop so the result never covers source pixels.
    let max_height = if state.translation().is_some() {
        180.
    } else {
        320.
    };
    let scale = (668.0 / width.max(1) as f32).min(max_height / height.max(1) as f32);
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
                s.set_status("已选中标注，拖动移动，Delete 删除");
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
            grid = grid.child(el().absolute(left, top).size(a, b).fill(Color {
                r: 0.55,
                g: 0.98,
                b: 0.32,
                a: 1.0,
            }));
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
                grid = grid.child(
                    el().absolute(l, t)
                        .size(a, b)
                        .fill(Color::BLACK.alpha(0.55)),
                )
            }
        }
        let blue = Color {
            r: 0.10,
            g: 0.55,
            b: 1.0,
            a: 1.0,
        };
        for (left, top, width, height) in [
            (x, y, w, 2.0),
            (x, y + h - 2.0, w, 2.0),
            (x, y, 2.0, h),
            (x + w - 2.0, y, 2.0, h),
        ] {
            grid = grid.child(el().absolute(left, top).size(width, height).fill(blue));
        }
        for (i, (a, b)) in GRIPS.iter().enumerate() {
            grid = grid.child(
                el().key(format!("crop-grip-{i}"))
                    .absolute(
                        x + w * (a + 1) as f32 / 2.0 - 4.0,
                        y + h * (b + 1) as f32 / 2.0 - 4.0,
                    )
                    .size(8.0, 8.0)
                    .fill(Color::WHITE),
            );
        }
    }
    grid
}

/// Stable Rune editor view. The canvas shows the frozen crop dimensions even when the offline
/// frame adapter cannot supply a native texture. A drag always maps to physical pixels.
pub fn editor_overlay_view(state: &EditorOverlayState, _: &mut Cx<EditorOverlayState>) -> El {
    const CANVAS_WIDTH: f32 = 700.0;
    const CANVAS_HEIGHT: f32 = 440.0;
    let source_extent = state.extent();
    let annotation_count = state.preview_annotations().len();
    let canvas = el()
        .key("editor-canvas")
        .size(CANVAS_WIDTH, CANVAS_HEIGHT)
        .radius(12.)
        .hit()
        .fill(Color {
            r: 0.055,
            g: 0.07,
            b: 0.09,
            a: 1.0,
        })
        .child(
            col()
                .key("editor-screenshot")
                .padding(16.0)
                .gap(6.0)
                .child(text(if state.screenshot_available() {
                    "冻结截图裁切"
                } else {
                    "请先取景"
                }))
                .child(text(format!(
                    "{} × {} px",
                    source_extent.0, source_extent.1
                )))
                .child(row().w(668.).center().child(preview_grid(state)))
                .child(
                    if let Some(value) = state.translation()
                        && state.can_translate
                        && state.text_valid.load(Ordering::Acquire)
                    {
                        screenshot_translation(state, value)
                    } else {
                        el()
                    },
                )
                .child(
                    text(format!("已载入 {} 个标注", annotation_count))
                        .key("editor-annotation-preview"),
                )
                .child(
                    text(format!(
                        "选区 {}×{} @ ({},{})",
                        state.selection().width,
                        state.selection().height,
                        state.selection().x,
                        state.selection().y
                    ))
                    .key("editor-selection"),
                ),
        );
    let mut charts = row().gap(8.0).child(action_button(
        "performance-toggle",
        if state.charts.iter().any(|v| *v) {
            "移除性能"
        } else {
            "附上性能"
        },
        EditorCommand::TogglePerformance,
    ));
    for (index, label) in crate::METRIC_LABELS.iter().enumerate() {
        if state.chart_available[index] {
            let name = format!("{} {}", if state.charts[index] { "✓" } else { "○" }, label);
            charts = charts.child(
                el().key(format!("chart-{index}"))
                    .role("button")
                    .label(format!(
                        "{label}曲线，{}",
                        if state.charts[index] {
                            "已附加"
                        } else {
                            "未附加"
                        }
                    ))
                    .w(74.0)
                    .h(32.0)
                    .center()
                    .hit()
                    .child(text(name).color(if state.charts[index] {
                        Color::srgb(0x98f6a1)
                    } else {
                        Color::WHITE
                    }))
                    .on_press(move |s: &mut EditorSnapshot, _: &mut Tx| {
                        s.queue(EditorCommand::ToggleChart(index))
                    }),
            );
        }
    }
    let toolbar = row()
        .key("editor-toolbar")
        .gap(6.0)
        .child(tool_button(
            state.tool(),
            "editor-tool-select",
            "选择",
            EditorTool::Select,
        ))
        .child(tool_button(
            state.tool(),
            "editor-tool-rectangle",
            "矩形",
            EditorTool::Rectangle,
        ))
        .child(tool_button(
            state.tool(),
            "editor-tool-arrow",
            "箭头",
            EditorTool::Arrow,
        ))
        .child(tool_button(
            state.tool(),
            "editor-tool-text",
            "文字",
            EditorTool::Text,
        ))
        .child(tool_button(
            state.tool(),
            "editor-tool-brush",
            "画笔",
            EditorTool::Brush,
        ))
        .child(tool_button(
            state.tool(),
            "editor-tool-occlusion",
            "实色遮挡",
            EditorTool::Occlusion,
        ))
        .child(action_button("editor-undo", "撤销", EditorCommand::Undo))
        .child(action_button("editor-redo", "重做", EditorCommand::Redo));
    let toolbar = if let Some(id) = state
        .selected_mark
        .filter(|_| state.tool() == EditorTool::Select)
    {
        toolbar.child(action_button(
            "delete-mark",
            "删除标注",
            EditorCommand::DeleteAnnotation(id),
        ))
    } else {
        toolbar
    };
    let submit = row()
        .key("editor-submit")
        .gap(6.0)
        .child(action_button(
            "editor-submit-png",
            "保存 PNG",
            EditorCommand::SubmitPng,
        ))
        .child(action_button(
            "editor-copy",
            "复制到剪贴板",
            EditorCommand::CopyPng,
        ))
        .child(action_button(
            "editor-sticker",
            "贴图",
            EditorCommand::CreateSticker,
        ))
        .child(action_button(
            "editor-cancel",
            "取消",
            EditorCommand::Cancel,
        ));
    col()
        .key("editor-surface")
        .w_full()
        .h_full()
        .padding(18.0)
        .gap(8.0)
        .fill(Color {
            r: 0.025,
            g: 0.03,
            b: 0.04,
            // Do not blend the previous translation into a masked revision.
            a: 1.0,
        })
        .child(text("截图编辑器").key("editor-title"))
        .child(if state.selecting {
            text("拖动框选或空格定点，方向键微调，Shift 加速，Enter 确认")
        } else if state.draft_rect.is_some() {
            row()
                .gap(8.0)
                .child(
                    rune::text_input(&state.draft, rune::TextStyle::new(16.0, 400.0))
                        .key("editor-draft")
                        .single_line()
                        .w(440.0)
                        .h(32.0)
                        .on_edit(|s: &mut EditorSnapshot| &mut s.draft)
                        .on_submit(|s: &mut EditorSnapshot, _| s.finish_text(true)),
                )
                .child(text("按 Enter 添加文字，Esc 取消输入"))
        } else {
            toolbar
        })
        .child(canvas)
        .child(
            text(format!(
                "版本 {} · {}",
                state.revision().value(),
                state.status()
            ))
            .key("editor-revision"),
        )
        .child(if state.selecting {
            el()
        } else {
            let mut language = row()
                .key("editor-translation")
                .gap(8.0)
                .child(action_button(
                    "editor-extract",
                    "提取文字",
                    EditorCommand::ExtractText,
                ));
            if state.recognizing {
                language = language.child(action_button(
                    "editor-stop",
                    "取消识别",
                    EditorCommand::CloseLanguage,
                ));
            } else if state.original.is_none() {
                language = language.child(action_button(
                    "editor-manual",
                    "手动输入",
                    EditorCommand::OpenManualText,
                ));
            }
            if state.original.is_some()
                && state.translation().is_none()
                && state.text_valid.load(Ordering::Acquire)
            {
                let result = if state.attached_language {
                    text_el(&state.correction.text)
                } else {
                    rune::text_input(&state.correction, rune::TextStyle::new(15.0, 400.0))
                        .key("editor-original")
                        .w(if state.can_translate { 320. } else { 400. })
                        .h(36.0)
                        .on_edit(|s: &mut EditorSnapshot| &mut s.correction)
                };
                language = language
                    .child(result)
                    .child(
                        editor_button("copy-language", "复制文字", 88., false).on_press(
                            |s: &mut EditorSnapshot, tx: &mut Tx| {
                                if !s.text_valid.load(Ordering::Acquire) {
                                    return;
                                }
                                if let Some(value) = s.translation().or_else(|| {
                                    s.original.as_ref().map(|_| s.correction.text.as_str())
                                }) {
                                    tx.copy(value.to_owned());
                                }
                            },
                        ),
                    )
                    .child(
                        editor_button(
                            "attach-language",
                            if state.attached_language {
                                "移除附文"
                            } else {
                                "附加文字"
                            },
                            90.,
                            false,
                        )
                        .on_press(|s: &mut EditorSnapshot, _: &mut Tx| {
                            s.queue(EditorCommand::ToggleLanguage(s.correction.text.clone()))
                        }),
                    );
                if state.can_translate {
                    language = language.child(
                        editor_button("editor-card", "结果卡", 76., false).on_press(
                            |s: &mut EditorSnapshot, _: &mut Tx| {
                                if s.text_valid.load(Ordering::Acquire) {
                                    s.queue(EditorCommand::OpenResult(s.correction.text.clone()))
                                }
                            },
                        ),
                    );
                }
                language = language.child(action_button(
                    "editor-close-language",
                    "关闭文字",
                    EditorCommand::CloseLanguage,
                ));
            }
            language
        })
        .child(
            if state.chart_available.iter().any(|v| *v) && state.draft_rect.is_none() {
                charts
            } else {
                text(state.stale_revision().map_or_else(
                    || "".to_owned(),
                    |revision| format!("过期结果已丢弃，结果版本 {}", revision.value()),
                ))
                .key("editor-stale")
            },
        )
        .child(if state.selecting {
            let mut actions = row().gap(12.0);
            if let Some(rect) = state.crop {
                actions = actions.child(
                    editor_button("confirm-crop", "确认选区", 124., false).on_press(
                        move |s: &mut EditorSnapshot, _: &mut Tx| {
                            s.queue(EditorCommand::Select(rect))
                        },
                    ),
                );
            }
            actions.child(action_button(
                "editor-cancel",
                "取消",
                EditorCommand::Cancel,
            ))
        } else if state.draft_rect.is_some() {
            row()
                .gap(16.0)
                .child(
                    el().w(96.0)
                        .h(32.0)
                        .hit()
                        .child(text("添加文字"))
                        .on_press(|s: &mut EditorSnapshot, _: &mut Tx| s.finish_text(true)),
                )
                .child(
                    el().w(96.0)
                        .h(32.0)
                        .hit()
                        .child(text("取消输入"))
                        .on_press(|s: &mut EditorSnapshot, _: &mut Tx| s.finish_text(false)),
                )
        } else if !state.sticker_choices.is_empty() {
            let mut choices = row().gap(6.0).child(text("已达上限，请选择要关闭的贴图"));
            for &id in &state.sticker_choices {
                choices = choices.child(
                    el().key(format!("sticker-close-{id}"))
                        .w(62.0)
                        .h(32.0)
                        .hit()
                        .child(text(format!("#{id}")))
                        .on_press(move |s: &mut EditorSnapshot, _: &mut Tx| {
                            s.sticker_choices.clear();
                            s.queue(EditorCommand::CloseSticker(id));
                        }),
                );
            }
            choices.child(
                el().key("sticker-limit-back")
                    .w(70.0)
                    .h(32.0)
                    .hit()
                    .child(text("返回"))
                    .on_press(|s: &mut EditorSnapshot, _: &mut Tx| s.sticker_choices.clear()),
            )
        } else {
            submit
        })
}
