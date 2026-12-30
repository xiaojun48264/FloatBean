//! RGBA rasterization helpers for composite charts, annotations, and text.

use super::{
    DeviceKind, FrozenMetricsSnapshot, GLYPHS, MetricKind, MetricSeriesSnapshot, MetricUnit,
    SnapshotCoverage,
};
use crate::{Annotation, AnnotationKind, PixelExtent};
use fb_core::MonoTime;

pub(super) fn draw_series(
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

pub(super) fn selected_coverage(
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

pub(super) fn series_has_sample_until(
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

pub(super) fn visible_series(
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

pub(super) fn unique_device_count(series: &[MetricSeriesSnapshot]) -> usize {
    let mut devices = Vec::new();
    for current in series {
        if !devices.contains(&current.device()) {
            devices.push(current.device());
        }
    }
    devices.len()
}

pub(super) fn draw_annotations(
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
pub(super) fn draw_text(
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

pub(super) fn device_kind_label(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Cpu => "CPU",
        DeviceKind::Memory => "MEM",
        DeviceKind::Gpu => "GPU",
        DeviceKind::Disk => "DISK",
        DeviceKind::Volume => "VOL",
        DeviceKind::Network => "NET",
    }
}
