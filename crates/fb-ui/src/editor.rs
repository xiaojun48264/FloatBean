//! Rune screenshot editor surface and the public command/state seam used by the desktop worker.
//!
//! The image adapter owns pixel buffers and revision validation. This module only owns the
//! presentation state, physical-pixel pointer mapping, and commands emitted by the controls.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use fb_core::{RectPx, Revision};
use rune::{Color, Cx, El, Tx, col, el, row, text};

/// The active drawing tool in the editor toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorTool {
    Select,
    Arrow,
    Text,
    Brush,
    Occlusion,
}

/// External actions emitted by the editor surface. The desktop worker translates these into
/// `EditorSession`, `Composite`, and `SubmissionProtocol` operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorCommand {
    SetTool(EditorTool),
    SetText(String),
    Select(RectPx),
    ApplyAnnotation { tool: EditorTool, rect: RectPx },
    Undo,
    Redo,
    Cancel,
    SubmitPng,
    CopyPng,
    CreateSticker,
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
#[derive(Debug, Clone)]
pub struct EditorSnapshot {
    extent_width: u32,
    extent_height: u32,
    preview_extent_width: u32,
    preview_extent_height: u32,
    revision: Revision,
    selection: RectPx,
    tool: EditorTool,
    text_input: String,
    preview_pixel: Option<[u8; 4]>,
    preview_pixels: Vec<u8>,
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
            extent_width: width,
            extent_height: height,
            preview_extent_width: width,
            preview_extent_height: height,
            revision,
            selection: RectPx::new(0, 0, width, height),
            tool: EditorTool::Select,
            text_input: String::new(),
            preview_pixel: None,
            preview_pixels: Vec::new(),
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

    pub fn set_text_input(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.text_input = text.clone();
        self.queue(EditorCommand::SetText(text));
    }

    pub fn set_preview_pixel(&mut self, pixel: Option<[u8; 4]>) {
        self.preview_pixel = pixel;
    }

    pub fn set_preview_pixels(&mut self, pixels: impl Into<Vec<u8>>) {
        self.preview_pixels = pixels.into();
        self.preview_pixel = self
            .preview_pixels
            .get(..4)
            .and_then(|pixel| pixel.try_into().ok());
    }

    pub fn set_preview_extent(&mut self, width: u32, height: u32) {
        self.preview_extent_width = width;
        self.preview_extent_height = height;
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

    fn queue(&self, command: EditorCommand) {
        self.command_queue
            .lock()
            .expect("editor command queue poisoned")
            .push_back(command);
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
}

impl RuneEditorSurface {
    pub fn new(handle: rune::OverlayHandle<EditorOverlayState>, snapshot: EditorSnapshot) -> Self {
        Self {
            handle,
            snapshot,
            visible: false,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn snapshot(&self) -> &EditorSnapshot {
        &self.snapshot
    }

    pub fn show(&mut self) {
        self.handle.show();
        self.visible = true;
    }

    pub fn hide(&mut self) {
        self.handle.hide();
        self.visible = false;
    }

    pub fn update_snapshot(&mut self, snapshot: EditorSnapshot) {
        self.snapshot = snapshot.clone();
        self.handle.update(move |state, _| *state = snapshot);
    }

    pub fn take_commands(&self) -> Vec<EditorCommand> {
        self.snapshot.take_commands()
    }
}

fn tool_button(key: &'static str, label: &'static str, tool: EditorTool) -> El {
    el().key(key)
        .w(108.0)
        .h(32.0)
        .hit()
        .on_press(move |state: &mut EditorOverlayState, _tx: &mut Tx| {
            state.set_tool(tool);
            state.queue(EditorCommand::SetTool(tool));
        })
        .child(text(label))
}

fn action_button(key: &'static str, label: &'static str, command: EditorCommand) -> El {
    el().key(key)
        .w(90.0)
        .h(32.0)
        .hit()
        .on_press(move |state: &mut EditorOverlayState, _tx: &mut Tx| {
            state.queue(command.clone());
        })
        .child(text(label))
}

const PREVIEW_GRID_COLUMNS: u32 = 32;
const PREVIEW_GRID_ROWS: u32 = 24;
const PREVIEW_INSET: f32 = 16.0;
const PREVIEW_GRID_WIDTH: f32 = 668.0;
const PREVIEW_GRID_HEIGHT: f32 = 320.0;

fn preview_source_pixel(state: &EditorSnapshot, x: u32, y: u32) -> Option<[u8; 4]> {
    let (width, height) = state.preview_extent();
    if width == 0 || height == 0 {
        return None;
    }
    let area = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?;
    if state.preview_pixels().len() != area.checked_mul(4)? {
        return None;
    }
    let index = usize::try_from(y)
        .ok()?
        .checked_mul(usize::try_from(width).ok()?)?
        .checked_add(usize::try_from(x).ok()?)?
        .checked_mul(4)?;
    state
        .preview_pixels()
        .get(index..index + 4)?
        .try_into()
        .ok()
}

fn preview_grid(state: &EditorSnapshot) -> El {
    let (source_width, source_height) = state.preview_extent();
    let cols = source_width.clamp(1, PREVIEW_GRID_COLUMNS);
    let rows = source_height.clamp(1, PREVIEW_GRID_ROWS);
    let cell_width = PREVIEW_GRID_WIDTH / cols as f32;
    let cell_height = PREVIEW_GRID_HEIGHT / rows as f32;
    let rows_view = (0..rows).map(|row_index| {
        let cells = (0..cols).map(|column_index| {
            let source_x = ((u64::from(column_index) * u64::from(source_width)) / u64::from(cols))
                .min(u64::from(source_width.saturating_sub(1))) as u32;
            let source_y = ((u64::from(row_index) * u64::from(source_height)) / u64::from(rows))
                .min(u64::from(source_height.saturating_sub(1))) as u32;
            let color = preview_source_pixel(state, source_x, source_y).map_or(
                Color {
                    r: 0.055,
                    g: 0.07,
                    b: 0.09,
                    a: 1.0,
                },
                |pixel| Color {
                    r: f32::from(pixel[0]) / 255.0,
                    g: f32::from(pixel[1]) / 255.0,
                    b: f32::from(pixel[2]) / 255.0,
                    a: f32::from(pixel[3]) / 255.0,
                },
            );
            el().key(format!("editor-pixel-r{row_index}-c{column_index}"))
                .label(format!("像素 {source_x},{source_y}"))
                .size(cell_width, cell_height)
                .fill(color)
        });
        row()
            .key(format!("editor-pixel-row-{row_index}"))
            .size(PREVIEW_GRID_WIDTH, cell_height)
            .children(cells)
    });
    col()
        .key("editor-pixel-grid")
        .size(PREVIEW_GRID_WIDTH, PREVIEW_GRID_HEIGHT)
        .gap(0.0)
        .children(rows_view)
}

fn annotation_overlays(state: &EditorSnapshot) -> impl Iterator<Item = El> + '_ {
    let (source_width, source_height) = state.extent();
    state.preview_annotations().iter().map(move |annotation| {
        let rect = annotation.rect();
        let x =
            PREVIEW_INSET + rect.x.max(0) as f32 * PREVIEW_GRID_WIDTH / source_width.max(1) as f32;
        let y = PREVIEW_INSET
            + rect.y.max(0) as f32 * PREVIEW_GRID_HEIGHT / source_height.max(1) as f32;
        let width = rect.width as f32 * PREVIEW_GRID_WIDTH / source_width.max(1) as f32;
        let height = rect.height as f32 * PREVIEW_GRID_HEIGHT / source_height.max(1) as f32;
        el().key(format!("editor-annotation-{}", annotation.id()))
            .label(format!("标注 {}", annotation.id()))
            .absolute(x, y)
            .size(width.max(1.0), height.max(1.0))
            .border(
                2.0,
                Color {
                    r: 1.0,
                    g: 0.85,
                    b: 0.2,
                    a: 0.95,
                },
            )
    })
}

/// Stable Rune editor view. The canvas shows the frozen crop dimensions even when the offline
/// frame adapter cannot supply a native texture. A drag always maps to physical pixels.
pub fn editor_overlay_view(state: &EditorOverlayState, _: &mut Cx<EditorOverlayState>) -> El {
    const CANVAS_WIDTH: f32 = 700.0;
    const CANVAS_HEIGHT: f32 = 440.0;
    let source_extent = state.extent();
    let canvas_state = state.clone();
    let annotation_count = state.preview_annotations().len();
    let canvas = el()
        .key("editor-canvas")
        .size(CANVAS_WIDTH, CANVAS_HEIGHT)
        .hit()
        .fill(Color {
            r: 0.055,
            g: 0.07,
            b: 0.09,
            a: 1.0,
        })
        .on_drag(move |s: &mut EditorOverlayState, drag, _tx: &mut Tx| {
            let selection = PhysicalSelection::from_drag(
                (drag.start_x, drag.start_y),
                (drag.start_x + drag.dx, drag.start_y + drag.dy),
                source_extent,
                (CANVAS_WIDTH, CANVAS_HEIGHT),
            );
            s.set_selection(selection.rect());
            if s.tool() != EditorTool::Select {
                s.queue(EditorCommand::ApplyAnnotation {
                    tool: s.tool(),
                    rect: selection.rect(),
                });
            } else {
                s.queue(EditorCommand::Select(selection.rect()));
            }
        })
        .child(
            col()
                .key("editor-screenshot")
                .padding(16.0)
                .gap(6.0)
                .child(text(if state.screenshot_available() {
                    "冻结截图裁切"
                } else {
                    "冻结截图裁切（离线预览）"
                }))
                .child(text(format!(
                    "{} × {} px",
                    source_extent.0, source_extent.1
                )))
                .child(preview_grid(state))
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
    // Keep a clone alive in the closure capture on older Rune revisions that require all move
    // captures to be used. The actual state is the retained overlay state above.
    let canvas = canvas.children(annotation_overlays(state));
    let _ = canvas_state;
    let toolbar = row()
        .key("editor-toolbar")
        .gap(6.0)
        .child(tool_button(
            "editor-tool-select",
            "选择",
            EditorTool::Select,
        ))
        .child(tool_button("editor-tool-arrow", "箭头", EditorTool::Arrow))
        .child(tool_button("editor-tool-text", "文字", EditorTool::Text))
        .child(tool_button("editor-tool-brush", "画笔", EditorTool::Brush))
        .child(tool_button(
            "editor-tool-occlusion",
            "实色遮挡",
            EditorTool::Occlusion,
        ))
        .child(action_button("editor-undo", "撤销", EditorCommand::Undo))
        .child(action_button("editor-redo", "重做", EditorCommand::Redo));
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
        .gap(10.0)
        .fill(Color {
            r: 0.025,
            g: 0.03,
            b: 0.04,
            a: 0.985,
        })
        .child(text("截图编辑器").key("editor-title"))
        .child(toolbar)
        .child(canvas)
        .child(
            text(format!(
                "版本 {} · {}",
                state.revision().value(),
                state.status()
            ))
            .key("editor-revision"),
        )
        .child(
            text(if state.text_input().is_empty() {
                "文字输入：点击后由宿主注入文本"
            } else {
                "文字输入已就绪"
            })
            .key("editor-text-input"),
        )
        .child(
            text(state.preview_pixel().map_or_else(
                || "像素预览：等待捕获帧".to_owned(),
                |pixel| {
                    format!(
                        "像素预览 RGBA({}, {}, {}, {})",
                        pixel[0], pixel[1], pixel[2], pixel[3]
                    )
                },
            ))
            .key("editor-pixel-preview"),
        )
        .child(
            text(state.translation().map_or_else(
                || "译文：等待结果".to_owned(),
                |value| format!("译文：{value}"),
            ))
            .key("editor-translation"),
        )
        .child(
            text(state.stale_revision().map_or_else(
                || "".to_owned(),
                |revision| format!("过期结果已丢弃，结果版本 {}", revision.value()),
            ))
            .key("editor-stale"),
        )
        .child(submit)
}
