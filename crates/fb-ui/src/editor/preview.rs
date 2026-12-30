//! Interactive screenshot canvas preview, crop handles, and annotation dragging.

use super::language_card::has_language_card;
use super::*;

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
const GRIPS: [(i32, i32); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
];

pub(super) fn preview_grid(state: &EditorSnapshot) -> El {
    let (width, height) = state.preview_extent();
    // Keep exact 320px/180px fit budgets so drag-to-physical-pixel mapping stays deterministic
    // and never crowds the translation card or bottom action bar inside 900x680.
    let max_height = if has_language_card(state) { 180. } else { 320. };
    let max_width = if state.selecting { 820.0 } else { 668.0 };
    let scale = (max_width / width.max(1) as f32).min(max_height / height.max(1) as f32);
    let source = state.extent();
    let mut grid = el()
        .key("editor-pixel-grid")
        .size(width as f32 * scale, height as f32 * scale)
        .pixels(&state.preview_image)
        .hit()
        .on_drag(move |s: &mut EditorOverlayState, drag, tx: &mut Tx| {
            if !s.screenshot_available() || s.draft_rect.is_some() {
                return;
            }
            if drag.cancelled() {
                if let Some((old, _, _)) = s.grab.take() {
                    s.crop = Some(old);
                    s.selection = old;
                }
                return;
            }
            let sx = drag.w / width.max(1) as f32;
            let sy = drag.h / height.max(1) as f32;
            let (x, y) = (
                (drag.start_x / sx).floor() as i32 - (width.saturating_sub(source.0) / 2) as i32,
                (drag.start_y / sy).floor() as i32,
            );
            let (dx, dy) = ((drag.dx / sx).round() as i32, (drag.dy / sy).round() as i32);
            if matches!(drag.phase, rune::Phase::Down) {
                s.grab = None;
                if let Some(r) = s.crop {
                    let grip = GRIPS.into_iter().find(|&(a, b)| {
                        let gx = (r.x as f32 + r.width as f32 * (a + 1) as f32 / 2.0) * sx;
                        let gy = (r.y as f32 + r.height as f32 * (b + 1) as f32 / 2.0) * sy;
                        (drag.start_x - gx).abs() <= 6.0 && (drag.start_y - gy).abs() <= 6.0
                    });
                    if let Some((a, b)) = grip.or_else(|| contains(r, x, y).then_some((0, 0))) {
                        s.grab = Some((r, a, b))
                    }
                }
                if !s.selecting && s.tool() == EditorTool::Select {
                    s.selected_mark = s
                        .preview_annotations
                        .iter()
                        .rev()
                        .find(|m| contains(m.rect, x, y))
                        .map(|m| m.id);
                    if let Some(mark) = s
                        .preview_annotations
                        .iter()
                        .find(|m| Some(m.id) == s.selected_mark)
                    {
                        s.selection = mark.rect;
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
                    s.queue(EditorCommand::MoveAnnotation(mark.id, rect.x, rect.y))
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
            rect.x -= (width.saturating_sub(source.0) / 2) as i32;
            if rect.x < 0
                || rect.y < 0
                || rect.x as u32 + rect.width > source.0
                || rect.y as u32 + rect.height > source.1
            {
                return;
            }
            if s.selecting || matches!(drag.phase, rune::Phase::Up) {
                s.apply_rect(rect, tx)
            }
        });
    if !state.selecting && state.tool() == EditorTool::Select && state.selected_mark.is_some() {
        let r = state.selection;
        let x = (r.x as f32 + (width.saturating_sub(source.0) / 2) as f32) * scale;
        let y = r.y as f32 * scale;
        let (w, h) = (r.width as f32 * scale, r.height as f32 * scale);
        for (left, top, a, b) in [
            (x, y, w, 2.),
            (x, y + h - 2., w, 2.),
            (x, y, 2., h),
            (x + w - 2., y, 2., h),
        ] {
            grid = grid.child(el().absolute(left, top).size(a, b).fill(theme::hud_mint()));
        }
    }
    if let Some(r) = state.crop {
        let (x, y, w, h) = (
            r.x as f32 * scale,
            r.y as f32 * scale,
            r.width as f32 * scale,
            r.height as f32 * scale,
        );
        let (right, bottom) = (width as f32 * scale, height as f32 * scale);
        for (l, t, a, b) in [
            (0.0, 0.0, right, y),
            (0.0, y + h, right, bottom - y - h),
            (0.0, y, x, h),
            (x + w, y, right - x - w, h),
        ] {
            if a > 0.0 && b > 0.0 {
                grid = grid.child(el().absolute(l, t).size(a, b).fill(theme::hud_scrim()));
            }
        }
        let stroke = theme::hud_crop_stroke();
        for (left, top, bw, bh) in [
            (x, y, w, 2.0),
            (x, y + h - 2.0, w, 2.0),
            (x, y, 2.0, h),
            (x + w - 2.0, y, 2.0, h),
        ] {
            grid = grid.child(el().absolute(left, top).size(bw, bh).fill(stroke));
        }
        for (i, (a, b)) in GRIPS.iter().enumerate() {
            grid = grid.child(
                el().key(format!("crop-grip-{i}"))
                    .absolute(
                        x + w * (a + 1) as f32 / 2.0 - 4.5,
                        y + h * (b + 1) as f32 / 2.0 - 4.5,
                    )
                    .size(9.0, 9.0)
                    .radius(2.)
                    .fill(Color::WHITE)
                    .border(1.5, stroke),
            );
        }
        let badge_y = if y >= 28. { y - 26. } else { y + 6. };
        let badge_x = x.clamp(4., (right - 104.).max(4.));
        grid = grid.child(
            el().absolute(badge_x, badge_y)
                .h(22.)
                .radius(11.)
                .fill(theme::hud_surface().alpha(0.9))
                .border(1., Color::WHITE.alpha(0.16))
                .center_y()
                .child(
                    row()
                        .child(el().w(8.))
                        .child(theme::tnum_label(
                            format!("{} × {} px", r.width, r.height),
                            11.5,
                            550.,
                            Color::WHITE,
                        ))
                        .child(el().w(8.)),
                ),
        );
    }
    grid
}
