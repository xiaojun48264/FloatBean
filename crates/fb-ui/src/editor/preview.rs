//! Fullscreen 1:1 screenshot canvas, PixPin custom selection with loupe, zero-latency live
//! vector annotations, inline text input, and in-place translated text overlays.

use super::language_card::has_language_drawer;
use super::*;
use rune::{LineCap, LineJoin, Path, Shape, StrokeStyle, canvas};

pub(super) fn shift_rect(r: RectPx, dx: i32, dy: i32, size: (u32, u32)) -> RectPx {
    RectPx::new(
        (r.x + dx).clamp(0, size.0.saturating_sub(r.width) as i32),
        (r.y + dy).clamp(0, size.1.saturating_sub(r.height) as i32),
        r.width,
        r.height,
    )
}

fn contains(r: RectPx, x: i32, y: i32) -> bool {
    x >= r.x && x < r.x + r.width as i32 && y >= r.y && y < r.y + r.height as i32
}

fn clamp_point(pt: (i32, i32), bounds: RectPx) -> (i32, i32) {
    let max_x = bounds.x + bounds.width.saturating_sub(1) as i32;
    let max_y = bounds.y + bounds.height.saturating_sub(1) as i32;
    (pt.0.clamp(bounds.x, max_x), pt.1.clamp(bounds.y, max_y))
}

fn rect_from_points(a: (i32, i32), b: (i32, i32)) -> RectPx {
    let x0 = a.0.min(b.0);
    let y0 = a.1.min(b.1);
    let x1 = a.0.max(b.0);
    let y1 = a.1.max(b.1);
    RectPx::new(
        x0,
        y0,
        u32::try_from(x1.saturating_sub(x0).saturating_add(1)).unwrap_or(1),
        u32::try_from(y1.saturating_sub(y0).saturating_add(1)).unwrap_or(1),
    )
}

pub(super) const GRIPS: [(i32, i32); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
];

/// Computed geometry of the preview canvas and active selection inside the overlay viewport.
#[derive(Debug, Clone, Copy)]
pub(super) struct CanvasLayout {
    pub viewport: (f32, f32),
    pub grid_x: f32,
    pub grid_y: f32,
    pub grid_w: f32,
    pub grid_h: f32,
    pub scale: f32,
    /// Active selection rectangle in viewport coordinates `[x, y, w, h]`.
    pub selection_rect: Option<[f32; 4]>,
}

pub(super) fn compute_layout(state: &EditorSnapshot, viewport: (f32, f32)) -> CanvasLayout {
    let vw = if viewport.0 > 1.0 { viewport.0 } else { 900.0 };
    let vh = if viewport.1 > 1.0 { viewport.1 } else { 680.0 };
    let (prev_w, prev_h) = state.preview_extent();
    let (src_w, _) = state.extent();

    if state.selecting {
        let scale = (vw / prev_w.max(1) as f32).min(vh / prev_h.max(1) as f32);
        let grid_w = prev_w as f32 * scale;
        let grid_h = prev_h as f32 * scale;
        let grid_x = ((vw - grid_w) * 0.5).max(0.0);
        let grid_y = ((vh - grid_h) * 0.5).max(0.0);
        let selection_rect = state.crop.map(|r| {
            [
                grid_x + r.x as f32 * scale,
                grid_y + r.y as f32 * scale,
                r.width as f32 * scale,
                r.height as f32 * scale,
            ]
        });
        return CanvasLayout {
            viewport: (vw, vh),
            grid_x,
            grid_y,
            grid_w,
            grid_h,
            scale,
            selection_rect,
        };
    }

    if state.display_extent.0 > 0 && state.display_extent.1 > 0 {
        let (dw, dh) = state.display_extent;
        let scale = (vw / dw as f32).min(vh / dh as f32);
        let screen_ox = ((vw - dw as f32 * scale) * 0.5).max(0.0);
        let screen_oy = ((vh - dh as f32 * scale) * 0.5).max(0.0);
        let grid_w = prev_w as f32 * scale;
        let grid_h = prev_h as f32 * scale;
        let extra_left = prev_w.saturating_sub(src_w) as f32 * 0.5 * scale;
        let raw_x = screen_ox + state.crop_origin.0 as f32 * scale - extra_left;
        let raw_y = screen_oy + state.crop_origin.1 as f32 * scale;
        let grid_x = raw_x.clamp(0.0, (vw - grid_w).max(0.0));
        let grid_y = raw_y.clamp(0.0, (vh - grid_h).max(0.0));
        let selection_rect = Some([grid_x, grid_y, grid_w, grid_h]);
        return CanvasLayout {
            viewport: (vw, vh),
            grid_x,
            grid_y,
            grid_w,
            grid_h,
            scale,
            selection_rect,
        };
    }

    let reserve_h = if has_language_drawer(state) {
        268.0
    } else if !state.overlay_blocks.is_empty() || state.translation().is_some() || state.recognizing
    {
        164.0
    } else {
        118.0
    };
    let max_w = (vw - 48.0).max(120.0);
    let max_h = (vh - reserve_h).max(120.0);
    let scale = (max_w / prev_w.max(1) as f32).min(max_h / prev_h.max(1) as f32);
    let grid_w = prev_w as f32 * scale;
    let grid_h = prev_h as f32 * scale;
    let grid_x = ((vw - grid_w) * 0.5).max(12.0);
    let top_pad = if has_language_drawer(state) {
        22.0
    } else {
        ((vh - reserve_h + 24.0 - grid_h) * 0.5).max(20.0)
    };
    let grid_y = top_pad.min((vh - grid_h - 64.0).max(12.0));
    CanvasLayout {
        viewport: (vw, vh),
        grid_x,
        grid_y,
        grid_w,
        grid_h,
        scale,
        selection_rect: Some([grid_x, grid_y, grid_w, grid_h]),
    }
}

fn estimate_overlay_font_size(text_val: &str, box_w: f32, box_h: f32, raw_line_h: f32) -> f32 {
    let inner_w = (box_w - 8.0).max(20.0);
    let inner_h = (box_h - 4.0).max(14.0);
    let start = (raw_line_h * 0.66).clamp(11.0, 22.0);
    let mut size = start;
    while size >= 10.5 {
        let avg_char_w = text_val
            .chars()
            .map(|c| {
                if c.is_ascii() {
                    size * 0.56
                } else {
                    size * 1.02
                }
            })
            .sum::<f32>();
        let lines = (avg_char_w / inner_w).ceil().max(1.0);
        let needed_h = lines * (size * 1.28);
        if needed_h <= inner_h + 2.0 {
            return size;
        }
        size -= 1.0;
    }
    10.0
}

fn build_loupe_pixels(state: &EditorSnapshot, cx: i32, cy: i32) -> rune::Pixels {
    const COLS: usize = 15;
    const ROWS: usize = 9;
    const CELL: usize = 9;
    const W: usize = COLS * CELL;
    const H: usize = ROWS * CELL;
    let mut buf = vec![0u8; W * H * 4];
    let half_c = (COLS / 2) as i32;
    let half_r = (ROWS / 2) as i32;

    for gy in 0..ROWS {
        for gx in 0..COLS {
            let sx = cx + gx as i32 - half_c;
            let sy = cy + gy as i32 - half_r;
            let rgb = state.sample_rgb(sx, sy).unwrap_or([18, 20, 24]);
            let px_rgba = [rgb[0], rgb[1], rgb[2], 255];
            let is_center = gx == COLS / 2 && gy == ROWS / 2;
            for dy in 0..CELL {
                for dx in 0..CELL {
                    let x = gx * CELL + dx;
                    let y = gy * CELL + dy;
                    let dst = (y * W + x) * 4;
                    let mut color = px_rgba;
                    if dx == 0 || dy == 0 {
                        color = [
                            (u16::from(rgb[0]) * 3 / 4) as u8,
                            (u16::from(rgb[1]) * 3 / 4) as u8,
                            (u16::from(rgb[2]) * 3 / 4) as u8,
                            255,
                        ];
                    }
                    if is_center && (dx == 0 || dy == 0 || dx == CELL - 1 || dy == CELL - 1) {
                        color = [152, 246, 161, 255];
                    }
                    buf[dst..dst + 4].copy_from_slice(&color);
                }
            }
        }
    }
    rune::Pixels::from_rgba(W as u32, H as u32, buf)
}

pub(super) fn magnifier_loupe(state: &EditorSnapshot, layout: CanvasLayout) -> El {
    if !state.selecting || state.preview_pixels().is_empty() || state.drawing_annotation {
        return el();
    }
    let Some((px, py)) = state.pointer_px else {
        return el();
    };
    if state.crop.is_some() && !state.dragging_selection {
        return el();
    }
    let (vw, vh) = layout.viewport;
    let cursor_x = layout.grid_x + px as f32 * layout.scale;
    let cursor_y = layout.grid_y + py as f32 * layout.scale;

    let loupe_w = 151.0;
    let loupe_h = 136.0;
    let mut lx = cursor_x + 18.0;
    let mut ly = cursor_y + 18.0;
    if lx + loupe_w > vw - 8.0 {
        lx = (cursor_x - loupe_w - 18.0).max(8.0);
    }
    if ly + loupe_h > vh - 8.0 {
        ly = (cursor_y - loupe_h - 18.0).max(8.0);
    }

    let rgb = state.sample_rgb(px, py).unwrap_or([0, 0, 0]);
    let hex = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
    let swatch = Color::srgba_u8(rgb[0], rgb[1], rgb[2], 255);
    let zoom_pixels = build_loupe_pixels(state, px, py);
    let footer_hint = if state.loupe_copied_hex.as_deref() == Some(hex.as_str()) {
        "已复制色值"
    } else {
        "按 C 复制色值"
    };

    col()
        .key("editor-loupe")
        .absolute(lx, ly)
        .size(loupe_w, loupe_h)
        .radius(10.0)
        .fill(theme::hud_surface().alpha(0.94))
        .border(1.0, Color::WHITE.alpha(0.18))
        .shadow(8.0, 22.0, Color::BLACK.alpha(0.48))
        .padding(7.0)
        .gap(5.0)
        .child(
            el().size(135.0, 81.0)
                .radius(5.0)
                .border(1.0, Color::WHITE.alpha(0.16))
                .pixels(&zoom_pixels),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .gap(5.0)
                .child(
                    el().size(11.0, 11.0)
                        .radius(3.0)
                        .fill(swatch)
                        .border(1.0, Color::WHITE.alpha(0.4)),
                )
                .child(theme::tnum_label(hex, 11.0, 600., Color::WHITE))
                .child(el().grow(1.))
                .child(theme::tnum_label(
                    format!("{px},{py}"),
                    10.5,
                    450.,
                    theme::hud_ink_secondary(),
                )),
        )
        .child(theme::label(
            footer_hint,
            10.0,
            450.,
            if state.loupe_copied_hex.is_some() {
                theme::hud_mint()
            } else {
                theme::hud_ink_secondary()
            },
        ))
}

const TEXT_CORNERS: [(i32, i32, Cursor); 4] = [
    (-1, -1, Cursor::ResizeNwse),
    (1, -1, Cursor::ResizeNesw),
    (1, 1, Cursor::ResizeNwse),
    (-1, 1, Cursor::ResizeNesw),
];

fn resize_rect_corner(
    origin: RectPx,
    dir: (i32, i32),
    delta: (i32, i32),
    bounds: RectPx,
    min_size: (u32, u32),
) -> RectPx {
    let (dir_x, dir_y) = dir;
    let (dx, dy) = delta;
    let (min_w, min_h) = min_size;
    let b_left = bounds.x;
    let b_top = bounds.y;
    let b_right = bounds.x.saturating_add(bounds.width as i32);
    let b_bottom = bounds.y.saturating_add(bounds.height as i32);
    let eff_min_w = min_w.min(bounds.width).max(1) as i32;
    let eff_min_h = min_h.min(bounds.height).max(1) as i32;
    let orig_right = origin.x.saturating_add(origin.width as i32);
    let orig_bottom = origin.y.saturating_add(origin.height as i32);
    let (left, right) = if dir_x < 0 {
        let max_left = orig_right.saturating_sub(eff_min_w).max(b_left);
        ((origin.x + dx).clamp(b_left, max_left), orig_right)
    } else {
        let min_right = origin.x.saturating_add(eff_min_w).min(b_right);
        (origin.x, (orig_right + dx).clamp(min_right, b_right))
    };
    let (top, bottom) = if dir_y < 0 {
        let max_top = orig_bottom.saturating_sub(eff_min_h).max(b_top);
        ((origin.y + dy).clamp(b_top, max_top), orig_bottom)
    } else {
        let min_bottom = origin.y.saturating_add(eff_min_h).min(b_bottom);
        (origin.y, (orig_bottom + dy).clamp(min_bottom, b_bottom))
    };
    RectPx::new(
        left,
        top,
        u32::try_from(right.saturating_sub(left))
            .unwrap_or(1)
            .max(1),
        u32::try_from(bottom.saturating_sub(top))
            .unwrap_or(1)
            .max(1),
    )
}

fn dashed_box_outline(key: String, w: f32, h: f32) -> El {
    let bw = w.max(4.0);
    let bh = h.max(4.0);
    let stroke_style = StrokeStyle::new()
        .with_cap(LineCap::Butt)
        .with_join(LineJoin::Miter)
        .with_dash_array([4.5, 3.5]);
    let outline = Shape::new()
        .stroke_styled(
            [
                [0.75, 0.75],
                [bw - 0.75, 0.75],
                [bw - 0.75, bh - 0.75],
                [0.75, bh - 0.75],
            ],
            true,
            1.25,
            stroke_style,
            Color::srgba_u8(188, 188, 188, 228),
        )
        .view_box(bw, bh);
    canvas(outline).key(key).absolute(0.0, 0.0).size(bw, bh)
}

fn preview_exterior_rgb(state: &EditorSnapshot, rect: RectPx) -> [u8; 3] {
    let mut rs = Vec::new();
    let mut gs = Vec::new();
    let mut bs = Vec::new();
    let (src_w, src_h) = state.extent();
    let inset_px = (state.preview_extent().0.saturating_sub(src_w) / 2) as i32;
    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = rect.x.saturating_add(rect.width as i32);
    let y1 = rect.y.saturating_add(rect.height as i32);
    let mut push = |sx: i32, sy: i32| {
        if sx < 0 || sy < 0 || sx as u32 >= src_w || sy as u32 >= src_h {
            return;
        }
        if let Some([r, g, b]) = state.sample_rgb(sx.saturating_add(inset_px), sy) {
            rs.push(r);
            gs.push(g);
            bs.push(b);
        }
    };
    for ring in 1..=2 {
        for sx in (x0 - ring)..=(x1 - 1 + ring) {
            push(sx, y0 - ring);
            push(sx, y1 - 1 + ring);
        }
        for sy in y0..y1 {
            push(x0 - ring, sy);
            push(x1 - 1 + ring, sy);
        }
    }
    if rs.is_empty() {
        return [18, 20, 24];
    }
    rs.sort_unstable();
    gs.sort_unstable();
    bs.sort_unstable();
    let mid = rs.len() / 2;
    [rs[mid], gs[mid], bs[mid]]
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
    let len = dx.hypot(dy);
    if !len.is_finite() || len < 1e-3 {
        return None;
    }
    let ux = dx / len;
    let uy = dy / len;
    let nx = -uy;
    let ny = ux;
    let head_len = (len * 0.22).clamp(head_min_px, head_max_px).min(len * 0.52);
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

fn render_live_annotation(
    mark: &LiveAnnotation,
    inset_x: f32,
    scale: f32,
    display_scale_percent: u32,
    grid_w: f32,
    grid_h: f32,
    key: String,
) -> El {
    let dpi = (display_scale_percent.max(100) as f32 / 100.0).clamp(1.0, 4.0);
    let color_of = |c: fb_core::AnnotationColor| Color::srgba_u8(c.red, c.green, c.blue, 255);
    match mark {
        LiveAnnotation::Rectangle { rect: r, style } => {
            let m = style.thickness.metrics(display_scale_percent);
            let x = inset_x + r.x as f32 * scale;
            let y = r.y as f32 * scale;
            let w = (r.width as f32 * scale).max(2.0);
            let h = (r.height as f32 * scale).max(2.0);
            el().key(key)
                .absolute(x, y)
                .size(w, h)
                .border((m.rect_border_px * scale).max(1.5), color_of(style.color))
        }
        LiveAnnotation::Occlusion {
            rect: r,
            mode,
            preview_rgb,
        } => {
            let x = inset_x + r.x as f32 * scale;
            let y = r.y as f32 * scale;
            let w = (r.width as f32 * scale).max(2.0);
            let h = (r.height as f32 * scale).max(2.0);
            match mode {
                fb_core::RedactionMode::BackgroundFill => {
                    let [cr, cg, cb] = *preview_rgb;
                    el().key(key)
                        .absolute(x, y)
                        .size(w, h)
                        .fill(Color::srgba_u8(cr, cg, cb, 255))
                        .border(1.0, Color::WHITE.alpha(0.28))
                }
                fb_core::RedactionMode::RandomNoise => {
                    // Render an opaque deterministic noise preview pattern while dragging.
                    let cols = ((w / 6.0).ceil() as usize).clamp(1, 32);
                    let rows = ((h / 6.0).ceil() as usize).clamp(1, 32);
                    let mut buf = vec![0u8; cols * rows * 4];
                    for ry in 0..rows {
                        for rx in 0..cols {
                            let mut z = (rx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                                ^ (ry as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9)
                                ^ 0xA076_1D64_78BD_642F;
                            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                            z ^= z >> 27;
                            let shade = 40u8.wrapping_add(((z & 0xFF) as u16 * 170 / 255) as u8);
                            let idx = (ry * cols + rx) * 4;
                            buf[idx..idx + 4].copy_from_slice(&[shade, shade, shade, 255]);
                        }
                    }
                    let pixels = rune::Pixels::from_rgba(cols as u32, rows as u32, buf);
                    el().key(key)
                        .absolute(x, y)
                        .size(w, h)
                        .pixels(&pixels)
                        .border(1.0, Color::WHITE.alpha(0.24))
                }
            }
        }
        LiveAnnotation::Arrow { start, end, style } => {
            let m = style.thickness.metrics(display_scale_percent);
            let Some(poly) = tapered_arrow_polygon(
                start.0 as f32,
                start.1 as f32,
                end.0 as f32,
                end.1 as f32,
                dpi * m.arrow_scale,
                m.head_min_px,
                m.head_max_px,
            ) else {
                return el();
            };
            let pts: Vec<[f32; 2]> = poly
                .into_iter()
                .map(|[px, py]| [inset_x + px * scale, py * scale])
                .collect();
            let shape = Shape::new().fill(pts, color_of(style.color));
            canvas(shape.view_box(grid_w.max(1.0), grid_h.max(1.0)))
                .key(key)
                .absolute(0.0, 0.0)
                .size(grid_w, grid_h)
        }
        LiveAnnotation::Brush { points, style } => {
            if points.is_empty() {
                return el();
            }
            let m = style.thickness.metrics(display_scale_percent);
            let stroke_vp = (m.stroke_px * scale).max(1.5);
            let ink = color_of(style.color);
            let shape = if points.len() == 1 {
                let p = [
                    inset_x + points[0].0 as f32 * scale,
                    points[0].1 as f32 * scale,
                ];
                Shape::new().line(p, [p[0] + 0.1, p[1]], stroke_vp, LineCap::Round, ink)
            } else {
                let mut path = Path::new().move_to([
                    inset_x + points[0].0 as f32 * scale,
                    points[0].1 as f32 * scale,
                ]);
                for pt in &points[1..] {
                    path = path.line_to([inset_x + pt.0 as f32 * scale, pt.1 as f32 * scale]);
                }
                Shape::new().stroke_path(&path, stroke_vp, LineCap::Round, ink)
            };
            canvas(shape.view_box(grid_w.max(1.0), grid_h.max(1.0)))
                .key(key)
                .absolute(0.0, 0.0)
                .size(grid_w, grid_h)
        }
        LiveAnnotation::Text {
            rect,
            text: value,
            style,
        } => {
            let m = style.thickness.metrics(display_scale_percent);
            let x = inset_x + rect.x as f32 * scale;
            let y = rect.y as f32 * scale;
            let w = (rect.width as f32 * scale).max(24.0);
            let h = (rect.height as f32 * scale).max(20.0);
            let font_vp = (m.font_px * scale).clamp(11.0, 72.0);
            el().key(key)
                .absolute(x, y)
                .size(w, h)
                .padding((6.0 * dpi * scale).max(2.0))
                .child(
                    text(value)
                        .font(TextStyle::new(font_vp, 500.))
                        .color(color_of(style.color))
                        .wrap()
                        .w_full(),
                )
        }
    }
}

fn commit_live_annotation(s: &mut EditorOverlayState, draft: LiveAnnotation) {
    s.pending_live_marks.push((s.revision(), draft.clone()));
    if s.selecting {
        let Some(crop) = s.crop else {
            return;
        };
        let to_local_pt = |p: (i32, i32)| {
            (
                p.0.saturating_sub(crop.x)
                    .clamp(0, crop.width.saturating_sub(1) as i32),
                p.1.saturating_sub(crop.y)
                    .clamp(0, crop.height.saturating_sub(1) as i32),
            )
        };
        let to_local_rect = |r: RectPx| {
            let lx = r.x.saturating_sub(crop.x).max(0);
            let ly = r.y.saturating_sub(crop.y).max(0);
            let lw = r.width.min(crop.width.saturating_sub(lx as u32));
            let lh = r.height.min(crop.height.saturating_sub(ly as u32));
            RectPx::new(lx, ly, lw, lh)
        };
        let next = match draft {
            LiveAnnotation::Rectangle { rect: r, .. } => {
                let lr = to_local_rect(r);
                if lr.width == 0 || lr.height == 0 {
                    return;
                }
                PostSelectAction::ApplyAnnotation {
                    tool: EditorTool::Rectangle,
                    rect: lr,
                }
            }
            LiveAnnotation::Occlusion { rect: r, .. } => {
                let lr = to_local_rect(r);
                if lr.width == 0 || lr.height == 0 {
                    return;
                }
                PostSelectAction::ApplyAnnotation {
                    tool: EditorTool::Occlusion,
                    rect: lr,
                }
            }
            LiveAnnotation::Arrow { start, end, .. } => PostSelectAction::ApplyDirectedArrow {
                start: to_local_pt(start),
                end: to_local_pt(end),
            },
            LiveAnnotation::Brush { points, .. } => {
                let local_pts: Vec<_> = points.into_iter().map(to_local_pt).collect();
                if local_pts.is_empty() {
                    return;
                }
                PostSelectAction::ApplyBrushStroke { points: local_pts }
            }
            LiveAnnotation::Text { rect, text, .. } => PostSelectAction::AddText {
                rect: to_local_rect(rect),
                text,
            },
        };
        s.queue(EditorCommand::CommitSelection { rect: crop, next });
        return;
    }

    match draft {
        LiveAnnotation::Rectangle { rect, .. } => {
            if rect.width > 0 && rect.height > 0 {
                s.queue(EditorCommand::ApplyAnnotation {
                    tool: EditorTool::Rectangle,
                    rect,
                });
            }
        }
        LiveAnnotation::Occlusion { rect, .. } => {
            if rect.width > 0 && rect.height > 0 {
                s.queue(EditorCommand::ApplyAnnotation {
                    tool: EditorTool::Occlusion,
                    rect,
                });
            }
        }
        LiveAnnotation::Arrow { start, end, .. } => {
            s.queue(EditorCommand::ApplyDirectedArrow { start, end });
        }
        LiveAnnotation::Brush { points, .. } => {
            if !points.is_empty() {
                s.queue(EditorCommand::ApplyBrushStroke { points });
            }
        }
        LiveAnnotation::Text { rect, text, .. } => {
            s.queue(EditorCommand::AddText { rect, text });
        }
    }
}

pub(super) fn preview_grid(state: &EditorSnapshot, layout: CanvasLayout) -> El {
    let (width, height) = state.preview_extent();
    let source = state.extent();
    let scale = layout.scale;
    let inset_px = (width.saturating_sub(source.0) / 2) as i32;
    let inset_x = inset_px as f32 * scale;
    let valid_text = state.text_valid.load(Ordering::Acquire);
    let cursor = if state.selecting {
        if state.crop.is_some() && state.tool() == EditorTool::Text {
            Cursor::Text
        } else {
            Cursor::Crosshair
        }
    } else if state.tool() == EditorTool::Select {
        Cursor::Default
    } else if state.tool() == EditorTool::Text {
        Cursor::Text
    } else {
        Cursor::Crosshair
    };

    let mut grid = el()
        .key("editor-pixel-grid")
        .absolute(layout.grid_x, layout.grid_y)
        .size(layout.grid_w, layout.grid_h);
    // While selecting with a live fullscreen capture, `editor-frozen-backdrop` already renders
    // the frozen desktop directly behind `editor-pixel-grid` so we avoid drawing the full-screen
    // texture twice or swapping it out on the first stroke.
    if !state.selecting || state.display_extent.0 == 0 {
        grid = grid.pixels(&state.preview_image);
    }
    grid = grid
        .cursor(cursor)
        .hit()
        .on_pointer_move_local(move |s: &mut EditorOverlayState, ev, _: &mut Tx| {
            if s.has_modal()
                || !s.selecting
                || !s.screenshot_available()
                || ev.w <= 0.0
                || ev.h <= 0.0
            {
                return;
            }
            let px = ((ev.x / ev.w) * width as f32)
                .floor()
                .clamp(0.0, width.saturating_sub(1) as f32) as i32;
            let py = ((ev.y / ev.h) * height as f32)
                .floor()
                .clamp(0.0, height.saturating_sub(1) as f32) as i32;
            s.pointer_px = Some((px, py));
            s.cursor = (px, py);
        })
        .on_secondary_press(|s: &mut EditorOverlayState, _, _: &mut Tx| {
            if !s.screenshot_available() {
                return;
            }
            if s.discard_prompt.is_some() {
                s.discard_prompt = None;
                return;
            }
            if s.replace_prompt.is_some() {
                s.replace_prompt = None;
                s.set_status("已取消保存，图片仍在");
                return;
            }
            if s.draft_rect.is_some() {
                s.finish_text(false);
                return;
            }
            if s.selecting {
                if s.crop.take().is_some() {
                    s.selection = RectPx::new(0, 0, 0, 0);
                    s.dragging_selection = false;
                    s.drawing_annotation = false;
                    s.live_draft = None;
                    s.set_tool(EditorTool::Select);
                    s.set_status("已取消选区，单击截全屏或重新拖拽框选");
                } else {
                    s.request_cancel();
                }
            } else {
                s.request_cancel();
            }
        })
        .on_double_press(|s: &mut EditorOverlayState, tx: &mut Tx| {
            if !s.screenshot_available() || s.has_modal() || s.draft_rect.is_some() {
                return;
            }
            if s.selecting {
                if s.tool() == EditorTool::Select
                    && let Some(rect) = s.crop
                {
                    s.queue(EditorCommand::CommitSelection {
                        rect,
                        next: PostSelectAction::CopyPng,
                    });
                }
            } else if s.tool() == EditorTool::Select {
                perform(s, EditorCommand::CopyPng, tx);
            }
        })
        .on_drag(move |s: &mut EditorOverlayState, drag, tx: &mut Tx| {
            if !s.screenshot_available() || s.has_modal() {
                return;
            }
            if s.dismissed_draft_on_down {
                if drag.cancelled() || matches!(drag.phase, rune::Phase::Up) {
                    s.dismissed_draft_on_down = false;
                }
                return;
            }
            if s.draft_rect.is_some() {
                if matches!(drag.phase, rune::Phase::Down) {
                    tx.instant();
                    let has_text = !s.draft.text.trim().is_empty();
                    s.finish_text(has_text);
                    s.dismissed_draft_on_down = true;
                }
                return;
            }
            if s.drawing_annotation || matches!(drag.phase, rune::Phase::Down) {
                // Snap live annotation mount, pending handoff, selection highlight, and inline
                // text box creation so nothing fades in from opacity 0 on press or release.
                tx.instant();
            }
            if drag.cancelled() {
                s.dragging_selection = false;
                s.drawing_annotation = false;
                s.live_draft = None;
                if let Some((old, _, _)) = s.grab.take() {
                    s.crop = Some(old);
                    s.selection = old;
                }
                return;
            }
            let sx = drag.w / width.max(1) as f32;
            let sy = drag.h / height.max(1) as f32;
            if sx <= 0.0 || sy <= 0.0 {
                return;
            }
            let to_src = |lx: f32, ly: f32| {
                (
                    ((lx / sx).floor() as i32 - inset_px)
                        .clamp(0, source.0.saturating_sub(1) as i32),
                    (ly / sy)
                        .floor()
                        .clamp(0.0, source.1.saturating_sub(1) as f32) as i32,
                )
            };
            let start_pt = to_src(drag.start_x, drag.start_y);
            let cur_pt = to_src(drag.x, drag.y);
            if s.selecting {
                let px = (drag.x / sx)
                    .floor()
                    .clamp(0.0, width.saturating_sub(1) as f32) as i32;
                let py = (drag.y / sy)
                    .floor()
                    .clamp(0.0, height.saturating_sub(1) as f32) as i32;
                s.pointer_px = Some((px, py));
                s.cursor = (px, py);
            }
            let (dx, dy) = ((drag.dx / sx).round() as i32, (drag.dy / sy).round() as i32);

            if matches!(drag.phase, rune::Phase::Down) {
                s.grab = None;
                s.live_draft = None;
                s.drawing_annotation = false;
                s.down_had_crop = s.crop.is_some();

                if s.selecting {
                    if let Some(r) = s.crop {
                        let grip = GRIPS.into_iter().find(|&(a, b)| {
                            let gx = (r.x as f32 + r.width as f32 * (a + 1) as f32 / 2.0) * sx;
                            let gy = (r.y as f32 + r.height as f32 * (b + 1) as f32 / 2.0) * sy;
                            (drag.start_x - gx).abs() <= 8.0 && (drag.start_y - gy).abs() <= 8.0
                        });
                        if let Some((a, b)) = grip {
                            s.grab = Some((r, a, b));
                            s.dragging_selection = true;
                            return;
                        }
                        if contains(r, start_pt.0, start_pt.1) {
                            if s.tool() == EditorTool::Select {
                                s.grab = Some((r, 0, 0));
                                s.dragging_selection = true;
                                return;
                            }
                            // Drawing directly on top of the frozen selection with zero reload
                            if s.tool() == EditorTool::Text {
                                let dpi = (s.display_scale_percent.max(100) as f32 / 100.0)
                                    .clamp(1.0, 4.0);
                                let default_w = (120.0 * dpi).round() as u32;
                                let default_h = (48.0 * dpi).round() as u32;
                                let avail_w = r.width.saturating_sub((start_pt.0 - r.x) as u32);
                                let avail_h = r.height.saturating_sub((start_pt.1 - r.y) as u32);
                                let w = default_w.min(avail_w).max(24.min(avail_w).max(1));
                                let h = default_h.min(avail_h).max(24.min(avail_h).max(1));
                                s.start_text(RectPx::new(start_pt.0, start_pt.1, w, h), tx);
                                return;
                            }
                            s.drawing_annotation = true;
                            let p = clamp_point(start_pt, r);
                            let style = s.annotation_style();
                            let mode = s.redaction_mode();
                            let initial_rect = RectPx::new(p.0, p.1, 1, 1);
                            s.live_draft = Some(match s.tool() {
                                EditorTool::Rectangle => LiveAnnotation::Rectangle {
                                    rect: initial_rect,
                                    style,
                                },
                                EditorTool::Occlusion => {
                                    let preview_rgb =
                                        if mode == fb_core::RedactionMode::BackgroundFill {
                                            preview_exterior_rgb(s, initial_rect)
                                        } else {
                                            [18, 20, 24]
                                        };
                                    LiveAnnotation::Occlusion {
                                        rect: initial_rect,
                                        mode,
                                        preview_rgb,
                                    }
                                }
                                EditorTool::Arrow => LiveAnnotation::Arrow {
                                    start: p,
                                    end: p,
                                    style,
                                },
                                EditorTool::Brush => LiveAnnotation::Brush {
                                    points: vec![p],
                                    style,
                                },
                                EditorTool::Select | EditorTool::Text => unreachable!(),
                            });
                            return;
                        }
                    }
                    s.dragging_selection = true;
                    return;
                }

                // Editing mode (`selecting == false`)
                if s.tool() == EditorTool::Select {
                    s.selected_mark = s
                        .preview_annotations
                        .iter()
                        .rev()
                        .find(|m| contains(m.rect, start_pt.0, start_pt.1))
                        .map(|m| m.id);
                    if let Some(mark) = s
                        .preview_annotations
                        .iter()
                        .copied()
                        .find(|m| Some(m.id) == s.selected_mark)
                    {
                        s.selection = mark.rect;
                        s.pending_style_edit = None;
                        if s.annotation_style() != mark.style() {
                            s.set_annotation_style(mark.style());
                            s.queue(EditorCommand::SetAnnotationStyle(mark.style()));
                        }
                    } else {
                        s.pending_style_edit = None;
                    }
                    return;
                }
                if s.tool() == EditorTool::Text {
                    let dpi = (s.display_scale_percent.max(100) as f32 / 100.0).clamp(1.0, 4.0);
                    let default_w = (120.0 * dpi).round() as u32;
                    let default_h = (48.0 * dpi).round() as u32;
                    let avail_w = source.0.saturating_sub(start_pt.0 as u32);
                    let avail_h = source.1.saturating_sub(start_pt.1 as u32);
                    let w = default_w.min(avail_w).max(24.min(avail_w).max(1));
                    let h = default_h.min(avail_h).max(24.min(avail_h).max(1));
                    s.start_text(RectPx::new(start_pt.0, start_pt.1, w, h), tx);
                    return;
                }
                s.drawing_annotation = true;
                let style = s.annotation_style();
                let mode = s.redaction_mode();
                let initial_rect = RectPx::new(start_pt.0, start_pt.1, 1, 1);
                s.live_draft = Some(match s.tool() {
                    EditorTool::Rectangle => LiveAnnotation::Rectangle {
                        rect: initial_rect,
                        style,
                    },
                    EditorTool::Occlusion => {
                        let preview_rgb = if mode == fb_core::RedactionMode::BackgroundFill {
                            preview_exterior_rgb(s, initial_rect)
                        } else {
                            [18, 20, 24]
                        };
                        LiveAnnotation::Occlusion {
                            rect: initial_rect,
                            mode,
                            preview_rgb,
                        }
                    }
                    EditorTool::Arrow => LiveAnnotation::Arrow {
                        start: start_pt,
                        end: start_pt,
                        style,
                    },
                    EditorTool::Brush => LiveAnnotation::Brush {
                        points: vec![start_pt],
                        style,
                    },
                    EditorTool::Select | EditorTool::Text => unreachable!(),
                });
                return;
            }

            // Live annotation drawing (works identically in Selecting-with-tool and Editing)
            if s.drawing_annotation {
                let bounds = if s.selecting {
                    s.crop
                        .unwrap_or_else(|| RectPx::new(0, 0, source.0, source.1))
                } else {
                    RectPx::new(0, 0, source.0, source.1)
                };
                let clamped_cur = clamp_point(cur_pt, bounds);
                let mut drag_rect = PhysicalSelection::from_drag(
                    (drag.start_x, drag.start_y),
                    (drag.x, drag.y),
                    (width, height),
                    (drag.w, drag.h),
                )
                .rect();
                drag_rect.x -= inset_px;
                let left = drag_rect.x.clamp(bounds.x, bounds.x + bounds.width as i32);
                let top = drag_rect.y.clamp(bounds.y, bounds.y + bounds.height as i32);
                let right = (drag_rect.x + drag_rect.width as i32)
                    .clamp(bounds.x, bounds.x + bounds.width as i32);
                let bottom = (drag_rect.y + drag_rect.height as i32)
                    .clamp(bounds.y, bounds.y + bounds.height as i32);
                let clamped_rect = RectPx::new(
                    left,
                    top,
                    u32::try_from(right.saturating_sub(left)).unwrap_or(0),
                    u32::try_from(bottom.saturating_sub(top)).unwrap_or(0),
                );
                let next_rect = if clamped_rect.width > 0 && clamped_rect.height > 0 {
                    clamped_rect
                } else {
                    rect_from_points(clamp_point(start_pt, bounds), clamped_cur)
                };
                let next_occlusion_rgb = matches!(
                    s.live_draft.as_ref(),
                    Some(LiveAnnotation::Occlusion {
                        mode: fb_core::RedactionMode::BackgroundFill,
                        ..
                    })
                )
                .then(|| preview_exterior_rgb(s, next_rect));
                match s.live_draft.as_mut() {
                    Some(LiveAnnotation::Rectangle { rect: r, .. }) => {
                        *r = next_rect;
                    }
                    Some(LiveAnnotation::Occlusion {
                        rect: r,
                        preview_rgb,
                        ..
                    }) => {
                        *r = next_rect;
                        if let Some(rgb) = next_occlusion_rgb {
                            *preview_rgb = rgb;
                        }
                    }
                    Some(LiveAnnotation::Arrow { end, .. }) => {
                        *end = clamped_cur;
                    }
                    Some(LiveAnnotation::Brush { points, .. })
                        if points.last().is_none_or(|last| {
                            (last.0 - clamped_cur.0).abs() + (last.1 - clamped_cur.1).abs() >= 2
                        }) && points.len() < 1024 =>
                    {
                        points.push(clamped_cur);
                    }
                    _ => {}
                }
                if matches!(drag.phase, rune::Phase::Up) {
                    s.drawing_annotation = false;
                    if let Some(draft) = s.live_draft.take() {
                        let meaningful = match &draft {
                            LiveAnnotation::Rectangle { rect: r, .. }
                            | LiveAnnotation::Occlusion { rect: r, .. } => {
                                r.width > 0 && r.height > 0
                            }
                            LiveAnnotation::Arrow { start, end, .. } => start != end,
                            LiveAnnotation::Brush { points: pts, .. } => !pts.is_empty(),
                            LiveAnnotation::Text { text, .. } => !text.trim().is_empty(),
                        };
                        if meaningful {
                            commit_live_annotation(s, draft);
                        }
                    }
                }
                return;
            }

            if let Some((r, a, b)) = s.grab {
                let axis = |origin: i32, len: u32, step: i32, dir: i32, max: u32| {
                    let end = origin + len as i32;
                    let left = if dir < 0 {
                        (origin + step).clamp(0, end - 1)
                    } else {
                        origin
                    };
                    let right = if dir > 0 {
                        (end + step).clamp(origin + 1, max as i32)
                    } else {
                        end
                    };
                    (left, (right - left) as u32)
                };
                let (left, w) = axis(r.x, r.width, dx, a, source.0);
                let (top, h) = axis(r.y, r.height, dy, b, source.1);
                let rect = if a == 0 && b == 0 {
                    shift_rect(r, dx, dy, source)
                } else {
                    RectPx::new(left, top, w, h)
                };
                s.selection = rect;
                s.crop = Some(rect);
                if matches!(drag.phase, rune::Phase::Up) {
                    s.grab = None;
                    s.dragging_selection = false;
                }
                return;
            }

            if let Some(mark) = s
                .preview_annotations
                .iter()
                .copied()
                .find(|m| Some(m.id) == s.selected_mark)
                && s.tool() == EditorTool::Select
            {
                let rect = shift_rect(mark.rect, dx, dy, source);
                s.selection = rect;
                s.set_status("已选中标注，拖动移动，按 Delete 删除");
                if matches!(drag.phase, rune::Phase::Up) && rect != mark.rect {
                    s.queue(EditorCommand::MoveAnnotation(mark.id, rect.x, rect.y));
                }
                return;
            }

            let mut rect = PhysicalSelection::from_drag(
                (drag.start_x, drag.start_y),
                (drag.x, drag.y),
                (width, height),
                (drag.w, drag.h),
            )
            .rect();
            rect.x -= inset_px;
            if rect.x < 0
                || rect.y < 0
                || rect.x as u32 + rect.width > source.0
                || rect.y as u32 + rect.height > source.1
            {
                if matches!(drag.phase, rune::Phase::Up) {
                    s.dragging_selection = false;
                }
                return;
            }
            if s.selecting {
                let is_up = matches!(drag.phase, rune::Phase::Up);
                if is_up {
                    s.dragging_selection = false;
                    // Single click before any selection immediately selects the entire screen.
                    if !s.down_had_crop
                        && drag.dx.hypot(drag.dy) <= 4.0
                        && source.0 > 0
                        && source.1 > 0
                    {
                        let full = RectPx::new(0, 0, source.0, source.1);
                        s.apply_rect(full, tx);
                        s.set_status(format!(
                            "已选全屏 {} × {} px · Enter 复制，右键取消",
                            source.0, source.1
                        ));
                        if s.intent == CaptureIntent::Translate {
                            s.queue(EditorCommand::Select(full));
                        }
                        return;
                    }
                }
                if rect.width > 0 && rect.height > 0 {
                    s.apply_rect(rect, tx);
                    if is_up
                        && s.intent == CaptureIntent::Translate
                        && rect.width >= 4
                        && rect.height >= 4
                    {
                        s.queue(EditorCommand::Select(rect));
                    }
                }
            } else if matches!(drag.phase, rune::Phase::Up) {
                s.apply_rect(rect, tx);
            }
        });

    // Crosshair guides before a selection is drawn
    if state.selecting
        && state.crop.is_none()
        && let Some((px, py)) = state.pointer_px
    {
        let cx = px as f32 * scale;
        let cy = py as f32 * scale;
        let guide = theme::hud_mint().alpha(0.55);
        grid = grid
            .child(el().absolute(0.0, cy).size(layout.grid_w, 1.0).fill(guide))
            .child(el().absolute(cx, 0.0).size(1.0, layout.grid_h).fill(guide));
    }

    // Selected annotation highlight in editing mode (text annotations use the reference
    // dashed bounding box with 4 circular corner resize handles; other marks keep the mint frame).
    if !state.selecting
        && state.tool() == EditorTool::Select
        && let Some(mark) = state
            .preview_annotations
            .iter()
            .copied()
            .find(|m| Some(m.id) == state.selected_mark)
    {
        let r = state.selection;
        let x = inset_x + r.x as f32 * scale;
        let y = r.y as f32 * scale;
        let (w, h) = (
            (r.width as f32 * scale).max(16.0),
            (r.height as f32 * scale).max(16.0),
        );
        if mark.is_text() {
            let dpi = (state.display_scale_percent.max(100) as f32 / 100.0).clamp(1.0, 4.0);
            let min_w = (44.0 * dpi).round() as u32;
            let min_h = (28.0 * dpi).round() as u32;
            let bounds = RectPx::new(0, 0, source.0, source.1);
            grid = grid.child(
                el().key("selected-text-box")
                    .absolute(x, y)
                    .size(w, h)
                    .child(dashed_box_outline("selected-text-border".to_owned(), w, h)),
            );
            for (idx, (dir_x, dir_y, handle_cursor)) in TEXT_CORNERS.into_iter().enumerate() {
                let hx = if dir_x < 0 { x - 5.0 } else { x + w - 5.0 };
                let hy = if dir_y < 0 { y - 5.0 } else { y + h - 5.0 };
                let mark_id = mark.id();
                let mark_rect = mark.rect();
                grid = grid.child(
                    el().key(format!("selected-text-handle-{idx}"))
                        .absolute(hx, hy)
                        .size(10.0, 10.0)
                        .radius(5.0)
                        .fill(Color::WHITE)
                        .border(1.5, Color::srgba_u8(115, 115, 115, 240))
                        .shadow(1.0, 4.0, Color::BLACK.alpha(0.35))
                        .cursor(handle_cursor)
                        .hit()
                        .on_drag(move |s: &mut EditorOverlayState, drag, tx: &mut Tx| {
                            tx.instant();
                            if drag.cancelled() {
                                if let Some(origin) = s.text_resize_origin.take() {
                                    s.selection = origin;
                                }
                                return;
                            }
                            if matches!(drag.phase, rune::Phase::Down) {
                                s.text_resize_origin = Some(s.selection);
                                return;
                            }
                            let origin = s.text_resize_origin.unwrap_or(mark_rect);
                            let dx_px = (drag.dx / scale.max(1e-3)).round() as i32;
                            let dy_px = (drag.dy / scale.max(1e-3)).round() as i32;
                            let next = resize_rect_corner(
                                origin,
                                (dir_x, dir_y),
                                (dx_px, dy_px),
                                bounds,
                                (min_w, min_h),
                            );
                            s.selection = next;
                            if matches!(drag.phase, rune::Phase::Up) {
                                s.text_resize_origin = None;
                                if next != mark_rect {
                                    s.queue(EditorCommand::ResizeAnnotation(mark_id, next));
                                }
                            }
                        }),
                );
            }
        } else {
            for (left, top, a, b) in [
                (x, y, w, 2.),
                (x, y + h - 2., w, 2.),
                (x, y, 2., h),
                (x + w - 2., y, 2., h),
            ] {
                grid = grid.child(el().absolute(left, top).size(a, b).fill(theme::hud_mint()));
            }
        }
    }

    // Optimistic pending marks (bridging worker rasterization so zero frames flash)
    for (idx, (_, mark)) in state.pending_live_marks.iter().enumerate() {
        grid = grid.child(render_live_annotation(
            mark,
            inset_x,
            scale,
            state.display_scale_percent,
            layout.grid_w,
            layout.grid_h,
            format!("pending-annotation-{idx}"),
        ));
    }

    // Active 60fps live vector preview while dragging
    if let Some(draft) = &state.live_draft {
        grid = grid.child(render_live_annotation(
            draft,
            inset_x,
            scale,
            state.display_scale_percent,
            layout.grid_w,
            layout.grid_h,
            "live-annotation-draft".to_owned(),
        ));
    }

    // Inline on-canvas transparent dashed text editor with 4 circular corner resize handles.
    if let Some(rect) = state.draft_rect {
        let style = state.annotation_style();
        let m = style.thickness.metrics(state.display_scale_percent);
        let dpi = (state.display_scale_percent.max(100) as f32 / 100.0).clamp(1.0, 4.0);
        let font_vp = (m.font_px * scale).clamp(11.0, 72.0);
        let draft_color =
            Color::srgba_u8(style.color.red, style.color.green, style.color.blue, 255);
        let box_w = (rect.width as f32 * scale).clamp(24.0, (layout.grid_w - 8.0).max(24.0));
        let box_h = (rect.height as f32 * scale).clamp(20.0, (layout.grid_h - 8.0).max(20.0));
        let bx = (inset_x + rect.x as f32 * scale).clamp(0.0, (layout.grid_w - box_w).max(0.0));
        let by = (rect.y as f32 * scale).clamp(0.0, (layout.grid_h - box_h).max(0.0));
        let pad_vp = (6.0 * dpi * scale).max(2.0);
        let bounds = if state.selecting {
            state
                .draft_crop
                .or(state.crop)
                .unwrap_or_else(|| RectPx::new(0, 0, source.0, source.1))
        } else {
            RectPx::new(0, 0, source.0, source.1)
        };
        let min_w = (44.0 * dpi).round() as u32;
        let min_h = (28.0 * dpi).round() as u32;
        grid = grid.child(
            el().key("editor-draft-box")
                .absolute(bx, by)
                .size(box_w, box_h)
                .child(dashed_box_outline(
                    "editor-draft-border".to_owned(),
                    box_w,
                    box_h,
                ))
                .child(
                    rune::text_input(&state.draft, TextStyle::new(font_vp, 500.))
                        .key("editor-draft")
                        .label("标注文字")
                        .w_full()
                        .h_full()
                        .padding(pad_vp)
                        .color(draft_color)
                        .on_edit(|s: &mut EditorSnapshot| &mut s.draft)
                        .on_submit(|s: &mut EditorSnapshot, tx: &mut Tx| {
                            tx.instant();
                            s.finish_text(true);
                        }),
                ),
        );
        for (idx, (dir_x, dir_y, handle_cursor)) in TEXT_CORNERS.into_iter().enumerate() {
            let hx = if dir_x < 0 {
                bx - 5.0
            } else {
                bx + box_w - 5.0
            };
            let hy = if dir_y < 0 {
                by - 5.0
            } else {
                by + box_h - 5.0
            };
            grid = grid.child(
                el().key(format!("editor-draft-handle-{idx}"))
                    .absolute(hx, hy)
                    .size(10.0, 10.0)
                    .radius(5.0)
                    .fill(Color::WHITE)
                    .border(1.5, Color::srgba_u8(115, 115, 115, 240))
                    .shadow(1.0, 4.0, Color::BLACK.alpha(0.35))
                    .cursor(handle_cursor)
                    .hit()
                    .on_drag(move |s: &mut EditorOverlayState, drag, tx: &mut Tx| {
                        tx.instant();
                        if drag.cancelled() {
                            if let Some(origin) = s.text_resize_origin.take() {
                                s.draft_rect = Some(origin);
                            }
                            return;
                        }
                        if matches!(drag.phase, rune::Phase::Down) {
                            s.text_resize_origin = s.draft_rect;
                            return;
                        }
                        let Some(origin) = s.text_resize_origin.or(s.draft_rect) else {
                            return;
                        };
                        let dx_px = (drag.dx / scale.max(1e-3)).round() as i32;
                        let dy_px = (drag.dy / scale.max(1e-3)).round() as i32;
                        s.draft_rect = Some(resize_rect_corner(
                            origin,
                            (dir_x, dir_y),
                            (dx_px, dy_px),
                            bounds,
                            (min_w, min_h),
                        ));
                        if matches!(drag.phase, rune::Phase::Up) {
                            s.text_resize_origin = None;
                        }
                    }),
            );
        }
    }

    // In-place translated text block overlays painted right over original text bounding boxes
    if !state.selecting
        && state.show_translation_overlay
        && valid_text
        && !state.overlay_blocks.is_empty()
    {
        let crop_w_pt = source.0 as f32 * scale;
        let crop_h_pt = source.1 as f32 * scale;
        for (idx, block) in state.overlay_blocks.iter().enumerate() {
            let pad_x = 3.0_f32;
            let pad_y = 2.0_f32;
            let bx = (inset_x + block.rect.x as f32 * scale - pad_x).max(inset_x);
            let by = (block.rect.y as f32 * scale - pad_y).max(0.0);
            let raw_w = block.rect.width as f32 * scale + pad_x * 2.0;
            let raw_h = block.rect.height as f32 * scale + pad_y * 2.0;
            let bw = raw_w.max(24.0).min((inset_x + crop_w_pt - bx).max(16.0));
            let bh = raw_h.max(20.0).min((crop_h_pt - by).max(16.0));
            let bg = Color::srgba_u8(
                block.bg_rgba[0],
                block.bg_rgba[1],
                block.bg_rgba[2],
                block.bg_rgba[3].max(236),
            );
            let fg = Color::srgba_u8(
                block.fg_rgba[0],
                block.fg_rgba[1],
                block.fg_rgba[2],
                block.fg_rgba[3],
            );
            let mut card = el()
                .key(format!("translation-overlay-{idx}"))
                .absolute(bx, by)
                .size(bw, bh)
                .radius(4.0)
                .fill(bg)
                .border(1.0, fg.alpha(0.18))
                .padding(3.0)
                .center_y();
            if let Some(translated) = &block.translation {
                let font_sz = estimate_overlay_font_size(
                    translated,
                    bw,
                    bh,
                    block.rect.height as f32 * scale,
                );
                let copy_value = translated.clone();
                card = card.child(
                    text(translated)
                        .font(TextStyle::new(font_sz, 500.))
                        .wrap()
                        .w_full()
                        .color(fg),
                );
                if state.tool() == EditorTool::Select {
                    card = card
                        .role("button")
                        .label(format!("复制译文：{translated}"))
                        .cursor(Cursor::Pointer)
                        .hit()
                        .on_press(move |s: &mut EditorOverlayState, tx: &mut Tx| {
                            tx.copy(copy_value.clone());
                            s.set_status("已复制该区域译文");
                        });
                }
            } else {
                card = card.child(theme::label("翻译中…", 11.0, 500., fg.alpha(0.68)));
            }
            grid = grid.child(card);
        }
    }

    // Translating spinner pill while OCR is running before blocks arrive
    if !state.selecting && state.recognizing && state.overlay_blocks.is_empty() {
        let pill_w = 224.0_f32.min((layout.grid_w - 16.0).max(150.0));
        let pill_x = ((layout.grid_w - pill_w) * 0.5).max(4.0);
        let pill_y = ((layout.grid_h - 34.0) * 0.5).max(4.0);
        let label = if state.can_translate {
            "正在识别并原位翻译…"
        } else {
            "正在本地提取文字…"
        };
        grid = grid.child(
            row()
                .key("translation-loading-pill")
                .absolute(pill_x, pill_y)
                .size(pill_w, 34.0)
                .radius(17.0)
                .center_y()
                .fill(theme::hud_surface().alpha(0.92))
                .border(1.0, theme::hud_mint().alpha(0.45))
                .shadow(6.0, 18.0, Color::BLACK.alpha(0.45))
                .child(el().w(12.0))
                .child(el().size(7.0, 7.0).radius(3.5).fill(theme::hud_mint()))
                .child(el().w(8.0))
                .child(theme::label(label, 12.0, 550., Color::WHITE).truncate())
                .child(el().grow(1.))
                .child(
                    el().key("editor-stop")
                        .role("button")
                        .label("取消识别")
                        .size(24.0, 24.0)
                        .radius(12.0)
                        .center()
                        .hover_fill(Color::WHITE.alpha(0.14))
                        .hit()
                        .child(theme::stroke_icon(
                            theme::ICON_CLOSE,
                            theme::hud_ink_secondary(),
                            13.0,
                        ))
                        .on_press(|s: &mut EditorOverlayState, _: &mut Tx| {
                            s.queue(EditorCommand::CloseLanguage);
                        }),
                )
                .child(el().w(6.0)),
        );
    }

    grid
}

/// Visual selection frame, 8 resize handles, and dimension badge drawn above the dark scrim
/// so neither the border nor the pixel dimension pill is dimmed.
pub(super) fn selection_chrome(state: &EditorSnapshot, layout: CanvasLayout) -> El {
    let Some(r) = state.crop else {
        return el();
    };
    let scale = layout.scale;
    let x = layout.grid_x + r.x as f32 * scale;
    let y = layout.grid_y + r.y as f32 * scale;
    let w = r.width as f32 * scale;
    let h = r.height as f32 * scale;
    let stroke = if state.intent == CaptureIntent::Translate {
        theme::hud_crop_stroke()
    } else {
        theme::hud_mint()
    };
    let mut layer = el().key("editor-selection-chrome").w_full().h_full();
    for (i, (a, b)) in GRIPS.iter().enumerate() {
        layer = layer.child(
            el().key(format!("crop-grip-{i}"))
                .absolute(
                    x + w * (a + 1) as f32 / 2.0 - 4.5,
                    y + h * (b + 1) as f32 / 2.0 - 4.5,
                )
                .size(9.0, 9.0)
                .radius(2.0)
                .fill(Color::WHITE)
                .border(1.5, stroke),
        );
    }
    let badge_y = if y >= 28.0 { y - 28.0 } else { y + 6.0 };
    let badge_x = x.clamp(4.0, (layout.viewport.0 - 118.0).max(4.0));
    layer.child(
        el().key("editor-size-badge")
            .absolute(badge_x, badge_y)
            .h(22.0)
            .radius(6.0)
            .fill(theme::hud_surface().alpha(0.94))
            .border(1.0, Color::WHITE.alpha(0.18))
            .center_y()
            .child(
                row()
                    .child(el().w(8.0))
                    .child(theme::tnum_label(
                        format!("{} × {} px", r.width, r.height),
                        11.5,
                        550.,
                        Color::WHITE,
                    ))
                    .child(el().w(8.0)),
            ),
    )
}
