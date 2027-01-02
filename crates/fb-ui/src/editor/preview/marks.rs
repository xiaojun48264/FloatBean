//! Direct manipulation of committed annotations. Hover and press share the
//! same physical geometry. A drag only sends a worker edit on release.
use super::*;

type Point = (i32, i32);
type Local = (f32, f32);

#[derive(Clone, Copy, Debug)]
enum Part {
    Body,
    Resize(i32, i32),
    Tail,
    Tip,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::editor) struct MarkDrag {
    id: u64,
    pub(super) origin: RectPx,
    part: Part,
}

impl MarkDrag {
    pub(super) fn cursor(self) -> Cursor {
        match self.part {
            Part::Body => Cursor::Move,
            Part::Resize(0, _) => Cursor::ResizeNs,
            Part::Resize(_, 0) => Cursor::ResizeEw,
            Part::Resize(x, y) if x == y => Cursor::ResizeNwse,
            Part::Resize(..) => Cursor::ResizeNesw,
            Part::Tail | Part::Tip => Cursor::Crosshair,
        }
    }
}

fn distance((x, y): Local, (a, b): Point) -> f32 {
    (x - a as f32).hypot(y - b as f32)
}

fn segment((x, y): Local, a: Point, b: Point) -> f32 {
    let (x, y) = (x - a.0 as f32, y - a.1 as f32);
    let (dx, dy) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
    let t = ((x * dx + y * dy) / (dx * dx + dy * dy).max(1.)).clamp(0., 1.);
    (x - t * dx).hypot(y - t * dy)
}

fn corner(r: RectPx, x: i32, y: i32) -> Point {
    (
        r.x + if x > 0 { r.width as i32 } else { 0 },
        r.y + if y > 0 { r.height as i32 } else { 0 },
    )
}

// Preserve the four corner keys. The remaining grips are top, right, bottom, left.
fn resize_grips(with_edges: bool) -> impl Iterator<Item = Point> {
    TEXT_CORNERS.into_iter().map(|(x, y, _)| (x, y)).chain(
        GRIPS
            .into_iter()
            .filter(move |&(x, y)| with_edges && (x == 0 || y == 0)),
    )
}

// The bounding box follows the stroke centerline. Keep half-pixel midpoints
// for odd dimensions so drawing and picking agree at every display scale.
fn grip_center(r: RectPx, dir: (i32, i32), stroke: f32) -> Local {
    let axis = |start: i32, length: u32, direction: i32| {
        start as f32 + (length as f32 + direction as f32 * (length as f32 - stroke)) * 0.5
    };
    (axis(r.x, r.width, dir.0), axis(r.y, r.height, dir.1))
}

fn handle(
    mark: &PreviewAnnotation,
    p: Local,
    selected: bool,
    scale: f32,
    dpi: u32,
) -> Option<Part> {
    let slop = if selected { 8. } else { 6. } / scale;
    let ellipse = matches!(mark.geometry, PreviewGeometry::Ellipse);
    let stroke = if mark.is_text() {
        0.
    } else {
        outline_width(mark.rect, mark.style, dpi, scale, ellipse) / scale
    };
    match mark.geometry {
        PreviewGeometry::Arrow { start, end } => {
            let (a, b) = (distance(p, start), distance(p, end));
            (a.min(b) <= slop).then_some(if a < b { Part::Tail } else { Part::Tip })
        }
        PreviewGeometry::Brush(_) | PreviewGeometry::Number(_) => None,
        _ => resize_grips(selected && !mark.is_text())
            .map(|(x, y)| {
                let (a, b) = grip_center(mark.rect, (x, y), stroke);
                ((p.0 - a).hypot(p.1 - b), Part::Resize(x, y))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .filter(|(d, _)| *d <= slop)
            .map(|(_, part)| part),
    }
}

fn body(mark: &PreviewAnnotation, p: Local, slop: f32, dpi: u32) -> bool {
    let r = mark.rect;
    let (x, y) = (p.0 - r.x as f32, p.1 - r.y as f32);
    let (w, h) = (r.width as f32, r.height as f32);
    let m = mark.style.thickness.metrics(dpi);
    let edge = slop + m.rect_border_px;
    match &mark.geometry {
        PreviewGeometry::Number(_) => (x - w * 0.5).hypot(y - h * 0.5) <= w * 0.5 + slop,
        PreviewGeometry::Rectangle => {
            let d = x.min(w - x).min(y).min(h - y);
            d >= -slop && d <= edge
        }
        PreviewGeometry::Ellipse => {
            let (a, b) = (w * 0.5, h * 0.5);
            let inside = |offset: f32| {
                a + offset > 0.
                    && b + offset > 0.
                    && ((x - a) / (a + offset)).powi(2) + ((y - b) / (b + offset)).powi(2) <= 1.
            };
            inside(slop) && !inside(-edge)
        }
        PreviewGeometry::Arrow { start, end } => {
            if segment(p, *start, *end) <= slop + m.stroke_px * 0.5 {
                return true;
            }
            // Include the flared head, but not the rest of its bounding box.
            let Some(poly) = tapered_arrow_polygon(
                start.0 as f32,
                start.1 as f32,
                end.0 as f32,
                end.1 as f32,
                (dpi as f32 / 100.).clamp(1., 4.) * m.arrow_scale,
                m.head_min_px,
                m.head_max_px,
            ) else {
                return false;
            };
            let mut inside = false;
            let mut last = poly[5];
            for next in poly {
                if (next[1] > p.1) != (last[1] > p.1)
                    && p.0 < (last[0] - next[0]) * (p.1 - next[1]) / (last[1] - next[1]) + next[0]
                {
                    inside = !inside;
                }
                last = next;
            }
            inside
        }
        PreviewGeometry::Brush(points) => {
            let radius = slop + m.stroke_px * 0.5;
            points.first().is_some_and(|&a| distance(p, a) <= radius)
                || points
                    .windows(2)
                    .any(|pair| segment(p, pair[0], pair[1]) <= radius)
        }
        PreviewGeometry::Text(_) => x >= -slop && x <= w + slop && y >= -slop && y <= h + slop,
    }
}

pub(super) fn pick(s: &EditorSnapshot, p: Local, scale: f32) -> Option<MarkDrag> {
    if scale <= 0. {
        return None;
    }
    let hit = |mark: &PreviewAnnotation, part| MarkDrag {
        id: mark.id,
        origin: mark.rect,
        part,
    };
    if let Some(mark) = s
        .preview_annotations
        .iter()
        .find(|m| Some(m.id) == s.selected_mark)
        && let Some(part) = handle(mark, p, true, scale, s.display_scale_percent)
    {
        return Some(hit(mark, part));
    }
    for mark in s.preview_annotations.iter().rev() {
        if matches!(mark.geometry, PreviewGeometry::Rectangle)
            && let Some(part) = handle(mark, p, false, scale, s.display_scale_percent)
        {
            return Some(hit(mark, part));
        }
        if body(mark, p, 4. / scale, s.display_scale_percent) {
            return Some(hit(mark, Part::Body));
        }
    }
    None
}

pub(super) fn select(s: &mut EditorSnapshot, active: MarkDrag) {
    let Some(mark) = s.preview_annotations.iter().find(|m| m.id == active.id) else {
        return;
    };
    s.selected_mark = Some(mark.id);
    s.tool = mark.tool();
    s.selection = mark.rect;
    s.pending_style_edit = None;
    if s.annotation_style != mark.style {
        s.annotation_style = mark.style;
        s.queue(EditorCommand::SetAnnotationStyle(mark.style));
    }
    s.set_status(if mark.is_text() {
        "双击编辑文字 · 拖动移动 · Delete 删除"
    } else {
        "拖动移动 · 方向键微调 · Delete 删除"
    });
}

pub(super) fn edit_selected_text(s: &mut EditorSnapshot, tx: &mut Tx) {
    if s.history_pending != 0 {
        return;
    }
    let Some(m) = s
        .preview_annotations
        .iter()
        .find(|m| Some(m.id) == s.selected_mark)
    else {
        return;
    };
    let PreviewGeometry::Text(value) = &m.geometry else {
        return;
    };
    let draft = rune::TextEdit::new(value.clone());
    s.editing_text = Some(m.id);
    s.mark_drag = None;
    s.start_text(m.rect, tx);
    s.draft = draft;
}

fn constrained_diagonal(a: Point, b: Point, bounds: RectPx, length: i32) -> Point {
    let available = |v: i32, target: i32, min: i32, n: u32| {
        if target < v {
            v - min
        } else {
            min + n as i32 - 1 - v
        }
    };
    let d = length
        .min(available(a.0, b.0, bounds.x, bounds.width))
        .min(available(a.1, b.1, bounds.y, bounds.height))
        .max(0);
    (
        a.0 + if b.0 < a.0 { -d } else { d },
        a.1 + if b.1 < a.1 { -d } else { d },
    )
}

pub(super) fn square(a: Point, b: Point, bounds: RectPx) -> RectPx {
    let length = (b.0 - a.0).abs().max((b.1 - a.1).abs());
    rect_from_points(a, constrained_diagonal(a, b, bounds, length))
}

pub(super) fn snapped(a: Point, b: Point, bounds: RectPx) -> Point {
    let dx = (b.0 - a.0).abs() as f32;
    let dy = (b.1 - a.1).abs() as f32;
    let cutoff = std::f32::consts::FRAC_PI_8.tan();
    if dy <= dx * cutoff {
        (b.0, a.1)
    } else if dx <= dy * cutoff {
        (a.0, b.1)
    } else {
        constrained_diagonal(a, b, bounds, ((dx + dy) * 0.5).round() as i32)
    }
}

pub(super) fn drag(
    s: &mut EditorSnapshot,
    active: MarkDrag,
    delta: Point,
    shift: bool,
    release: bool,
) {
    let Some(mark) = s.preview_annotations.iter().find(|m| m.id == active.id) else {
        s.mark_drag = None;
        s.live_draft = None;
        return;
    };
    let (width, height) = s.extent();
    let bounds = RectPx::new(0, 0, width, height);
    let (dx, dy) = delta;
    let id = active.id;
    let r = active.origin;
    if delta == (0, 0) {
        s.selection = r;
        s.live_draft = None;
        if release {
            s.mark_drag = None;
        }
        return;
    }
    let command = match active.part {
        Part::Body => {
            let rect = shift_rect(r, dx, dy, s.extent());
            s.selection = rect;
            (rect != r).then_some(EditorCommand::MoveAnnotation(id, rect.x, rect.y))
        }
        Part::Resize(x, y) => {
            let rect = if shift && x != 0 && y != 0 && !mark.is_text() {
                let fixed = corner(r, -x, -y);
                let moving = corner(r, x, y);
                let side = ((moving.0 + dx - fixed.0) * x)
                    .max((moving.1 + dy - fixed.1) * y)
                    .max(1)
                    .min(if x > 0 {
                        width as i32 - fixed.0
                    } else {
                        fixed.0
                    })
                    .min(if y > 0 {
                        height as i32 - fixed.1
                    } else {
                        fixed.1
                    });
                RectPx::new(
                    fixed.0 + (side * x).min(0),
                    fixed.1 + (side * y).min(0),
                    side as u32,
                    side as u32,
                )
            } else if mark.is_text() {
                resize_rect(
                    r,
                    (x, y),
                    delta,
                    bounds,
                    font::minimum_size(mark.style, s.display_scale_percent, bounds),
                )
            } else {
                resize_rect(r, (x, y), delta, bounds, (1, 1))
            };
            s.selection = rect;
            (rect != r).then_some(EditorCommand::ResizeAnnotation(id, rect))
        }
        Part::Tail | Part::Tip => {
            let PreviewGeometry::Arrow { start, end } = mark.geometry else {
                return;
            };
            let tail = matches!(active.part, Part::Tail);
            let (fixed, old) = if tail { (end, start) } else { (start, end) };
            let mut p = clamp_point((old.0 + dx, old.1 + dy), bounds);
            if shift {
                p = snapped(fixed, p, bounds);
            }
            if p == fixed {
                p = old;
            }
            let (start, end) = if tail { (p, end) } else { (start, p) };
            s.selection = rect_from_points(start, end);
            s.live_draft = Some(LiveAnnotation::Arrow {
                start,
                end,
                style: mark.style,
            });
            (p != old).then_some(EditorCommand::EditArrow { id, start, end })
        }
    };
    if release {
        s.mark_drag = None;
        s.live_draft = None;
        if let Some(command) = command {
            s.commit_geometry(id, command);
        }
    }
}

fn dot(key: String, x: f32, y: f32) -> El {
    el().key(key)
        .absolute(x - 5., y - 5.)
        .size(10., 10.)
        .radius(5.)
        .fill(Color::WHITE)
        .border(1.5, theme::brand_primary())
        .shadow(1., 4., Color::BLACK.alpha(0.4))
}

fn guide(
    points: Vec<[f32; 2]>,
    closed: bool,
    selected: bool,
    color: fb_core::AnnotationColor,
    layout: CanvasLayout,
) -> El {
    let ink =
        if u32::from(color.red) * 3 + u32::from(color.green) * 6 + u32::from(color.blue) > 1500 {
            Color::BLACK
        } else {
            Color::WHITE
        };
    let mut style = StrokeStyle::new()
        .with_cap(LineCap::Butt)
        .with_join(LineJoin::Miter);
    if selected {
        style = style.with_dash_array([4.5, 3.5]);
    }
    let path = Shape::new().stroke_styled(
        points,
        closed,
        1.,
        style,
        ink.alpha(if selected { 0.92 } else { 0.48 }),
    );
    canvas(path.view_box(layout.grid_w, layout.grid_h))
        .key(if selected {
            "mark-selection-path"
        } else {
            "mark-hover-path"
        })
        .absolute(0., 0.)
        .size(layout.grid_w, layout.grid_h)
        .instant_changes()
}

pub(super) fn render(
    mut grid: El,
    s: &EditorSnapshot,
    hover: Option<MarkDrag>,
    layout: CanvasLayout,
    inset: f32,
) -> El {
    let scale = layout.scale;
    // Picking gives the selected grips priority over overlapping marks.
    // Paint them last so their visual and pointer ordering agree.
    let mut grips = Vec::new();
    for m in &s.preview_annotations {
        // The active text field replaces its own mark, including during IME composition.
        if Some(m.id) == s.editing_text {
            continue;
        }
        let selected = Some(m.id) == s.selected_mark;
        let r = if selected { s.selection } else { m.rect };
        let (x, y) = (inset + r.x as f32 * scale, r.y as f32 * scale);
        let (w, h) = (r.width as f32 * scale, r.height as f32 * scale);
        let (dx, dy) = (r.x - m.rect.x, r.y - m.rect.y);
        let style = m.style;
        let shape = match &m.geometry {
            PreviewGeometry::Arrow { start, end } => {
                let (a, b) = if selected
                    && let Some(LiveAnnotation::Arrow { start, end, .. }) = s.live_draft
                {
                    (start, end)
                } else {
                    ((start.0 + dx, start.1 + dy), (end.0 + dx, end.1 + dy))
                };
                LiveAnnotation::Arrow {
                    start: a,
                    end: b,
                    style,
                }
            }
            PreviewGeometry::Brush(points) => LiveAnnotation::Brush {
                points: points.iter().map(|p| (p.0 + dx, p.1 + dy)).collect(),
                style,
            },
            PreviewGeometry::Ellipse => LiveAnnotation::Ellipse { rect: r, style },
            PreviewGeometry::Number(number) => LiveAnnotation::Number {
                rect: r,
                number: *number,
                style,
            },
            PreviewGeometry::Text(value) => LiveAnnotation::Text {
                rect: r,
                style,
                text: value.clone(),
            },
            _ => LiveAnnotation::Rectangle { rect: r, style },
        };
        grid = grid.child(
            render_live_annotation(&shape, inset, layout, s, format!("editor-mark-{}", m.id))
                .instant_changes(),
        );
        if !selected && !hover.is_some_and(|hit| hit.id == m.id) {
            continue;
        }
        let to_grid = |p: Point| [inset + p.0 as f32 * scale, p.1 as f32 * scale];
        match &shape {
            LiveAnnotation::Number { .. } => {
                grid = grid.child(
                    el().key(format!("number-ring-{}", m.id))
                        .absolute(x - 2., y - 2.)
                        .size(w + 4., h + 4.)
                        .radius(w * 0.5 + 2.)
                        .border(
                            1.5,
                            if selected {
                                theme::hud_mint()
                            } else {
                                Color::WHITE
                            },
                        ),
                );
            }
            LiveAnnotation::Rectangle { .. } | LiveAnnotation::Ellipse { .. } => {
                let ellipse = matches!(shape, LiveAnnotation::Ellipse { .. });
                let stroke = outline_width(r, style, s.display_scale_percent, scale, ellipse);
                let half = stroke * 0.5;
                let local = if ellipse && !selected {
                    ellipse_path(w, h, stroke)
                } else {
                    vec![
                        [half, half],
                        [w - half, half],
                        [w - half, h - half],
                        [half, h - half],
                    ]
                };
                let path = local.into_iter().map(|[a, b]| [x + a, y + b]).collect();
                grid = grid.child(guide(path, true, selected, style.color, layout));
                if selected {
                    for (idx, dir) in resize_grips(true).enumerate() {
                        let (gx, gy) = grip_center(r, dir, stroke / scale);
                        grips.push(dot(
                            format!("selected-shape-handle-{idx}"),
                            inset + gx * scale,
                            gy * scale,
                        ));
                    }
                }
            }
            LiveAnnotation::Arrow { start, end, .. } => {
                let endpoints = [to_grid(*start), to_grid(*end)];
                grid = grid.child(guide(
                    endpoints.to_vec(),
                    false,
                    selected,
                    style.color,
                    layout,
                ));
                if selected {
                    for (idx, [x, y]) in endpoints.into_iter().enumerate() {
                        grips.push(dot(format!("selected-arrow-handle-{idx}"), x, y));
                    }
                }
            }
            LiveAnnotation::Brush { points, .. } if !selected && points.len() > 1 => {
                let path = points.iter().copied().map(to_grid).collect();
                grid = grid.child(guide(path, false, false, style.color, layout));
            }
            LiveAnnotation::Text { .. } if !selected => {
                grid = grid.child(
                    el().key("mark-hover")
                        .absolute(x, y)
                        .size(w, h)
                        .border(1., theme::hud_mint().alpha(0.8))
                        .instant_changes(),
                );
            }
            _ => {}
        }
    }
    for grip in grips {
        grid = grid.child(grip);
    }
    grid
}
