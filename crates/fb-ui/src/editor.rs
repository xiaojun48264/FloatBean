//! Rune screenshot editor surface and the public command/state seam used by the desktop worker.
//!
//! The image adapter owns pixel buffers and revision validation. This module only owns the
//! presentation state, physical-pixel pointer mapping, and commands emitted by the controls.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::theme;
use fb_core::{AnnotationStyle, RectPx, RedactionMode, Revision, TextBlock};
use rune::{Color, Cursor, Cx, El, TextStyle, Tx, col, el, row, text};
use rune::{Key, KeyEvent};

mod font;
pub use font::{fit as fit_annotation_text, rasterize_annotation};
mod language_card;
mod output;
pub use output::{DraftCommit, DraftReceipt};
use output::{Output, PendingDraft};
mod preview;
pub(crate) mod scroll;
pub use scroll::{ScrollAction, ScrollPreview};
pub(crate) mod save;
pub(crate) mod snap;
pub use snap::SnapWindow;
#[cfg(test)]
mod tests;
mod view;

use preview::shift_rect;
pub use view::editor_overlay_view;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorTool {
    /// Idle canvas state; never exposed as a toolbar button.
    Select,
    Number,
    Rectangle,
    Ellipse,
    Arrow,
    Text,
    Brush,
    Occlusion,
}

/// What initiated the capture overlay. `Translate` commits on pointer release and runs
/// in-place OCR translation immediately; `Screenshot` keeps the PixPin custom selection active
/// with live handles and floating toolbar until the user picks a tool or output action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaptureIntent {
    #[default]
    Screenshot,
    Translate,
}

/// Immediate follow-up action executed atomically after committing a custom selection rect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PostSelectAction {
    EditTool(EditorTool),
    ApplyAnnotation {
        tool: EditorTool,
        rect: RectPx,
    },
    ApplyDirectedArrow {
        start: (i32, i32),
        end: (i32, i32),
    },
    ApplyBrushStroke {
        points: Vec<(i32, i32)>,
    },
    AddText {
        rect: RectPx,
        text: String,
    },
    TranslateOverlay,
    ExtractText,
    CopyPng,
    SaveTo {
        path: std::path::PathBuf,
        replace: bool,
    },
    CreateSticker,
}

/// Live vector annotation rendered at 60fps directly in Rune while dragging or waiting for
/// the worker composite to finish rasterizing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveAnnotation {
    Number {
        rect: RectPx,
        number: usize,
        style: AnnotationStyle,
    },
    Ellipse {
        rect: RectPx,
        style: AnnotationStyle,
    },
    Rectangle {
        rect: RectPx,
        style: AnnotationStyle,
    },
    Arrow {
        start: (i32, i32),
        end: (i32, i32),
        style: AnnotationStyle,
    },
    Brush {
        points: Vec<(i32, i32)>,
        style: AnnotationStyle,
    },
    Occlusion {
        rect: RectPx,
        mode: RedactionMode,
        preview_rgb: [u8; 3],
    },
    Text {
        rect: RectPx,
        text: String,
        style: AnnotationStyle,
    },
}

/// In-editor self-drawn confirmation modal shown before discarding unsaved edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscardPrompt {
    CloseEditor,
    ExitApp { stickers: usize },
}

/// External actions emitted by the editor surface. The desktop worker translates these into
/// `EditorSession`, `Composite`, and `SubmissionProtocol` operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorCommand {
    Scroll(ScrollAction),
    CommitDraft(DraftCommit),
    ExtractText,
    FinishOcrCopy,
    TranslateSelection,
    ToggleTranslationOverlay,
    FlipTranslationTarget,
    CommitSelection {
        rect: RectPx,
        next: PostSelectAction,
    },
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
    ToggleLanguage(String),
    MoveAnnotation(u64, i32, i32),
    ResizeAnnotation(u64, RectPx),
    EditArrow {
        id: u64,
        start: (i32, i32),
        end: (i32, i32),
    },
    UpdateAnnotationStyle {
        id: u64,
        style: AnnotationStyle,
    },
    DeleteAnnotation(u64),
    SetTool(EditorTool),
    SetAnnotationStyle(AnnotationStyle),
    SetRedactionMode(RedactionMode),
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
    ApplyDirectedArrow {
        start: (i32, i32),
        end: (i32, i32),
    },
    ApplyBrushStroke {
        points: Vec<(i32, i32)>,
    },
    Undo,
    Redo,
    Cancel,
    ConfirmDiscard {
        exit: bool,
    },
    SubmitPng,
    SaveTo {
        path: std::path::PathBuf,
        replace: bool,
    },
    CopyPng,
    CreateSticker,
    CloseSticker(u64),
}

/// Geometry in physical crop pixels for picking and manipulating marks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewGeometry {
    Number(usize),
    Rectangle,
    Ellipse,
    Arrow { start: (i32, i32), end: (i32, i32) },
    Brush(Vec<(i32, i32)>),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewAnnotation {
    id: u64,
    rect: RectPx,
    geometry: PreviewGeometry,
    style: AnnotationStyle,
}

impl PreviewAnnotation {
    pub const fn new(id: u64, rect: RectPx) -> Self {
        Self {
            id,
            rect,
            geometry: PreviewGeometry::Rectangle,
            style: AnnotationStyle::new(
                fb_core::AnnotationColor::RED,
                fb_core::AnnotationThickness::Medium,
            ),
        }
    }

    pub const fn text(id: u64, rect: RectPx) -> Self {
        Self {
            id,
            rect,
            geometry: PreviewGeometry::Text(String::new()),
            style: AnnotationStyle::new(
                fb_core::AnnotationColor::RED,
                fb_core::AnnotationThickness::Medium,
            ),
        }
    }

    pub const fn with_style(mut self, style: AnnotationStyle) -> Self {
        self.style = style;
        self
    }

    pub fn with_geometry(mut self, geometry: PreviewGeometry) -> Self {
        self.geometry = geometry;
        self
    }

    fn tool(&self) -> EditorTool {
        match self.geometry {
            PreviewGeometry::Rectangle => EditorTool::Rectangle,
            PreviewGeometry::Number(_) => EditorTool::Number,
            PreviewGeometry::Ellipse => EditorTool::Ellipse,
            PreviewGeometry::Text(_) => EditorTool::Text,
            PreviewGeometry::Arrow { .. } => EditorTool::Arrow,
            PreviewGeometry::Brush(_) => EditorTool::Brush,
        }
    }

    pub const fn id(&self) -> u64 {
        self.id
    }

    pub const fn rect(&self) -> RectPx {
        self.rect
    }

    pub const fn is_text(&self) -> bool {
        matches!(self.geometry, PreviewGeometry::Text(_))
    }

    pub const fn style(&self) -> AnnotationStyle {
        self.style
    }
}

impl Drop for PreviewAnnotation {
    fn drop(&mut self) {
        if let PreviewGeometry::Text(value) = &mut self.geometry {
            fb_core::zeroize_string(value);
        }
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

fn mask_backdrop_crop(
    extent: (u32, u32),
    src: &[u8],
    crop_origin: (i32, i32),
    crop_extent: (u32, u32),
) -> Arc<[u8]> {
    let mut buf = src.to_vec();
    let (w, h) = extent;
    let x0 = crop_origin.0.clamp(0, w as i32) as u32;
    let y0 = crop_origin.1.clamp(0, h as i32) as u32;
    let x1 = crop_origin
        .0
        .saturating_add(crop_extent.0 as i32)
        .clamp(0, w as i32) as u32;
    let y1 = crop_origin
        .1
        .saturating_add(crop_extent.1 as i32)
        .clamp(0, h as i32) as u32;
    let row_bytes = w as usize * 4;
    if buf.len() >= row_bytes * h as usize {
        for y in y0..y1 {
            let row = y as usize * row_bytes;
            for x in x0..x1 {
                let idx = row + x as usize * 4;
                buf[idx..idx + 4].copy_from_slice(&[0, 0, 0, 255]);
            }
        }
    }
    Arc::from(buf)
}

#[derive(Debug, Clone)]
pub struct EditorSnapshot {
    /// The last editor request processed by the worker (not a translation revision).
    pub processed_request: u64,
    pub draft_receipt: Option<DraftReceipt>,
    pending_draft: Option<PendingDraft>,
    pub history_completed: u64,
    history_pending: u64,
    selection_pending: bool,
    output_pending: bool,
    // Prevent an irreversible text copy while the displayed edit still needs
    // a worker snapshot. Unlike text_valid, this does not hide the OCR drawer.
    awaiting_preview: Arc<AtomicBool>,
    correction_generation: u64,
    original: Option<(Revision, String)>,
    correction: rune::TextEdit,
    pub intent: CaptureIntent,
    pub display_id: Option<u64>,
    pub display_extent: (u32, u32),
    pub display_scale_percent: u32,
    pub crop_origin: (i32, i32),
    pub overlay_blocks: Vec<TextBlock>,
    pub show_translation_overlay: bool,
    pub translation_progress: Option<(usize, usize)>,
    pub(crate) show_text_drawer: bool,
    pub(crate) ocr_scroll: (f32, f32, f32),
    pub(crate) translation_scroll: (f32, f32, f32),
    pub(crate) pointer_px: Option<(i32, i32)>,
    pointer_local: Option<(f32, f32)>,
    pub(crate) dragging_selection: bool,
    pub(crate) down_had_crop: bool,
    clearing_mark: bool,
    pub(crate) drawing_annotation: bool,
    pub(crate) live_draft: Option<LiveAnnotation>,
    pub(crate) pending_live_marks: Vec<(Revision, LiveAnnotation)>,
    pub(crate) draft_crop: Option<RectPx>,
    pub(crate) loupe_copied_hex: Option<String>,
    pub snap_windows: Arc<[SnapWindow]>,
    pub can_scroll: bool,
    pub scrolling: Option<ScrollPreview>,
    /// The original source rectangle and monitor size, independent of the
    /// dimensions of the stitched thumbnail. Only live capture exposes it.
    pub scroll_viewport: Option<(RectPx, (u32, u32))>,
    pub scroll_input_blocked: bool,
    pub scroll_shield_ready: Option<Arc<AtomicBool>>,
    pub scroll_permit: Option<Arc<AtomicBool>>,
    pub scroll_error: Option<&'static str>,
    pub long_image: bool,
    window_only: bool,
    chosen_level: Option<RectPx>,
    pending_level: Option<((i32, i32), usize)>,
    level_scroll: f32,
    waiting_for_controls: bool,
    down_target: Option<RectPx>,
    pub attached_language: bool,
    pub recognizing: bool,
    pub translating: bool,
    pub can_translate: bool,
    pub target: fb_core::SelectionLanguage,
    text_valid: Arc<AtomicBool>,
    crop: Option<RectPx>,
    grab: Option<(RectPx, i32, i32)>,
    selected_mark: Option<u64>,
    mark_drag: Option<preview::MarkDrag>,
    editing_text: Option<u64>,
    pending_style_edit: Option<(u64, AnnotationStyle)>,
    drafting: Arc<AtomicBool>,
    cursor: (i32, i32),
    anchor: Option<(i32, i32)>,
    draft_rect: Option<RectPx>,
    draft_manual_size: bool,
    pub(crate) dismissed_draft_on_down: bool,
    pub(crate) text_resize_origin: Option<RectPx>,
    draft: rune::TextEdit,
    font_query: Option<rune::TextEdit>,
    pub(crate) sticker_choices: Vec<u64>,
    pub(crate) discard_prompt: Option<DiscardPrompt>,
    pub(crate) replace_prompt: Option<(std::path::PathBuf, Option<RectPx>)>,
    save_dialog: Option<save::SaveDialog>,
    pub selecting: bool,
    pub unsaved: bool,
    pub redactions_committed: bool,
    wake: CommandWake,
    pub capture_id: fb_core::CaptureId,
    extent_width: u32,
    extent_height: u32,
    preview_extent_width: u32,
    preview_extent_height: u32,
    revision: Revision,
    selection: RectPx,
    tool: EditorTool,
    annotation_style: AnnotationStyle,
    redaction_mode: RedactionMode,
    text_input: String,
    preview_pixel: Option<[u8; 4]>,
    preview_pixels: Arc<[u8]>,
    preview_image: rune::Pixels,
    preview_tiles: Arc<[scroll::Tile]>,
    /// Source pixel at the center of the detail viewport, or fit to window.
    long_position: Option<f32>,
    frozen_backdrop_pixels: Arc<[u8]>,
    frozen_backdrop: Option<((u32, u32), rune::Pixels)>,
    preview_annotations: Vec<PreviewAnnotation>,
    redaction_rects: Vec<RectPx>,
    screenshot_available: bool,
    translation: Option<String>,
    stale_revision: Option<Revision>,
    status: String,
    command_queue: Arc<Mutex<VecDeque<(Revision, EditorCommand)>>>,
}

impl EditorSnapshot {
    pub fn new(width: u32, height: u32, revision: Revision) -> Self {
        Self {
            processed_request: 0,
            draft_receipt: None,
            pending_draft: None,
            history_completed: 0,
            history_pending: 0,
            selection_pending: false,
            output_pending: false,
            awaiting_preview: Default::default(),
            correction_generation: 0,
            crop: None,
            grab: None,
            selected_mark: None,
            mark_drag: None,
            editing_text: None,
            pending_style_edit: None,
            drafting: Default::default(),
            original: None,
            correction: Default::default(),
            intent: CaptureIntent::Screenshot,
            display_id: None,
            display_extent: (0, 0),
            display_scale_percent: 100,
            crop_origin: (0, 0),
            overlay_blocks: Vec::new(),
            show_translation_overlay: true,
            translation_progress: None,
            show_text_drawer: false,
            ocr_scroll: (0.0, 0.0, 0.0),
            translation_scroll: (0.0, 0.0, 0.0),
            pointer_px: None,
            pointer_local: None,
            dragging_selection: false,
            down_had_crop: false,
            clearing_mark: false,
            drawing_annotation: false,
            live_draft: None,
            pending_live_marks: Vec::new(),
            draft_crop: None,
            loupe_copied_hex: None,
            snap_windows: Arc::default(),
            can_scroll: false,
            scrolling: None,
            scroll_viewport: None,
            scroll_input_blocked: false,
            scroll_shield_ready: None,
            scroll_permit: None,
            long_image: false,
            scroll_error: None,
            window_only: false,
            chosen_level: None,
            pending_level: None,
            level_scroll: 0.,
            waiting_for_controls: false,
            down_target: None,
            attached_language: false,
            recognizing: false,
            translating: false,
            can_translate: false,
            target: fb_core::SelectionLanguage::Chinese,
            text_valid: Arc::new(AtomicBool::new(true)),
            cursor: (0, 0),
            anchor: None,
            draft_rect: None,
            draft_manual_size: false,
            dismissed_draft_on_down: false,
            text_resize_origin: None,
            draft: Default::default(),
            font_query: None,
            sticker_choices: Vec::new(),
            discard_prompt: None,
            replace_prompt: None,
            save_dialog: None,
            selecting: false,
            unsaved: false,
            redactions_committed: false,
            wake: CommandWake::default(),
            capture_id: fb_core::CaptureId::default(),
            extent_width: width,
            extent_height: height,
            preview_extent_width: width,
            preview_extent_height: height,
            revision,
            selection: RectPx::new(0, 0, width, height),
            tool: EditorTool::Select,
            annotation_style: AnnotationStyle::default(),
            redaction_mode: RedactionMode::default(),
            text_input: String::new(),
            preview_pixel: None,
            preview_pixels: Arc::default(),
            preview_image: rune::Pixels::new(),
            preview_tiles: Arc::default(),
            long_position: None,
            frozen_backdrop_pixels: Arc::default(),
            frozen_backdrop: None,
            preview_annotations: Vec::new(),
            redaction_rects: Vec::new(),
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

    pub const fn annotation_style(&self) -> AnnotationStyle {
        self.annotation_style
    }

    pub const fn redaction_mode(&self) -> RedactionMode {
        self.redaction_mode
    }

    pub fn set_annotation_style(&mut self, style: AnnotationStyle) {
        self.annotation_style = style;
    }

    pub fn set_redaction_mode(&mut self, mode: RedactionMode) {
        self.redaction_mode = mode;
    }

    pub(crate) fn apply_style_selection(&mut self, style: AnnotationStyle) {
        if self.canvas_locked() || self.gesture_active() {
            return;
        }
        self.annotation_style = style;
        if self.editing_text.is_some() {
            return;
        }
        if !self.selecting
            && let Some(id) = self.selected_mark
        {
            let bounds = RectPx::new(0, 0, self.extent_width, self.extent_height);
            self.pending_style_edit = Some((id, style));
            if let Some(mark) = self.preview_annotations.iter_mut().find(|m| m.id == id) {
                let resize = mark.style.font_family != style.font_family
                    || mark.style.thickness != style.thickness;
                mark.style = style;
                if resize && matches!(mark.geometry, PreviewGeometry::Number(_)) {
                    mark.rect = style.resize_number(mark.rect, bounds, self.display_scale_percent);
                    self.selection = mark.rect;
                } else if resize
                    && let PreviewGeometry::Text(value) = &mark.geometry
                    && !value.is_empty()
                {
                    let rect =
                        font::fit(value, style, self.display_scale_percent, mark.rect, bounds);
                    if rect != mark.rect {
                        mark.rect = rect;
                        self.selection = rect;
                    }
                }
            }
            self.queue(EditorCommand::UpdateAnnotationStyle { id, style });
        } else {
            self.pending_style_edit = None;
            self.queue(EditorCommand::SetAnnotationStyle(style));
        }
    }

    pub(crate) fn apply_redaction_mode(&mut self, mode: RedactionMode) {
        if self.canvas_locked() || self.gesture_active() {
            return;
        }
        self.redaction_mode = mode;
        self.queue(EditorCommand::SetRedactionMode(mode));
    }

    pub fn text_input(&self) -> &str {
        &self.text_input
    }

    pub fn preview_pixel(&self) -> Option<[u8; 4]> {
        self.preview_pixel
    }

    /// The masked background and attached panels. Editable annotations are layered separately.
    pub fn preview_pixels(&self) -> &[u8] {
        &self.preview_pixels
    }

    pub(crate) fn frozen_backdrop(&self) -> Option<((u32, u32), &rune::Pixels)> {
        self.frozen_backdrop
            .as_ref()
            .map(|(extent, pixels)| (*extent, pixels))
    }

    /// Volatile-zeroes all OCR, translation, and annotation text fields held by the UI snapshot.
    fn scrub_text_fields(&mut self) {
        if let Some((_, mut text)) = self.original.take() {
            fb_core::zeroize_string(&mut text);
        }
        fb_core::zeroize_string(&mut self.correction.text);
        fb_core::zeroize_string(&mut self.draft.text);
        if let Some(mut text) = self.translation.take() {
            fb_core::zeroize_string(&mut text);
        }
        if let Some(mut hex) = self.loupe_copied_hex.take() {
            fb_core::zeroize_string(&mut hex);
        }
        if let Some(LiveAnnotation::Text { mut text, .. }) = self.live_draft.take() {
            fb_core::zeroize_string(&mut text);
        }
        for (_, mark) in &mut self.pending_live_marks {
            if let LiveAnnotation::Text { text, .. } = mark {
                fb_core::zeroize_string(text);
            }
        }
        self.pending_live_marks.clear();
        self.preview_annotations.clear();
        for block in &mut self.overlay_blocks {
            fb_core::zeroize_string(&mut block.source);
            if let Some(mut text) = block.translation.take() {
                fb_core::zeroize_string(&mut text);
            }
        }
        self.overlay_blocks.clear();
        fb_core::zeroize_string(&mut self.text_input);
    }

    pub(crate) fn scrub_pixels(&mut self) {
        self.preview_tiles = Arc::default();
        self.preview_image = rune::Pixels::new();
        self.frozen_backdrop = None;
        if let Some(buf) = Arc::get_mut(&mut self.preview_pixels) {
            fb_core::zeroize_bytes(buf);
        }
        self.preview_pixels = Arc::default();
        if let Some(buf) = Arc::get_mut(&mut self.frozen_backdrop_pixels) {
            fb_core::zeroize_bytes(buf);
        }
        self.frozen_backdrop_pixels = Arc::default();
        self.scrub_text_fields();
    }

    /// Exclusively clears the shared `rune::Pixels` frames (dropping references held by Rune's
    /// previous-frame retained tree) before volatile-zeroizing the backing RGBA buffers in place.
    pub(crate) fn scrub_pixels_exclusive(&mut self) {
        self.preview_image.set_shared(0, 0, Arc::default());
        if let Some((_, pixels)) = self.frozen_backdrop.take() {
            pixels.set_shared(0, 0, Arc::default());
        }
        self.scrub_pixels();
    }

    /// Mirror kept on `RuneEditorSurface` for host queries (`snapshot()`, `preview_pixels()`).
    /// Drops `rune::Pixels` GPU handles so the live overlay exclusively owns them, while
    /// replacing `self.snapshot` before `handle.update` ensures previous-frame `preview_pixels`
    /// `Arc` strong counts drop to 1 for in-place volatile zeroization.
    pub(crate) fn host_mirror(&self) -> Self {
        let mut mirror = self.clone();
        mirror.preview_image = rune::Pixels::new();
        mirror.preview_tiles = Arc::default();
        mirror.frozen_backdrop = None;
        mirror.frozen_backdrop_pixels = Arc::default();
        mirror
    }

    /// Apply a worker-published snapshot onto the live Rune overlay state without animating
    /// selection-to-edit canvas bounds or dropping the frozen fullscreen backdrop.
    pub fn apply_worker_snapshot(&mut self, mut snapshot: EditorSnapshot, tx: &mut Tx) {
        let tool = self.tool();
        let style = self.annotation_style();
        let worker_style = snapshot.annotation_style();
        let redaction = self.redaction_mode();
        let mark = self.selected_mark;
        let pending_style = self.pending_style_edit;
        let edit_ack = self.processed_request != snapshot.processed_request;
        let same = self.capture_id == snapshot.capture_id && snapshot.screenshot_available();
        let same_mode = self.scrolling.is_some() == snapshot.scrolling.is_some()
            && self.long_image == snapshot.long_image;
        let geometry_jumped = !same
            || !same_mode
            || self.passes_scroll_input() != snapshot.passes_scroll_input()
            || self.selecting != snapshot.selecting
            || self.preview_extent() != snapshot.preview_extent()
            || self.crop_origin != snapshot.crop_origin;
        if geometry_jumped {
            tx.settle();
        }
        let reuse_image = same
            && same_mode
            && self.selecting == snapshot.selecting
            && self.preview_extent() == snapshot.preview_extent()
            && self.preview_pixels() == snapshot.preview_pixels();
        let update_in_place = same
            && !self.selecting
            && !snapshot.selecting
            && self.preview_extent() == snapshot.preview_extent()
            && !snapshot.preview_pixels().is_empty();
        let prev_image = if reuse_image {
            // Keep `preview_image` and `preview_pixels` pointing to the exact same `Arc`
            // allocation so no unredacted buffer is ever orphaned inside `rune::Pixels`.
            snapshot.preview_image = rune::Pixels::new();
            if let Some(buf) = Arc::get_mut(&mut snapshot.preview_pixels) {
                fb_core::zeroize_bytes(buf);
            }
            snapshot.preview_pixels = self.preview_pixels.clone();
            snapshot.preview_tiles = self.preview_tiles.clone();
            Some(self.preview_image.clone())
        } else if update_in_place {
            let image = self.preview_image.clone();
            let (w, h) = snapshot.preview_extent();
            image.set_shared(w, h, snapshot.preview_pixels.clone());
            Some(image)
        } else {
            None
        };
        let (frozen_backdrop, frozen_backdrop_pixels) =
            if !same || !same_mode || snapshot.long_image || snapshot.redactions_committed {
                if let Some((_, pixels)) = self.frozen_backdrop.take() {
                    pixels.set_shared(0, 0, Arc::default());
                }
                if let Some(buf) = Arc::get_mut(&mut self.frozen_backdrop_pixels) {
                    fb_core::zeroize_bytes(buf);
                }
                self.frozen_backdrop_pixels = Arc::default();
                (None, Arc::default())
            } else if self.selecting && !snapshot.selecting && !self.preview_pixels().is_empty() {
                // Blank out the selected crop area inside the dimmed fullscreen backdrop so
                // pre-redaction crop pixels are never retained outside the active composite,
                // then release & zeroize the full unredacted selecting buffer immediately.
                let extent = self.preview_extent();
                let masked = mask_backdrop_crop(
                    extent,
                    self.preview_pixels(),
                    snapshot.crop_origin,
                    snapshot.extent(),
                );
                self.preview_image.set_shared(0, 0, Arc::default());
                self.preview_image = rune::Pixels::new();
                if let Some(buf) = Arc::get_mut(&mut self.preview_pixels) {
                    fb_core::zeroize_bytes(buf);
                }
                self.preview_pixels = Arc::default();
                let pixels = rune::Pixels::from_shared(extent.0, extent.1, masked.clone());
                (Some((extent, pixels)), masked)
            } else {
                (
                    self.frozen_backdrop.clone(),
                    self.frozen_backdrop_pixels.clone(),
                )
            };
        if same && snapshot.original.is_some() && snapshot.original == self.original {
            snapshot.correction = std::mem::take(&mut self.correction);
            snapshot.correction_generation = self.correction_generation;
            snapshot.ocr_scroll = self.ocr_scroll;
            snapshot.translation_scroll = self.translation_scroll;
        } else {
            fb_core::zeroize_string(&mut self.correction.text);
        }
        if same {
            if same_mode {
                let removed = if self.selecting && !snapshot.selecting {
                    snapshot.crop_origin.1 as f32
                } else {
                    0.
                };
                snapshot.long_position =
                    self.long_position.map(|center| (center - removed).max(0.));
            }
            snapshot.show_text_drawer = self.show_text_drawer;
            if same_mode {
                snapshot.pointer_px = self.pointer_px;
                snapshot.loupe_copied_hex = self.loupe_copied_hex.clone();
            }
            snapshot.frozen_backdrop = frozen_backdrop;
            snapshot.frozen_backdrop_pixels = frozen_backdrop_pixels;
            snapshot.discard_prompt = self.discard_prompt;
            if snapshot.revision() == self.revision() && self.selecting == snapshot.selecting {
                snapshot.replace_prompt = self.replace_prompt.take();
                snapshot.save_dialog = self.save_dialog.take();
            } else if self.save_dialog.is_some() || self.replace_prompt.is_some() {
                snapshot.set_status("截图已更改，请核对预览后重新保存");
            }
            if self.selecting == snapshot.selecting && !edit_ack {
                snapshot.pending_live_marks = self
                    .pending_live_marks
                    .iter()
                    .filter(|(rev, _)| *rev >= snapshot.revision())
                    .cloned()
                    .collect();
            }
        }
        // A translation can advance the output revision without changing the
        // coordinate space of the current gesture or text field.
        let same_canvas = same
            && same_mode
            && self.selecting == snapshot.selecting
            && self.extent() == snapshot.extent()
            && self.crop_origin == snapshot.crop_origin;
        if same_canvas {
            let completed = snapshot
                .history_completed
                .saturating_sub(self.history_completed);
            snapshot.history_pending = self.history_pending.saturating_sub(completed);
            // A newer revision invalidates a queued selection/output before
            // host dispatch. In that case no worker receipt will ever arrive.
            if !edit_ack && snapshot.revision() == self.revision() {
                snapshot.selection_pending = self.selection_pending;
                snapshot.output_pending = self.output_pending;
            }
            snapshot.crop = self.crop;
            snapshot.selection = self.selection;
            snapshot.dragging_selection = self.dragging_selection;
            snapshot.pointer_local = self.pointer_local;
            snapshot.grab = self.grab;
            let target_present = self.selected_mark.is_none()
                || snapshot
                    .preview_annotations
                    .iter()
                    .any(|m| Some(m.id) == self.selected_mark);
            if target_present {
                snapshot.mark_drag = self.mark_drag;
                snapshot.text_resize_origin = self.text_resize_origin;
            }
            snapshot.editing_text = self.editing_text;
            snapshot.down_had_crop = self.down_had_crop;
            snapshot.down_target = self.down_target;
            snapshot.window_only = self.window_only;
            snapshot.chosen_level = self.chosen_level;
            snapshot.pending_level = self.pending_level;
            snapshot.level_scroll = self.level_scroll;
            snapshot.waiting_for_controls = self.waiting_for_controls;
            snapshot.clearing_mark = self.clearing_mark;
            snapshot.drawing_annotation = self.drawing_annotation;
            if target_present || self.mark_drag.is_none() {
                snapshot.live_draft = self.live_draft.clone();
            }
            snapshot.draft = std::mem::take(&mut self.draft);
            snapshot.font_query = self.font_query.take();
            snapshot.draft_rect = self.draft_rect;
            snapshot.draft_manual_size = self.draft_manual_size;
            snapshot.dismissed_draft_on_down = self.dismissed_draft_on_down;
            snapshot.draft_crop = self.draft_crop;
            snapshot.drafting = self.drafting.clone();
            snapshot.anchor = self.anchor;
            snapshot.cursor = self.cursor;
        }
        let pending = self.pending_draft.take().filter(|_| same);
        if !reuse_image && !update_in_place {
            self.preview_image.set_shared(0, 0, Arc::default());
            self.preview_image = rune::Pixels::new();
            if let Some(buf) = Arc::get_mut(&mut self.preview_pixels) {
                fb_core::zeroize_bytes(buf);
            }
            self.preview_pixels = Arc::default();
        }
        *self = snapshot;
        if let Some(image) = prev_image {
            self.preview_image = image;
        }
        if same {
            self.tool = if same_mode { tool } else { EditorTool::Select };
            self.selected_mark =
                mark.filter(|id| self.preview_annotations.iter().any(|m| m.id == *id));
            if self.editing_text.is_some() {
                self.annotation_style = style;
            } else if let Some(selected) = self
                .preview_annotations
                .iter()
                .find(|m| Some(m.id) == self.selected_mark)
            {
                self.tool = selected.tool();
                if self.mark_drag.is_none() && self.text_resize_origin.is_none() {
                    self.selection = selected.rect;
                }
                if let Some((pending_id, desired)) = pending_style
                    && pending_id == selected.id
                {
                    if selected.style() == desired {
                        self.pending_style_edit = None;
                        self.annotation_style = selected.style();
                    } else if !edit_ack {
                        // Worker snapshot is from an earlier in-flight edit; keep the newer
                        // local selection until the latest `UpdateAnnotationStyle` lands.
                        self.pending_style_edit = Some((pending_id, desired));
                        self.annotation_style = desired;
                        if let Some(m) = self
                            .preview_annotations
                            .iter_mut()
                            .find(|m| m.id == pending_id)
                        {
                            m.style = desired;
                        }
                    } else {
                        self.pending_style_edit = None;
                        self.annotation_style = selected.style();
                    }
                } else {
                    self.pending_style_edit = None;
                    self.annotation_style = selected.style();
                    if selected.style() != worker_style {
                        self.queue(EditorCommand::SetAnnotationStyle(selected.style()));
                    }
                }
            } else {
                self.pending_style_edit = None;
                self.annotation_style = style;
            }
            self.redaction_mode = redaction;
            self.resolve_draft(pending, tx);
        }
    }

    pub fn preview_annotations(&self) -> &[PreviewAnnotation] {
        &self.preview_annotations
    }

    // Keep hit testing and painting in sync between pointer-up and the next
    // worker snapshot, even if the user immediately changes the selection.
    fn commit_geometry(&mut self, id: u64, command: EditorCommand) {
        if let Some(mark) = self.preview_annotations.iter_mut().find(|m| m.id == id) {
            let dx = self.selection.x - mark.rect.x;
            let dy = self.selection.y - mark.rect.y;
            let shift = |point: &mut (i32, i32)| {
                point.0 += dx;
                point.1 += dy;
            };
            match (&mut mark.geometry, &command) {
                (
                    PreviewGeometry::Arrow { start, end },
                    EditorCommand::EditArrow {
                        start: a, end: b, ..
                    },
                ) => {
                    *start = *a;
                    *end = *b;
                }
                (PreviewGeometry::Arrow { start, end }, _) => {
                    shift(start);
                    shift(end);
                }
                (PreviewGeometry::Brush(points), _) => points.iter_mut().for_each(shift),
                _ => {}
            }
            mark.rect = self.selection;
        }
        self.queue(command);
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
        if tool != EditorTool::Select {
            self.selected_mark = None;
            self.pending_style_edit = None;
        }
    }

    pub(crate) fn has_draft(&self) -> bool {
        self.drafting.load(Ordering::Acquire)
    }

    pub fn discard_prompt(&self) -> Option<DiscardPrompt> {
        self.discard_prompt
    }

    pub fn replace_prompt_path(&self) -> Option<&std::path::Path> {
        self.replace_prompt.as_ref().map(|(path, _)| path.as_path())
    }

    pub(crate) fn has_modal(&self) -> bool {
        self.output_pending
            || self.pending_draft.is_some()
            || self.discard_prompt.is_some()
            || self.replace_prompt.is_some()
            || self.save_dialog.is_some()
    }

    pub fn queue_save_path(&mut self, mut path: std::path::PathBuf, commit_crop: Option<RectPx>) {
        path.set_extension("png");
        if path.try_exists().unwrap_or(false) {
            self.replace_prompt = Some((path, commit_crop));
            return;
        }
        self.queue_save_confirmed(path, commit_crop, false);
    }

    pub(crate) fn queue_save_confirmed(
        &mut self,
        path: std::path::PathBuf,
        commit_crop: Option<RectPx>,
        replace: bool,
    ) {
        if let Some(rect) = commit_crop {
            self.queue_output(EditorCommand::CommitSelection {
                rect,
                next: PostSelectAction::SaveTo { path, replace },
            });
        } else {
            self.queue_output(EditorCommand::SaveTo { path, replace });
        }
    }

    pub fn needs_discard_confirm(&self) -> bool {
        self.unsaved || self.has_draft() || !self.pending_live_marks.is_empty()
    }

    pub(crate) fn request_cancel(&mut self) {
        if self.needs_discard_confirm() {
            self.discard_prompt = Some(DiscardPrompt::CloseEditor);
        } else {
            self.queue(EditorCommand::Cancel);
        }
    }

    pub(crate) fn start_text(&mut self, rect: RectPx, tx: &mut Tx) {
        tx.instant();
        self.drafting.store(true, Ordering::Release);
        self.draft_rect = Some(rect);
        self.draft_manual_size = false;
        self.text_resize_origin = None;
        self.draft_crop = if self.selecting { self.crop } else { None };
        self.draft = Default::default();
        tx.focus("editor-draft", true);
    }

    fn fitted_draft(&self) -> Option<RectPx> {
        let anchor = self.draft_rect?;
        if self.draft_manual_size {
            return Some(anchor);
        }
        let bounds = self
            .draft_crop
            .unwrap_or_else(|| RectPx::new(0, 0, self.extent_width, self.extent_height));
        let composing = self.draft.is_composing().then(|| self.draft.display().0);
        let value = composing.as_deref().unwrap_or(&self.draft.text);
        // Do not undo a deliberate resize just by double-clicking and pressing Enter.
        if let Some(id) = self.editing_text
            && self.preview_annotations.iter().any(|m| {
                m.id == id
                    && m.style == self.annotation_style
                    && matches!(&m.geometry,PreviewGeometry::Text(t) if t==value)
            })
        {
            return Some(anchor);
        }
        Some(font::fit(
            value,
            self.annotation_style,
            self.display_scale_percent,
            anchor,
            bounds,
        ))
    }

    fn draft_changed(&self) -> bool {
        let Some(rect) = self.fitted_draft() else {
            return false;
        };
        if self.draft.text.trim().is_empty() {
            return self.editing_text.is_some();
        }
        let Some(id) = self.editing_text else {
            return true;
        };
        self.preview_annotations.iter().find(|mark| mark.id==id).is_none_or(|mark|
            mark.rect!=rect || mark.style!=self.annotation_style ||
            !matches!(&mark.geometry,PreviewGeometry::Text(value) if *value==self.draft.text))
    }

    pub(crate) fn finish_text(&mut self, apply: bool) {
        if self.pending_draft.is_some() {
            return;
        }
        if apply && self.draft_changed() {
            self.submit_draft(None);
            return;
        }
        self.drafting.store(false, Ordering::Release);
        self.text_resize_origin = None;
        self.draft_crop = None;
        self.draft_rect = None;
        if let Some(id) = self.editing_text.take()
            && let Some(mark) = self.preview_annotations.iter().find(|m| m.id == id)
        {
            self.annotation_style = mark.style;
            self.selection = mark.rect;
        }
        fb_core::zeroize_string(&mut self.draft.text);
        self.draft = Default::default();
    }

    fn submit_selection(&mut self, rect: RectPx) {
        if !self.selection_pending && self.pending_live_marks.is_empty() {
            self.selection_pending = true;
            self.queue(EditorCommand::Select(rect));
        }
    }

    fn apply_rect(&mut self, rect: RectPx, tx: &mut Tx) {
        if rect.width == 0 || rect.height == 0 || self.draft_rect.is_some() {
            return;
        }
        self.anchor = None;
        self.scroll_error = None;
        self.set_selection(rect);
        if self.selecting {
            self.crop = Some(rect);
        } else if self.tool() == EditorTool::Select {
            self.submit_selection(rect)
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
        if self.long_image {
            self.preview_tiles = scroll::Tile::split(self.preview_extent(), &self.preview_pixels);
        }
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

    pub fn set_redaction_rects(&mut self, rects: Vec<RectPx>) {
        self.redaction_rects = rects;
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
    pub fn set_pointer_for_preview(&mut self, px: (i32, i32)) {
        self.pointer_px = Some(px);
    }

    pub fn crop_rect(&self) -> Option<RectPx> {
        self.crop
    }

    pub fn pointer_px(&self) -> Option<(i32, i32)> {
        self.pointer_px
    }

    pub fn live_draft(&self) -> Option<&LiveAnnotation> {
        self.live_draft.as_ref()
    }

    pub fn pending_live_marks_len(&self) -> usize {
        self.pending_live_marks.len()
    }

    pub fn loupe_copied_hex(&self) -> Option<&str> {
        self.loupe_copied_hex.as_deref()
    }

    pub(crate) fn sample_rgb(&self, px: i32, py: i32) -> Option<[u8; 3]> {
        let (w, h) = self.preview_extent();
        if px < 0 || py < 0 || px as u32 >= w || py as u32 >= h {
            return None;
        }
        let idx = (py as usize * w as usize + px as usize) * 4;
        let p = self.preview_pixels.get(idx..idx + 3)?;
        Some([p[0], p[1], p[2]])
    }

    pub(crate) fn copy_hovered_hex(&mut self, tx: &mut Tx) -> bool {
        let Some((px, py)) = self.pointer_px else {
            return false;
        };
        let Some([r, g, b]) = self.sample_rgb(px, py) else {
            return false;
        };
        let hex = format!("#{r:02X}{g:02X}{b:02X}");
        tx.copy(hex.clone());
        self.loupe_copied_hex = Some(hex.clone());
        self.set_status(format!("已复制颜色 {hex}"));
        true
    }

    pub(crate) fn combined_translation(&self) -> Option<String> {
        if let Some(t) = self.translation()
            && !t.trim().is_empty()
        {
            return Some(t.to_owned());
        }
        let joined = self
            .overlay_blocks
            .iter()
            .filter_map(|b| b.translation.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        (!joined.is_empty()).then_some(joined)
    }

    #[doc(hidden)]
    pub fn set_sticker_choices_for_preview(&mut self, ids: Vec<u64>) {
        self.sticker_choices = ids;
    }

    pub(crate) fn original_revision(&self) -> Option<Revision> {
        self.original.as_ref().map(|(r, _)| *r)
    }
    pub fn set_original(&mut self, revision: Revision, text: &str) {
        self.correction_generation = self.correction_generation.wrapping_add(1);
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
        queue
            .drain(..)
            .filter_map(|(issued, command)| {
                // A newer preview can arrive between overlay input and host drain.
                // A prior output request must never authorize that newer image.
                let bound = command.is_output()
                    || matches!(
                        command,
                        EditorCommand::Select(_) | EditorCommand::CommitSelection { .. }
                    );
                (!bound || issued == self.revision()).then_some(command)
            })
            .collect()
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
        if let Some(permit) = &self.scroll_permit
            && (matches!(
                command,
                EditorCommand::Cancel
                    | EditorCommand::ConfirmDiscard { .. }
                    | EditorCommand::Scroll(ScrollAction::Finish)
            ) || (self.scrolling.is_some_and(|p| p.automatic)
                && matches!(
                    command,
                    EditorCommand::Scroll(ScrollAction::SetAutomatic(false))
                )))
        {
            permit.store(false, Ordering::Release);
        }
        if self.output_pending {
            return;
        }
        if self.draft_rect.is_some() && matches!(command, EditorCommand::Undo | EditorCommand::Redo)
        {
            return;
        }
        if command.is_output() && !self.output_ready() {
            return;
        }
        if !command.is_output()
            && !matches!(
                &command,
                EditorCommand::SetTool(_)
                    | EditorCommand::SetAnnotationStyle(_)
                    | EditorCommand::SetRedactionMode(_)
                    | EditorCommand::CloseSticker(_)
                    | EditorCommand::PinTranslation
                    | EditorCommand::OpenResult(_)
                    | EditorCommand::Cancel
                    | EditorCommand::ConfirmDiscard { .. }
            )
        {
            self.awaiting_preview.store(true, Ordering::Release);
        }
        if matches!(
            &command,
            EditorCommand::Cancel
                | EditorCommand::ConfirmDiscard { .. }
                | EditorCommand::CloseLanguage
                | EditorCommand::ExtractText
                | EditorCommand::TranslateSelection
                | EditorCommand::FlipTranslationTarget
                | EditorCommand::Undo
                | EditorCommand::Redo
                | EditorCommand::Select(_)
                | EditorCommand::CommitSelection { .. }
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
            .push_back((self.revision(), command));
        if let Some(wake) = &self.wake.0 {
            wake();
        }
    }
}

impl Drop for EditorSnapshot {
    fn drop(&mut self) {
        self.scrub_pixels();
    }
}

/// A physical-pixel selection produced by a drag in the screenshot canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicalSelection {
    rect: RectPx,
}

impl PhysicalSelection {
    // Rune points and viewport sizes are f32. Snap only values within the
    // round-trip error of an integer boundary, including 4K fractional DPI.
    fn boundary(point: f32, canvas: f32, pixels: u32) -> f64 {
        let v = f64::from(point.clamp(0., canvas)) * f64::from(pixels) / f64::from(canvas);
        let rounded = v.round();
        if (rounded - v).abs() <= f64::from(f32::EPSILON) * v.max(1.) * 2. {
            rounded
        } else {
            v
        }
    }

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
        let x = |point| Self::boundary(point, canvas_width, source_width);
        let y = |point| Self::boundary(point, canvas_height, source_height);
        let left = x(start.0.min(end.0)).floor() as i32;
        let top = y(start.1.min(end.1)).floor() as i32;
        let right = x(start.0.max(end.0)).ceil() as i32;
        let bottom = y(start.1.max(end.1)).ceil() as i32;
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
    configured_display: Option<u64>,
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
            snapshot: snapshot.host_mirror(),
            visible: false,
            hidden: Arc::new(AtomicBool::new(true)),
            configured_display: None,
        }
    }

    fn sync_display(&mut self, display_id: Option<u64>) {
        if let Some(id) = display_id
            && self.configured_display != Some(id)
        {
            self.handle
                .set_display(rune::DisplayTarget::Native(rune::NativeDisplayId::Windows(
                    id as isize,
                )));
            self.handle
                .set_placement(Some(rune::OverlayPlacement::FullScreen));
            self.configured_display = Some(id);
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
        self.sync_display(self.snapshot.display_id);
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
            self.configured_display = None;
        }
    }

    pub fn set_status(&mut self, status: String) {
        self.snapshot.set_status(status.clone());
        self.handle.update(move |s, _| s.set_status(status));
    }

    pub(crate) fn reject_draft(&self, token: u64) {
        self.handle.update(move |s, tx| {
            s.awaiting_preview.store(false, Ordering::Release);
            s.reject_draft(token, tx);
        });
    }

    pub(crate) fn reject_history(&self) {
        self.handle
            .update(|s, _| s.history_pending = s.history_pending.saturating_sub(1));
    }

    pub(crate) fn reject_selection(&self) {
        self.handle.update(|s, _| {
            s.awaiting_preview.store(false, Ordering::Release);
            s.selection_pending = false;
        });
    }

    pub(crate) fn reject_output(&self) {
        self.handle.update(|s, _| s.output_pending = false);
    }

    pub(crate) fn choose_sticker_to_close(&mut self, ids: Vec<u64>) {
        self.snapshot.sticker_choices = ids.clone();
        self.handle.update(move |s, _| {
            s.output_pending = false;
            s.sticker_choices = ids;
        });
    }

    pub(crate) fn prompt_discard(&mut self, prompt: DiscardPrompt) {
        self.snapshot.discard_prompt = Some(prompt);
        self.handle
            .update(move |s, _| s.discard_prompt = Some(prompt));
        if self.visible {
            self.handle.request_keys();
        }
    }

    pub fn clear(&mut self) {
        if let Some(permit) = &self.snapshot.scroll_permit {
            permit.store(false, Ordering::Release);
        }
        self.hide();
        if self.snapshot.passes_scroll_input() {
            self.handle.set_input(rune::OverlayInput::All);
        }
        self.configured_display = None;
        self.snapshot.scrub_pixels();
        let empty = EditorSnapshot::new(0, 0, Revision::new(0));
        self.snapshot = empty.host_mirror();
        self.handle.update(move |state, tx| {
            state.scrub_pixels_exclusive();
            state.apply_worker_snapshot(empty, tx);
        });
    }

    pub fn update_snapshot(&mut self, mut snapshot: EditorSnapshot) {
        if snapshot.passes_scroll_input() != self.snapshot.passes_scroll_input() {
            self.handle.set_input(if snapshot.passes_scroll_input() {
                rune::OverlayInput::Regions
            } else {
                rune::OverlayInput::All
            });
        }
        if self.snapshot.capture_id == snapshot.capture_id
            && self.snapshot.screenshot_available()
            && snapshot.screenshot_available()
        {
            snapshot.command_queue = self.snapshot.command_queue.clone();
            if self.snapshot.selecting == snapshot.selecting
                && self.snapshot.extent() == snapshot.extent()
                && self.snapshot.crop_origin == snapshot.crop_origin
            {
                snapshot.drafting = self.snapshot.drafting.clone();
            }
        }
        self.snapshot = snapshot.host_mirror();
        self.sync_display(snapshot.display_id);
        self.handle.update(move |state, tx| {
            state.apply_worker_snapshot(snapshot, tx);
        });
        // A slow Rune frame must not leave a manual input hole open while
        // the worker starts sending wheel messages underneath it.
        if let Some(ready) = self.snapshot.scroll_shield_ready.clone() {
            self.handle.after_presented(move |s, outcome, _| {
                if outcome.is_presented()
                    && !s.passes_scroll_input()
                    && s.scroll_shield_ready
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &ready))
                {
                    ready.store(true, Ordering::Release);
                }
            });
        }
    }

    pub fn take_commands(&self) -> Vec<EditorCommand> {
        self.snapshot.take_commands()
    }
}

pub(crate) fn perform(state: &mut EditorSnapshot, command: EditorCommand, tx: &mut Tx) {
    if state.has_modal() {
        return;
    }
    if command == EditorCommand::Cancel {
        state.request_cancel();
        return;
    }
    if let Some(output) = Output::from_command(&command) {
        state.request_output(output, tx);
        return;
    }
    if state.selecting {
        match command {
            EditorCommand::Select(_) | EditorCommand::CommitSelection { .. } => {
                state.queue(command);
            }
            _ => {}
        }
        return;
    }
    if matches!(command, EditorCommand::Undo | EditorCommand::Redo) {
        if state.draft_rect.is_some() || state.gesture_active() {
            state.set_status("请先完成当前编辑");
            return;
        }
        state.pending_style_edit = None;
        state.history_pending += 1;
    }
    state.queue(command);
}

pub(crate) fn editor_key(s: &mut EditorSnapshot, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !s.screenshot_available() {
        return false;
    }
    if s.scrolling.is_some() {
        return scroll::key(s, event);
    }
    if s.output_pending
        || (s.history_pending != 0 && !matches!(event.key, Key::Command('z' | 'y') | Key::Escape))
    {
        return true;
    }
    if s.pending_draft.is_some() {
        if event.key == Key::Escape {
            s.cancel_pending_output();
        }
        return true;
    }
    if s.selection_pending || (s.selecting && !s.pending_live_marks.is_empty()) {
        return true;
    }
    if s.gesture_active() && matches!(event.key, Key::Enter | Key::Command('s')) {
        return true;
    }
    if (s.mark_drag.is_some()
        || s.text_resize_origin.is_some()
        || s.drawing_annotation
        || s.dragging_selection)
        && matches!(
            event.key,
            Key::Delete | Key::Left | Key::Up | Key::Down | Key::Right | Key::Text(_)
        )
    {
        return true;
    }
    if s.discard_prompt.is_some() {
        if event.key == Key::Escape {
            s.discard_prompt = None;
        }
        return true;
    }
    if s.replace_prompt.is_some() {
        if event.key == Key::Escape {
            s.replace_prompt = None;
            s.set_status("已取消保存，图片仍在");
        }
        return true;
    }
    if s.save_dialog.is_some() {
        return save::key(s, event, tx);
    }
    if s.font_query.is_some() {
        if event.key == Key::Escape {
            font::close(s, tx);
            return true;
        }
        return false;
    }
    if s.draft_rect.is_some() {
        if s.draft.is_composing() {
            return false;
        }
        match event.key {
            Key::Command('s') => perform(s, EditorCommand::SubmitPng, tx),
            Key::Enter if !event.mods.shift => {
                tx.instant();
                s.finish_text(true);
            }
            Key::Escape => {
                tx.instant();
                s.finish_text(false);
            }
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
        Key::Tab if s.selecting && s.crop.is_none() && !s.gesture_active() => {
            s.chosen_level = None;
            s.pending_level = None;
            s.level_scroll = 0.;
            s.window_only = !s.window_only;
            s.probe_hover(tx);
            tx.instant();
        }
        Key::Command('a') if s.selecting && !s.gesture_active() => {
            let (w, h) = s.extent();
            let full = RectPx::new(0, 0, w, h);
            s.apply_rect(full, tx);
            if s.intent == CaptureIntent::Translate {
                s.submit_selection(full);
            }
        }
        Key::Text(value)
            if s.selecting
                && !event.mods.ctrl
                && !event.mods.alt
                && !event.mods.cmd
                && !event.mods.logo
                && (value == "c" || value == "C") =>
        {
            return s.copy_hovered_hex(tx);
        }
        Key::Escape if s.selected_mark.take().is_some() => {
            s.pending_style_edit = None;
            s.tool = EditorTool::Select;
        }
        Key::Escape if s.show_text_drawer => {
            s.show_text_drawer = false;
        }
        Key::Escape if s.original.is_some() || s.recognizing || !s.overlay_blocks.is_empty() => {
            s.queue(EditorCommand::CloseLanguage)
        }
        Key::Escape if s.crop.take().is_some() => {
            s.set_tool(EditorTool::Select);
            s.live_draft = None;
            s.drawing_annotation = false;
            s.set_status("已取消选区，单击选取或重新拖拽框选");
            s.selection = RectPx::new(0, 0, 0, 0);
        }
        Key::Enter if s.selecting => {
            if let Some(rect) = s.crop {
                if s.intent == CaptureIntent::Translate {
                    s.submit_selection(rect);
                } else {
                    s.request_output(Output::Copy, tx);
                }
            }
            return true;
        }
        Key::Delete if s.selected_mark.is_some() => {
            let id = s.selected_mark.take().unwrap();
            s.queue(EditorCommand::DeleteAnnotation(id))
        }
        Key::Escape if s.anchor.take().is_some() => s.set_status("已取消定点"),
        Key::Escape => s.request_cancel(),
        Key::Enter if s.anchor.is_none() => perform(s, EditorCommand::CopyPng, tx),
        Key::Enter => return true,
        Key::Command('s') if s.anchor.is_none() => perform(s, EditorCommand::SubmitPng, tx),
        Key::Command('z') => perform(s, EditorCommand::Undo, tx),
        Key::Command('y') => perform(s, EditorCommand::Redo, tx),
        Key::Text(value) if value == " " => {
            if !s.selecting && s.tool() == EditorTool::Number {
                let (w, h) = s.extent();
                s.selected_mark = None;
                s.apply_rect(
                    s.annotation_style.number_rect(
                        s.cursor,
                        RectPx::new(0, 0, w, h),
                        s.display_scale_percent,
                    ),
                    tx,
                );
            } else if let Some((a, b)) = s.anchor {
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
            if let Some(id) = s.selected_mark {
                let next = shift_rect(s.selection, dx, dy, (width, height));
                if s.selection != next {
                    s.selection = next;
                    s.commit_geometry(id, EditorCommand::MoveAnnotation(id, next.x, next.y));
                }
                return true;
            }
            if let Some(rect) = s.crop {
                let rect = if event.mods.ctrl || event.mods.alt {
                    let dir = if event.mods.alt { -1 } else { 1 };
                    preview::resize_rect(
                        rect,
                        (dir, dir),
                        (dx, dy),
                        RectPx::new(0, 0, width, height),
                        (1, 1),
                    )
                } else {
                    shift_rect(rect, dx, dy, (width, height))
                };
                s.crop = Some(rect);
                s.scroll_error = None;
                s.selection = rect;
                return true;
            }
            let last = (
                width.saturating_sub(1) as i32,
                height.saturating_sub(1) as i32,
            );
            let exclusive = i32::from(s.anchor.is_some());
            let (x, y) = (
                (x + dx).clamp(0, last.0 + exclusive),
                (y + dy).clamp(0, last.1 + exclusive),
            );
            s.cursor = (x, y);
            s.pointer_px = Some((x.min(last.0), y.min(last.1)));
            s.probe_hover(tx);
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
