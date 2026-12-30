//! Editor canvas preview, HUD toolbar, and overlay view layout.

use super::language_card::{
    has_language_card, ocr_only_card, recognizing_card, screenshot_translation,
};
use super::*;

#[derive(Clone, Copy)]
enum HudStyle {
    Primary,
    Elevated,
    Ghost,
    ActiveAccent,
    Danger,
}

fn hud_button(
    key: &'static str,
    title: &str,
    width: f32,
    height: f32,
    icon: Option<&'static str>,
    style: HudStyle,
) -> El {
    let (bg, hover, ink, weight, border) = match style {
        HudStyle::Primary => (
            theme::hud_mint(),
            theme::hud_mint_hover(),
            Color::BLACK,
            650.,
            None,
        ),
        HudStyle::Elevated => (
            theme::hud_elevated(),
            theme::hud_elevated_hover(),
            theme::hud_ink_primary(),
            550.,
            Some(Color::WHITE.alpha(0.10)),
        ),
        HudStyle::Ghost => (
            Color::WHITE.alpha(0.06),
            Color::WHITE.alpha(0.12),
            theme::hud_ink_secondary(),
            500.,
            None,
        ),
        HudStyle::ActiveAccent => (
            theme::hud_mint().alpha(0.16),
            theme::hud_mint().alpha(0.24),
            theme::hud_mint(),
            600.,
            Some(theme::hud_mint().alpha(0.42)),
        ),
        HudStyle::Danger => (
            theme::hud_danger().alpha(0.14),
            theme::hud_danger().alpha(0.24),
            theme::hud_danger(),
            550.,
            Some(theme::hud_danger().alpha(0.42)),
        ),
    };
    let mut inner = row().center_y().gap(5.);
    if let Some(d) = icon {
        inner = inner.child(theme::stroke_icon(d, ink, 14.5));
    }
    inner = inner.child(theme::label(title, 12., weight, ink));
    let mut btn = el()
        .key(key)
        .role("button")
        .label(title.to_owned())
        .size(width, height)
        .radius(height / 2.)
        .center()
        .fill(bg)
        .hover_fill(hover)
        .hit()
        .child(inner);
    if let Some(c) = border {
        btn = btn.border(1., c);
    }
    btn
}

fn tool_button(
    current: EditorTool,
    key: &'static str,
    title: &'static str,
    icon: &'static str,
    tool: EditorTool,
) -> El {
    let active = current == tool;
    let ink = if active {
        Color::BLACK
    } else {
        theme::hud_ink_tool()
    };
    el().key(key)
        .role("button")
        .label(if active {
            format!("{title}，已选中")
        } else {
            title.to_owned()
        })
        .size(64., 30.)
        .radius(15.)
        .center()
        .fill(if active {
            theme::hud_mint()
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(if active {
            theme::hud_mint_hover()
        } else {
            Color::WHITE.alpha(0.09)
        })
        .hit()
        .child(
            row()
                .center_y()
                .gap(4.5)
                .child(theme::stroke_icon(icon, ink, 15.))
                .child(theme::label(
                    title,
                    12.,
                    if active { 650. } else { 500. },
                    ink,
                )),
        )
        .on_press(move |state: &mut EditorOverlayState, _tx: &mut Tx| {
            state.set_tool(tool);
            state.queue(EditorCommand::SetTool(tool));
        })
}

fn history_icon_button(
    key: &'static str,
    title: &'static str,
    icon: &'static str,
    command: EditorCommand,
) -> El {
    el().key(key)
        .role("button")
        .label(title)
        .size(30., 30.)
        .radius(15.)
        .center()
        .hover_fill(Color::WHITE.alpha(0.09))
        .hit()
        .child(theme::stroke_icon(icon, theme::hud_ink_secondary(), 15.))
        .on_press(move |state: &mut EditorOverlayState, tx: &mut Tx| {
            perform(state, command.clone(), tx);
        })
}

fn action_button(
    key: &'static str,
    title: &str,
    width: f32,
    icon: Option<&'static str>,
    style: HudStyle,
    command: EditorCommand,
) -> El {
    hud_button(key, title, width, 34., icon, style).on_press(
        move |state: &mut EditorOverlayState, tx: &mut Tx| {
            perform(state, command.clone(), tx);
        },
    )
}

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

fn preview_grid(state: &EditorSnapshot) -> El {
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

fn editor_mode_label(state: &EditorSnapshot) -> &'static str {
    if state.selecting {
        "· 框选区域"
    } else if state.charts.iter().any(|v| *v) {
        "· 带状态截图预览"
    } else if state.translation().is_some() && state.can_translate {
        "· 截图翻译"
    } else if state.original.is_some() {
        "· 截图提取文字"
    } else {
        "· 截图编辑"
    }
}

/// Stable Rune editor view (`900 x 680` centered standalone window).
/// Unified Dark HUD chrome with FloatBean Green (`#239B71` / `#98F6A1`) accents and
/// high-readability Light Card overlays for translation and OCR results.
pub fn editor_overlay_view(state: &EditorOverlayState, _: &mut Cx<EditorOverlayState>) -> El {
    let source_extent = state.extent();
    let has_charts = state.chart_available.iter().any(|v| *v);
    let charts_active = state.charts.iter().any(|v| *v);
    let valid_text = state.text_valid.load(Ordering::Acquire);
    let show_translation =
        !state.selecting && state.translation().is_some() && state.can_translate && valid_text;
    let show_ocr =
        !state.selecting && state.original.is_some() && state.translation().is_none() && valid_text;
    let show_loading = !state.selecting && state.recognizing && !show_translation && !show_ocr;
    let show_stale_notice = !state.selecting
        && state.stale_revision().is_some()
        && !show_translation
        && !show_ocr
        && !show_loading;

    // 1. Top Header (48px)
    let size_text = if let Some(r) = state.crop {
        format!("{} × {} px", r.width, r.height)
    } else {
        format!("{} × {} px", source_extent.0, source_extent.1)
    };
    let freeze_text = match &state.frozen_time {
        Some(t) if !t.is_empty() => format!("快照已冻结 · {t}"),
        _ => "快照已冻结".to_owned(),
    };
    let header = row()
        .key("editor-title")
        .w_full()
        .h(48.)
        .center_y()
        .fill(theme::hud_surface().alpha(0.76))
        .border_sides([0., 0., 1., 0.], theme::hud_divider())
        .child(el().w(18.))
        .child(theme::logo_tinted(20., theme::hud_mint()))
        .child(el().w(8.))
        .child(theme::label("浮豆", 15., 650., theme::hud_ink_primary()))
        .child(el().w(6.))
        .child(theme::label(
            editor_mode_label(state),
            13.,
            450.,
            theme::hud_ink_secondary(),
        ))
        .child(el().w(10.))
        .child(
            el().h(24.)
                .radius(12.)
                .fill(theme::hud_elevated())
                .border(1., Color::WHITE.alpha(0.10))
                .center_y()
                .child(
                    row()
                        .child(el().w(10.))
                        .child(theme::tnum_label(size_text, 12., 500., theme::brand_soft()))
                        .child(el().w(10.)),
                ),
        )
        .child(el().grow(1.))
        .child(
            el().h(24.)
                .radius(12.)
                .fill(Color::WHITE.alpha(0.06))
                .center_y()
                .child(
                    row()
                        .child(el().w(10.))
                        .child(theme::tnum_label(
                            freeze_text,
                            12.,
                            450.,
                            theme::hud_ink_secondary(),
                        ))
                        .child(el().w(10.)),
                ),
        )
        .child(el().w(8.))
        .child(
            el().role("button")
                .label("关闭编辑器")
                .size(30., 30.)
                .radius(9.)
                .center()
                .hover_fill(Color::WHITE.alpha(0.10))
                .hit()
                .child(theme::stroke_icon(
                    theme::ICON_CLOSE,
                    theme::hud_ink_secondary(),
                    16.,
                ))
                .on_press(|s: &mut EditorSnapshot, tx: &mut Tx| {
                    perform(s, EditorCommand::Cancel, tx);
                }),
        )
        .child(el().w(14.));

    // 2. Contextual Toolbar (46px)
    let toolbar_bar =
        if state.selecting {
            row()
                .w_full()
                .h(46.)
                .center_y()
                .fill(theme::hud_bar())
                .border_sides([0., 0., 1., 0.], theme::hud_divider_soft())
                .child(el().w(18.))
                .child(theme::label(
                    "拖动框选目标区域 · 方向键微调 1px，Shift + 方向键微调 10px，空格键盘定点",
                    12.,
                    450.,
                    theme::hud_ink_secondary(),
                ))
                .child(el().grow(1.))
                .child(
                    el().h(26.)
                        .radius(13.)
                        .fill(theme::hud_elevated())
                        .center_y()
                        .child(
                            row()
                                .child(el().w(10.))
                                .child(theme::label("Enter 确认选区", 12., 550., theme::hud_mint()))
                                .child(el().w(10.)),
                        ),
                )
                .child(el().w(18.))
        } else {
            let tool_capsule = row()
                .key("editor-toolbar")
                .h(38.)
                .radius(19.)
                .fill(theme::hud_surface())
                .border(1., Color::WHITE.alpha(0.10))
                .center_y()
                .child(el().w(4.))
                .child(tool_button(
                    state.tool(),
                    "editor-tool-select",
                    "选择",
                    theme::ICON_SELECT,
                    EditorTool::Select,
                ))
                .child(el().w(2.))
                .child(tool_button(
                    state.tool(),
                    "editor-tool-rectangle",
                    "矩形",
                    theme::ICON_RECT,
                    EditorTool::Rectangle,
                ))
                .child(el().w(2.))
                .child(tool_button(
                    state.tool(),
                    "editor-tool-arrow",
                    "箭头",
                    theme::ICON_ARROW,
                    EditorTool::Arrow,
                ))
                .child(el().w(2.))
                .child(tool_button(
                    state.tool(),
                    "editor-tool-text",
                    "文字",
                    theme::ICON_TEXT,
                    EditorTool::Text,
                ))
                .child(el().w(2.))
                .child(tool_button(
                    state.tool(),
                    "editor-tool-brush",
                    "画笔",
                    theme::ICON_BRUSH,
                    EditorTool::Brush,
                ))
                .child(el().w(2.))
                .child(tool_button(
                    state.tool(),
                    "editor-tool-occlusion",
                    "遮挡",
                    theme::ICON_OCCLUDE,
                    EditorTool::Occlusion,
                ))
                .child(el().w(5.))
                .child(el().size(1., 15.).fill(Color::WHITE.alpha(0.16)))
                .child(el().w(4.))
                .child(history_icon_button(
                    "editor-undo",
                    "撤销",
                    theme::ICON_UNDO,
                    EditorCommand::Undo,
                ))
                .child(el().w(2.))
                .child(history_icon_button(
                    "editor-redo",
                    "重做",
                    theme::ICON_REDO,
                    EditorCommand::Redo,
                ))
                .child(el().w(4.));

            let mut right_group = row().key("editor-translation").center_y().gap(6.).child(
                hud_button(
                    "editor-extract",
                    if state.can_translate {
                        "截图翻译"
                    } else {
                        "提取文字"
                    },
                    96.,
                    32.,
                    Some(theme::ICON_TRANSLATE),
                    if show_translation || show_ocr || show_loading {
                        HudStyle::ActiveAccent
                    } else {
                        HudStyle::Elevated
                    },
                )
                .on_press(|s: &mut EditorOverlayState, tx: &mut Tx| {
                    perform(s, EditorCommand::ExtractText, tx);
                }),
            );
            if !state.recognizing && state.original.is_none() {
                right_group = right_group.child(
                    hud_button("editor-manual", "手动输入", 74., 32., None, HudStyle::Ghost)
                        .on_press(|s: &mut EditorOverlayState, tx: &mut Tx| {
                            perform(s, EditorCommand::OpenManualText, tx);
                        }),
                );
            }
            if has_charts && state.draft_rect.is_none() {
                right_group = right_group.child(
                    hud_button(
                        "performance-toggle",
                        if charts_active {
                            "移除性能"
                        } else {
                            "附上性能"
                        },
                        94.,
                        32.,
                        Some(theme::ICON_PERF),
                        if charts_active {
                            HudStyle::ActiveAccent
                        } else {
                            HudStyle::Elevated
                        },
                    )
                    .on_press(|s: &mut EditorOverlayState, tx: &mut Tx| {
                        perform(s, EditorCommand::TogglePerformance, tx);
                    }),
                );
            }

            let mut bar = row()
                .w_full()
                .h(46.)
                .center_y()
                .fill(theme::hud_bar())
                .border_sides([0., 0., 1., 0.], theme::hud_divider_soft())
                .child(el().w(16.))
                .child(tool_capsule);
            if let Some(id) = state
                .selected_mark
                .filter(|_| state.tool() == EditorTool::Select)
            {
                bar = bar.child(el().w(8.)).child(
                    hud_button("delete-mark", "删除标注", 72., 30., None, HudStyle::Danger)
                        .on_press(move |s: &mut EditorOverlayState, tx: &mut Tx| {
                            perform(s, EditorCommand::DeleteAnnotation(id), tx);
                        }),
                );
            }
            bar.child(el().grow(1.))
                .child(right_group)
                .child(el().w(16.))
        };

    // 3. Optional Performance Metric Chip Subbar (36px)
    let perf_subbar = if !state.selecting && state.draft_rect.is_none() && has_charts {
        let mut chips = row()
            .w_full()
            .h(36.)
            .center_y()
            .fill(theme::hud_subbar())
            .border_sides([0., 0., 1., 0.], theme::hud_divider_soft())
            .child(el().w(18.))
            .child(theme::label(
                "附加指标：",
                12.,
                500.,
                theme::hud_ink_secondary(),
            ))
            .child(el().w(4.));
        for (index, name) in crate::METRIC_LABELS.iter().enumerate() {
            if state.chart_available[index] {
                let on = state.charts[index];
                let tint = theme::metric_tint(index);
                let title = format!("{} {name}", if on { "✓" } else { "○" });
                chips = chips
                    .child(
                        el().key(format!("chart-{index}"))
                            .role("button")
                            .label(format!(
                                "{name}曲线，{}",
                                if on { "已附加" } else { "未附加" }
                            ))
                            .size(66., 24.)
                            .radius(12.)
                            .center()
                            .fill(if on {
                                tint.alpha(0.16)
                            } else {
                                theme::hud_elevated()
                            })
                            .hover_fill(if on {
                                tint.alpha(0.24)
                            } else {
                                theme::hud_elevated_hover()
                            })
                            .border(
                                1.,
                                if on {
                                    tint.alpha(0.42)
                                } else {
                                    Color::WHITE.alpha(0.10)
                                },
                            )
                            .hit()
                            .child(theme::label(
                                title,
                                12.,
                                if on { 600. } else { 500. },
                                if on { tint } else { theme::hud_ink_secondary() },
                            ))
                            .on_press(move |s: &mut EditorSnapshot, _: &mut Tx| {
                                s.queue(EditorCommand::ToggleChart(index));
                            }),
                    )
                    .child(el().w(6.));
            }
        }
        let coverage = match &state.frozen_time {
            Some(t) if !t.is_empty() => format!("已冻结 {t}（最近 60 秒）"),
            _ => "已冻结触发前 60 秒性能快照".to_owned(),
        };
        chips
            .child(el().grow(1.))
            .child(theme::tnum_label(
                coverage,
                12.,
                450.,
                theme::hud_ink_secondary(),
            ))
            .child(el().w(18.))
    } else {
        el()
    };

    // 4. Main Dark Studio Canvas (grow(1.))
    let preview_frame = el()
        .key("editor-screenshot")
        .radius(10.)
        .fill(theme::hud_surface())
        .border(
            1.,
            if state.selecting {
                Color::WHITE.alpha(0.14)
            } else {
                theme::hud_metric_gpu().alpha(0.55)
            },
        )
        .shadow(10., 28., Color::BLACK.alpha(0.42))
        .child(preview_grid(state));

    let draft_bar = if state.draft_rect.is_some() {
        row()
            .h(40.)
            .radius(20.)
            .fill(theme::hud_surface())
            .border(1., theme::hud_mint().alpha(0.58))
            .shadow(10., 24., Color::BLACK.alpha(0.46))
            .center_y()
            .child(el().w(14.))
            .child(theme::label("文字", 12., 600., theme::hud_mint()))
            .child(el().w(8.))
            .child(el().size(1., 14.).fill(Color::WHITE.alpha(0.16)))
            .child(el().w(8.))
            .child(
                rune::text_input(&state.draft, TextStyle::new(13.5, 450.))
                    .key("editor-draft")
                    .label("标注文字")
                    .single_line()
                    .w(300.)
                    .h(28.)
                    .padding(4.)
                    .radius(7.)
                    .fill(Color::WHITE.alpha(0.10))
                    .border(1., Color::WHITE.alpha(0.18))
                    .color(Color::WHITE)
                    .on_edit(|s: &mut EditorSnapshot| &mut s.draft)
                    .on_submit(|s: &mut EditorSnapshot, _| s.finish_text(true)),
            )
            .child(el().w(8.))
            .child(
                hud_button(
                    "editor-draft-apply",
                    "添加",
                    56.,
                    28.,
                    None,
                    HudStyle::Primary,
                )
                .on_press(|s: &mut EditorSnapshot, _: &mut Tx| s.finish_text(true)),
            )
            .child(el().w(6.))
            .child(
                hud_button(
                    "editor-draft-cancel",
                    "取消",
                    54.,
                    28.,
                    None,
                    HudStyle::Ghost,
                )
                .on_press(|s: &mut EditorSnapshot, _: &mut Tx| s.finish_text(false)),
            )
            .child(el().w(8.))
    } else {
        el()
    };

    let language_overlay = if show_translation {
        screenshot_translation(state, state.translation().unwrap())
    } else if show_ocr {
        ocr_only_card(state)
    } else if show_loading {
        recognizing_card(state)
    } else {
        el()
    };

    let stale_notice = if show_stale_notice {
        row()
            .key("editor-stale")
            .w(668.)
            .h(46.)
            .radius(13.)
            .fill(theme::hud_notice_bg())
            .border(1., theme::hud_metric_disk().alpha(0.38))
            .center_y()
            .child(el().w(14.))
            .child(el().size(8., 8.).radius(4.).fill(theme::hud_metric_disk()))
            .child(el().w(10.))
            .child(theme::label(
                "画面遮挡已更新，旧识别与关联译文已安全清除。",
                12.5,
                500.,
                Color::WHITE,
            ))
            .child(el().grow(1.))
            .child(
                hud_button(
                    "editor-stale-reextract",
                    "重新提取文字",
                    104.,
                    28.,
                    None,
                    HudStyle::Primary,
                )
                .on_press(|s: &mut EditorOverlayState, tx: &mut Tx| {
                    perform(s, EditorCommand::ExtractText, tx);
                }),
            )
            .child(el().w(12.))
    } else {
        el().key("editor-stale").size(1., 1.)
    };

    let mut canvas_col = col()
        .key("editor-canvas")
        .w_full()
        .grow(1.)
        .padding(14.)
        .gap(12.)
        .center()
        .fill(theme::hud_window())
        .child(preview_frame);
    if state.draft_rect.is_some() {
        canvas_col = canvas_col.child(draft_bar);
    }
    if show_translation || show_ocr || show_loading {
        canvas_col = canvas_col.child(language_overlay);
    }
    canvas_col = canvas_col.child(stale_notice);

    // 5. Bottom Footer (54px)
    let footer = if state.selecting {
        let mut right = row().center_y().gap(8.).child(action_button(
            "editor-cancel",
            "取消（Esc）",
            96.,
            None,
            HudStyle::Ghost,
            EditorCommand::Cancel,
        ));
        if let Some(rect) = state.crop {
            right = right.child(
                hud_button(
                    "confirm-crop",
                    "确认选区（Enter）",
                    136.,
                    34.,
                    None,
                    HudStyle::Primary,
                )
                .on_press(move |s: &mut EditorSnapshot, _: &mut Tx| {
                    s.queue(EditorCommand::Select(rect));
                }),
            );
        }
        row()
            .w_full()
            .h(54.)
            .center_y()
            .fill(theme::hud_surface().alpha(0.84))
            .border_sides([1., 0., 0., 0.], theme::hud_divider())
            .child(el().w(18.))
            .child(
                theme::label(
                    "框选仅限当前屏幕，跨边界自动夹紧",
                    12.,
                    450.,
                    theme::hud_ink_secondary(),
                )
                .key("editor-revision"),
            )
            .child(el().grow(1.))
            .child(right)
            .child(el().w(18.))
    } else if !state.sticker_choices.is_empty() {
        let mut choices = row().center_y().gap(6.);
        for &id in &state.sticker_choices {
            choices = choices.child(
                el().key(format!("sticker-close-{id}"))
                    .role("button")
                    .label(format!("关闭贴图 #{id}"))
                    .size(58., 32.)
                    .radius(16.)
                    .center()
                    .fill(theme::hud_elevated())
                    .hover_fill(theme::hud_elevated_hover())
                    .border(1., Color::WHITE.alpha(0.10))
                    .hit()
                    .child(theme::tnum_label(
                        format!("#{id} ×"),
                        12.,
                        550.,
                        Color::WHITE,
                    ))
                    .on_press(move |s: &mut EditorSnapshot, _: &mut Tx| {
                        s.sticker_choices.clear();
                        s.queue(EditorCommand::CloseSticker(id));
                    }),
            );
        }
        choices = choices.child(
            hud_button(
                "sticker-limit-back",
                "返回",
                66.,
                32.,
                None,
                HudStyle::Ghost,
            )
            .on_press(|s: &mut EditorSnapshot, _: &mut Tx| s.sticker_choices.clear()),
        );
        row()
            .w_full()
            .h(54.)
            .center_y()
            .fill(theme::hud_surface().alpha(0.9))
            .border_sides([1., 0., 0., 0.], theme::hud_divider())
            .child(el().w(18.))
            .child(el().size(8., 8.).radius(4.).fill(theme::hud_metric_disk()))
            .child(el().w(8.))
            .child(
                theme::label(
                    "贴图已达 5 张上限，请选择要关闭的贴图：",
                    12.,
                    550.,
                    theme::hud_metric_disk(),
                )
                .key("editor-revision"),
            )
            .child(el().grow(1.))
            .child(choices)
            .child(el().w(18.))
    } else {
        let status_copy = if state.draft_rect.is_some() {
            "按 Enter 确认文字草稿，Esc 取消输入".to_owned()
        } else if charts_active {
            "预览与复制/保存共用同一展平合成图，不含用户名或进程名".to_owned()
        } else if !state.status().is_empty() {
            state.status().to_owned()
        } else {
            "Enter 复制图片 · Ctrl+S 保存 PNG · Esc 退出".to_owned()
        };
        let copy_title = if charts_active {
            "复制带状态截图"
        } else {
            "复制到剪贴板"
        };
        let copy_width = if charts_active { 134. } else { 122. };
        let submit = row()
            .key("editor-submit")
            .center_y()
            .gap(8.)
            .child(action_button(
                "editor-sticker",
                "贴图",
                64.,
                None,
                HudStyle::Elevated,
                EditorCommand::CreateSticker,
            ))
            .child(action_button(
                "editor-submit-png",
                "保存 PNG",
                88.,
                None,
                HudStyle::Elevated,
                EditorCommand::SubmitPng,
            ))
            .child(action_button(
                "editor-cancel",
                "取消",
                64.,
                None,
                HudStyle::Ghost,
                EditorCommand::Cancel,
            ))
            .child(action_button(
                "editor-copy",
                copy_title,
                copy_width,
                Some(theme::ICON_COPY),
                HudStyle::Primary,
                EditorCommand::CopyPng,
            ));
        row()
            .w_full()
            .h(54.)
            .center_y()
            .fill(theme::hud_surface().alpha(0.84))
            .border_sides([1., 0., 0., 0.], theme::hud_divider())
            .child(el().w(18.))
            .child(el().size(7., 7.).radius(3.5).fill(theme::hud_mint()))
            .child(el().w(8.))
            .child(
                theme::label(status_copy, 12., 450., theme::hud_ink_secondary())
                    .key("editor-revision")
                    .truncate(),
            )
            .child(el().grow(1.))
            .child(submit)
            .child(el().w(18.))
    };

    col()
        .key("editor-surface")
        .w_full()
        .h_full()
        .fill(theme::hud_window())
        .child(header)
        .child(toolbar_bar)
        .child(perf_subbar)
        .child(canvas_col)
        .child(footer)
}
