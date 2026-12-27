use fb_core::Revision;
use fb_metrics::{FrozenMetricsSnapshot, MetricKind, SnapshotCoverage};

use crate::{MaskedCrop, PixelExtent};

pub const COMPOSITE_PANEL_HEIGHT: u32 = 64;
const MAX_TEXT_BYTES: usize = 256;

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
        if !snapshot.series().iter().any(|series| {
            series.metric() == metric && series.points().iter().any(|point| point.value().is_some())
        }) {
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
        if text.len() > MAX_TEXT_BYTES {
            return Err(ComposeError::TextTooLong);
        }
        self.translation = Some(text);
        Ok(self)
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
    pub fn as_masked_crop(&self) -> MaskedCrop {
        MaskedCrop::from_parts(self.extent, self.rgba8.clone(), self.revision)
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
    if !metrics.is_empty() {
        let Some(snapshot) = request.snapshot.as_ref() else {
            return Err(ComposeError::PerformanceUnavailable);
        };
        coverage = Some(snapshot.coverage());
        for metric in &metrics {
            let found = snapshot
                .series()
                .iter()
                .any(|s| s.metric() == *metric && s.points().iter().any(|p| p.value().is_some()));
            if !found {
                return Err(ComposeError::NoSamplesForMetric(*metric));
            }
        }
        series.extend(
            snapshot
                .series()
                .iter()
                .filter(|s| metrics.contains(&s.metric()))
                .cloned(),
        );
    }
    let append = !metrics.is_empty()
        || request.translation.is_some()
        || !request.status.is_empty()
        || request.island_summary.is_some();
    let base_extent = request.base.extent();
    let panel_height = if append { COMPOSITE_PANEL_HEIGHT } else { 0 };
    let out_extent = PixelExtent::new(
        base_extent.width,
        base_extent.height.saturating_add(panel_height),
    );
    let area = out_extent.checked_area().ok_or(ComposeError::InvalidBase)?;
    let mut out = vec![0u8; area.saturating_mul(4)];
    let base_row = usize::try_from(base_extent.width)
        .map_err(|_| ComposeError::InvalidBase)?
        .saturating_mul(4);
    let out_row = usize::try_from(out_extent.width)
        .map_err(|_| ComposeError::InvalidBase)?
        .saturating_mul(4);
    for y in 0..usize::try_from(base_extent.height).map_err(|_| ComposeError::InvalidBase)? {
        let src = y.saturating_mul(base_row);
        let dst = y.saturating_mul(out_row);
        out[dst..dst + base_row].copy_from_slice(&request.base.rgba8()[src..src + base_row]);
    }
    if append {
        let panel_start = usize::try_from(base_extent.height)
            .map_err(|_| ComposeError::InvalidBase)?
            .saturating_mul(out_row);
        for px in out[panel_start..].chunks_exact_mut(4) {
            px.copy_from_slice(&[24, 28, 36, 255]);
        }
        draw_overlay_bars(
            &mut out,
            out_row,
            panel_start,
            request.status.len(),
            request.translation.is_some(),
            request.island_summary.is_some(),
        );
        if !series.is_empty() {
            draw_series(
                &mut out,
                out_extent,
                panel_start,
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
        has_translation: request.translation.is_some(),
        status_count: request.status.len(),
        has_island_summary: request.island_summary.is_some(),
    })
}

fn draw_overlay_bars(
    out: &mut [u8],
    row: usize,
    panel_start: usize,
    statuses: usize,
    translation: bool,
    island: bool,
) {
    let width = row / 4;
    let mut y = 0usize;
    let mut draw = |color: [u8; 4]| {
        if y >= 64 {
            return;
        }
        let start = panel_start + y.saturating_mul(row);
        let end = start + row;
        for px in out[start..end]
            .chunks_exact_mut(4)
            .take(width.saturating_sub(4))
        {
            px.copy_from_slice(&color);
        }
        y += 4;
    };
    for _ in 0..statuses {
        draw([62, 98, 160, 255]);
    }
    if translation {
        draw([72, 140, 96, 255]);
    }
    if island {
        draw([168, 118, 60, 255]);
    }
}

fn draw_series(
    out: &mut [u8],
    extent: PixelExtent,
    panel_start: usize,
    coverage: SnapshotCoverage,
    series: &[fb_metrics::MetricSeriesSnapshot],
) {
    let row = usize::try_from(extent.width).unwrap_or(0).saturating_mul(4);
    let width = usize::try_from(extent.width).unwrap_or(0);
    let height = usize::try_from(extent.height).unwrap_or(0);
    let panel_h = height.saturating_sub(panel_start / row.max(1));
    let chart_h = panel_h.saturating_sub(4).max(1);
    let end = coverage.end.as_millis();
    let start = coverage.start.map(|s| s.as_millis()).unwrap_or(end);
    for (index, s) in series.iter().enumerate() {
        let color = [
            [64, 180, 220, 255],
            [220, 160, 64, 255],
            [132, 220, 120, 255],
            [208, 110, 180, 255],
        ][index % 4];
        for point in s.points().iter().filter(|p| p.value().is_some()) {
            let x = if end == start {
                0
            } else {
                (((point.at().as_millis().saturating_sub(start)).min(end.saturating_sub(start))
                    as u128
                    * width as u128)
                    / (end.saturating_sub(start) as u128)) as usize
            };
            let value = point.value().unwrap_or(0.0).abs();
            let y = chart_h.saturating_sub(
                ((value.min(1.0) * chart_h as f64) as usize).min(chart_h.saturating_sub(1)),
            );
            let offset = panel_start
                + y.saturating_mul(row)
                + x.min(width.saturating_sub(1)).saturating_mul(4);
            if offset + 4 <= out.len() {
                out[offset..offset + 4].copy_from_slice(&color);
            }
        }
    }
}
