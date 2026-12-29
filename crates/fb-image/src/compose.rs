use fb_core::{DeviceGeneration, MonoTime, Revision};

use crate::{Annotation, AnnotationKind, MaskedCrop, PixelExtent};

pub const COMPOSITE_PANEL_HEIGHT: u32 = 144;
pub type GlyphRasterizer = fn(&str, u32) -> Option<(u32, u32, Vec<u8>)>;
static GLYPHS: std::sync::OnceLock<GlyphRasterizer> = std::sync::OnceLock::new();
pub fn install_glyph_rasterizer(render: GlyphRasterizer) {
    let _ = GLYPHS.set(render);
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
    let rendered_annotations =
        draw_annotations(&mut base, base_row, base_extent, request.base.annotations());
    request.base.seal_masks(&mut base);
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
        has_translation: request.translation.is_some(),
        status_count: request.status.len(),
        has_island_summary: request.island_summary.is_some(),
        trigger_time,
        rendered_annotations,
    })
}

fn draw_series(
    out: &mut [u8],
    extent: PixelExtent,
    panel_start: usize,
    coverage: SnapshotCoverage,
    series: &[MetricSeriesSnapshot],
) {
    let row = usize::try_from(extent.width).unwrap_or(0).saturating_mul(4);
    let width = usize::try_from(extent.width).unwrap_or(0);
    let height = usize::try_from(extent.height).unwrap_or(0);
    let panel_h = height.saturating_sub(panel_start / row.max(1));
    let chart_top = series.len() * 20;
    let chart_h = panel_h.saturating_sub(chart_top).max(1);
    let end = coverage.end.as_millis();
    let start = coverage.start.map(|s| s.as_millis()).unwrap_or(end);
    for (index, s) in series.iter().enumerate() {
        let color = [
            [64, 180, 220, 255],
            [220, 160, 64, 255],
            [132, 220, 120, 255],
            [208, 110, 180, 255],
            [110, 150, 255, 255],
            [255, 126, 100, 255],
            [240, 210, 84, 255],
            [124, 222, 193, 255],
        ][index % 8];
        let values: Vec<_> = s
            .points()
            .iter()
            .filter(|point| point.at() <= coverage.end)
            .filter_map(|point| point.value().map(|value| (point, value)))
            .collect();
        if values.is_empty() {
            continue;
        }
        let unit = values[0].0.unit();
        let min = values
            .iter()
            .map(|(_, value)| *value)
            .fold(f64::INFINITY, f64::min);
        let max = values
            .iter()
            .map(|(_, value)| *value)
            .fold(f64::NEG_INFINITY, f64::max);
        draw_text(
            out,
            row,
            extent,
            2,
            panel_start,
            index,
            &format!(
                "{}   末次 {}   峰值 {}",
                metric_label(s.metric()),
                format_metric_value(values.last().unwrap().1, unit),
                format_metric_value(max, unit)
            ),
            color,
        );
        let mut previous = None;
        for point in s.points().iter().filter(|p| p.at() <= coverage.end) {
            let Some(value) = point.value() else {
                previous = None;
                continue;
            };
            let x = if end == start {
                0
            } else {
                (((point.at().as_millis().saturating_sub(start)).min(end.saturating_sub(start))
                    as u128
                    * width as u128)
                    / (end.saturating_sub(start) as u128)) as usize
            };
            let normalized = normalize_metric(value, unit, min, max);
            let y = chart_top.saturating_add(chart_h.saturating_sub(1).saturating_sub(
                ((normalized * chart_h as f64) as usize).min(chart_h.saturating_sub(1)),
            ));
            let x = x.min(width.saturating_sub(1)) as i32;
            let y = (panel_start / row + y) as i32;
            if let Some((px, py, time)) = previous
                && point.at().saturating_duration_since(time) <= 2000
            {
                draw_line(out, row, extent, px, py, x, y, color);
            } else {
                set_pixel(out, row, extent, x, y, color);
            }
            previous = Some((x, y, point.at()));
        }
    }
}

fn selected_coverage(
    snapshot: &FrozenMetricsSnapshot,
    series: &[MetricSeriesSnapshot],
) -> SnapshotCoverage {
    let start = series
        .iter()
        .flat_map(|series| series.points().iter())
        .filter(|point| point.at() <= snapshot.end_time() && point.value().is_some())
        .map(|point| point.at())
        .min();
    SnapshotCoverage {
        start,
        end: snapshot.end_time(),
    }
}

fn series_has_sample_until(
    series: &MetricSeriesSnapshot,
    end_time: MonoTime,
    metric: MetricKind,
) -> bool {
    series.metric() == metric
        && series.points().iter().any(|point| {
            point.at() <= end_time
                && end_time.saturating_duration_since(point.at()) < 60_000
                && point.value().is_some()
        })
}

fn visible_series(
    series: &MetricSeriesSnapshot,
    end_time: MonoTime,
) -> Option<MetricSeriesSnapshot> {
    let points = series
        .points()
        .iter()
        .filter(|point| {
            point.at() <= end_time && end_time.saturating_duration_since(point.at()) < 60_000
        })
        .cloned()
        .collect::<Vec<_>>();
    if points.iter().any(|point| point.value().is_some()) {
        Some(MetricSeriesSnapshot::new(
            series.device(),
            series.metric(),
            points,
        ))
    } else {
        None
    }
}

fn unique_device_count(series: &[MetricSeriesSnapshot]) -> usize {
    let mut devices = Vec::new();
    for current in series {
        if !devices.contains(&current.device()) {
            devices.push(current.device());
        }
    }
    devices.len()
}

fn draw_annotations(
    out: &mut [u8],
    row: usize,
    extent: PixelExtent,
    annotations: &[Annotation],
) -> usize {
    let mut count = 0;
    for annotation in annotations {
        let color = match annotation.kind {
            AnnotationKind::Rectangle => [255, 96, 96, 255],
            AnnotationKind::Ellipse => [255, 190, 80, 255],
            AnnotationKind::Arrow => [255, 71, 65, 255],
            AnnotationKind::Brush => [100, 240, 150, 255],
            AnnotationKind::Text(_) => [230, 54, 30, 255],
        };
        let rect = annotation.rect;
        match &annotation.kind {
            AnnotationKind::Rectangle => {
                let right = rect
                    .x
                    .saturating_add(i32::try_from(rect.width).unwrap_or(1) - 1);
                let bottom = rect
                    .y
                    .saturating_add(i32::try_from(rect.height).unwrap_or(1) - 1);
                for x in rect.x..=right {
                    set_pixel(out, row, extent, x, rect.y, color);
                    set_pixel(out, row, extent, x, bottom, color);
                }
                for y in rect.y..=bottom {
                    set_pixel(out, row, extent, rect.x, y, color);
                    set_pixel(out, row, extent, right, y, color);
                }
            }
            AnnotationKind::Ellipse => {
                let cx = rect.x as f64 + f64::from(rect.width) / 2.0;
                let cy = rect.y as f64 + f64::from(rect.height) / 2.0;
                let rx = (f64::from(rect.width) / 2.0).max(0.5);
                let ry = (f64::from(rect.height) / 2.0).max(0.5);
                for y in rect.y
                    ..rect
                        .y
                        .saturating_add(i32::try_from(rect.height).unwrap_or(0))
                {
                    for x in rect.x
                        ..rect
                            .x
                            .saturating_add(i32::try_from(rect.width).unwrap_or(0))
                    {
                        let dx = (f64::from(x) + 0.5 - cx) / rx;
                        let dy = (f64::from(y) + 0.5 - cy) / ry;
                        if (dx * dx + dy * dy - 1.0).abs() < 0.35 {
                            set_pixel(out, row, extent, x, y, color);
                        }
                    }
                }
            }
            AnnotationKind::Arrow | AnnotationKind::Brush => {
                let x0 = rect.x;
                let y0 = rect.y;
                let x1 = rect
                    .x
                    .saturating_add(i32::try_from(rect.width).unwrap_or(1) - 1);
                let y1 = rect
                    .y
                    .saturating_add(i32::try_from(rect.height).unwrap_or(1) - 1);
                if matches!(annotation.kind, AnnotationKind::Arrow) {
                    let dx = f64::from(x1 - x0);
                    let dy = f64::from(y1 - y0);
                    let length = dx.hypot(dy).max(1.0);
                    let head = (length * 0.22).clamp(1.0, 22.0);
                    let (ux, uy) = (dx / length, dy / length);
                    let stroke = |out: &mut [u8], x: i32, y: i32, ink| {
                        for offset in -1..=1 {
                            let ox = if ux < uy { offset } else { 0 };
                            let oy = if ux < uy { 0 } else { offset };
                            draw_line(out, row, extent, x + ox, y + oy, x1 + ox, y1 + oy, ink);
                        }
                    };
                    stroke(out, x0, y0, color);
                    for side in [-1.0, 1.0] {
                        let x = f64::from(x1) - head * (ux + side * uy * 0.5);
                        let y = f64::from(y1) - head * (uy - side * ux * 0.5);
                        stroke(out, x.round() as i32, y.round() as i32, color);
                    }
                } else {
                    draw_line(out, row, extent, x0, y0, x1, y1, color);
                    draw_line(
                        out,
                        row,
                        extent,
                        x0.saturating_add(1),
                        y0,
                        x1,
                        y1.saturating_sub(1),
                        color,
                    );
                }
            }
            AnnotationKind::Text(text) => {
                draw_text_at(out, row, extent, rect.x, rect.y, text, color)
            }
        }
        count += 1;
    }
    count
}

fn set_pixel(out: &mut [u8], row: usize, extent: PixelExtent, x: i32, y: i32, color: [u8; 4]) {
    if x < 0
        || y < 0
        || x >= i32::try_from(extent.width).unwrap_or(i32::MAX)
        || y >= i32::try_from(extent.height).unwrap_or(i32::MAX)
    {
        return;
    }
    let index = usize::try_from(y).unwrap_or(0).saturating_mul(row)
        + usize::try_from(x).unwrap_or(0).saturating_mul(4);
    if index + 4 <= out.len() {
        out[index..index + 4].copy_from_slice(&color);
    }
}

// These raster helpers keep all geometry and target-buffer parameters explicit at the call site.
#[allow(clippy::too_many_arguments)]
fn draw_line(
    out: &mut [u8],
    row: usize,
    extent: PixelExtent,
    mut x0: i32,
    mut y0: i32,
    x1: i32,
    y1: i32,
    color: [u8; 4],
) {
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut error = dx + dy;
    loop {
        set_pixel(out, row, extent, x0, y0, color);
        if x0 == x1 && y0 == y1 {
            break;
        }
        let twice = error.saturating_mul(2);
        if twice >= dy {
            error += dy;
            x0 += sx;
        }
        if twice <= dx {
            error += dx;
            y0 += sy;
        }
    }
}

// These raster helpers keep all geometry and target-buffer parameters explicit at the call site.
#[allow(clippy::too_many_arguments)]
fn draw_text(
    out: &mut [u8],
    row: usize,
    extent: PixelExtent,
    x: i32,
    panel_start: usize,
    line: usize,
    text: &str,
    color: [u8; 4],
) {
    let y = i32::try_from(panel_start / row.max(1))
        .unwrap_or(0)
        .saturating_add(i32::try_from(line.saturating_mul(20)).unwrap_or(i32::MAX));
    draw_text_at(out, row, extent, x, y, text, color);
}

fn draw_text_at(
    out: &mut [u8],
    row: usize,
    extent: PixelExtent,
    x: i32,
    y: i32,
    text: &str,
    color: [u8; 4],
) {
    if let Some(renderer) = GLYPHS.get()
        && let Some((w, h, mask)) = renderer(text, extent.width.saturating_sub(x.max(0) as u32))
    {
        for (i, alpha) in mask.into_iter().take(w as usize * h as usize).enumerate() {
            if alpha == 0 {
                continue;
            }
            let px = x + i as i32 % w as i32;
            let py = y + i as i32 / w as i32;
            if px < 0 || py < 0 || px >= extent.width as i32 || py >= extent.height as i32 {
                continue;
            }
            let dst = py as usize * row + px as usize * 4;
            for ch in 0..3 {
                out[dst + ch] = ((u32::from(color[ch]) * u32::from(alpha)
                    + u32::from(out[dst + ch]) * (255 - u32::from(alpha)))
                    / 255) as u8;
            }
            out[dst + 3] = 255;
        }
        return;
    }
    let mut cursor = x;
    for character in text.chars() {
        let seed = character as u32;
        for gy in 0..7usize {
            let bits = if character.is_whitespace() {
                0
            } else if character.is_ascii() {
                let base = match character.to_ascii_uppercase() {
                    '0'..='9' => 0b01110,
                    'A'..='Z' => 0b11111,
                    ':' | '.' | '%' | '-' | '/' => 0b00100,
                    _ => 0b10001,
                };
                base ^ (((seed as usize + gy * 3) & 0b00101) as u8)
            } else {
                0b11111 ^ (((seed as usize + gy) & 0b00101) as u8)
            };
            for gx in 0..5usize {
                if bits & (1 << (4 - gx)) != 0 {
                    set_pixel(out, row, extent, cursor + gx as i32, y + gy as i32, color);
                }
            }
        }
        cursor += 6;
        if cursor >= i32::try_from(extent.width).unwrap_or(i32::MAX) {
            break;
        }
    }
}

fn normalize_metric(value: f64, unit: MetricUnit, min: f64, max: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    match unit {
        MetricUnit::Fraction => value.clamp(0.0, 1.0),
        MetricUnit::Bytes | MetricUnit::BytesPerSecond => {
            if min < 0.0 {
                normalize_range(value, min, max)
            } else if max <= 0.0 {
                0.0
            } else {
                (value / max).clamp(0.0, 1.0)
            }
        }
        MetricUnit::Celsius => normalize_range(value, min, max),
    }
}

fn normalize_range(value: f64, min: f64, max: f64) -> f64 {
    if !min.is_finite() || !max.is_finite() || (max - min).abs() < f64::EPSILON {
        0.5
    } else {
        ((value - min) / (max - min)).clamp(0.0, 1.0)
    }
}

fn format_metric_value(value: f64, unit: MetricUnit) -> String {
    match unit {
        MetricUnit::Fraction => format!("{:.0}%", value * 100.0),
        MetricUnit::Bytes => format_bytes(value, "B"),
        MetricUnit::BytesPerSecond => format_bytes(value, "B/s"),
        MetricUnit::Celsius => format!("{value:.1}C"),
    }
}

fn format_bytes(value: f64, base: &str) -> String {
    let (scaled, suffix) = if value.abs() >= 1_000_000_000.0 {
        (value / 1_000_000_000.0, "G")
    } else if value.abs() >= 1_000_000.0 {
        (value / 1_000_000.0, "M")
    } else if value.abs() >= 1_000.0 {
        (value / 1_000.0, "K")
    } else {
        (value, "")
    };
    format!("{scaled:.1}{suffix}{base}")
}

fn metric_label(metric: MetricKind) -> &'static str {
    match metric {
        MetricKind::CpuTotal => "CPU",
        MetricKind::MemoryUsed => "MEM",
        MetricKind::MemoryAvailable => "MEM_AVAIL",
        MetricKind::MemoryTotal => "MEM_TOTAL",
        MetricKind::MemoryFraction => "MEM%",
        MetricKind::GpuUtilization => "GPU",
        MetricKind::GpuTemperature => "GPU_TEMP",
        MetricKind::DiskReadBytesPerSecond => "磁盘读取",
        MetricKind::DiskWriteBytesPerSecond => "磁盘写入",
        MetricKind::DiskActivityFraction => "DISK%",
        MetricKind::VolumeAvailable => "VOL_AVAIL",
        MetricKind::VolumeTotal => "VOL_TOTAL",
        MetricKind::NetworkReceiveBytesPerSecond => "网络下行",
        MetricKind::NetworkTransmitBytesPerSecond => "网络上行",
        MetricKind::CpuLogical(_) => "CPU_LOGICAL",
        MetricKind::GpuDedicatedUsed => "GPU_DED_USED",
        MetricKind::GpuDedicatedTotal => "GPU_DED_TOTAL",
        MetricKind::GpuSharedUsed => "GPU_SHARED_USED",
        MetricKind::GpuSharedTotal => "GPU_SHARED_TOTAL",
    }
}

fn device_kind_label(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Cpu => "CPU",
        DeviceKind::Memory => "MEM",
        DeviceKind::Gpu => "GPU",
        DeviceKind::Disk => "DISK",
        DeviceKind::Volume => "VOL",
        DeviceKind::Network => "NET",
    }
}
