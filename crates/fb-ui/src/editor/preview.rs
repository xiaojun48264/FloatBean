//! Fullscreen 1:1 screenshot canvas, PixPin custom selection with loupe, zero-latency live
//! vector annotations, inline text input, and in-place translated text overlays.

use super::language_card::has_language_drawer;
use super::*;
use rune::{LineCap, LineJoin, Path, Shape, StrokeStyle, canvas};
mod marks;
pub(super) use marks::MarkDrag;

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

fn physical_pixel(point: f32, canvas: f32, pixels: u32) -> i32 {
    PhysicalSelection::boundary(point, canvas, pixels)
        .floor()
        .clamp(0., f64::from(pixels.saturating_sub(1))) as i32
}

#[test]
fn fractional_dpi_round_trips_all_4k_pixel_boundaries() {
    for scale in [1., 1.25, 1.5, 1.75, 2., 2.25] {
        let canvas = 3840. / scale;
        for pixel in 0..3840 {
            let x = pixel as f32 / scale;
            assert_eq!(physical_pixel(x, canvas, 3840), pixel);
            let selection = PhysicalSelection::from_drag(
                (x, 0.),
                ((pixel + 1) as f32 / scale, 1.),
                (3840, 100),
                (canvas, 100.),
            )
            .rect();
            assert_eq!(selection, RectPx::new(pixel, 0, 1, 1));
        }
    }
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

// Keep the hit radius in logical points. In very small selections several
// handles can overlap; choose the nearest one for both hover and press.
fn grip_at(r: RectPx, (x, y): (f32, f32), sx: f32, sy: f32) -> Option<(i32, i32)> {
    GRIPS
        .into_iter()
        .filter_map(|(a, b)| {
            let dx = x - (r.x as f32 + r.width as f32 * (a + 1) as f32 / 2.) * sx;
            let dy = y - (r.y as f32 + r.height as f32 * (b + 1) as f32 / 2.) * sy;
            (dx.abs() <= 8. && dy.abs() <= 8.).then_some((dx * dx + dy * dy, (a, b)))
        })
        .min_by(|p, q| p.0.total_cmp(&q.0))
        .map(|(_, grip)| grip)
}

fn crop_cursor(state: &EditorSnapshot, scale: f32) -> Cursor {
    let grip = state.grab.map(|(_, a, b)| (a, b)).or_else(|| {
        if state.dragging_selection || state.drawing_annotation || state.draft_rect.is_some() {
            return None;
        }
        let r = state.crop?;
        grip_at(r, state.pointer_local?, scale, scale).or_else(|| {
            let (x, y) = state.pointer_px?;
            (state.tool() == EditorTool::Select && contains(r, x, y)).then_some((0, 0))
        })
    });
    match grip {
        Some((0, 0)) => Cursor::Move,
        Some((0, _)) => Cursor::ResizeNs,
        Some((_, 0)) => Cursor::ResizeEw,
        Some((a, b)) if a == b => Cursor::ResizeNwse,
        Some(_) => Cursor::ResizeNesw,
        None if state.crop.is_some() && state.tool() == EditorTool::Text => Cursor::Text,
        None => Cursor::Crosshair,
    }
}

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

    if state.long_image {
        let available = (vh - 148.).max(32.);
        let width_scale = (vw - 48.).max(32.) / prev_w.max(1) as f32;
        let fit = width_scale.min(available / prev_h.max(1) as f32);
        let scale = if state.long_position.is_some() {
            width_scale.min(1.).max(fit)
        } else {
            fit
        };
        let grid_w = prev_w as f32 * scale;
        let grid_h = prev_h as f32 * scale;
        let grid_x = (vw - grid_w) * 0.5;
        let grid_y = if let Some(pos) = state.long_position {
            44. - (pos * scale - available * 0.5).clamp(0., (grid_h - available).max(0.))
        } else {
            ((vh - 104. - grid_h) * 0.5).max(4.)
        };
        let r = state.crop.unwrap_or(RectPx::new(0, 0, prev_w, prev_h));
        let selection_rect = Some([
            grid_x + r.x as f32 * scale,
            grid_y + r.y as f32 * scale,
            r.width as f32 * scale,
            r.height as f32 * scale,
        ]);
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

    if state.selecting {
        let scale = (vw / prev_w.max(1) as f32).min(vh / prev_h.max(1) as f32);
        let grid_w = prev_w as f32 * scale;
        let grid_h = prev_h as f32 * scale;
        let grid_x = ((vw - grid_w) * 0.5).max(0.0);
        let grid_y = ((vh - grid_h) * 0.5).max(0.0);
        let selection_rect = state.crop.or_else(|| state.hover_rect()).map(|r| {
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
                    let cross =
                        (gx == COLS / 2 && dx == CELL / 2) || (gy == ROWS / 2 && dy == CELL / 2);
                    if (!is_center && cross)
                        || (is_center && (dx == 0 || dy == 0 || dx == CELL - 1 || dy == CELL - 1))
                    {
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
    let loupe_h = 155.0;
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
                .pixels(&zoom_pixels)
                .image_filter(rune::ImageFilter::Nearest),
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
        .child(
            theme::tnum_label(
                format!("RGB  {}  {}  {}", rgb[0], rgb[1], rgb[2]),
                11.,
                500.,
                Color::WHITE,
            )
            .key("loupe-rgb"),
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

pub(super) fn resize_rect(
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
    let (left, right) = if dir_x == 0 {
        (origin.x, orig_right)
    } else if dir_x < 0 {
        let max_left = orig_right.saturating_sub(eff_min_w).max(b_left);
        ((origin.x + dx).clamp(b_left, max_left), orig_right)
    } else {
        let min_right = origin.x.saturating_add(eff_min_w).min(b_right);
        (origin.x, (orig_right + dx).clamp(min_right, b_right))
    };
    let (top, bottom) = if dir_y == 0 {
        (origin.y, orig_bottom)
    } else if dir_y < 0 {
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

// Rune places rectangle borders inside their box. The ellipse is stroked
// about its path. Keep both guide paths half a rendered stroke from the edge.
fn outline_width(rect: RectPx, style: AnnotationStyle, dpi: u32, scale: f32, ellipse: bool) -> f32 {
    (style.thickness.metrics(dpi).rect_border_px * scale)
        .max(if ellipse { 1. } else { 1.5 })
        .min(rect.width.min(rect.height) as f32 * scale)
}

fn ellipse_path(w: f32, h: f32, stroke: f32) -> Vec<[f32; 2]> {
    (0..128)
        .map(|i| {
            let theta = i as f32 * std::f32::consts::TAU / 128.;
            [
                w * 0.5 + (w - stroke) * 0.5 * theta.cos(),
                h * 0.5 + (h - stroke) * 0.5 * theta.sin(),
            ]
        })
        .collect()
}

/// Stroke caps and arrowheads extend past their control points. Clip only
/// the ink to the source crop, leaving the grips independently hittable.
fn render_live_annotation(
    mark: &LiveAnnotation,
    inset_x: f32,
    layout: CanvasLayout,
    state: &EditorSnapshot,
    key: String,
) -> El {
    let scale = layout.scale;
    let display_scale_percent = state.display_scale_percent;
    let (grid_w, grid_h) = (layout.grid_w, layout.grid_h);
    let stroke_canvas = |shape: Shape, key: String| {
        let bounds = state
            .crop
            .filter(|_| state.selecting)
            .unwrap_or(RectPx::new(0, 0, state.extent_width, state.extent_height));
        let x = inset_x + bounds.x as f32 * scale;
        let y = bounds.y as f32 * scale;
        el().key(key)
            .absolute(x, y)
            .size(bounds.width as f32 * scale, bounds.height as f32 * scale)
            .clip_rounded(0.)
            .child(
                canvas(shape.view_box(grid_w.max(1.), grid_h.max(1.)))
                    .absolute(-x, -y)
                    .size(grid_w, grid_h),
            )
    };
    let dpi = (display_scale_percent.max(100) as f32 / 100.0).clamp(1.0, 4.0);
    let color_of = |c: fb_core::AnnotationColor| Color::srgba_u8(c.red, c.green, c.blue, 255);
    match mark {
        LiveAnnotation::Number {
            rect,
            number,
            style,
        } => {
            let d = rect.width.min(rect.height).clamp(1, 160);
            let pixels = rune::Pixels::from_rgba(d, d, style.number_pixels(*number, d));
            el().key(key)
                .absolute(inset_x + rect.x as f32 * scale, rect.y as f32 * scale)
                .size(d as f32 * scale, d as f32 * scale)
                .pixels(&pixels)
        }
        LiveAnnotation::Ellipse { rect, style } => {
            let w = rect.width as f32 * scale;
            let h = rect.height as f32 * scale;
            let stroke = outline_width(*rect, *style, display_scale_percent, scale, true);
            let points = ellipse_path(w, h, stroke);
            let shape = Shape::new().stroke_with(
                points,
                true,
                stroke,
                LineCap::Round,
                color_of(style.color),
            );
            canvas(shape.view_box(w, h))
                .key(key)
                .absolute(inset_x + rect.x as f32 * scale, rect.y as f32 * scale)
                .size(w, h)
        }
        LiveAnnotation::Rectangle { rect: r, style } => {
            let stroke = outline_width(*r, *style, display_scale_percent, scale, false);
            let x = inset_x + r.x as f32 * scale;
            let y = r.y as f32 * scale;
            let w = r.width as f32 * scale;
            let h = r.height as f32 * scale;
            el().key(key)
                .absolute(x, y)
                .size(w, h)
                .border(stroke, color_of(style.color))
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
                fb_core::RedactionMode::Mosaic(size) => {
                    let cols = r.width.div_ceil(size.pixels()).max(1);
                    let rows = r.height.div_ceil(size.pixels()).max(1);
                    let mut buf = Vec::with_capacity((cols * rows * 4) as usize);
                    for ry in 0..rows {
                        for rx in 0..cols {
                            buf.extend_from_slice(&fb_core::MosaicSize::tile(rx, ry));
                        }
                    }
                    let pixels = rune::Pixels::from_rgba(cols, rows, buf);
                    let cell = size.pixels() as f32 * scale;
                    el().key(key)
                        .absolute(x, y)
                        .size(w, h)
                        .clip_rounded(0.)
                        .child(
                            el().absolute(0., 0.)
                                .size(cols as f32 * cell, rows as f32 * cell)
                                .pixels(&pixels)
                                .image_filter(rune::ImageFilter::Nearest),
                        )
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
            stroke_canvas(shape, key)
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
            stroke_canvas(shape, key)
        }
        LiveAnnotation::Text {
            rect,
            text: value,
            style,
        } => {
            let m = style.thickness.metrics(display_scale_percent);
            let x = inset_x + rect.x as f32 * scale;
            let y = rect.y as f32 * scale;
            let w = rect.width as f32 * scale;
            let h = rect.height as f32 * scale;
            let font_vp = m.font_px * scale;
            el().key(key)
                .absolute(x, y)
                .size(w, h)
                .padding(font::padding(display_scale_percent) as f32 * scale)
                .clip_rounded(0.)
                .child(
                    text(value)
                        .font(font::text_style(*style, font_vp))
                        .color(color_of(style.color))
                        .wrap_anywhere()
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
            LiveAnnotation::Number { rect, .. } => PostSelectAction::ApplyAnnotation {
                tool: EditorTool::Number,
                rect: to_local_rect(rect),
            },
            LiveAnnotation::Ellipse { rect, .. } => PostSelectAction::ApplyAnnotation {
                tool: EditorTool::Ellipse,
                rect: to_local_rect(rect),
            },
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
        LiveAnnotation::Number { rect, .. } => s.queue(EditorCommand::ApplyAnnotation {
            tool: EditorTool::Number,
            rect,
        }),
        LiveAnnotation::Ellipse { rect, .. } => s.queue(EditorCommand::ApplyAnnotation {
            tool: EditorTool::Ellipse,
            rect,
        }),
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
    let hover = if !state.selecting
        && !state.drawing_annotation
        && state.draft_rect.is_none()
        && state.tool() != EditorTool::Occlusion
    {
        state
            .pointer_local
            .and_then(|(x, y)| marks::pick(state, (x / scale - inset_px as f32, y / scale), scale))
    } else {
        None
    };
    let cursor = if state.selecting {
        crop_cursor(state, scale)
    } else if let Some(hit) = state.mark_drag.or(hover) {
        hit.cursor()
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
        grid = state.paint_preview(grid, scale);
    }
    grid = grid
        .cursor(cursor)
        .hit()
        .on_wheel(|s: &mut EditorSnapshot, ev: rune::WheelEvent, tx: &mut Tx| s.wheel_level(ev, tx))
        .on_hover_change(|s: &mut EditorSnapshot, inside, _| {
            if !inside && !s.selecting {
                s.pointer_local = None;
            }
        })
        .on_pointer_move_local(move |s: &mut EditorOverlayState, ev, tx: &mut Tx| {
            if s.has_modal() || !s.screenshot_available() || ev.w <= 0.0 || ev.h <= 0.0 {
                return;
            }
            s.pointer_local = Some((ev.x, ev.y));
            if !s.selecting {
                if s.preview_annotations.is_empty()
                    && !s.drawing_annotation
                    && s.draft_rect.is_none()
                {
                    tx.live_only();
                }
                return;
            }
            let px = physical_pixel(ev.x, ev.w, width);
            let py = physical_pixel(ev.y, ev.h, height);
            s.pointer_px = Some((px, py));
            s.cursor = (px, py);
            s.probe_hover(tx);
            tx.instant();
        })
        .on_secondary_press(|s: &mut EditorOverlayState, _, _: &mut Tx| {
            if !s.screenshot_available()
                || s.output_pending
                || s.pending_draft.is_some()
                || (s.selecting && !s.pending_live_marks.is_empty())
            {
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
                    s.set_status("已取消选区，单击选取或重新拖拽框选");
                } else {
                    s.request_cancel();
                }
            } else {
                s.request_cancel();
            }
        })
        .on_double_press(|s: &mut EditorOverlayState, tx: &mut Tx| {
            if !s.screenshot_available() || s.canvas_locked() || s.draft_rect.is_some() {
                return;
            }
            if s.selecting {
                if s.tool() == EditorTool::Select && s.crop.is_some() {
                    s.request_output(Output::Copy, tx);
                }
            } else if s.selected_mark.is_some() {
                marks::edit_selected_text(s, tx);
            } else if s.tool() == EditorTool::Select {
                perform(s, EditorCommand::CopyPng, tx);
            }
        })
        .on_drag(move |s: &mut EditorOverlayState, drag, tx: &mut Tx| {
            if s.dismissed_draft_on_down {
                if drag.cancelled() || matches!(drag.phase, rune::Phase::Up) {
                    s.dismissed_draft_on_down = false;
                }
                return;
            }
            if !s.screenshot_available() || s.canvas_locked() {
                return;
            }
            if s.draft_rect.is_some() {
                if matches!(drag.phase, rune::Phase::Down) {
                    tx.instant();
                    s.finish_text(true);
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
                if let Some(active) = s.mark_drag.take() {
                    s.selection = active.origin;
                }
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
                    (physical_pixel(lx, drag.w, width) - inset_px)
                        .clamp(0, source.0.saturating_sub(1) as i32),
                    physical_pixel(ly, drag.h, height).min(source.1.saturating_sub(1) as i32),
                )
            };
            let start_pt = to_src(drag.start_x, drag.start_y);
            let cur_pt = to_src(drag.x, drag.y);
            s.pointer_local = Some((drag.x, drag.y));
            if s.selecting {
                s.pointer_px = Some(cur_pt);
                s.cursor = cur_pt;
            }
            let (dx, dy) = ((drag.dx / sx).round() as i32, (drag.dy / sy).round() as i32);

            if matches!(drag.phase, rune::Phase::Down) {
                s.grab = None;
                s.live_draft = None;
                s.drawing_annotation = false;
                s.down_had_crop = s.crop.is_some();
                s.scroll_error = None;
                s.down_target = s.snap_at(start_pt);
                s.clearing_mark = false;

                if s.selecting {
                    if let Some(r) = s.crop {
                        let grip = grip_at(r, (drag.start_x, drag.start_y), sx, sy);
                        if let Some((a, b)) = grip {
                            s.grab = Some((r, a, b));
                            s.dragging_selection = true;
                            return;
                        }
                        if contains(r, start_pt.0, start_pt.1) && s.tool() == EditorTool::Select {
                            s.grab = Some((r, 0, 0));
                            s.dragging_selection = true;
                            return;
                        }
                    }
                    if !s.crop.is_some_and(|r| contains(r, start_pt.0, start_pt.1)) {
                        s.dragging_selection = true;
                        return;
                    }
                } else {
                    s.mark_drag = None;
                    let point = (drag.start_x / sx - inset_px as f32, drag.start_y / sy);
                    // When redacting, a drag may start on a mark. Only resolve
                    // the click if the pointer is released without dragging.
                    if s.tool() != EditorTool::Occlusion
                        && let Some(hit) = marks::pick(s, point, scale)
                    {
                        marks::select(s, hit);
                        s.mark_drag = Some(hit);
                        if drag.clicks == 2 {
                            marks::edit_selected_text(s, tx);
                        }
                        return;
                    }
                    let cleared = s.selected_mark.take().is_some();
                    s.clearing_mark = cleared;
                    s.pending_style_edit = None;
                    if s.tool() == EditorTool::Select || (cleared && s.tool() == EditorTool::Text) {
                        return;
                    }
                }
                if s.tool() == EditorTool::Text {
                    s.start_text(RectPx::new(start_pt.0, start_pt.1, 0, 0), tx);
                    return;
                }
                s.drawing_annotation = true;
                let style = s.annotation_style();
                let mode = s.redaction_mode();
                let initial_rect = RectPx::new(start_pt.0, start_pt.1, 1, 1);
                s.live_draft = Some(match s.tool() {
                    EditorTool::Number => {
                        let bounds = s.crop.unwrap_or(RectPx::new(0, 0, source.0, source.1));
                        let number = 1
                            + s.preview_annotations
                                .iter()
                                .filter(|a| matches!(a.geometry, PreviewGeometry::Number(_)))
                                .count()
                            + s.pending_live_marks
                                .iter()
                                .filter(|(_, a)| matches!(a, LiveAnnotation::Number { .. }))
                                .count();
                        LiveAnnotation::Number {
                            rect: style.number_rect(start_pt, bounds, s.display_scale_percent),
                            number,
                            style,
                        }
                    }
                    EditorTool::Ellipse => LiveAnnotation::Ellipse {
                        rect: initial_rect,
                        style,
                    },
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

            if let Some(active) = s.mark_drag {
                tx.instant();
                marks::drag(
                    s,
                    active,
                    (dx, dy),
                    tx.mods().shift,
                    matches!(drag.phase, rune::Phase::Up),
                );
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
                let next_rect = if tx.mods().shift
                    && matches!(s.tool(), EditorTool::Rectangle | EditorTool::Ellipse)
                {
                    marks::square(start_pt, clamped_cur, bounds)
                } else if clamped_rect.width > 0 && clamped_rect.height > 0 {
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
                    Some(LiveAnnotation::Number { rect, style, .. }) => {
                        *rect = style.number_rect(clamped_cur, bounds, s.display_scale_percent);
                    }
                    Some(
                        LiveAnnotation::Rectangle { rect: r, .. }
                        | LiveAnnotation::Ellipse { rect: r, .. },
                    ) => {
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
                    Some(LiveAnnotation::Arrow { start, end, .. }) => {
                        *end = if tx.mods().shift {
                            marks::snapped(*start, clamped_cur, bounds)
                        } else {
                            clamped_cur
                        };
                    }
                    Some(LiveAnnotation::Brush { points, .. })
                        if points.last().is_none_or(|last| {
                            let distance =
                                (last.0 - clamped_cur.0).abs() + (last.1 - clamped_cur.1).abs();
                            distance >= 2
                                || (distance != 0 && matches!(drag.phase, rune::Phase::Up))
                        }) && points.len() < 1024 =>
                    {
                        points.push(clamped_cur);
                    }
                    _ => {}
                }
                if matches!(drag.phase, rune::Phase::Up) {
                    s.drawing_annotation = false;
                    if let Some(draft) = s.live_draft.take() {
                        if !s.selecting
                            && matches!(draft, LiveAnnotation::Occlusion { .. })
                            && drag.dx.hypot(drag.dy) < 2.
                            && let Some(hit) = marks::pick(
                                s,
                                (drag.start_x / sx - inset_px as f32, drag.start_y / sy),
                                scale,
                            )
                        {
                            marks::select(s, hit);
                            return;
                        }
                        let meaningful = match &draft {
                            LiveAnnotation::Number { .. } => true,
                            LiveAnnotation::Rectangle { rect: r, .. }
                            | LiveAnnotation::Ellipse { rect: r, .. }
                            | LiveAnnotation::Occlusion { rect: r, .. } => {
                                r.width > 0 && r.height > 0 && drag.dx.hypot(drag.dy) >= 2.
                            }
                            LiveAnnotation::Arrow { start, end, .. } => start != end,
                            LiveAnnotation::Brush { points, .. } => {
                                // A loop ends where it began. Sampling already filters
                                // repeated points, so only a single point is a click.
                                !points.is_empty() && (!s.clearing_mark || points.len() > 1)
                            }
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

            if !s.selecting {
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
            let is_up = matches!(drag.phase, rune::Phase::Up);
            if is_up {
                s.dragging_selection = false;
                // Freeze the highlighted target on press, including while UIA is responding.
                if !s.down_had_crop && drag.dx.hypot(drag.dy) <= 4.0 && source.0 > 0 && source.1 > 0
                {
                    let target = s
                        .down_target
                        .take()
                        .unwrap_or(RectPx::new(0, 0, source.0, source.1));
                    s.apply_rect(target, tx);
                    s.set_status(format!(
                        "已选 {} × {} px · Enter 复制，右键取消",
                        target.width, target.height
                    ));
                    if s.intent == CaptureIntent::Translate {
                        s.submit_selection(target);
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
                    s.submit_selection(rect);
                }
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

    if !state.selecting {
        grid = translations(grid, state, inset_x, scale, source, valid_text);
        // The background is already masked. Only translated blocks can need
        // resealing. Keep all manual marks above both committed and live masks.
        if valid_text && state.show_translation_overlay && !state.overlay_blocks.is_empty() {
            grid = seal_translations(grid, state, layout, inset_x);
        }
    }
    grid = transient_marks(grid, state, layout, inset_x, true);
    if !state.selecting {
        grid = marks::render(grid, state, hover, layout, inset_x);
    }
    if !state.selecting
        && state.draft_rect.is_none()
        && let Some(mark) = state
            .preview_annotations
            .iter()
            .find(|m| Some(m.id) == state.selected_mark && m.is_text())
    {
        let r = state.selection;
        let x = inset_x + r.x as f32 * scale;
        let y = r.y as f32 * scale;
        let (w, h) = (r.width as f32 * scale, r.height as f32 * scale);
        {
            let bounds = RectPx::new(0, 0, source.0, source.1);
            let min_size = font::minimum_size(mark.style, state.display_scale_percent, bounds);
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
                            if s.canvas_locked() {
                                return;
                            }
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
                            let next = resize_rect(
                                origin,
                                (dir_x, dir_y),
                                (dx_px, dy_px),
                                bounds,
                                min_size,
                            );
                            s.selection = next;
                            if matches!(drag.phase, rune::Phase::Up) {
                                s.text_resize_origin = None;
                                if next != mark_rect {
                                    s.commit_geometry(
                                        mark_id,
                                        EditorCommand::ResizeAnnotation(mark_id, next),
                                    );
                                }
                            }
                        }),
                );
            }
        }
    }

    grid = transient_marks(grid, state, layout, inset_x, false);

    // Inline on-canvas transparent dashed text editor with 4 circular corner resize handles.
    if let Some(rect) = state.fitted_draft() {
        let style = state.annotation_style();
        let m = style.thickness.metrics(state.display_scale_percent);
        let font_vp = m.font_px * scale;
        let draft_color =
            Color::srgba_u8(style.color.red, style.color.green, style.color.blue, 255);
        let box_w = rect.width as f32 * scale;
        let box_h = rect.height as f32 * scale;
        let bx = inset_x + rect.x as f32 * scale;
        let by = rect.y as f32 * scale;
        let pad_vp = font::padding(state.display_scale_percent) as f32 * scale;
        let bounds = if state.selecting {
            state
                .draft_crop
                .or(state.crop)
                .unwrap_or_else(|| RectPx::new(0, 0, source.0, source.1))
        } else {
            RectPx::new(0, 0, source.0, source.1)
        };
        let min_size = font::minimum_size(style, state.display_scale_percent, bounds);
        grid = grid.child(
            el().key("editor-draft-box")
                .absolute(bx, by)
                .size(box_w, box_h)
                .instant_changes()
                .child(dashed_box_outline(
                    "editor-draft-border".to_owned(),
                    box_w,
                    box_h,
                ))
                .child(
                    rune::text_input(&state.draft, font::text_style(style, font_vp))
                        .key("editor-draft")
                        .label("标注文字")
                        .wrap_anywhere()
                        .w_full()
                        .h_full()
                        .padding(pad_vp)
                        .color(draft_color)
                        .on_edit(|s: &mut EditorSnapshot| &mut s.draft)
                        .on_input_key(|s: &mut EditorSnapshot, event, tx| {
                            // Rune normally consumes Escape to blur the field. Cancel
                            // the annotation here, before a later canvas press commits it.
                            if s.draft.is_composing() {
                                return false;
                            }
                            match event.key {
                                Key::Escape => {
                                    tx.instant();
                                    tx.blur();
                                    s.finish_text(false);
                                    true
                                }
                                Key::Command('s') => {
                                    s.request_output(Output::Save, tx);
                                    true
                                }
                                _ => false,
                            }
                        })
                        .on_input_change(|s: &mut EditorSnapshot, tx| {
                            s.draft_manual_size = false;
                            tx.instant();
                        })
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
                        if s.canvas_locked() {
                            return;
                        }
                        tx.instant();
                        if drag.cancelled() {
                            if let Some(origin) = s.text_resize_origin.take() {
                                s.draft_rect = Some(origin);
                            }
                            return;
                        }
                        if matches!(drag.phase, rune::Phase::Down) {
                            s.text_resize_origin = s.fitted_draft();
                            return;
                        }
                        let Some(origin) = s.text_resize_origin.or(s.draft_rect) else {
                            return;
                        };
                        let dx_px = (drag.dx / scale.max(1e-3)).round() as i32;
                        let dy_px = (drag.dy / scale.max(1e-3)).round() as i32;
                        s.draft_manual_size = true;
                        s.draft_rect = Some(resize_rect(
                            origin,
                            (dir_x, dir_y),
                            (dx_px, dy_px),
                            bounds,
                            min_size,
                        ));
                        if matches!(drag.phase, rune::Phase::Up) {
                            s.text_resize_origin = None;
                        }
                    }),
            );
        }
    }

    progress(grid, state, layout)
}

fn transient_marks(
    mut grid: El,
    state: &EditorSnapshot,
    layout: CanvasLayout,
    inset_x: f32,
    redactions: bool,
) -> El {
    let belongs =
        |mark: &LiveAnnotation| matches!(mark, LiveAnnotation::Occlusion { .. }) == redactions;
    let draw =
        |mark: &LiveAnnotation, key| render_live_annotation(mark, inset_x, layout, state, key);
    for (idx, (_, mark)) in state.pending_live_marks.iter().enumerate() {
        if belongs(mark) {
            grid = grid.child(draw(mark, format!("pending-annotation-{idx}")));
        }
    }
    if state.drawing_annotation
        && let Some(draft) = &state.live_draft
        && belongs(draft)
    {
        grid = grid.child(draw(draft, "live-annotation-draft".to_owned()));
    }
    grid
}

fn seal_translations(
    mut grid: El,
    state: &EditorSnapshot,
    layout: CanvasLayout,
    inset_x: f32,
) -> El {
    let scale = layout.scale;
    for (i, rect) in state.redaction_rects.iter().enumerate() {
        let x = inset_x + rect.x as f32 * scale;
        let y = rect.y as f32 * scale;
        grid = grid.child(
            el().key(format!("editor-mask-{i}"))
                .absolute(x, y)
                .size(rect.width as f32 * scale, rect.height as f32 * scale)
                .clip_rounded(0.)
                .instant_changes()
                .child(state.paint_preview(
                    el().absolute(-x, -y).size(layout.grid_w, layout.grid_h),
                    scale,
                )),
        );
    }
    grid
}

fn translations(
    mut grid: El,
    state: &EditorSnapshot,
    inset_x: f32,
    scale: f32,
    source: (u32, u32),
    valid_text: bool,
) -> El {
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
                        .help("复制该区域译文")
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

    grid
}

fn progress(mut grid: El, state: &EditorSnapshot, layout: CanvasLayout) -> El {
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
                        .help("取消识别（Esc）")
                        .focusable(true)
                        .cursor(Cursor::Pointer)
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
