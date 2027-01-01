use fb_core::{DeviceGeneration, MonoTime, Revision};

use crate::{MaskedCrop, PixelExtent};

pub const COMPOSITE_PANEL_HEIGHT: u32 = 144;
pub type GlyphRasterizer = fn(&str, u32) -> Option<(u32, u32, Vec<u8>)>;
static GLYPHS: std::sync::OnceLock<GlyphRasterizer> = std::sync::OnceLock::new();
pub fn install_glyph_rasterizer(render: GlyphRasterizer) {
    let _ = GLYPHS.set(render);
}

/// Rasterizes a single line of text into an alpha coverage mask `(width, height, alpha_bytes)`
/// for `(text, max_width_px, font_px)`.
pub type SizedGlyphRasterizer = fn(&str, u32, u32) -> Option<(u32, u32, Vec<u8>)>;
static SIZED_GLYPHS: std::sync::OnceLock<SizedGlyphRasterizer> = std::sync::OnceLock::new();
pub fn install_sized_glyph_rasterizer(render: SizedGlyphRasterizer) {
    let _ = SIZED_GLYPHS.set(render);
}

/// Lay out an annotation in its physical text box, including font fallback and wrapping.
pub type AnnotationRasterizer =
    fn(&str, u32, u32, fb_core::AnnotationStyle, u32) -> Option<(u32, u32, Vec<u8>)>;
static ANNOTATION_GLYPHS: std::sync::OnceLock<AnnotationRasterizer> = std::sync::OnceLock::new();
pub fn install_annotation_rasterizer(render: AnnotationRasterizer) {
    let _ = ANNOTATION_GLYPHS.set(render);
}

const MAX_TEXT_BYTES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DeviceKind {
    Cpu,
    Memory,
    Gpu,
    Disk,
    Volume,
    Network,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeviceIdentity {
    pub kind: DeviceKind,
    pub id: u64,
    pub generation: DeviceGeneration,
}
impl DeviceIdentity {
    pub const fn new(kind: DeviceKind, id: u64, generation: DeviceGeneration) -> Self {
        Self {
            kind,
            id,
            generation,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MetricKind {
    CpuTotal,
    CpuLogical(u16),
    MemoryUsed,
    MemoryAvailable,
    MemoryTotal,
    MemoryFraction,
    GpuUtilization,
    GpuDedicatedUsed,
    GpuDedicatedTotal,
    GpuSharedUsed,
    GpuSharedTotal,
    GpuTemperature,
    DiskReadBytesPerSecond,
    DiskWriteBytesPerSecond,
    DiskActivityFraction,
    VolumeAvailable,
    VolumeTotal,
    NetworkReceiveBytesPerSecond,
    NetworkTransmitBytesPerSecond,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricUnit {
    Fraction,
    Bytes,
    BytesPerSecond,
    Celsius,
}
#[derive(Debug, Clone, PartialEq)]
pub struct MetricPoint {
    at: MonoTime,
    value: Option<f64>,
    unit: MetricUnit,
}
impl MetricPoint {
    pub const fn new(at: MonoTime, value: Option<f64>, unit: MetricUnit) -> Self {
        Self { at, value, unit }
    }
    pub const fn at(&self) -> MonoTime {
        self.at
    }
    pub const fn value(&self) -> Option<f64> {
        self.value
    }
    pub const fn unit(&self) -> MetricUnit {
        self.unit
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct MetricSeriesSnapshot {
    device: DeviceIdentity,
    metric: MetricKind,
    points: Vec<MetricPoint>,
}
impl MetricSeriesSnapshot {
    pub fn new(device: DeviceIdentity, metric: MetricKind, points: Vec<MetricPoint>) -> Self {
        Self {
            device,
            metric,
            points,
        }
    }
    pub const fn device(&self) -> DeviceIdentity {
        self.device
    }
    pub const fn metric(&self) -> MetricKind {
        self.metric
    }
    pub fn points(&self) -> &[MetricPoint] {
        &self.points
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotCoverage {
    pub start: Option<MonoTime>,
    pub end: MonoTime,
}
#[derive(Debug, Clone, PartialEq)]
pub struct FrozenMetricsSnapshot {
    local_time: Option<String>,
    end_time: MonoTime,
    series: Vec<MetricSeriesSnapshot>,
}
impl FrozenMetricsSnapshot {
    pub fn new(end_time: MonoTime, series: Vec<MetricSeriesSnapshot>) -> Self {
        Self {
            end_time,
            series,
            local_time: None,
        }
    }
    pub fn with_local_time(mut self, label: String) -> Self {
        self.local_time = Some(label);
        self
    }
    pub fn local_time(&self) -> Option<&str> {
        self.local_time.as_deref()
    }
    pub const fn end_time(&self) -> MonoTime {
        self.end_time
    }
    pub fn series(&self) -> &[MetricSeriesSnapshot] {
        &self.series
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposeError {
    InvalidBase,
    StaleRevision {
        expected: Revision,
        actual: Revision,
    },
    Cancelled,
    PerformanceUnavailable,
    NoSamplesForMetric(MetricKind),
    TextTooLong,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusEntry {
    label: String,
    value: String,
}

impl StatusEntry {
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Result<Self, ComposeError> {
        let label = label.into();
        let value = value.into();
        if label.len() + value.len() > MAX_TEXT_BYTES {
            return Err(ComposeError::TextTooLong);
        }
        Ok(Self { label, value })
    }
    pub fn label(&self) -> &str {
        &self.label
    }
    pub fn value(&self) -> &str {
        &self.value
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompositeRequest {
    base: MaskedCrop,
    revision: Revision,
    snapshot: Option<FrozenMetricsSnapshot>,
    selected_metrics: Vec<MetricKind>,
    translation: Option<String>,
    overlay_blocks: Vec<fb_core::TextBlock>,
    annotation_scale_percent: u32,
    status: Vec<StatusEntry>,
    island_summary: Option<String>,
    cancelled: bool,
}

impl CompositeRequest {
    pub fn new(base: MaskedCrop, revision: Revision) -> Result<Self, ComposeError> {
        if base.source_revision() != revision {
            return Err(ComposeError::StaleRevision {
                expected: revision,
                actual: base.source_revision(),
            });
        }
        let area = base
            .extent()
            .checked_area()
            .ok_or(ComposeError::InvalidBase)?;
        if base.rgba8().len() != area.saturating_mul(4) {
            return Err(ComposeError::InvalidBase);
        }
        Ok(Self {
            base,
            revision,
            snapshot: None,
            selected_metrics: Vec::new(),
            translation: None,
            overlay_blocks: Vec::new(),
            annotation_scale_percent: 100,
            status: Vec::new(),
            island_summary: None,
            cancelled: false,
        })
    }

    pub fn with_performance(mut self, snapshot: FrozenMetricsSnapshot) -> Self {
        self.snapshot = Some(snapshot);
        self
    }
    pub fn with_snapshot(self, snapshot: FrozenMetricsSnapshot) -> Self {
        self.with_performance(snapshot)
    }

    pub fn select_metric(mut self, metric: MetricKind) -> Result<Self, ComposeError> {
        let Some(snapshot) = self.snapshot.as_ref() else {
            return Err(ComposeError::PerformanceUnavailable);
        };
        if !snapshot
            .series()
            .iter()
            .any(|series| series_has_sample_until(series, snapshot.end_time(), metric))
        {
            return Err(ComposeError::NoSamplesForMetric(metric));
        }
        if !self.selected_metrics.contains(&metric) {
            self.selected_metrics.push(metric);
        }
        Ok(self)
    }
    pub fn with_metrics<I>(mut self, metrics: I) -> Result<Self, ComposeError>
    where
        I: IntoIterator<Item = MetricKind>,
    {
        for metric in metrics {
            self = self.select_metric(metric)?;
        }
        Ok(self)
    }
    pub fn with_translation(mut self, text: impl Into<String>) -> Result<Self, ComposeError> {
        let text = text.into();
        if text.len() > 16 * 1024 {
            return Err(ComposeError::TextTooLong);
        }
        self.translation = Some(text);
        Ok(self)
    }
    pub fn with_overlay_blocks(mut self, blocks: Vec<fb_core::TextBlock>) -> Self {
        self.overlay_blocks = blocks;
        self
    }
    pub fn with_annotation_scale(mut self, scale_percent: u32) -> Self {
        self.annotation_scale_percent = scale_percent.clamp(100, 400);
        self
    }
    pub fn with_status(mut self, entry: StatusEntry) -> Self {
        self.status.push(entry);
        self
    }
    pub fn with_island_summary(mut self, summary: impl Into<String>) -> Result<Self, ComposeError> {
        let summary = summary.into();
        if summary.len() > MAX_TEXT_BYTES {
            return Err(ComposeError::TextTooLong);
        }
        self.island_summary = Some(summary);
        Ok(self)
    }
    pub fn cancel(mut self) -> Self {
        self.cancelled = true;
        self
    }
    pub fn revision(&self) -> Revision {
        self.revision
    }
    pub fn selected_metrics(&self) -> &[MetricKind] {
        &self.selected_metrics
    }
    pub fn render(self) -> Result<Composite, ComposeError> {
        compose(self)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Composite {
    extent: PixelExtent,
    rgba8: Vec<u8>,
    revision: Revision,
    coverage: Option<SnapshotCoverage>,
    attached_metrics: Vec<MetricKind>,
    has_translation: bool,
    status_count: usize,
    has_island_summary: bool,
    trigger_time: Option<MonoTime>,
    rendered_annotations: usize,
}

impl Composite {
    pub const fn extent(&self) -> PixelExtent {
        self.extent
    }
    pub fn rgba8(&self) -> &[u8] {
        &self.rgba8
    }
    pub const fn revision(&self) -> Revision {
        self.revision
    }
    pub const fn coverage(&self) -> Option<SnapshotCoverage> {
        self.coverage
    }
    pub fn attached_metrics(&self) -> &[MetricKind] {
        &self.attached_metrics
    }
    pub const fn has_translation(&self) -> bool {
        self.has_translation
    }
    pub const fn status_count(&self) -> usize {
        self.status_count
    }
    pub const fn has_island_summary(&self) -> bool {
        self.has_island_summary
    }
    pub const fn trigger_time(&self) -> Option<MonoTime> {
        self.trigger_time
    }
    pub const fn rendered_annotations(&self) -> usize {
        self.rendered_annotations
    }
    pub fn as_masked_crop(&self) -> MaskedCrop {
        MaskedCrop::from_parts(self.extent, self.rgba8.clone(), self.revision)
    }
    pub fn zeroize(&mut self) {
        crate::zeroize_vec(&mut self.rgba8);
    }
}

impl Drop for Composite {
    fn drop(&mut self) {
        self.zeroize();
    }
}

pub fn compose(request: CompositeRequest) -> Result<Composite, ComposeError> {
    if request.cancelled {
        return Err(ComposeError::Cancelled);
    }
    if request.base.source_revision() != request.revision {
        return Err(ComposeError::StaleRevision {
            expected: request.revision,
            actual: request.base.source_revision(),
        });
    }
    let metrics = request.selected_metrics.clone();
    let mut series = Vec::new();
    let mut coverage = None;
    let mut trigger_time = None;
    if !metrics.is_empty() {
        let Some(snapshot) = request.snapshot.as_ref() else {
            return Err(ComposeError::PerformanceUnavailable);
        };
        for metric in &metrics {
            let found = snapshot
                .series()
                .iter()
                .any(|s| series_has_sample_until(s, snapshot.end_time(), *metric));
            if !found {
                return Err(ComposeError::NoSamplesForMetric(*metric));
            }
        }
        series.extend(
            snapshot
                .series()
                .iter()
                .filter(|s| metrics.contains(&s.metric()))
                .filter_map(|s| visible_series(s, snapshot.end_time())),
        );
        coverage = Some(selected_coverage(snapshot, &series));
        trigger_time = Some(snapshot.end_time());
    }
    let append = !metrics.is_empty()
        || request.translation.is_some()
        || !request.status.is_empty()
        || request.island_summary.is_some();
    let base_extent = request.base.extent();
    let output_width = if append {
        base_extent.width.max(480)
    } else {
        base_extent.width
    };
    let mut wrapped = Vec::new();
    if let Some(value) = &request.translation {
        for row in value.split('\n') {
            let mut line = String::new();
            for c in row.chars() {
                if line.encode_utf16().count() >= ((output_width - 12) / 16) as usize {
                    wrapped.push(std::mem::take(&mut line));
                }
                line.push(c);
            }
            wrapped.push(line);
        }
    }
    let panel_height = if append {
        let lines = request.status.len()
            + wrapped.len()
            + usize::from(request.island_summary.is_some())
            + usize::from(!series.is_empty())
            + unique_device_count(&series);
        u32::try_from(
            ((lines + series.len()).saturating_mul(20) + 44).max(COMPOSITE_PANEL_HEIGHT as usize),
        )
        .unwrap_or(COMPOSITE_PANEL_HEIGHT)
    } else {
        0
    };
    let out_extent = PixelExtent::new(
        output_width,
        base_extent
            .height
            .checked_add(panel_height)
            .ok_or(ComposeError::InvalidBase)?,
    );
    let area = out_extent.checked_area().ok_or(ComposeError::InvalidBase)?;
    let bytes = area
        .checked_mul(4)
        .filter(|n| *n <= 256 * 1024 * 1024)
        .ok_or(ComposeError::InvalidBase)?;
    let mut out = Vec::new();
    out.try_reserve_exact(bytes)
        .map_err(|_| ComposeError::InvalidBase)?;
    out.resize(bytes, 0);
    let base_row = usize::try_from(base_extent.width)
        .map_err(|_| ComposeError::InvalidBase)?
        .saturating_mul(4);
    let out_row = usize::try_from(out_extent.width)
        .map_err(|_| ComposeError::InvalidBase)?
        .saturating_mul(4);
    let mut base = request.base.rgba8().to_vec();
    let has_overlay_translation = request.overlay_blocks.iter().any(|block| {
        block
            .translation
            .as_deref()
            .is_some_and(|text| !text.trim().is_empty())
    });
    if !request.overlay_blocks.is_empty() {
        draw_overlay_blocks(&mut base, base_row, base_extent, &request.overlay_blocks);
    }
    // Seal derived content before drawing manual marks. Even antialiased strokes
    // blend only with the opaque replacement, never the original pixels.
    request.base.seal_masks(&mut base);
    let rendered_annotations = draw_annotations(
        &mut base,
        base_row,
        base_extent,
        request.base.annotations(),
        request.annotation_scale_percent,
    );
    let inset = (output_width - base_extent.width) as usize / 2 * 4;
    if output_width != base_extent.width {
        for pixel in out.as_chunks_mut::<4>().0 {
            *pixel = [24, 28, 36, 255]
        }
    }
    for (y, line) in base.chunks_exact(base_row).enumerate() {
        let dst = y * out_row + inset;
        out[dst..dst + base_row].copy_from_slice(line);
    }
    crate::zeroize_vec(&mut base);
    if append {
        let panel_start = usize::try_from(base_extent.height)
            .map_err(|_| ComposeError::InvalidBase)?
            .saturating_mul(out_row);
        for px in out[panel_start..].as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[24, 28, 36, 255]);
        }
        let mut line = 0usize;
        for entry in &request.status {
            draw_text(
                &mut out,
                out_row,
                out_extent,
                0,
                panel_start,
                line,
                &format!("{}: {}", entry.label(), entry.value()),
                [210, 220, 235, 255],
            );
            line += 1;
        }
        for text in &wrapped {
            draw_text(
                &mut out,
                out_row,
                out_extent,
                0,
                panel_start,
                line,
                text,
                [130, 220, 160, 255],
            );
            line += 1;
        }
        if let Some(text) = request.island_summary.as_deref() {
            draw_text(
                &mut out,
                out_row,
                out_extent,
                0,
                panel_start,
                line,
                &format!("island: {text}"),
                [235, 180, 100, 255],
            );
            line += 1;
        }
        if let (Some(snapshot), Some(coverage)) = (request.snapshot.as_ref(), coverage) {
            draw_text(
                &mut out,
                out_row,
                out_extent,
                0,
                panel_start,
                line,
                &format!(
                    "{}  ·  覆盖 {:.1} 秒",
                    snapshot
                        .local_time()
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("{}ms", snapshot.end_time().as_millis())),
                    coverage
                        .start
                        .map_or(0, |start| coverage.end.saturating_duration_since(start))
                        as f64
                        / 1000.0
                ),
                [170, 185, 205, 255],
            );
            line += 1;
            let mut seen_devices = Vec::new();
            for current in &series {
                let device = current.device();
                if seen_devices.contains(&device) {
                    continue;
                }
                seen_devices.push(device);
                draw_text(
                    &mut out,
                    out_row,
                    out_extent,
                    0,
                    panel_start,
                    line,
                    &format!("{} {}", device_kind_label(device.kind), device.id),
                    [170, 185, 205, 255],
                );
                line += 1;
            }
        }
        if !series.is_empty() {
            draw_series(
                &mut out,
                out_extent,
                panel_start + line * 20 * out_row,
                coverage.unwrap(),
                &series,
            );
        }
    }
    Ok(Composite {
        extent: out_extent,
        rgba8: out,
        revision: request.revision,
        coverage,
        attached_metrics: metrics,
        has_translation: request.translation.is_some() || has_overlay_translation,
        status_count: request.status.len(),
        has_island_summary: request.island_summary.is_some(),
        trigger_time,
        rendered_annotations,
    })
}

mod render;
use render::{
    device_kind_label, draw_annotations, draw_overlay_blocks, draw_series, draw_text,
    selected_coverage, series_has_sample_until, unique_device_count, visible_series,
};
