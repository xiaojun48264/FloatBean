use fb_core::{AnnotationStyle, RectPx, RedactionMode, Revision};

use crate::{zeroize_string, zeroize_vec};

/// An opaque RGB colour used for redaction. The alpha channel is always forced to 255.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaskColor {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

impl MaskColor {
    pub const fn new(red: u8, green: u8, blue: u8) -> Self {
        Self { red, green, blue }
    }
    const fn rgba(self) -> [u8; 4] {
        [self.red, self.green, self.blue, 255]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnotationKind {
    /// Its ordinal is derived from the surviving annotations in insertion order.
    Number,
    Rectangle,
    Ellipse,
    Arrow,
    DirectedArrow {
        start: (i32, i32),
        end: (i32, i32),
    },
    Brush,
    Freehand(Vec<(i32, i32)>),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    pub id: u64,
    pub kind: AnnotationKind,
    pub rect: RectPx,
    pub style: AnnotationStyle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OcclusionFill {
    /// Opaque solid colour (explicit colour or exterior-perimeter sampled background).
    Solid(MaskColor),
    Mosaic(fb_core::MosaicSize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Occlusion {
    rect: RectPx,
    fill: OcclusionFill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidationReason {
    SourceChanged,
    OcclusionChanged,
    AnnotationChanged,
    UserCancelled,
    Locked,
    DisplayChanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    InvalidPixelBuffer,
    ZeroAreaSelection,
    OutOfBounds,
    Cancelled,
    NoUndo,
    NoRedo,
    StaleRevision {
        expected: Revision,
        actual: Revision,
    },
    EmptyText,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageResult {
    text: String,
    source_revision: Revision,
}

impl LanguageResult {
    pub fn text(&self) -> &str {
        &self.text
    }
    pub const fn source_revision(&self) -> Revision {
        self.source_revision
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskedCrop {
    extent: crate::PixelExtent,
    rgba8: Vec<u8>,
    source_revision: Revision,
    annotations: Vec<Annotation>,
    masks: Vec<Occlusion>,
}

impl MaskedCrop {
    pub(crate) fn from_parts(
        extent: crate::PixelExtent,
        rgba8: Vec<u8>,
        source_revision: Revision,
    ) -> Self {
        Self {
            extent,
            rgba8,
            source_revision,
            annotations: Vec::new(),
            masks: Vec::new(),
        }
    }

    pub(crate) fn from_parts_with_annotations(
        extent: crate::PixelExtent,
        rgba8: Vec<u8>,
        source_revision: Revision,
        annotations: Vec<Annotation>,
        masks: Vec<Occlusion>,
    ) -> Self {
        Self {
            extent,
            rgba8,
            source_revision,
            annotations,
            masks,
        }
    }

    pub const fn extent(&self) -> crate::PixelExtent {
        self.extent
    }
    pub(crate) fn seal_masks(&self, output: &mut [u8]) {
        apply_masks(output, self.extent, &self.masks)
    }
    pub fn rgba8(&self) -> &[u8] {
        &self.rgba8
    }
    pub const fn source_revision(&self) -> Revision {
        self.source_revision
    }
    pub fn annotations(&self) -> &[Annotation] {
        &self.annotations
    }
    pub fn zeroize(&mut self) {
        zeroize_vec(&mut self.rgba8);
    }
}

impl Drop for MaskedCrop {
    fn drop(&mut self) {
        self.zeroize();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EditState {
    annotations: Vec<Annotation>,
    occlusions: Vec<Occlusion>,
}

/// Platform-independent editor state. Pixel ownership is released on cancel and the
/// constructor immediately reduces the source to the selected crop. The masked crop is
/// the only buffer exposed to OCR or export adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorSession {
    extent: crate::PixelExtent,
    crop: RectPx,
    pixels: Option<Vec<u8>>,
    annotations: Vec<Annotation>,
    occlusions: Vec<Occlusion>,
    unbaked_redactions: bool,
    flattened_edits: bool,
    history: Vec<EditState>,
    history_index: usize,
    revision: Revision,
    language_revision: Revision,
    next_annotation_id: u64,
    language_result: Option<LanguageResult>,
    invalidation: Option<InvalidationReason>,
    cancelled: bool,
}

impl EditorSession {
    pub fn new(
        extent: crate::PixelExtent,
        mut pixels: Vec<u8>,
        crop: RectPx,
        revision: Revision,
    ) -> Result<Self, EditError> {
        let Some(area) = extent.checked_area() else {
            zeroize_vec(&mut pixels);
            return Err(EditError::InvalidPixelBuffer);
        };
        if pixels.len() != area.saturating_mul(4) {
            zeroize_vec(&mut pixels);
            return Err(EditError::InvalidPixelBuffer);
        }
        if crop.width == 0 || crop.height == 0 {
            zeroize_vec(&mut pixels);
            return Err(EditError::ZeroAreaSelection);
        }
        if !rect_within_extent(crop, extent) {
            zeroize_vec(&mut pixels);
            return Err(EditError::OutOfBounds);
        }
        let crop_width = usize::try_from(crop.width).map_err(|_| {
            zeroize_vec(&mut pixels);
            EditError::InvalidPixelBuffer
        })?;
        let crop_height = usize::try_from(crop.height).map_err(|_| {
            zeroize_vec(&mut pixels);
            EditError::InvalidPixelBuffer
        })?;
        let source_width = usize::try_from(extent.width).map_err(|_| {
            zeroize_vec(&mut pixels);
            EditError::InvalidPixelBuffer
        })?;
        let crop_x = usize::try_from(crop.x).map_err(|_| {
            zeroize_vec(&mut pixels);
            EditError::InvalidPixelBuffer
        })?;
        let crop_y = usize::try_from(crop.y).map_err(|_| {
            zeroize_vec(&mut pixels);
            EditError::InvalidPixelBuffer
        })?;
        let mut cropped_pixels =
            vec![0u8; crop_width.saturating_mul(crop_height).saturating_mul(4)];
        for y in 0..crop_height {
            let source_start = (crop_y + y)
                .saturating_mul(source_width)
                .saturating_add(crop_x)
                .saturating_mul(4);
            let target_start = y.saturating_mul(crop_width).saturating_mul(4);
            let target_end = target_start.saturating_add(crop_width.saturating_mul(4));
            cropped_pixels[target_start..target_end].copy_from_slice(
                &pixels[source_start..source_start + crop_width.saturating_mul(4)],
            );
        }
        // Immediately wipe the uncropped full-screen buffer so pixels outside the crop
        // cannot linger in freed heap memory.
        zeroize_vec(&mut pixels);
        let state = EditState {
            annotations: Vec::new(),
            occlusions: Vec::new(),
        };
        Ok(Self {
            extent: crate::PixelExtent::new(crop.width, crop.height),
            crop,
            pixels: Some(cropped_pixels),
            annotations: Vec::new(),
            occlusions: Vec::new(),
            unbaked_redactions: false,
            flattened_edits: false,
            history: vec![state],
            history_index: 0,
            revision,
            language_revision: revision,
            next_annotation_id: 1,
            language_result: None,
            invalidation: None,
            cancelled: false,
        })
    }

    pub const fn extent(&self) -> crate::PixelExtent {
        self.extent
    }
    pub const fn has_unbaked_redactions(&self) -> bool {
        self.unbaked_redactions && !self.occlusions.is_empty()
    }
    pub const fn crop(&self) -> RectPx {
        self.crop
    }
    pub const fn revision(&self) -> Revision {
        self.revision
    }
    pub fn annotations(&self) -> &[Annotation] {
        &self.annotations
    }
    /// Ordinary drawing changes the export, but not the masked pixels sent to OCR.
    pub const fn language_revision(&self) -> Revision {
        self.language_revision
    }
    pub fn has_edits(&self) -> bool {
        self.flattened_edits || !self.annotations.is_empty() || !self.occlusions.is_empty()
    }

    /// The interactive canvas draws annotations and translated blocks separately.
    /// Only the appended panels and margins come from the flattened export.
    /// Mask the crop before handing the sole preview buffer to the UI.
    pub fn preview_background(&self, composite: &crate::Composite) -> Option<std::sync::Arc<[u8]>> {
        let size = composite.extent();
        if composite.revision() != self.revision
            || size.width < self.extent.width
            || size.height < self.extent.height
        {
            return None;
        }
        let pixels = self.pixels.as_deref()?;
        let inset = (size.width - self.extent.width) as usize / 2 * 4;
        let mut image: std::sync::Arc<[u8]> = if size == self.extent {
            pixels.into()
        } else {
            composite.rgba8().into()
        };
        let output = &mut std::sync::Arc::get_mut(&mut image)?[inset..];
        if size != self.extent {
            for (dst, src) in output
                .chunks_mut(size.width as usize * 4)
                .zip(pixels.chunks_exact(self.extent.width as usize * 4))
            {
                dst[..src.len()].copy_from_slice(src);
            }
        }
        apply_masks(output, size, &self.occlusions);
        Some(image)
    }

    pub fn redaction_rects(&self) -> impl Iterator<Item = RectPx> + '_ {
        self.occlusions.iter().map(|o| o.rect)
    }

    pub fn invalidation_reason(&self) -> Option<InvalidationReason> {
        self.invalidation
    }
    pub fn add_annotation(&mut self, kind: AnnotationKind, rect: RectPx) -> Result<u64, EditError> {
        self.add_annotation_with_style(kind, rect, AnnotationStyle::default())
    }

    pub fn add_annotation_with_style(
        &mut self,
        kind: AnnotationKind,
        rect: RectPx,
        style: AnnotationStyle,
    ) -> Result<u64, EditError> {
        self.ensure_active()?;
        if rect.width == 0 || rect.height == 0 {
            return Err(EditError::ZeroAreaSelection);
        }
        if let AnnotationKind::Text(text) = &kind
            && text.trim().is_empty()
        {
            return Err(EditError::EmptyText);
        }
        if let AnnotationKind::Freehand(points) = &kind
            && points.is_empty()
        {
            return Err(EditError::ZeroAreaSelection);
        }
        if !rect_within_extent(rect, self.extent) {
            return Err(EditError::OutOfBounds);
        }
        let id = self.next_annotation_id;
        self.next_annotation_id = self.next_annotation_id.saturating_add(1);
        self.annotations.push(Annotation {
            id,
            kind,
            rect,
            style,
        });
        self.commit_edit(InvalidationReason::AnnotationChanged);
        Ok(id)
    }

    pub fn update_annotation_style(
        &mut self,
        id: u64,
        style: AnnotationStyle,
    ) -> Result<(), EditError> {
        self.update_annotation_style_at_scale(id, style, 100)
    }

    pub fn update_annotation_style_at_scale(
        &mut self,
        id: u64,
        style: AnnotationStyle,
        dpi: u32,
    ) -> Result<(), EditError> {
        self.ensure_active()?;
        let mark = self
            .annotations
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or(EditError::OutOfBounds)?;
        if mark.style != style {
            if mark.kind == AnnotationKind::Number && mark.style.thickness != style.thickness {
                mark.rect = style.resize_number(
                    mark.rect,
                    RectPx::new(0, 0, self.extent.width, self.extent.height),
                    dpi,
                );
            }
            mark.style = style;
            self.commit_edit(InvalidationReason::AnnotationChanged);
        }
        Ok(())
    }

    pub fn add_occlusion(&mut self, rect: RectPx, color: MaskColor) -> Result<(), EditError> {
        self.ensure_active()?;
        if rect.width == 0 || rect.height == 0 {
            return Err(EditError::ZeroAreaSelection);
        }
        if !rect_within_extent(rect, self.extent) {
            return Err(EditError::OutOfBounds);
        }
        self.occlusions.push(Occlusion {
            rect,
            fill: OcclusionFill::Solid(color),
        });
        self.unbaked_redactions = true;
        self.commit_edit(InvalidationReason::OcclusionChanged);
        Ok(())
    }

    /// Add a strictly non-reversible redaction using either exterior-perimeter background
    /// sampling (never reading interior pixels) or source-independent mosaic tiles.
    pub fn add_redaction(&mut self, rect: RectPx, mode: RedactionMode) -> Result<(), EditError> {
        self.ensure_active()?;
        if rect.width == 0 || rect.height == 0 {
            return Err(EditError::ZeroAreaSelection);
        }
        if !rect_within_extent(rect, self.extent) {
            return Err(EditError::OutOfBounds);
        }
        let fill = match mode {
            RedactionMode::BackgroundFill => {
                let pixels = self.pixels.as_ref().ok_or(EditError::Cancelled)?;
                let color =
                    sample_exterior_background_color(pixels, self.extent, rect, &self.occlusions);
                OcclusionFill::Solid(color)
            }
            RedactionMode::Mosaic(size) => OcclusionFill::Mosaic(size),
        };
        self.occlusions.push(Occlusion { rect, fill });
        self.unbaked_redactions = true;
        self.commit_edit(InvalidationReason::OcclusionChanged);
        Ok(())
    }

    /// Destructively bakes all active redactions directly into the owned pixel buffer and
    /// discards any undo history that could resurrect pre-redaction pixels, while keeping
    /// the redaction below manual annotations for subsequent redraws. Returns `true`
    /// when one or more unbaked redactions were committed.
    pub fn commit_redactions_destructively(&mut self) -> bool {
        if !self.unbaked_redactions || self.occlusions.is_empty() {
            return false;
        }
        if let Some(pixels) = self.pixels.as_mut() {
            apply_masks(pixels, self.extent, &self.occlusions);
        }
        self.unbaked_redactions = false;
        self.flattened_edits = true;
        self.history = vec![EditState {
            annotations: self.annotations.clone(),
            occlusions: self.occlusions.clone(),
        }];
        self.history_index = 0;
        if let Some(mut result) = self.language_result.take() {
            zeroize_string(&mut result.text);
        }
        true
    }

    pub fn move_annotation(&mut self, id: u64, x: i32, y: i32) -> Result<(), EditError> {
        self.ensure_active()?;
        let mark = self
            .annotations
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or(EditError::OutOfBounds)?;
        let rect = RectPx::new(x, y, mark.rect.width, mark.rect.height);
        if !rect_within_extent(rect, self.extent) {
            return Err(EditError::OutOfBounds);
        }
        if mark.rect != rect {
            let dx = rect.x - mark.rect.x;
            let dy = rect.y - mark.rect.y;
            match &mut mark.kind {
                AnnotationKind::DirectedArrow { start, end } => {
                    start.0 = start.0.saturating_add(dx);
                    start.1 = start.1.saturating_add(dy);
                    end.0 = end.0.saturating_add(dx);
                    end.1 = end.1.saturating_add(dy);
                }
                AnnotationKind::Freehand(points) => {
                    for p in points {
                        p.0 = p.0.saturating_add(dx);
                        p.1 = p.1.saturating_add(dy);
                    }
                }
                _ => {}
            }
            mark.rect = rect;
            self.commit_edit(InvalidationReason::AnnotationChanged);
        }
        Ok(())
    }

    pub fn resize_annotation(&mut self, id: u64, rect: RectPx) -> Result<(), EditError> {
        self.ensure_active()?;
        if rect.width == 0 || rect.height == 0 {
            return Err(EditError::ZeroAreaSelection);
        }
        if !rect_within_extent(rect, self.extent) {
            return Err(EditError::OutOfBounds);
        }
        let mark = self
            .annotations
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or(EditError::OutOfBounds)?;
        if mark.rect != rect {
            mark.rect = rect;
            self.commit_edit(InvalidationReason::AnnotationChanged);
        }
        Ok(())
    }

    pub fn edit_arrow(
        &mut self,
        id: u64,
        start: (i32, i32),
        end: (i32, i32),
    ) -> Result<(), EditError> {
        self.ensure_active()?;
        if start == end {
            return Err(EditError::ZeroAreaSelection);
        }
        if [start, end].iter().any(|&(x, y)| {
            x < 0 || y < 0 || x as u32 >= self.extent.width || y as u32 >= self.extent.height
        }) {
            return Err(EditError::OutOfBounds);
        }
        let mark = self
            .annotations
            .iter_mut()
            .find(|a| {
                a.id == id
                    && matches!(
                        a.kind,
                        AnnotationKind::Arrow | AnnotationKind::DirectedArrow { .. }
                    )
            })
            .ok_or(EditError::OutOfBounds)?;
        let kind = AnnotationKind::DirectedArrow { start, end };
        if mark.kind != kind {
            mark.rect = RectPx::new(
                start.0.min(end.0),
                start.1.min(end.1),
                start.0.abs_diff(end.0) + 1,
                start.1.abs_diff(end.1) + 1,
            );
            mark.kind = kind;
            self.commit_edit(InvalidationReason::AnnotationChanged);
        }
        Ok(())
    }

    pub fn edit_text(
        &mut self,
        id: u64,
        rect: RectPx,
        text: String,
        style: AnnotationStyle,
    ) -> Result<(), EditError> {
        self.ensure_active()?;
        if text.trim().is_empty() {
            return Err(EditError::EmptyText);
        }
        if rect.width == 0 || rect.height == 0 || !rect_within_extent(rect, self.extent) {
            return Err(EditError::OutOfBounds);
        }
        let mark = self
            .annotations
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or(EditError::OutOfBounds)?;
        let AnnotationKind::Text(previous) = &mut mark.kind else {
            return Err(EditError::OutOfBounds);
        };
        if *previous != text || mark.style != style || mark.rect != rect {
            zeroize_string(previous);
            *previous = text;
            mark.style = style;
            mark.rect = rect;
            self.commit_edit(InvalidationReason::AnnotationChanged);
        }
        Ok(())
    }

    pub fn remove_annotation(&mut self, id: u64) -> Result<(), EditError> {
        self.ensure_active()?;
        let Some(index) = self
            .annotations
            .iter()
            .position(|annotation| annotation.id == id)
        else {
            return Err(EditError::OutOfBounds);
        };
        self.annotations.remove(index);
        self.commit_edit(InvalidationReason::AnnotationChanged);
        Ok(())
    }

    pub fn undo(&mut self) -> Result<(), EditError> {
        self.ensure_active()?;
        if self.history_index == 0 {
            return Err(EditError::NoUndo);
        }
        self.history_index -= 1;
        self.restore_state();
        Ok(())
    }

    pub fn redo(&mut self) -> Result<(), EditError> {
        self.ensure_active()?;
        if self.history_index + 1 >= self.history.len() {
            return Err(EditError::NoRedo);
        }
        self.history_index += 1;
        self.restore_state();
        Ok(())
    }

    pub fn output_options_changed(&mut self) {
        self.revision = self.revision.next();
    }
    pub fn accept_language_result(
        &mut self,
        source_revision: Revision,
        text: impl Into<String>,
    ) -> Result<(), EditError> {
        self.ensure_active()?;
        if source_revision != self.language_revision {
            return Err(EditError::StaleRevision {
                expected: self.language_revision,
                actual: source_revision,
            });
        }
        self.language_result = Some(LanguageResult {
            text: text.into(),
            source_revision,
        });
        Ok(())
    }

    pub fn clear_language_result(&mut self) {
        if let Some(mut result) = self.language_result.take() {
            zeroize_string(&mut result.text);
        }
    }
    pub fn language_result(&self) -> Option<&LanguageResult> {
        self.language_result.as_ref()
    }

    /// Replace the current crop with a selection from the owned crop pixels. The previous
    /// source is discarded and the revision advances, so in-flight OCR and export results
    /// cannot be applied to the newly selected pixels.
    pub fn select_crop(&mut self, selection: RectPx) -> Result<(), EditError> {
        self.ensure_active()?;
        let mut crop = self.masked_crop()?;
        let pixels = if crop.annotations.is_empty() {
            std::mem::take(&mut crop.rgba8)
        } else {
            crate::CompositeRequest::new(crop, self.revision)
                .and_then(crate::CompositeRequest::render)
                .map_err(|_| EditError::InvalidPixelBuffer)?
                .rgba8()
                .to_vec()
        };
        let mut selected =
            EditorSession::new(self.extent, pixels, selection, self.revision.next())?;
        selected.flattened_edits = self.has_edits();
        *self = selected;
        Ok(())
    }

    /// Produce only the selected crop. Occlusion pixels are replaced with an opaque
    /// colour before the buffer leaves the editor, so transparency cannot reveal the source.
    pub fn masked_crop(&self) -> Result<MaskedCrop, EditError> {
        self.ensure_active()?;
        let pixels = self.pixels.as_ref().ok_or(EditError::Cancelled)?;
        // All edits are local to the owned buffer. The source origin was consumed
        // exactly once when EditorSession::new copied the selected rows.
        let mut output = pixels.clone();
        apply_masks(&mut output, self.extent, &self.occlusions);
        Ok(MaskedCrop::from_parts_with_annotations(
            self.extent,
            output,
            self.revision,
            self.annotations.clone(),
            self.occlusions.clone(),
        ))
    }

    pub fn cancel(&mut self, reason: InvalidationReason) {
        if let Some(mut pixels) = self.pixels.take() {
            zeroize_vec(&mut pixels);
        }
        self.annotations.clear();
        self.occlusions.clear();
        self.history.clear();
        if let Some(mut result) = self.language_result.take() {
            zeroize_string(&mut result.text);
        }
        self.invalidation = Some(reason);
        self.cancelled = true;
    }

    fn ensure_active(&self) -> Result<(), EditError> {
        if self.pixels.is_none() || self.cancelled {
            Err(EditError::Cancelled)
        } else {
            Ok(())
        }
    }

    fn commit_edit(&mut self, reason: InvalidationReason) {
        self.history.truncate(self.history_index + 1);
        self.history.push(EditState {
            annotations: self.annotations.clone(),
            occlusions: self.occlusions.clone(),
        });
        self.history_index = self.history.len() - 1;
        self.bump_revision(reason);
    }

    fn restore_state(&mut self) {
        let state = &self.history[self.history_index];
        let reason = if self.occlusions == state.occlusions {
            InvalidationReason::AnnotationChanged
        } else {
            InvalidationReason::OcclusionChanged
        };
        self.annotations = state.annotations.clone();
        self.occlusions = state.occlusions.clone();
        self.unbaked_redactions =
            self.history_index > 0 && self.occlusions != self.history[0].occlusions;
        self.bump_revision(reason);
    }

    fn bump_revision(&mut self, reason: InvalidationReason) {
        self.revision = self.revision.next();
        if reason != InvalidationReason::AnnotationChanged {
            self.language_revision = self.revision;
            if let Some(mut result) = self.language_result.take() {
                zeroize_string(&mut result.text);
            }
        }
        self.invalidation = Some(reason);
    }
}

impl Drop for EditorSession {
    fn drop(&mut self) {
        if let Some(mut pixels) = self.pixels.take() {
            zeroize_vec(&mut pixels);
        }
        if let Some(mut result) = self.language_result.take() {
            zeroize_string(&mut result.text);
        }
    }
}

fn rect_contains_point(rect: RectPx, x: i32, y: i32) -> bool {
    x >= rect.x
        && y >= rect.y
        && x < rect.x.saturating_add(rect.width as i32)
        && y < rect.y.saturating_add(rect.height as i32)
}

/// Samples a solid opaque background colour strictly from a 2-pixel ring *outside* `rect`
/// (excluding any pixel inside `rect` or inside prior redactions). Zero interior pixels are
/// ever inspected, guaranteeing zero mutual information with the redacted region.
fn sample_exterior_background_color(
    pixels: &[u8],
    extent: crate::PixelExtent,
    rect: RectPx,
    existing: &[Occlusion],
) -> MaskColor {
    let w = extent.width as i32;
    let h = extent.height as i32;
    let stride = extent.width as usize;
    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = rect.x.saturating_add(rect.width as i32);
    let y1 = rect.y.saturating_add(rect.height as i32);
    let mut reds = Vec::new();
    let mut greens = Vec::new();
    let mut blues = Vec::new();

    let mut push_sample = |sx: i32, sy: i32| {
        if sx < 0 || sy < 0 || sx >= w || sy >= h {
            return;
        }
        if rect_contains_point(rect, sx, sy)
            || existing.iter().any(|o| rect_contains_point(o.rect, sx, sy))
        {
            return;
        }
        let idx = (sy as usize * stride + sx as usize) * 4;
        if idx + 4 <= pixels.len() {
            reds.push(pixels[idx]);
            greens.push(pixels[idx + 1]);
            blues.push(pixels[idx + 2]);
        }
    };

    for ring in 1..=2 {
        let top = y0 - ring;
        let bottom = y1 - 1 + ring;
        for sx in (x0 - ring)..=(x1 - 1 + ring) {
            push_sample(sx, top);
            push_sample(sx, bottom);
        }
        let left = x0 - ring;
        let right = x1 - 1 + ring;
        for sy in y0..y1 {
            push_sample(left, sy);
            push_sample(right, sy);
        }
    }

    if reds.is_empty() {
        return MaskColor::new(18, 20, 24);
    }
    reds.sort_unstable();
    greens.sort_unstable();
    blues.sort_unstable();
    let mid = reds.len() / 2;
    MaskColor::new(reds[mid], greens[mid], blues[mid])
}

fn rect_within_extent(rect: RectPx, extent: crate::PixelExtent) -> bool {
    let right = i64::from(rect.x).saturating_add(i64::from(rect.width));
    let bottom = i64::from(rect.y).saturating_add(i64::from(rect.height));
    rect.x >= 0
        && rect.y >= 0
        && right <= i64::from(extent.width)
        && bottom <= i64::from(extent.height)
}

fn apply_masks(output: &mut [u8], extent: crate::PixelExtent, masks: &[Occlusion]) {
    let stride = extent.width as usize;
    for mask in masks {
        let rect = mask.rect;
        match mask.fill {
            OcclusionFill::Solid(color) => {
                let rgba = color.rgba();
                for y in rect.y as usize..rect.y as usize + rect.height as usize {
                    let start = (y * stride + rect.x as usize) * 4;
                    for pixel in output[start..start + rect.width as usize * 4]
                        .as_chunks_mut::<4>()
                        .0
                    {
                        pixel.copy_from_slice(&rgba);
                    }
                }
            }
            OcclusionFill::Mosaic(size) => {
                for ly in 0..rect.height {
                    let y = rect.y as usize + ly as usize;
                    let by = ly / size.pixels();
                    let start = (y * stride + rect.x as usize) * 4;
                    for (bx, pixels) in output[start..start + rect.width as usize * 4]
                        .as_chunks_mut::<4>()
                        .0
                        .chunks_mut(size.pixels() as usize)
                        .enumerate()
                    {
                        pixels.fill(fb_core::MosaicSize::tile(bx as u32, by));
                    }
                }
            }
        }
    }
}
