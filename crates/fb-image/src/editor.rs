use fb_core::{RectPx, Revision};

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
    Rectangle,
    Ellipse,
    Arrow,
    Brush,
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    pub id: u64,
    pub kind: AnnotationKind,
    pub rect: RectPx,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Occlusion {
    rect: RectPx,
    color: MaskColor,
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
        }
    }

    pub(crate) fn from_parts_with_annotations(
        extent: crate::PixelExtent,
        rgba8: Vec<u8>,
        source_revision: Revision,
        annotations: Vec<Annotation>,
    ) -> Self {
        Self {
            extent,
            rgba8,
            source_revision,
            annotations,
        }
    }

    pub const fn extent(&self) -> crate::PixelExtent {
        self.extent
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
    history: Vec<EditState>,
    history_index: usize,
    revision: Revision,
    next_annotation_id: u64,
    language_result: Option<LanguageResult>,
    invalidation: Option<InvalidationReason>,
    cancelled: bool,
}

impl EditorSession {
    pub fn new(
        extent: crate::PixelExtent,
        pixels: Vec<u8>,
        crop: RectPx,
        revision: Revision,
    ) -> Result<Self, EditError> {
        let Some(area) = extent.checked_area() else {
            return Err(EditError::InvalidPixelBuffer);
        };
        if pixels.len() != area.saturating_mul(4) {
            return Err(EditError::InvalidPixelBuffer);
        }
        if crop.width == 0 || crop.height == 0 {
            return Err(EditError::ZeroAreaSelection);
        }
        if !rect_within_extent(crop, extent) {
            return Err(EditError::OutOfBounds);
        }
        let crop_width = usize::try_from(crop.width).map_err(|_| EditError::InvalidPixelBuffer)?;
        let crop_height =
            usize::try_from(crop.height).map_err(|_| EditError::InvalidPixelBuffer)?;
        let source_width =
            usize::try_from(extent.width).map_err(|_| EditError::InvalidPixelBuffer)?;
        let crop_x = usize::try_from(crop.x).map_err(|_| EditError::InvalidPixelBuffer)?;
        let crop_y = usize::try_from(crop.y).map_err(|_| EditError::InvalidPixelBuffer)?;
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
        let state = EditState {
            annotations: Vec::new(),
            occlusions: Vec::new(),
        };
        Ok(Self {
            extent,
            crop,
            pixels: Some(cropped_pixels),
            annotations: Vec::new(),
            occlusions: Vec::new(),
            history: vec![state],
            history_index: 0,
            revision,
            next_annotation_id: 1,
            language_result: None,
            invalidation: None,
            cancelled: false,
        })
    }

    pub const fn extent(&self) -> crate::PixelExtent {
        self.extent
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
    pub fn invalidation_reason(&self) -> Option<InvalidationReason> {
        self.invalidation
    }
    pub fn add_annotation(&mut self, kind: AnnotationKind, rect: RectPx) -> Result<u64, EditError> {
        self.ensure_active()?;
        if rect.width == 0 || rect.height == 0 {
            return Err(EditError::ZeroAreaSelection);
        }
        if let AnnotationKind::Text(text) = &kind {
            if text.trim().is_empty() {
                return Err(EditError::EmptyText);
            }
        }
        if !rect_within_extent(rect, self.extent) {
            return Err(EditError::OutOfBounds);
        }
        let id = self.next_annotation_id;
        self.next_annotation_id = self.next_annotation_id.saturating_add(1);
        self.annotations.push(Annotation { id, kind, rect });
        self.commit_edit(InvalidationReason::AnnotationChanged);
        Ok(id)
    }

    pub fn add_occlusion(&mut self, rect: RectPx, color: MaskColor) -> Result<(), EditError> {
        self.ensure_active()?;
        if rect.width == 0 || rect.height == 0 {
            return Err(EditError::ZeroAreaSelection);
        }
        if !rect_within_extent(rect, self.extent) {
            return Err(EditError::OutOfBounds);
        }
        self.occlusions.push(Occlusion { rect, color });
        self.commit_edit(InvalidationReason::OcclusionChanged);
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
        self.bump_revision(InvalidationReason::SourceChanged);
        Ok(())
    }

    pub fn redo(&mut self) -> Result<(), EditError> {
        self.ensure_active()?;
        if self.history_index + 1 >= self.history.len() {
            return Err(EditError::NoRedo);
        }
        self.history_index += 1;
        self.restore_state();
        self.bump_revision(InvalidationReason::SourceChanged);
        Ok(())
    }

    pub fn accept_language_result(
        &mut self,
        source_revision: Revision,
        text: impl Into<String>,
    ) -> Result<(), EditError> {
        self.ensure_active()?;
        if source_revision != self.revision {
            return Err(EditError::StaleRevision {
                expected: self.revision,
                actual: source_revision,
            });
        }
        self.language_result = Some(LanguageResult {
            text: text.into(),
            source_revision,
        });
        Ok(())
    }

    pub fn language_result(&self) -> Option<&LanguageResult> {
        self.language_result.as_ref()
    }

    /// Replace the current crop with a selection from the owned crop pixels. The previous
    /// source is discarded and the revision advances, so in-flight OCR and export results
    /// cannot be applied to the newly selected pixels.
    pub fn select_crop(&mut self, selection: RectPx) -> Result<(), EditError> {
        self.ensure_active()?;
        let crop = self.masked_crop()?;
        let selected = EditorSession::new(
            crop.extent(),
            crop.rgba8().to_vec(),
            selection,
            self.revision.next(),
        )?;
        *self = selected;
        Ok(())
    }

    /// Produce only the selected crop. Occlusion pixels are replaced with an opaque
    /// colour before the buffer leaves the editor, so transparency cannot reveal the source.
    pub fn masked_crop(&self) -> Result<MaskedCrop, EditError> {
        self.ensure_active()?;
        let pixels = self.pixels.as_ref().ok_or(EditError::Cancelled)?;
        let width = usize::try_from(self.crop.width).map_err(|_| EditError::InvalidPixelBuffer)?;
        let height =
            usize::try_from(self.crop.height).map_err(|_| EditError::InvalidPixelBuffer)?;
        let extent = crate::PixelExtent::new(self.crop.width, self.crop.height);
        let mut output = vec![0u8; width.saturating_mul(height).saturating_mul(4)];
        for y in 0..height {
            for x in 0..width {
                let source_x = usize::try_from(self.crop.x).unwrap_or(0).saturating_add(x);
                let source_y = usize::try_from(self.crop.y).unwrap_or(0).saturating_add(y);
                let source_index = y.saturating_mul(width).saturating_add(x).saturating_mul(4);
                let output_index = y.saturating_mul(width).saturating_add(x).saturating_mul(4);
                output[output_index..output_index + 4]
                    .copy_from_slice(&pixels[source_index..source_index + 4]);
                for occlusion in &self.occlusions {
                    if contains(
                        occlusion.rect,
                        i32::try_from(source_x).unwrap_or(i32::MAX),
                        i32::try_from(source_y).unwrap_or(i32::MAX),
                    ) {
                        output[output_index..output_index + 4]
                            .copy_from_slice(&occlusion.color.rgba());
                        break;
                    }
                }
            }
        }
        let crop_x = self.crop.x;
        let crop_y = self.crop.y;
        let annotations = self
            .annotations
            .iter()
            .filter_map(|annotation| {
                let x = annotation.rect.x.saturating_sub(crop_x);
                let y = annotation.rect.y.saturating_sub(crop_y);
                let right = i64::from(x).saturating_add(i64::from(annotation.rect.width));
                let bottom = i64::from(y).saturating_add(i64::from(annotation.rect.height));
                let left = i64::from(x).max(0);
                let top = i64::from(y).max(0);
                let clipped_right = right.min(i64::from(extent.width));
                let clipped_bottom = bottom.min(i64::from(extent.height));
                if clipped_right <= left || clipped_bottom <= top {
                    return None;
                }
                Some(Annotation {
                    id: annotation.id,
                    kind: annotation.kind.clone(),
                    rect: RectPx::new(
                        i32::try_from(left).ok()?,
                        i32::try_from(top).ok()?,
                        u32::try_from(clipped_right - left).ok()?,
                        u32::try_from(clipped_bottom - top).ok()?,
                    ),
                })
            })
            .collect();
        Ok(MaskedCrop::from_parts_with_annotations(
            extent,
            output,
            self.revision,
            annotations,
        ))
    }

    pub fn cancel(&mut self, reason: InvalidationReason) {
        self.pixels = None;
        self.annotations.clear();
        self.occlusions.clear();
        self.history.clear();
        self.language_result = None;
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
        self.annotations = state.annotations.clone();
        self.occlusions = state.occlusions.clone();
    }

    fn bump_revision(&mut self, reason: InvalidationReason) {
        self.revision = self.revision.next();
        self.language_result = None;
        self.invalidation = Some(reason);
    }
}

fn rect_within_extent(rect: RectPx, extent: crate::PixelExtent) -> bool {
    let right = i64::from(rect.x).saturating_add(i64::from(rect.width));
    let bottom = i64::from(rect.y).saturating_add(i64::from(rect.height));
    rect.x >= 0
        && rect.y >= 0
        && right <= i64::from(extent.width)
        && bottom <= i64::from(extent.height)
}

fn contains(rect: RectPx, x: i32, y: i32) -> bool {
    x >= rect.x
        && y >= rect.y
        && i64::from(x) < i64::from(rect.x).saturating_add(i64::from(rect.width))
        && i64::from(y) < i64::from(rect.y).saturating_add(i64::from(rect.height))
}
