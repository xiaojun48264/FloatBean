//! OCR line-to-paragraph layout grouping and perimeter background/foreground color sampling.

use fb_core::{RectPx, TextBlock};

use crate::PixelExtent;

const LIGHT_BG_LUMA_THRESHOLD: f64 = 140.0;
const DARK_INK_RGBA: [u8; 4] = [20, 24, 28, 255];
const LIGHT_INK_RGBA: [u8; 4] = [245, 247, 250, 255];
const OVERLAY_BG_ALPHA: u8 = 248;

#[derive(Debug, Clone)]
struct NormalizedLine {
    rect: RectPx,
    text: String,
}

impl NormalizedLine {
    fn center_y(&self) -> f64 {
        f64::from(self.rect.y) + f64::from(self.rect.height) * 0.5
    }
}

#[derive(Debug, Clone)]
struct BlockAccumulator {
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
    text: String,
    line_count: u32,
    height_sum: u64,
}

impl BlockAccumulator {
    fn from_line(line: NormalizedLine) -> Self {
        let left = i64::from(line.rect.x);
        let top = i64::from(line.rect.y);
        let right = left + i64::from(line.rect.width);
        let bottom = top + i64::from(line.rect.height);
        Self {
            left,
            top,
            right,
            bottom,
            text: line.text,
            line_count: 1,
            height_sum: u64::from(line.rect.height),
        }
    }

    fn avg_line_height(&self) -> f64 {
        self.height_sum as f64 / f64::from(self.line_count.max(1))
    }

    fn width(&self) -> i64 {
        (self.right - self.left).max(0)
    }

    fn can_merge(&self, next: &NormalizedLine) -> bool {
        let line_h = self.avg_line_height();
        let next_h = f64::from(next.rect.height);
        let min_h = line_h.min(next_h);
        let max_h = line_h.max(next_h);
        if max_h > min_h * 1.55 {
            return false;
        }

        let next_top = i64::from(next.rect.y);
        let v_gap = (next_top - self.bottom) as f64;
        if v_gap < -0.35 * line_h || v_gap > 0.85 * line_h {
            return false;
        }

        let not_side_by_side = next_top >= self.bottom - (line_h as i64 / 3);
        if !not_side_by_side {
            return false;
        }

        let next_left = i64::from(next.rect.x);
        let next_right = next_left + i64::from(next.rect.width);
        let overlap = (self.right.min(next_right) - self.left.max(next_left)).max(0) as f64;
        let min_w = self.width().min(i64::from(next.rect.width)) as f64;
        let has_overlap = overlap >= min_w * 0.25;
        let aligned_left = (next_left - self.left).abs() <= ((line_h as i64) * 2).max(24);

        has_overlap || aligned_left
    }

    fn merge(&mut self, next: NormalizedLine) {
        let prev_cjk = self.text.chars().last().is_some_and(is_cjk);
        let next_cjk = next.text.chars().next().is_some_and(is_cjk);
        if !(prev_cjk || next_cjk) {
            self.text.push(' ');
        }
        self.text.push_str(&next.text);

        let next_left = i64::from(next.rect.x);
        let next_top = i64::from(next.rect.y);
        let next_right = next_left + i64::from(next.rect.width);
        let next_bottom = next_top + i64::from(next.rect.height);

        self.left = self.left.min(next_left);
        self.top = self.top.min(next_top);
        self.right = self.right.max(next_right);
        self.bottom = self.bottom.max(next_bottom);
        self.line_count = self.line_count.saturating_add(1);
        self.height_sum = self.height_sum.saturating_add(u64::from(next.rect.height));
    }

    fn into_text_block(self, extent: PixelExtent) -> Option<TextBlock> {
        let rect = RectPx::new(
            self.left as i32,
            self.top as i32,
            (self.right - self.left).max(0) as u32,
            (self.bottom - self.top).max(0) as u32,
        );
        let clamped = clamp_rect(rect, extent)?;
        Some(TextBlock::new(clamped, self.text))
    }
}

fn is_cjk(ch: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&ch)
}

fn clamp_rect(rect: RectPx, extent: PixelExtent) -> Option<RectPx> {
    if extent.width == 0 || extent.height == 0 || rect.width == 0 || rect.height == 0 {
        return None;
    }
    let ext_w = i64::from(extent.width);
    let ext_h = i64::from(extent.height);
    let left = i64::from(rect.x).clamp(0, ext_w);
    let top = i64::from(rect.y).clamp(0, ext_h);
    let right = (i64::from(rect.x) + i64::from(rect.width)).clamp(0, ext_w);
    let bottom = (i64::from(rect.y) + i64::from(rect.height)).clamp(0, ext_h);
    if right <= left || bottom <= top {
        return None;
    }
    Some(RectPx::new(
        left as i32,
        top as i32,
        (right - left) as u32,
        (bottom - top) as u32,
    ))
}

fn sort_reading_order(mut lines: Vec<NormalizedLine>) -> Vec<NormalizedLine> {
    if lines.len() <= 1 {
        return lines;
    }
    // Establish a strict total order by vertical center first so row clustering is deterministic
    // and never relies on a non-transitive comparator.
    lines.sort_by(|a, b| {
        a.center_y()
            .total_cmp(&b.center_y())
            .then_with(|| a.rect.x.cmp(&b.rect.x))
            .then_with(|| a.rect.y.cmp(&b.rect.y))
    });

    let mut rows: Vec<Vec<NormalizedLine>> = Vec::new();
    for line in lines {
        let same_row = rows.last().is_some_and(|row| {
            let anchor = &row[0];
            let min_h = f64::from(anchor.rect.height.min(line.rect.height));
            (anchor.center_y() - line.center_y()).abs() <= 0.5 * min_h
        });
        if same_row {
            if let Some(row) = rows.last_mut() {
                row.push(line);
            }
        } else {
            rows.push(vec![line]);
        }
    }

    let mut ordered = Vec::new();
    for mut row in rows {
        row.sort_by(|a, b| {
            a.rect
                .x
                .cmp(&b.rect.x)
                .then_with(|| a.rect.y.cmp(&b.rect.y))
        });
        ordered.extend(row);
    }
    ordered
}

/// Groups raw OCR lines into paragraph-level [`TextBlock`]s in reading order.
pub fn group_ocr_lines(lines: Vec<(RectPx, String)>, extent: PixelExtent) -> Vec<TextBlock> {
    let normalized: Vec<NormalizedLine> = lines
        .into_iter()
        .filter_map(|(rect, text)| {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return None;
            }
            let rect = clamp_rect(rect, extent)?;
            Some(NormalizedLine {
                rect,
                text: trimmed.to_owned(),
            })
        })
        .collect();

    let ordered = sort_reading_order(normalized);
    let mut blocks: Vec<BlockAccumulator> = Vec::new();

    for line in ordered {
        if let Some(current) = blocks.last_mut()
            && current.can_merge(&line)
        {
            current.merge(line);
        } else {
            blocks.push(BlockAccumulator::from_line(line));
        }
    }

    blocks
        .into_iter()
        .filter_map(|acc| acc.into_text_block(extent))
        .collect()
}

/// Samples a 2px perimeter ring around `rect` to estimate background fill and contrasting ink.
pub fn sample_block_colors(rgba8: &[u8], extent: PixelExtent, rect: RectPx) -> ([u8; 4], [u8; 4]) {
    let default_colors = ([255, 255, 255, OVERLAY_BG_ALPHA], DARK_INK_RGBA);
    let Some(area) = extent.checked_area() else {
        return default_colors;
    };
    let Some(expected_len) = area.checked_mul(4) else {
        return default_colors;
    };
    if rgba8.len() < expected_len {
        return default_colors;
    }
    let Some(clamped) = clamp_rect(rect, extent) else {
        return default_colors;
    };

    let ext_w = i64::from(extent.width);
    let ext_h = i64::from(extent.height);
    let x0 = i64::from(clamped.x);
    let y0 = i64::from(clamped.y);
    let x1 = x0 + i64::from(clamped.width);
    let y1 = y0 + i64::from(clamped.height);

    let ox0 = (x0 - 2).max(0);
    let oy0 = (y0 - 2).max(0);
    let ox1 = (x1 + 2).min(ext_w);
    let oy1 = (y1 + 2).min(ext_h);

    let row_stride = extent.width as usize * 4;
    let mut rs = Vec::new();
    let mut gs = Vec::new();
    let mut bs = Vec::new();

    let push_pixel = |x: i64, y: i64, rs: &mut Vec<u8>, gs: &mut Vec<u8>, bs: &mut Vec<u8>| {
        let idx = (y as usize) * row_stride + (x as usize) * 4;
        rs.push(rgba8[idx]);
        gs.push(rgba8[idx + 1]);
        bs.push(rgba8[idx + 2]);
    };

    // Sample the 2px ring just outside `clamped`.
    for y in oy0..y0 {
        for x in ox0..ox1 {
            push_pixel(x, y, &mut rs, &mut gs, &mut bs);
        }
    }
    for y in y1..oy1 {
        for x in ox0..ox1 {
            push_pixel(x, y, &mut rs, &mut gs, &mut bs);
        }
    }
    for y in y0..y1 {
        for x in ox0..x0 {
            push_pixel(x, y, &mut rs, &mut gs, &mut bs);
        }
        for x in x1..ox1 {
            push_pixel(x, y, &mut rs, &mut gs, &mut bs);
        }
    }

    // Fall back to `rect`'s own border pixels when `rect` fills the entire extent.
    if rs.is_empty() {
        for x in x0..x1 {
            push_pixel(x, y0, &mut rs, &mut gs, &mut bs);
        }
        if y1 - 1 > y0 {
            for x in x0..x1 {
                push_pixel(x, y1 - 1, &mut rs, &mut gs, &mut bs);
            }
        }
        for y in (y0 + 1)..(y1 - 1) {
            push_pixel(x0, y, &mut rs, &mut gs, &mut bs);
            if x1 - 1 > x0 {
                push_pixel(x1 - 1, y, &mut rs, &mut gs, &mut bs);
            }
        }
    }

    if rs.is_empty() {
        return default_colors;
    }

    let med_r = median_u8(&mut rs);
    let med_g = median_u8(&mut gs);
    let med_b = median_u8(&mut bs);
    let bg_rgba = [med_r, med_g, med_b, OVERLAY_BG_ALPHA];
    let luma = 0.299 * f64::from(med_r) + 0.587 * f64::from(med_g) + 0.114 * f64::from(med_b);
    let fg_rgba = if luma >= LIGHT_BG_LUMA_THRESHOLD {
        DARK_INK_RGBA
    } else {
        LIGHT_INK_RGBA
    };
    (bg_rgba, fg_rgba)
}

fn median_u8(values: &mut [u8]) -> u8 {
    values.sort_unstable();
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        values[mid]
    } else {
        ((u16::from(values[mid - 1]) + u16::from(values[mid])) / 2) as u8
    }
}

/// Groups OCR lines into paragraph blocks and samples each block's background and ink colors.
pub fn prepare_text_blocks(
    lines: Vec<(RectPx, String)>,
    rgba8: &[u8],
    extent: PixelExtent,
) -> Vec<TextBlock> {
    let mut blocks = group_ocr_lines(lines, extent);
    for block in &mut blocks {
        let (bg, fg) = sample_block_colors(rgba8, extent, block.rect);
        block.bg_rgba = bg;
        block.fg_rgba = fg;
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled_rgba(extent: PixelExtent, color: [u8; 4]) -> Vec<u8> {
        let pixels = extent.width as usize * extent.height as usize;
        let mut buf = Vec::with_capacity(pixels * 4);
        for _ in 0..pixels {
            buf.extend_from_slice(&color);
        }
        buf
    }

    fn set_px(buf: &mut [u8], extent: PixelExtent, x: u32, y: u32, color: [u8; 4]) {
        let idx = (y as usize * extent.width as usize + x as usize) * 4;
        buf[idx..idx + 4].copy_from_slice(&color);
    }

    #[test]
    fn multiline_english_paragraph_merges_with_space() {
        let extent = PixelExtent::new(400, 200);
        let lines = vec![
            (
                RectPx::new(20, 44, 180, 18),
                "second line of text".to_owned(),
            ),
            (
                RectPx::new(20, 20, 220, 18),
                "  First line here  ".to_owned(),
            ),
            (RectPx::new(20, 68, 120, 18), "third line.".to_owned()),
            (RectPx::new(0, 0, 50, 10), "   ".to_owned()),
        ];

        let blocks = group_ocr_lines(lines, extent);
        assert_eq!(blocks.len(), 1);
        assert_eq!(
            blocks[0].source,
            "First line here second line of text third line."
        );
        assert_eq!(blocks[0].rect, RectPx::new(20, 20, 220, 66));
    }

    #[test]
    fn multiline_cjk_paragraph_merges_without_spaces() {
        let extent = PixelExtent::new(300, 200);
        let lines = vec![
            (RectPx::new(16, 10, 160, 20), "这是第一行文字".to_owned()),
            (RectPx::new(16, 36, 140, 20), "紧接着第二行".to_owned()),
        ];

        let blocks = group_ocr_lines(lines, extent);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].source, "这是第一行文字紧接着第二行");
    }

    #[test]
    fn side_by_side_ui_buttons_stay_separate() {
        let extent = PixelExtent::new(400, 120);
        let lines = vec![
            (RectPx::new(180, 22, 80, 22), "Cancel".to_owned()),
            (RectPx::new(20, 20, 80, 22), "Confirm".to_owned()),
        ];

        let blocks = group_ocr_lines(lines, extent);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].source, "Confirm");
        assert_eq!(blocks[1].source, "Cancel");
    }

    #[test]
    fn paragraphs_with_large_vertical_gap_stay_separate() {
        let extent = PixelExtent::new(400, 300);
        let lines = vec![
            (
                RectPx::new(20, 20, 200, 18),
                "Paragraph one line one".to_owned(),
            ),
            (
                RectPx::new(20, 44, 190, 18),
                "Paragraph one line two".to_owned(),
            ),
            (
                RectPx::new(20, 110, 210, 18),
                "Paragraph two starts".to_owned(),
            ),
        ];

        let blocks = group_ocr_lines(lines, extent);
        assert_eq!(blocks.len(), 2);
        assert_eq!(
            blocks[0].source,
            "Paragraph one line one Paragraph one line two"
        );
        assert_eq!(blocks[1].source, "Paragraph two starts");
    }

    #[test]
    fn sample_block_colors_handles_dark_and_light_ui_with_outliers() {
        let extent = PixelExtent::new(80, 60);
        let rect = RectPx::new(16, 16, 40, 20);

        let mut dark = filled_rgba(extent, [28, 32, 38, 255]);
        // Inject bright outlier pixels along the perimeter ring.
        set_px(&mut dark, extent, 15, 16, [255, 255, 255, 255]);
        set_px(&mut dark, extent, 16, 15, [250, 10, 10, 255]);
        set_px(&mut dark, extent, 56, 36, [240, 240, 240, 255]);
        let (dark_bg, dark_fg) = sample_block_colors(&dark, extent, rect);
        assert_eq!(dark_bg, [28, 32, 38, 248]);
        assert_eq!(dark_fg, [245, 247, 250, 255]);

        let mut light = filled_rgba(extent, [242, 244, 248, 255]);
        // Inject dark outlier pixels along the perimeter ring.
        set_px(&mut light, extent, 15, 16, [0, 0, 0, 255]);
        set_px(&mut light, extent, 16, 15, [10, 10, 10, 255]);
        set_px(&mut light, extent, 56, 36, [5, 5, 5, 255]);
        let (light_bg, light_fg) = sample_block_colors(&light, extent, rect);
        assert_eq!(light_bg, [242, 244, 248, 248]);
        assert_eq!(light_fg, [20, 24, 28, 255]);
    }

    #[test]
    fn sample_block_colors_falls_back_to_own_border_when_rect_fills_extent() {
        let extent = PixelExtent::new(20, 12);
        let buf = filled_rgba(extent, [30, 40, 50, 255]);
        let (bg, fg) = sample_block_colors(&buf, extent, RectPx::new(0, 0, 20, 12));
        assert_eq!(bg, [30, 40, 50, 248]);
        assert_eq!(fg, [245, 247, 250, 255]);
    }

    #[test]
    fn prepare_text_blocks_groups_and_populates_colors() {
        let extent = PixelExtent::new(160, 80);
        let buf = filled_rgba(extent, [24, 28, 36, 255]);
        let lines = vec![
            (RectPx::new(12, 12, 100, 16), "Hello".to_owned()),
            (RectPx::new(12, 32, 90, 16), "world".to_owned()),
        ];

        let blocks = prepare_text_blocks(lines, &buf, extent);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].source, "Hello world");
        assert_eq!(blocks[0].bg_rgba, [24, 28, 36, 248]);
        assert_eq!(blocks[0].fg_rgba, [245, 247, 250, 255]);
    }
}
