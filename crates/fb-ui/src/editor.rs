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

mod language_card;
mod preview;
#[cfg(test)]
mod tests;
mod view;

use preview::shift_rect;
pub use view::editor_overlay_view;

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
