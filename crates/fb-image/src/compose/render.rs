//! RGBA rasterization helpers for composite charts, annotations, and text.

use super::{
    DeviceKind, FrozenMetricsSnapshot, GLYPHS, MetricKind, MetricSeriesSnapshot, MetricUnit,
    SIZED_GLYPHS, SnapshotCoverage,
};
use crate::{Annotation, AnnotationKind, PixelExtent};
use fb_core::{MonoTime, TextBlock};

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

pub(super) fn draw_overlay_blocks(
    out: &mut [u8],
    row: usize,
    extent: PixelExtent,
    blocks: &[TextBlock],
) {
    const PAD: i64 = 3;
    let ext_w = i64::from(extent.width);
    let ext_h = i64::from(extent.height);

    for block in blocks {
        let Some(raw_text) = block.translation.as_deref() else {
            continue;
        };
        let text = raw_text.trim();
        if text.is_empty() || block.rect.width == 0 || block.rect.height == 0 {
            continue;
        }

        let px0 = (i64::from(block.rect.x) - PAD).clamp(0, ext_w);
        let py0 = (i64::from(block.rect.y) - PAD).clamp(0, ext_h);
        let px1 = (i64::from(block.rect.x) + i64::from(block.rect.width) + PAD).clamp(0, ext_w);
        let py1 = (i64::from(block.rect.y) + i64::from(block.rect.height) + PAD).clamp(0, ext_h);
        if px1 <= px0 || py1 <= py0 {
            continue;
        }

        let box_x = px0 as i32;
        let box_y = py0 as i32;
        let box_w = (px1 - px0) as u32;
        let box_h = (py1 - py0) as u32;
        let rounded = box_w >= 12 && box_h >= 12;

        fill_rounded_rect(
            out,
            row,
            extent,
            box_x,
            box_y,
            box_w,
            box_h,
            rounded,
            block.bg_rgba,
        );

        let inner_pad_x: i32 = if box_w >= 12 { 3 } else { 1 };
        let inner_pad_y: i32 = if box_h >= 12 { 2 } else { 0 };
        let inner_x = box_x + inner_pad_x;
        let inner_y = box_y + inner_pad_y;
        let inner_w = box_w.saturating_sub((inner_pad_x * 2) as u32).max(1);
        let inner_h = box_h.saturating_sub((inner_pad_y * 2) as u32).max(1);

        let (font_px, lines) = choose_overlay_layout(text, block.rect.height, inner_w, inner_h);
        let clip = ClipRect {
            x0: box_x,
            y0: box_y,
            x1: box_x + box_w as i32,
            y1: box_y + box_h as i32,
        };

        render_overlay_lines(
            out,
            row,
            extent,
            inner_x,
            inner_y,
            inner_w,
            inner_h,
            font_px,
            &lines,
            block.fg_rgba,
            clip,
        );
    }
}

#[derive(Clone, Copy)]
struct ClipRect {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

enum RasterizedLine {
    Mask {
        width: u32,
        height: u32,
        alpha: Vec<u8>,
    },
    Bitmap(String),
}

impl RasterizedLine {
    fn height(&self) -> u32 {
        match self {
            Self::Mask { height, .. } => *height,
            Self::Bitmap(_) => 7,
        }
    }
}

fn line_height_for(font_px: u32) -> u32 {
    ((font_px as f32) * 1.25).ceil().max((font_px + 2) as f32) as u32
}

fn choose_overlay_layout(
    text: &str,
    block_height: u32,
    inner_w: u32,
    inner_h: u32,
) -> (u32, Vec<String>) {
    let start_px = block_height.clamp(12, 36);
    for candidate_px in (11..=start_px).rev() {
        let lines = wrap_overlay_text(text, inner_w, candidate_px);
        let line_step = line_height_for(candidate_px);
        let total_h = (lines.len() as u32).saturating_mul(line_step);
        if total_h <= inner_h {
            return (candidate_px, lines);
        }
    }
    (12, wrap_overlay_text(text, inner_w, 12))
}

fn is_cjk_or_wide(ch: char) -> bool {
    matches!(
        ch,
        '\u{3000}'..='\u{303f}'
            | '\u{3040}'..='\u{30ff}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{ac00}'..='\u{d7af}'
            | '\u{ff00}'..='\u{ffef}'
    )
}

fn char_advance_px(ch: char, font_px: u32) -> f32 {
    if ch == ' ' {
        font_px as f32 * 0.35
    } else if is_cjk_or_wide(ch) {
        font_px as f32
    } else {
        font_px as f32 * 0.58
    }
}

fn measure_str_px(text: &str, font_px: u32) -> f32 {
    text.chars().map(|ch| char_advance_px(ch, font_px)).sum()
}

fn tokenize_for_wrap(paragraph: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut ascii_word = String::new();

    for ch in paragraph.chars() {
        if ch.is_whitespace() {
            if !ascii_word.is_empty() {
                tokens.push(std::mem::take(&mut ascii_word));
            }
            if tokens.last().is_some_and(|t| t != " ") {
                tokens.push(" ".to_owned());
            }
        } else if is_cjk_or_wide(ch) {
            if !ascii_word.is_empty() {
                tokens.push(std::mem::take(&mut ascii_word));
            }
            tokens.push(ch.to_string());
        } else {
            ascii_word.push(ch);
        }
    }
    if !ascii_word.is_empty() {
        tokens.push(ascii_word);
    }
    tokens
}

fn push_long_token(
    token: &str,
    limit: f32,
    font_px: u32,
    lines: &mut Vec<String>,
    current: &mut String,
    current_w: &mut f32,
) {
    for ch in token.chars() {
        let ch_w = char_advance_px(ch, font_px);
        if !current.is_empty() && *current_w + ch_w > limit {
            lines.push(std::mem::take(current));
            *current_w = 0.0;
        }
        current.push(ch);
        *current_w += ch_w;
    }
}

fn wrap_overlay_text(text: &str, max_width: u32, font_px: u32) -> Vec<String> {
    let limit = max_width.max(1) as f32;
    let mut lines = Vec::new();

    for raw_paragraph in text.split('\n') {
        let paragraph = raw_paragraph.trim();
        if paragraph.is_empty() {
            continue;
        }
        let tokens = tokenize_for_wrap(paragraph);
        let mut current = String::new();
        let mut current_w = 0.0f32;

        for token in tokens {
            let token_w = measure_str_px(&token, font_px);
            if current.is_empty() {
                if token == " " {
                    continue;
                }
                if token_w <= limit {
                    current.push_str(&token);
                    current_w = token_w;
                } else {
                    push_long_token(
                        &token,
                        limit,
                        font_px,
                        &mut lines,
                        &mut current,
                        &mut current_w,
                    );
                }
                continue;
            }

            if current_w + token_w <= limit {
                current.push_str(&token);
                current_w += token_w;
            } else if token == " " {
                while current.ends_with(' ') {
                    current.pop();
                }
                if !current.is_empty() {
                    lines.push(std::mem::take(&mut current));
                }
                current_w = 0.0;
            } else {
                while current.ends_with(' ') {
                    current.pop();
                }
                if !current.is_empty() {
                    lines.push(std::mem::take(&mut current));
                }
                current_w = 0.0;
                if token_w <= limit {
                    current.push_str(&token);
                    current_w = token_w;
                } else {
                    push_long_token(
                        &token,
                        limit,
                        font_px,
                        &mut lines,
                        &mut current,
                        &mut current_w,
                    );
                }
            }
        }
        while current.ends_with(' ') {
            current.pop();
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }

    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[allow(clippy::too_many_arguments)]
fn fill_rounded_rect(
    out: &mut [u8],
    row: usize,
    extent: PixelExtent,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    rounded: bool,
    color: [u8; 4],
) {
    let w = width as i32;
    let h = height as i32;
    for ly in 0..h {
        let ry = ly.min(h - 1 - ly);
        for lx in 0..w {
            if rounded {
                let rx = lx.min(w - 1 - lx);
                if (rx == 0 && ry <= 1) || (rx == 1 && ry == 0) {
                    continue;
                }
            }
            blend_pixel(out, row, extent, x + lx, y + ly, color);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_overlay_lines(
    out: &mut [u8],
    row: usize,
    extent: PixelExtent,
    inner_x: i32,
    inner_y: i32,
    inner_w: u32,
    inner_h: u32,
    font_px: u32,
    lines: &[String],
    fg_rgba: [u8; 4],
    clip: ClipRect,
) {
    let mut rasterized = Vec::with_capacity(lines.len());
    for line in lines {
        let rendered = SIZED_GLYPHS
            .get()
            .and_then(|render| render(line, inner_w, font_px))
            .or_else(|| GLYPHS.get().and_then(|render| render(line, inner_w)));
        match rendered {
            Some((width, height, alpha)) if width > 0 && height > 0 => {
                rasterized.push(RasterizedLine::Mask {
                    width,
                    height,
                    alpha,
                });
            }
            _ => rasterized.push(RasterizedLine::Bitmap(line.clone())),
        }
    }

    let gap: u32 = 2;
    let total_h: u32 = rasterized
        .iter()
        .map(RasterizedLine::height)
        .sum::<u32>()
        .saturating_add((rasterized.len().saturating_sub(1) as u32).saturating_mul(gap));

    let mut cursor_y = if total_h <= inner_h {
        inner_y + ((inner_h - total_h) / 2) as i32
    } else {
        inner_y
    };

    for item in rasterized {
        let h = item.height();
        match item {
            RasterizedLine::Mask {
                width,
                height,
                alpha,
            } => {
                blit_mask_clipped(
                    out, row, extent, inner_x, cursor_y, width, height, &alpha, fg_rgba, clip,
                );
            }
            RasterizedLine::Bitmap(text) => {
                draw_bitmap_text_clipped(out, row, extent, inner_x, cursor_y, &text, fg_rgba, clip);
            }
        }
        cursor_y = cursor_y.saturating_add(h.saturating_add(gap) as i32);
        if cursor_y >= clip.y1 {
            break;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn blit_mask_clipped(
    out: &mut [u8],
    row: usize,
    extent: PixelExtent,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    mask: &[u8],
    color: [u8; 4],
    clip: ClipRect,
) {
    let limit = (width as usize).saturating_mul(height as usize);
    for (i, &alpha) in mask.iter().take(limit).enumerate() {
        if alpha == 0 {
            continue;
        }
        let px = x + (i as u32 % width) as i32;
        let py = y + (i as u32 / width) as i32;
        if px < clip.x0 || px >= clip.x1 || py < clip.y0 || py >= clip.y1 {
            continue;
        }
        let eff_alpha = ((u32::from(alpha) * u32::from(color[3]) + 127) / 255) as u8;
        blend_pixel(
            out,
            row,
            extent,
            px,
            py,
            [color[0], color[1], color[2], eff_alpha],
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_bitmap_text_clipped(
    out: &mut [u8],
    row: usize,
    extent: PixelExtent,
    x: i32,
    y: i32,
    text: &str,
    color: [u8; 4],
    clip: ClipRect,
) {
    let mut cursor = x;
    for character in text.chars() {
        if cursor >= clip.x1 {
            break;
        }
        let seed = character as u32;
        for gy in 0..7usize {
            let py = y + gy as i32;
            if py < clip.y0 || py >= clip.y1 {
                continue;
            }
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
                    let px = cursor + gx as i32;
                    if px >= clip.x0 && px < clip.x1 {
                        blend_pixel(out, row, extent, px, py, color);
                    }
                }
            }
        }
        cursor += 6;
    }
}

fn blend_pixel(out: &mut [u8], row: usize, extent: PixelExtent, x: i32, y: i32, color: [u8; 4]) {
    if x < 0
        || y < 0
        || x >= i32::try_from(extent.width).unwrap_or(i32::MAX)
        || y >= i32::try_from(extent.height).unwrap_or(i32::MAX)
    {
        return;
    }
    let alpha = u32::from(color[3]);
    if alpha == 0 {
        return;
    }
    let index = usize::try_from(y).unwrap_or(0).saturating_mul(row)
        + usize::try_from(x).unwrap_or(0).saturating_mul(4);
    if index + 4 > out.len() {
        return;
    }
    if alpha == 255 {
        out[index..index + 4].copy_from_slice(&color);
    } else {
        let inv = 255 - alpha;
        for ch in 0..3 {
            out[index + ch] =
                ((u32::from(color[ch]) * alpha + u32::from(out[index + ch]) * inv + 127) / 255)
                    as u8;
        }
        out[index + 3] = 255;
    }
}

#[cfg(test)]
fn annotation_metrics(scale_percent: u32) -> (i32, f32, f32, f32, u32) {
    let m = fb_core::AnnotationThickness::Medium.metrics(scale_percent);
    (
        m.rect_border_px as i32,
        m.stroke_px,
        m.head_min_px,
        m.head_max_px,
        m.font_px as u32,
    )
}

pub(super) fn draw_annotations(
    out: &mut [u8],
    row: usize,
    extent: PixelExtent,
    annotations: &[Annotation],
    scale_percent: u32,
) -> usize {
    let dpi = (scale_percent.max(100) as f32 / 100.0).clamp(1.0, 4.0);
    let mut count = 0;
    let mut number = 0;
    for annotation in annotations {
        let color = annotation.style.color.rgba();
        let m = annotation.style.thickness.metrics(scale_percent);
        let rect_border_px = m.rect_border_px as i32;
        let stroke_px = m.stroke_px;
        let head_min_px = m.head_min_px;
        let head_max_px = m.head_max_px;
        let arrow_scale = m.arrow_scale;
        let font_px = m.font_px as u32;
        let rect = annotation.rect;
        match &annotation.kind {
            AnnotationKind::Number => {
                number += 1;
                let side = rect.width.min(rect.height).min(160) as usize;
                let pixels = annotation.style.number_pixels(number, side as u32);
                for (i, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
                    blend_pixel(
                        out,
                        row,
                        extent,
                        rect.x + (i % side) as i32,
                        rect.y + (i / side) as i32,
                        *p,
                    );
                }
            }
            AnnotationKind::Rectangle => {
                let right = rect
                    .x
                    .saturating_add(i32::try_from(rect.width).unwrap_or(1) - 1);
                let bottom = rect
                    .y
                    .saturating_add(i32::try_from(rect.height).unwrap_or(1) - 1);
                for inset in 0..rect_border_px {
                    let top = (rect.y + inset).min(bottom);
                    let bot = (bottom - inset).max(rect.y);
                    let left = (rect.x + inset).min(right);
                    let rgt = (right - inset).max(rect.x);
                    for x in rect.x..=right {
                        set_pixel(out, row, extent, x, top, color);
                        set_pixel(out, row, extent, x, bot, color);
                    }
                    for y in rect.y..=bottom {
                        set_pixel(out, row, extent, left, y, color);
                        set_pixel(out, row, extent, rgt, y, color);
                    }
                }
            }
            AnnotationKind::Ellipse => {
                let cx = rect.x as f64 + f64::from(rect.width) / 2.0;
                let cy = rect.y as f64 + f64::from(rect.height) / 2.0;
                let rx = (f64::from(rect.width) / 2.0).max(0.5);
                let ry = (f64::from(rect.height) / 2.0).max(0.5);
                let inner_x = rx - f64::from(rect_border_px);
                let inner_y = ry - f64::from(rect_border_px);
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
                        if dx * dx + dy * dy <= 1.
                            && (inner_x <= 0.
                                || inner_y <= 0.
                                || (dx * rx / inner_x).powi(2) + (dy * ry / inner_y).powi(2) >= 1.)
                        {
                            set_pixel(out, row, extent, x, y, color);
                        }
                    }
                }
            }
            AnnotationKind::DirectedArrow { start, end } => {
                draw_arrow(
                    out,
                    row,
                    extent,
                    start.0,
                    start.1,
                    end.0,
                    end.1,
                    dpi * arrow_scale,
                    head_min_px,
                    head_max_px,
                    color,
                );
            }
            AnnotationKind::Freehand(points) => {
                if points.len() == 1 {
                    draw_capsule(
                        out,
                        row,
                        extent,
                        points[0].0 as f32,
                        points[0].1 as f32,
                        points[0].0 as f32,
                        points[0].1 as f32,
                        stroke_px,
                        color,
                    );
                } else {
                    for seg in points.windows(2) {
                        draw_capsule(
                            out,
                            row,
                            extent,
                            seg[0].0 as f32,
                            seg[0].1 as f32,
                            seg[1].0 as f32,
                            seg[1].1 as f32,
                            stroke_px,
                            color,
                        );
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
                    draw_arrow(
                        out,
                        row,
                        extent,
                        x0,
                        y0,
                        x1,
                        y1,
                        dpi * arrow_scale,
                        head_min_px,
                        head_max_px,
                        color,
                    );
                } else {
                    draw_capsule(
                        out, row, extent, x0 as f32, y0 as f32, x1 as f32, y1 as f32, stroke_px,
                        color,
                    );
                }
            }
            AnnotationKind::Text(text) => {
                draw_annotation_text(out, row, extent, rect, text, font_px, dpi, annotation.style)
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

/// Anti-aliased round-capped capsule rasterizer matching Rune's `LineCap::Round` stroke width.
#[allow(clippy::too_many_arguments)]
fn draw_capsule(
    out: &mut [u8],
    row: usize,
    extent: PixelExtent,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    diameter_px: f32,
    color: [u8; 4],
) {
    let radius = (diameter_px * 0.5).max(0.5);
    let pad = (radius + 1.5).ceil() as i32;
    let min_x = (x0.min(x1).floor() as i32 - pad).max(0);
    let max_x = (x0.max(x1).ceil() as i32 + pad).min(extent.width.saturating_sub(1) as i32);
    let min_y = (y0.min(y1).floor() as i32 - pad).max(0);
    let max_y = (y0.max(y1).ceil() as i32 + pad).min(extent.height.saturating_sub(1) as i32);
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len_sq = dx * dx + dy * dy;

    for py in min_y..=max_y {
        let cy = py as f32 + 0.5;
        for px in min_x..=max_x {
            let cx = px as f32 + 0.5;
            let dist = if len_sq <= 1e-6 {
                (cx - x0).hypot(cy - y0)
            } else {
                let t = (((cx - x0) * dx + (cy - y0) * dy) / len_sq).clamp(0.0, 1.0);
                (cx - (x0 + t * dx)).hypot(cy - (y0 + t * dy))
            };
            let cov = (radius + 0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                let alpha = (cov * f32::from(color[3]) + 0.5).clamp(0.0, 255.0) as u8;
                blend_pixel(
                    out,
                    row,
                    extent,
                    px,
                    py,
                    [color[0], color[1], color[2], alpha],
                );
            }
        }
    }
}

fn tapered_arrow_polygon(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    dpi: f32,
    head_min_px: f32,
    head_max_px: f32,
) -> Option<[[f32; 2]; 6]> {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let length = dx.hypot(dy);
    if !length.is_finite() || length < 1e-3 {
        return None;
    }
    let ux = dx / length;
    let uy = dy / length;
    let nx = -uy;
    let ny = ux;
    let head_len = (length * 0.22)
        .clamp(head_min_px, head_max_px)
        .min(length * 0.52);
    let head_half_w = (head_len * 0.44).max(3.0 * dpi);
    let neck_dist = head_len * 0.80;
    let neck_half_w = (head_half_w * 0.34)
        .clamp(2.4 * dpi, 6.2 * dpi)
        .min(head_half_w * 0.65);
    Some([
        [x1, y1],
        [
            x1 - ux * head_len + nx * head_half_w,
            y1 - uy * head_len + ny * head_half_w,
        ],
        [
            x1 - ux * neck_dist + nx * neck_half_w,
            y1 - uy * neck_dist + ny * neck_half_w,
        ],
        [x0, y0],
        [
            x1 - ux * neck_dist - nx * neck_half_w,
            y1 - uy * neck_dist - ny * neck_half_w,
        ],
        [
            x1 - ux * head_len - nx * head_half_w,
            y1 - uy * head_len - ny * head_half_w,
        ],
    ])
}

fn point_in_polygon(px: f32, py: f32, poly: &[[f32; 2]]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let [xi, yi] = poly[i];
        let [xj, yj] = poly[j];
        let crosses = (yi > py) != (yj > py);
        if crosses {
            let x_intersect = (xj - xi) * (py - yi) / (yj - yi) + xi;
            if px < x_intersect {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// 4x4 supersampled anti-aliased polygon fill matching Rune's GPU `Shape::fill`.
fn fill_polygon_aa(
    out: &mut [u8],
    row: usize,
    extent: PixelExtent,
    poly: &[[f32; 2]],
    color: [u8; 4],
) {
    if poly.len() < 3 {
        return;
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &[vx, vy] in poly {
        min_x = min_x.min(vx);
        min_y = min_y.min(vy);
        max_x = max_x.max(vx);
        max_y = max_y.max(vy);
    }
    let x0 = (min_x.floor() as i32 - 1).max(0);
    let y0 = (min_y.floor() as i32 - 1).max(0);
    let x1 = (max_x.ceil() as i32 + 1).min(extent.width.saturating_sub(1) as i32);
    let y1 = (max_y.ceil() as i32 + 1).min(extent.height.saturating_sub(1) as i32);
    const SAMPLES: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
    for py in y0..=y1 {
        for px in x0..=x1 {
            let mut hits = 0u32;
            for &sy in &SAMPLES {
                let fy = py as f32 + sy;
                for &sx in &SAMPLES {
                    if point_in_polygon(px as f32 + sx, fy, poly) {
                        hits += 1;
                    }
                }
            }
            if hits > 0 {
                let alpha = ((hits * u32::from(color[3]) + 8) / 16).min(255) as u8;
                blend_pixel(
                    out,
                    row,
                    extent,
                    px,
                    py,
                    [color[0], color[1], color[2], alpha],
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_arrow(
    out: &mut [u8],
    row: usize,
    extent: PixelExtent,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    dpi: f32,
    head_min_px: f32,
    head_max_px: f32,
    color: [u8; 4],
) {
    if let Some(poly) = tapered_arrow_polygon(
        x0 as f32,
        y0 as f32,
        x1 as f32,
        y1 as f32,
        dpi,
        head_min_px,
        head_max_px,
    ) {
        fill_polygon_aa(out, row, extent, &poly, color);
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

#[allow(clippy::too_many_arguments)]
fn draw_annotation_text(
    out: &mut [u8],
    row: usize,
    extent: PixelExtent,
    rect: fb_core::RectPx,
    text: &str,
    font_px: u32,
    dpi: f32,
    style: fb_core::AnnotationStyle,
) {
    let color = style.color.rgba();
    let pad = (6.0 * dpi).round() as i32;
    let inner_x = rect.x.saturating_add(pad);
    let inner_y = rect.y.saturating_add(pad);
    let max_from_extent = extent.width.saturating_sub(inner_x.max(0) as u32);
    let box_inner_w = rect.width.saturating_sub((pad * 2) as u32).max(1);
    let wrap_w = box_inner_w.min(max_from_extent.max(1));
    let clip = ClipRect {
        x0: rect.x.max(0),
        y0: rect.y.max(0),
        x1: rect
            .x
            .saturating_add(i32::try_from(rect.width).unwrap_or(i32::MAX))
            .min(i32::try_from(extent.width).unwrap_or(i32::MAX)),
        y1: rect
            .y
            .saturating_add(i32::try_from(rect.height).unwrap_or(i32::MAX))
            .min(i32::try_from(extent.height).unwrap_or(i32::MAX)),
    };
    let inner_h = rect.height.saturating_sub((pad * 2) as u32).max(1);
    if let Some((w, h, mask)) = super::ANNOTATION_GLYPHS
        .get()
        .and_then(|render| render(text, wrap_w, inner_h, style, font_px))
        && w > 0
        && h > 0
        && (w as usize).checked_mul(h as usize) == Some(mask.len())
    {
        blit_mask_clipped(out, row, extent, inner_x, inner_y, w, h, &mask, color, clip);
        return;
    }
    let lines = wrap_overlay_text(text, wrap_w, font_px);
    let mut cursor_y = inner_y;
    let gap = (2.0 * dpi).round().max(2.0) as u32;
    for line in &lines {
        if cursor_y >= clip.y1 {
            break;
        }
        let rendered = SIZED_GLYPHS
            .get()
            .and_then(|render| render(line, wrap_w, font_px))
            .or_else(|| GLYPHS.get().and_then(|render| render(line, wrap_w)));
        match rendered {
            Some((w, h, mask)) if w > 0 && h > 0 => {
                blit_mask_clipped(
                    out, row, extent, inner_x, cursor_y, w, h, &mask, color, clip,
                );
                cursor_y = cursor_y.saturating_add(h.saturating_add(gap) as i32);
            }
            _ => {
                draw_bitmap_text_clipped(out, row, extent, inner_x, cursor_y, line, color, clip);
                cursor_y = cursor_y.saturating_add(7 + gap as i32);
            }
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_overlay_text_wraps_ascii_words_and_cjk_chars() {
        let ascii = wrap_overlay_text("Hello world from FloatBean", 80, 14);
        assert_eq!(ascii, vec!["Hello", "world from", "FloatBean"]);

        let cjk = wrap_overlay_text("这是一段需要换行的中文翻译", 70, 14);
        assert_eq!(cjk, vec!["这是一段需", "要换行的中", "文翻译"]);

        let mixed = wrap_overlay_text("使用 Rust 语言开发", 70, 14);
        assert_eq!(mixed, vec!["使用 Rust", "语言开发"]);
    }

    #[test]
    fn choose_overlay_layout_shrinks_font_until_lines_fit() {
        let (font_px, lines) = choose_overlay_layout(
            "这是一段很长很长的中文翻译内容用于测试自适应字号",
            32,
            120,
            44,
        );
        assert!((11..=32).contains(&font_px));
        assert!(lines.len() >= 2);
        let (fallback_px, _) = choose_overlay_layout(&"超长文本".repeat(30), 20, 40, 16);
        assert_eq!(fallback_px, 12);
    }

    #[test]
    fn annotation_metrics_scale_consistently_with_display_dpi() {
        let m100 = annotation_metrics(100);
        let m150 = annotation_metrics(150);
        assert_eq!(m100, (3, 3.0, 15.0, 36.0, 20));
        assert_eq!(m150, (4, 5.0, 22.5, 54.0, 30));

        // Verify a 150% DPI rectangle renders a 4px border and a tapered filled arrow widens
        // monotonically from tail toward the arrowhead.
        let extent = PixelExtent::new(160, 96);
        let row = 160 * 4;
        let mut buf = vec![0u8; 160 * 96 * 4];
        let annotations = vec![
            Annotation {
                id: 1,
                kind: AnnotationKind::Rectangle,
                rect: fb_core::RectPx::new(4, 4, 24, 24),
                style: fb_core::AnnotationStyle::default(),
            },
            Annotation {
                id: 2,
                kind: AnnotationKind::DirectedArrow {
                    start: (10, 64),
                    end: (146, 64),
                },
                rect: fb_core::RectPx::new(10, 44, 137, 41),
                style: fb_core::AnnotationStyle::default(),
            },
        ];
        assert_eq!(
            draw_annotations(&mut buf, row, extent, &annotations, 150),
            2
        );
        // Rectangle top border covers y = 4, 5, 6, 7 (4px thick) and leaves y = 8 untouched.
        for y in 4..8 {
            let idx = (y * 160 + 12) * 4;
            assert_eq!(&buf[idx..idx + 4], &[255, 71, 65, 255], "row {y}");
        }
        assert_eq!(buf[(8 * 160 + 12) * 4], 0);
        let red_span = |x: usize| (32..96).filter(|&y| buf[(y * 160 + x) * 4] > 128).count();
        let tail_span = red_span(24);
        let mid_span = red_span(84);
        let head_span = red_span(122);
        assert!(
            tail_span < mid_span && mid_span < head_span,
            "expected tapered arrow tail ({tail_span}) < mid ({mid_span}) < head ({head_span})"
        );
    }
}
