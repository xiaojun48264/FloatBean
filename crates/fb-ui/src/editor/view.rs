//! Fullscreen PixPin-style screenshot capture scrim, floating selection-anchored toolbar,
//! translation control bar, and optional text drawer.

use super::language_card::{
    OCR_CARD_HEIGHT, TRANSLATION_CARD_HEIGHT, has_language_drawer, ocr_only_card,
    screenshot_translation,
};
use super::preview::{
    CanvasLayout, compute_layout, magnifier_loupe, preview_grid, selection_chrome,
};
use super::*;

#[derive(Clone, Copy)]
pub(super) enum PillStyle {
    Primary,
    Elevated,
    Ghost,
    ActiveAccent,
    Danger,
}

pub(super) fn bar_button(
    key: &'static str,
    title: &str,
    a11y_label: &str,
    width: f32,
    height: f32,
    icon: Option<&'static str>,
    style: PillStyle,
) -> El {
    let (bg, hover, ink, weight, border) = match style {
        PillStyle::Primary => (
            theme::hud_mint(),
            theme::hud_mint_hover(),
            Color::BLACK,
            650.,
            None,
        ),
        PillStyle::Elevated => (
            Color::WHITE.alpha(0.08),
            Color::WHITE.alpha(0.16),
            theme::hud_ink_primary(),
            550.,
            Some(Color::WHITE.alpha(0.10)),
        ),
        PillStyle::Ghost => (
            Color::TRANSPARENT,
            Color::WHITE.alpha(0.11),
            theme::hud_ink_tool(),
            500.,
            None,
        ),
        PillStyle::ActiveAccent => (
            theme::hud_mint().alpha(0.18),
            theme::hud_mint().alpha(0.28),
            theme::hud_mint(),
            600.,
            Some(theme::hud_mint().alpha(0.46)),
        ),
        PillStyle::Danger => (
            theme::hud_danger().alpha(0.15),
            theme::hud_danger().alpha(0.26),
            theme::hud_danger(),
            550.,
            Some(theme::hud_danger().alpha(0.42)),
        ),
    };
    let mut inner = row().center_y().gap(4.);
    if let Some(d) = icon {
        inner = inner.child(theme::stroke_icon(d, ink, 14.5));
    }
    if !title.is_empty() {
        inner = inner.child(theme::label(title, 11.5, weight, ink));
    }
    let mut btn = el()
        .key(key)
        .role("button")
        .label(a11y_label.to_owned())
        .help(a11y_label)
        .focusable(true)
        .size(width, height)
        .radius(8.0)
        .center()
        .fill(bg)
        .hover_fill(hover)
        .cursor(Cursor::Pointer)
        .hit()
        .child(inner);
    if let Some(c) = border {
        btn = btn.border(1., c);
    }
    btn
}

fn tool_icon_button(
    current: EditorTool,
    selecting: bool,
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
        .help(match tool {
            EditorTool::Rectangle => "矩形 · 按住 Shift 绘制正方形",
            EditorTool::Ellipse => "椭圆 · 按住 Shift 绘制正圆",
            EditorTool::Arrow => "箭头 · 按住 Shift 按 45° 对齐",
            EditorTool::Text => "文字 · 双击已有文字重新编辑",
            EditorTool::Number => "序号 · 单击依次编号，删除后自动重排",
            _ => title,
        })
        .focusable(true)
        .label(if active {
            format!("{title}，已选中")
        } else {
            title.to_owned()
        })
        .size(30., 30.)
        .radius(8.)
        .center()
        .fill(if active {
            theme::hud_mint()
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(if active {
            theme::hud_mint_hover()
        } else {
            Color::WHITE.alpha(0.11)
        })
        .cursor(Cursor::Pointer)
        .hit()
        .child(theme::stroke_icon(icon, ink, 15.5))
        .on_press(move |state: &mut EditorOverlayState, _tx: &mut Tx| {
            if state.canvas_locked() || state.gesture_active() {
                return;
            }
            if state.draft_rect.is_some() {
                state.finish_text(true);
            }
            let next = if state.tool() == tool && state.selected_mark.is_none() {
                EditorTool::Select
            } else {
                tool
            };
            state.selected_mark = None;
            state.set_tool(next);
            if !selecting {
                state.queue(EditorCommand::SetTool(next));
            }
        })
}

fn icon_action(
    key: &'static str,
    title: &'static str,
    icon: &'static str,
    tint: Color,
    command: EditorCommand,
) -> El {
    el().key(key)
        .role("button")
        .label(title)
        .help(title)
        .focusable(true)
        .size(30., 30.)
        .radius(8.)
        .center()
        .hover_fill(Color::WHITE.alpha(0.11))
        .cursor(Cursor::Pointer)
        .hit()
        .child(theme::stroke_icon(icon, tint, 15.))
        .on_press(move |state: &mut EditorOverlayState, tx: &mut Tx| {
            perform(state, command.clone(), tx);
        })
}

/// Anchor a floating bar relative to `sel` `[x, y, w, h]`: prefer directly below right-aligned,
/// flip above if clipped at bottom, or float inside near bottom if selection spans the screen.
pub(super) fn anchor_floating_bar(
    sel: [f32; 4],
    bar_w: f32,
    bar_h: f32,
    viewport: (f32, f32),
) -> (f32, f32) {
    let (vw, vh) = viewport;
    let margin = 10.0;
    let [sx, sy, sw, sh] = sel;
    let max_x = (vw - bar_w - margin).max(margin);
    let x = (sx + sw - bar_w).clamp(margin, max_x);
    let below = sy + sh + margin;
    if below + bar_h + margin <= vh {
        return (x, below);
    }
    let above = sy - bar_h - margin;
    if above >= margin {
        return (x, above);
    }
    let inside = (sy + sh - bar_h - 12.0).clamp(margin, (vh - bar_h - margin).max(margin));
    (x, inside)
}

fn add_scrim(mut root: El, layout: CanvasLayout, dim_whole: bool) -> El {
    let (vw, vh) = layout.viewport;
    if dim_whole {
        return root.child(
            el().key("editor-scrim-full")
                .absolute(0.0, 0.0)
                .size(vw, vh)
                .fill(Color::BLACK.alpha(0.32)),
        );
    }
    let Some([sx, sy, sw, sh]) = layout.selection_rect else {
        return root;
    };
    let scrim = theme::hud_scrim();
    let right = (sx + sw).min(vw);
    let bottom = (sy + sh).min(vh);
    for (key, l, t, w, h) in [
        ("editor-scrim-top", 0.0, 0.0, vw, sy.max(0.0)),
        (
            "editor-scrim-bottom",
            0.0,
            bottom,
            vw,
            (vh - bottom).max(0.0),
        ),
        (
            "editor-scrim-left",
            0.0,
            sy.max(0.0),
            sx.max(0.0),
            (bottom - sy.max(0.0)).max(0.0),
        ),
        (
            "editor-scrim-right",
            right,
            sy.max(0.0),
            (vw - right).max(0.0),
            (bottom - sy.max(0.0)).max(0.0),
        ),
    ] {
        if w > 0.5 && h > 0.5 {
            root = root.child(el().key(key).absolute(l, t).size(w, h).fill(scrim));
        }
    }
    root
}

fn build_floating_toolbar(
    state: &EditorSnapshot,
    selecting_crop: Option<RectPx>,
    translation_active: bool,
) -> (El, f32) {
    let mut bar = row()
        .key("editor-toolbar")
        .h(40.)
        .radius(12.)
        .fill(theme::hud_surface().alpha(0.95))
        .border(1., Color::WHITE.alpha(0.15))
        .shadow(10., 26., Color::BLACK.alpha(0.46))
        .center_y()
        .child(el().w(6.));
    let mut width = 12.0_f32;

    for (key, title, icon, tool) in [
        (
            "editor-tool-rectangle",
            "矩形",
            theme::ICON_RECT,
            EditorTool::Rectangle,
        ),
        (
            "editor-tool-ellipse",
            "椭圆",
            theme::ICON_ELLIPSE,
            EditorTool::Ellipse,
        ),
        (
            "editor-tool-arrow",
            "箭头",
            theme::ICON_ARROW,
            EditorTool::Arrow,
        ),
        (
            "editor-tool-brush",
            "画笔",
            theme::ICON_BRUSH,
            EditorTool::Brush,
        ),
        (
            "editor-tool-text",
            "文字",
            theme::ICON_TEXT,
            EditorTool::Text,
        ),
        (
            "editor-tool-number",
            "序号",
            "M10 1.5 C21.3 1.5 21.3 18.5 10 18.5 C-1.3 18.5 -1.3 1.5 10 1.5 Z M7.5 8 L10.5 5.8 V14.3 M8 14.3 H13",
            EditorTool::Number,
        ),
        (
            "editor-tool-occlusion",
            "安全擦除",
            theme::ICON_OCCLUDE,
            EditorTool::Occlusion,
        ),
    ] {
        bar = bar
            .child(tool_icon_button(
                state.tool(),
                selecting_crop.is_some(),
                key,
                title,
                icon,
                tool,
            ))
            .child(el().w(2.));
        width += 32.0;
    }

    let history_tint =
        if selecting_crop.is_some() || state.draft_rect.is_some() || state.gesture_active() {
            theme::hud_ink_secondary().alpha(0.38)
        } else {
            theme::hud_ink_secondary()
        };
    bar = bar
        .child(el().w(3.))
        .child(el().size(1., 16.).fill(Color::WHITE.alpha(0.16)))
        .child(el().w(3.))
        .child(icon_action(
            "editor-undo",
            "撤销（Ctrl+Z）",
            theme::ICON_UNDO,
            history_tint,
            EditorCommand::Undo,
        ))
        .child(el().w(2.))
        .child(icon_action(
            "editor-redo",
            "重做（Ctrl+Y）",
            theme::ICON_REDO,
            history_tint,
            EditorCommand::Redo,
        ));
    width += 69.0;
    if selecting_crop.is_none()
        && state.draft_rect.is_none()
        && let Some(id) = state.selected_mark
    {
        bar = bar.child(el().w(4.)).child(
            bar_button(
                "delete-mark",
                "删",
                "删除标注（Delete）",
                32.,
                30.,
                None,
                PillStyle::Danger,
            )
            .on_press(move |s: &mut EditorOverlayState, tx: &mut Tx| {
                perform(s, EditorCommand::DeleteAnnotation(id), tx);
            }),
        );
        width += 36.0;
    }

    bar = bar
        .child(el().w(4.))
        .child(el().size(1., 16.).fill(Color::WHITE.alpha(0.16)))
        .child(el().w(4.));
    width += 9.0;

    if state.can_scroll
        && let Some(crop) = selecting_crop
    {
        bar = bar
            .child(
                bar_button(
                    "editor-long-capture",
                    "长截图",
                    "滚动拼接选区内的内容",
                    58.,
                    30.,
                    None,
                    PillStyle::Elevated,
                )
                .on_press(move |s: &mut EditorSnapshot, _: &mut Tx| {
                    s.scroll_action(ScrollAction::Start(crop))
                }),
            )
            .child(el().w(4.));
        width += 62.;
    }

    // Language cluster
    let mut feature_group = row().key("editor-translation").center_y().gap(4.);
    let mut feature_w = 0.0_f32;
    if state.can_translate {
        let crop_copy = selecting_crop;
        feature_group = feature_group.child(
            bar_button(
                "editor-translate",
                "翻译",
                "原位截图翻译",
                56.,
                30.,
                Some(theme::ICON_TRANSLATE),
                if translation_active {
                    PillStyle::ActiveAccent
                } else {
                    PillStyle::Elevated
                },
            )
            .on_press(move |s: &mut EditorOverlayState, tx: &mut Tx| {
                if let Some(rect) = crop_copy {
                    s.queue(EditorCommand::CommitSelection {
                        rect,
                        next: PostSelectAction::TranslateOverlay,
                    });
                } else {
                    perform(s, EditorCommand::TranslateSelection, tx);
                }
            }),
        );
        feature_w += 56.0;
    }
    {
        let crop_copy = selecting_crop;
        let ocr_active = !state.selecting
            && state.original.is_some()
            && state.overlay_blocks.is_empty()
            && state.translation().is_none();
        feature_group = feature_group.child(
            bar_button(
                "editor-extract",
                "文字",
                "离线提取文字",
                54.,
                30.,
                Some(theme::ICON_TEXT_LIST),
                if ocr_active {
                    PillStyle::ActiveAccent
                } else {
                    PillStyle::Ghost
                },
            )
            .on_press(move |s: &mut EditorOverlayState, tx: &mut Tx| {
                if let Some(rect) = crop_copy {
                    s.queue(EditorCommand::CommitSelection {
                        rect,
                        next: PostSelectAction::ExtractText,
                    });
                } else {
                    perform(s, EditorCommand::ExtractText, tx);
                }
            }),
        );
        feature_w += if feature_w > 0.0 { 58.0 } else { 54.0 };
    }
    bar = bar.child(feature_group);
    width += feature_w;

    bar = bar
        .child(el().w(4.))
        .child(el().size(1., 16.).fill(Color::WHITE.alpha(0.16)))
        .child(el().w(4.));
    width += 9.0;

    // Output cluster (Pin Sticker, Save PNG, Cancel, Copy)
    let submit = row()
        .key("editor-submit")
        .center_y()
        .gap(4.)
        .child(
            bar_button(
                "editor-sticker",
                "贴图",
                "钉到桌面贴图",
                54.,
                30.,
                Some(theme::ICON_PIN),
                PillStyle::Elevated,
            )
            .on_press(move |s: &mut EditorOverlayState, tx: &mut Tx| {
                perform(s, EditorCommand::CreateSticker, tx);
            }),
        )
        .child(
            bar_button(
                "editor-submit-png",
                "保存",
                "保存为 PNG（Ctrl+S）",
                54.,
                30.,
                Some(theme::ICON_SAVE),
                PillStyle::Elevated,
            )
            .on_press(|s: &mut EditorOverlayState, tx: &mut Tx| {
                perform(s, EditorCommand::SubmitPng, tx);
            }),
        )
        .child(icon_action(
            "editor-cancel",
            "取消（Esc）",
            theme::ICON_CLOSE,
            theme::hud_ink_secondary(),
            EditorCommand::Cancel,
        ))
        .child(
            bar_button(
                "editor-copy",
                "复制",
                "复制到剪贴板（Enter）",
                64.,
                30.,
                Some(theme::ICON_CHECK),
                PillStyle::Primary,
            )
            .on_press(move |s: &mut EditorOverlayState, tx: &mut Tx| {
                perform(s, EditorCommand::CopyPng, tx);
            }),
        );
    bar = bar.child(submit).child(el().w(6.));
    width += 54.0 + 4.0 + 54.0 + 4.0 + 30.0 + 4.0 + 64.0;

    (bar, width)
}

fn build_annotation_style_subbar(state: &EditorSnapshot, is_text_context: bool) -> (El, f32) {
    let style = state.annotation_style();
    let mut bar = row()
        .key("editor-style-subbar")
        .h(34.0)
        .radius(10.0)
        .fill(theme::hud_surface().alpha(0.95))
        .border(1.0, Color::WHITE.alpha(0.15))
        .shadow(8.0, 20.0, Color::BLACK.alpha(0.42))
        .center_y()
        .child(el().w(8.0));
    let mut width = 16.0_f32;
    if is_text_context {
        bar = bar.child(font::trigger(style)).child(el().w(6.));
        width += 122.;
    }

    for (idx, thickness) in fb_core::AnnotationThickness::ALL.into_iter().enumerate() {
        let active = style.thickness == thickness;
        let label_text = if is_text_context || state.tool() == EditorTool::Number {
            thickness.text_label()
        } else {
            thickness.stroke_label()
        };
        let dot_size = match thickness {
            fb_core::AnnotationThickness::Small => 4.5,
            fb_core::AnnotationThickness::Medium => 7.5,
            fb_core::AnnotationThickness::Large => 11.0,
        };
        let child = if is_text_context || state.tool() == EditorTool::Number {
            theme::label(
                label_text,
                11.5,
                600.,
                if active {
                    Color::BLACK
                } else {
                    theme::hud_ink_primary()
                },
            )
        } else {
            el().size(dot_size, dot_size)
                .radius(dot_size * 0.5)
                .fill(if active { Color::BLACK } else { Color::WHITE })
        };
        let description = format!(
            "{}{label_text}",
            if is_text_context {
                "字号"
            } else if state.tool() == EditorTool::Number {
                "大小"
            } else {
                "粗细"
            }
        );
        bar = bar
            .child(
                el().key(format!("editor-thickness-{idx}"))
                    .role("button")
                    .label(description.clone())
                    .help(description)
                    .focusable(true)
                    .size(26.0, 26.0)
                    .radius(7.0)
                    .center()
                    .fill(if active {
                        theme::hud_mint()
                    } else {
                        Color::TRANSPARENT
                    })
                    .hover_fill(if active {
                        theme::hud_mint_hover()
                    } else {
                        Color::WHITE.alpha(0.12)
                    })
                    .cursor(Cursor::Pointer)
                    .hit()
                    .child(child)
                    .on_press(move |s: &mut EditorOverlayState, tx: &mut Tx| {
                        tx.instant();
                        let mut next = s.annotation_style();
                        next.thickness = thickness;
                        s.apply_style_selection(next);
                    }),
            )
            .child(el().w(3.0));
        width += 29.0;
    }

    bar = bar
        .child(el().w(3.0))
        .child(el().size(1.0, 16.0).fill(Color::WHITE.alpha(0.16)))
        .child(el().w(6.0));
    width += 10.0;

    for (idx, color) in fb_core::AnnotationColor::PALETTE.into_iter().enumerate() {
        let active = style.color == color;
        let swatch = Color::srgba_u8(color.red, color.green, color.blue, 255);
        bar = bar
            .child(
                el().key(format!("editor-color-{idx}"))
                    .role("button")
                    .help(color.label())
                    .focusable(true)
                    .label(if active {
                        format!("{}，已选中", color.label())
                    } else {
                        color.label().to_owned()
                    })
                    .size(24.0, 24.0)
                    .radius(12.0)
                    .center()
                    .fill(if active {
                        Color::WHITE.alpha(0.22)
                    } else {
                        Color::TRANSPARENT
                    })
                    .hover_fill(Color::WHITE.alpha(0.16))
                    .border(
                        if active { 1.5 } else { 0.0 },
                        if active {
                            theme::hud_mint()
                        } else {
                            Color::TRANSPARENT
                        },
                    )
                    .cursor(Cursor::Pointer)
                    .hit()
                    .child(
                        el().size(14.0, 14.0)
                            .radius(7.0)
                            .fill(swatch)
                            .border(1.0, Color::WHITE.alpha(0.45)),
                    )
                    .on_press(move |s: &mut EditorOverlayState, tx: &mut Tx| {
                        tx.instant();
                        let mut next = s.annotation_style();
                        next.color = color;
                        s.apply_style_selection(next);
                    }),
            )
            .child(el().w(2.0));
        width += 26.0;
    }

    bar = bar.child(el().w(6.0));
    (bar, width)
}

fn build_redaction_subbar(state: &EditorSnapshot) -> (El, f32) {
    let mode = state.redaction_mode();
    let mut bar = row()
        .key("editor-redaction-subbar")
        .h(34.0)
        .radius(10.0)
        .fill(theme::hud_surface().alpha(0.95))
        .border(1.0, Color::WHITE.alpha(0.15))
        .shadow(8.0, 20.0, Color::BLACK.alpha(0.42))
        .center_y()
        .child(el().w(8.0));
    let mut width = 16.0_f32;
    for (idx, candidate) in fb_core::RedactionMode::ALL.into_iter().enumerate() {
        let active = std::mem::discriminant(&mode) == std::mem::discriminant(&candidate);
        bar = bar
            .child(
                bar_button(
                    if idx == 0 {
                        "editor-redaction-bg"
                    } else {
                        "editor-redaction-mosaic"
                    },
                    candidate.label(),
                    candidate.label(),
                    74.0,
                    26.0,
                    None,
                    if active {
                        PillStyle::ActiveAccent
                    } else {
                        PillStyle::Ghost
                    },
                )
                .on_press(move |s: &mut EditorOverlayState, tx: &mut Tx| {
                    tx.instant();
                    s.apply_redaction_mode(candidate);
                }),
            )
            .child(el().w(4.0));
        width += 78.0;
    }
    if let RedactionMode::Mosaic(current) = mode {
        use fb_core::MosaicSize::*;
        for (size, key, label) in [
            (Small, "mosaic-small", "小"),
            (Medium, "mosaic-medium", "中"),
            (Large, "mosaic-large", "大"),
        ] {
            let help = format!("马赛克颗粒：{label}（{} px）", size.pixels());
            bar = bar.child(
                bar_button(
                    key,
                    label,
                    &help,
                    28.,
                    26.,
                    None,
                    if current == size {
                        PillStyle::ActiveAccent
                    } else {
                        PillStyle::Ghost
                    },
                )
                .on_press(move |s: &mut EditorSnapshot, tx: &mut Tx| {
                    tx.instant();
                    s.apply_redaction_mode(RedactionMode::Mosaic(size));
                }),
            );
            width += 28.;
        }
    }
    bar = bar
        .child(el().size(1.0, 14.0).fill(Color::WHITE.alpha(0.16)))
        .child(el().w(8.0))
        .child(theme::label(
            "擦除底图，手动标注仍会显示",
            11.0,
            500.,
            theme::hud_ink_secondary(),
        ))
        .child(el().w(10.0));
    width += 210.0;
    (bar, width)
}

fn build_translation_subbar(state: &EditorSnapshot, width_cap: f32) -> (El, f32) {
    let dir_label = if state.target == fb_core::SelectionLanguage::English {
        "中 → 英"
    } else {
        "英 → 中"
    };
    let status_text = if let Some((done, total)) = state.translation_progress
        && done < total
    {
        format!("翻译中 {done}/{total}…")
    } else if state.recognizing {
        "本地识别中…".to_owned()
    } else if !state.overlay_blocks.is_empty() {
        let count = state
            .overlay_blocks
            .iter()
            .filter(|b| b.translation.is_some())
            .count();
        format!("已原位覆盖 {count} 处")
    } else {
        state.status().to_owned()
    };

    let bar_w = 516.0_f32.min(width_cap.max(360.0));
    let bar = row()
        .key("translation-control-bar")
        .size(bar_w, 34.)
        .radius(10.)
        .fill(theme::hud_surface().alpha(0.94))
        .border(1., theme::hud_mint().alpha(0.32))
        .shadow(8., 20., Color::BLACK.alpha(0.42))
        .center_y()
        .child(el().w(8.))
        .child(
            bar_button(
                "editor-flip-target",
                dir_label,
                "切换翻译方向",
                68.,
                26.,
                Some(theme::ICON_SWAP),
                PillStyle::Elevated,
            )
            .on_press(|s: &mut EditorOverlayState, tx: &mut Tx| {
                perform(s, EditorCommand::FlipTranslationTarget, tx);
            }),
        )
        .child(el().w(4.))
        .child(
            bar_button(
                "editor-toggle-overlay",
                if state.show_translation_overlay {
                    "原位译文"
                } else {
                    "显示原文"
                },
                "切换显示原位译文或原图",
                76.,
                26.,
                Some(theme::ICON_EYE),
                if state.show_translation_overlay {
                    PillStyle::ActiveAccent
                } else {
                    PillStyle::Ghost
                },
            )
            .on_press(|s: &mut EditorOverlayState, tx: &mut Tx| {
                s.show_translation_overlay = !s.show_translation_overlay;
                perform(s, EditorCommand::ToggleTranslationOverlay, tx);
            }),
        )
        .child(el().w(4.))
        .child(
            bar_button(
                "editor-toggle-drawer",
                "原文",
                "展开或收起原文与编辑面板",
                52.,
                26.,
                Some(theme::ICON_TEXT_LIST),
                if state.show_text_drawer {
                    PillStyle::ActiveAccent
                } else {
                    PillStyle::Ghost
                },
            )
            .on_press(|s: &mut EditorOverlayState, _: &mut Tx| {
                s.show_text_drawer = !s.show_text_drawer;
            }),
        )
        .child(el().w(6.))
        .child(
            theme::tnum_label(status_text, 11.5, 500., theme::hud_ink_secondary())
                .key("editor-revision")
                .truncate(),
        )
        .child(el().grow(1.))
        .child(
            bar_button(
                "editor-pin",
                "钉住",
                "钉住译文浮窗",
                54.,
                26.,
                Some(theme::ICON_PIN),
                PillStyle::Elevated,
            )
            .on_press(|s: &mut EditorOverlayState, _: &mut Tx| {
                if s.text_valid.load(Ordering::Acquire) && s.combined_translation().is_some() {
                    s.queue(EditorCommand::PinTranslation);
                }
            }),
        )
        .child(el().w(4.))
        .child(
            bar_button(
                "copy-language",
                "复制译文",
                "复制全部译文",
                76.,
                26.,
                Some(theme::ICON_COPY),
                PillStyle::Primary,
            )
            .on_press(|s: &mut EditorOverlayState, tx: &mut Tx| {
                if s.text_valid.load(Ordering::Acquire)
                    && let Some(val) = s.combined_translation()
                {
                    tx.copy(val);
                    s.set_status("已复制全部译文");
                }
            }),
        )
        .child(el().w(6.));
    (bar, bar_w)
}

fn build_discard_dialog(prompt: DiscardPrompt, viewport: (f32, f32)) -> El {
    let (vw, vh) = viewport;
    let (exit, title, body, confirm_label) = match prompt {
        DiscardPrompt::CloseEditor => (
            false,
            "放弃本次编辑？",
            "未保存的标注与修改将丢失。".to_owned(),
            "放弃编辑",
        ),
        DiscardPrompt::ExitApp { stickers: 0 } => (
            true,
            "退出浮豆？",
            "退出会清除当前截图和未保存的修改。".to_owned(),
            "确认退出",
        ),
        DiscardPrompt::ExitApp { stickers } => (
            true,
            "退出浮豆？",
            format!(
                "退出会清除当前截图、未保存的修改以及 {stickers} 张贴图，且不会在下次启动时恢复。"
            ),
            "确认退出",
        ),
    };
    let card_w = 340.0_f32.min((vw - 32.0).max(260.0));
    let dialog = col()
        .key("editor-discard-dialog")
        .role("dialog")
        .label(title)
        .w(card_w)
        .radius(14.0)
        .padding(18.0)
        .gap(16.0)
        .fill(theme::hud_notice_bg().alpha(0.97))
        .border(1.0, Color::WHITE.alpha(0.16))
        .shadow(14.0, 36.0, Color::BLACK.alpha(0.58))
        .child(
            row()
                .w_full()
                .gap(12.0)
                .child(
                    el().size(36.0, 36.0)
                        .radius(10.0)
                        .fill(theme::hud_danger().alpha(0.14))
                        .border(1.0, theme::hud_danger().alpha(0.32))
                        .center()
                        .child(theme::stroke_icon(
                            theme::ICON_WARN,
                            theme::hud_danger(),
                            18.0,
                        )),
                )
                .child(
                    col()
                        .grow(1.0)
                        .gap(5.0)
                        .child(theme::label(title, 14.5, 650., theme::hud_ink_primary()))
                        .child(
                            text(body)
                                .font(TextStyle::new(12.5, 450.))
                                .color(theme::hud_ink_secondary())
                                .wrap()
                                .w_full(),
                        ),
                ),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(el().grow(1.0))
                .child(
                    bar_button(
                        "editor-discard-cancel",
                        "继续编辑",
                        "继续编辑（Esc）",
                        84.0,
                        32.0,
                        None,
                        PillStyle::Elevated,
                    )
                    .on_press(|s: &mut EditorOverlayState, _: &mut Tx| {
                        s.discard_prompt = None;
                    }),
                )
                .child(
                    bar_button(
                        "editor-discard-confirm",
                        confirm_label,
                        confirm_label,
                        84.0,
                        32.0,
                        None,
                        PillStyle::Danger,
                    )
                    .on_press(move |s: &mut EditorOverlayState, _: &mut Tx| {
                        s.discard_prompt = None;
                        s.queue(EditorCommand::ConfirmDiscard { exit });
                    }),
                ),
        );
    el().key("editor-discard-backdrop")
        .absolute(0.0, 0.0)
        .size(vw, vh)
        .fill(Color::BLACK.alpha(0.42))
        .center()
        .hit()
        .child(dialog)
}

fn build_replace_dialog(
    path: &std::path::Path,
    commit_crop: Option<RectPx>,
    viewport: (f32, f32),
) -> El {
    let (vw, vh) = viewport;
    let body = format!(
        "文件已存在：{}\n选择“保留原文件”可再次另存。",
        path.display()
    );
    let path_for_confirm = path.to_path_buf();
    let card_w = 380.0_f32.min((vw - 32.0).max(280.0));
    let dialog = col()
        .key("editor-replace-dialog")
        .role("dialog")
        .label("确认替换已有 PNG")
        .w(card_w)
        .radius(14.0)
        .padding(18.0)
        .gap(16.0)
        .fill(theme::hud_notice_bg().alpha(0.97))
        .border(1.0, Color::WHITE.alpha(0.16))
        .shadow(14.0, 36.0, Color::BLACK.alpha(0.58))
        .child(
            row()
                .w_full()
                .gap(12.0)
                .child(
                    el().size(36.0, 36.0)
                        .radius(10.0)
                        .fill(theme::hud_metric_disk().alpha(0.15))
                        .border(1.0, theme::hud_metric_disk().alpha(0.35))
                        .center()
                        .child(theme::stroke_icon(
                            theme::ICON_WARN,
                            theme::hud_metric_disk(),
                            18.0,
                        )),
                )
                .child(
                    col()
                        .grow(1.0)
                        .gap(5.0)
                        .child(theme::label(
                            "确认替换已有 PNG？",
                            14.5,
                            650.,
                            theme::hud_ink_primary(),
                        ))
                        .child(
                            text(body)
                                .font(TextStyle::new(12.5, 450.))
                                .color(theme::hud_ink_secondary())
                                .wrap_anywhere()
                                .w_full(),
                        ),
                ),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(el().grow(1.0))
                .child(
                    bar_button(
                        "editor-replace-cancel",
                        "保留原文件",
                        "保留原文件（Esc）",
                        94.0,
                        32.0,
                        None,
                        PillStyle::Elevated,
                    )
                    .on_press(|s: &mut EditorOverlayState, _: &mut Tx| {
                        s.replace_prompt = None;
                        s.set_status("已取消保存，图片仍在");
                    }),
                )
                .child(
                    bar_button(
                        "editor-replace-confirm",
                        "替换文件",
                        "替换已有文件",
                        84.0,
                        32.0,
                        None,
                        PillStyle::Danger,
                    )
                    .on_press(move |s: &mut EditorOverlayState, _: &mut Tx| {
                        s.replace_prompt = None;
                        s.save_dialog = None;
                        s.queue_save_confirmed(path_for_confirm.clone(), commit_crop, true);
                    }),
                ),
        );
    el().key("editor-replace-backdrop")
        .absolute(0.0, 0.0)
        .size(vw, vh)
        .fill(Color::BLACK.alpha(0.42))
        .center()
        .hit()
        .child(dialog)
}

/// PixPin-style fullscreen 1:1 frozen-desktop selection and in-place translation overlay view.
pub fn editor_overlay_view(state: &EditorOverlayState, cx: &mut Cx<EditorOverlayState>) -> El {
    cx.help_look(
        rune::HelpLook::system(true)
            .fill(theme::hud_surface())
            .radius(7.)
            .padding(9., 5.)
            .side(rune::Side::Top)
            .margin(6.)
            .delay(0.4)
            .skip_delay(0.3)
            .on_focus(true)
            .fade(0.1, 0., 1.),
    );
    if !state.screenshot_available() && state.extent() == (0, 0) {
        return el().key("editor-surface").w_full().h_full();
    }
    let layout = compute_layout(state, cx.window_size());
    let (vw, vh) = layout.viewport;
    if let Some(preview) = state.scrolling {
        return scroll::view(state, preview, (vw, vh));
    }
    let valid_text = state.text_valid.load(Ordering::Acquire);
    let has_overlay_or_translation = !state.selecting
        && valid_text
        && (!state.overlay_blocks.is_empty() || state.translation().is_some() || state.recognizing);
    let show_drawer = has_language_drawer(state);
    let show_stale_notice = !state.selecting
        && state.stale_revision().is_some()
        && !has_overlay_or_translation
        && !show_drawer;

    let backdrop_fill = if state.display_extent.0 > 0 {
        Color::TRANSPARENT
    } else {
        theme::hud_window()
    };

    let mut root = el()
        .key("editor-surface")
        .w_full()
        .h_full()
        .fill(backdrop_fill);

    // 1. Canvas image & interactive hit layer.
    // Always keep the fullscreen frozen backdrop mounted as child 0 whenever a display capture
    // is active, so committing the first stroke never remounts or re-uploads the backdrop texture
    // and never shifts the child order of the scrim or crop canvas.
    let mut canvas_layer = el().key("editor-canvas").w_full().h_full();
    let backdrop_source = if state.display_extent.0 > 0 {
        if state.selecting {
            (!state.preview_pixels().is_empty())
                .then(|| (state.preview_extent(), &state.preview_image))
        } else {
            state.frozen_backdrop()
        }
    } else {
        None
    };
    if let Some(((bw, bh), backdrop)) = backdrop_source {
        let (dw, dh) = state.display_extent;
        let scale = (vw / dw.max(1) as f32).min(vh / dh.max(1) as f32);
        let back_w = bw as f32 * scale;
        let back_h = bh as f32 * scale;
        let back_x = ((vw - back_w) * 0.5).max(0.0);
        let back_y = ((vh - back_h) * 0.5).max(0.0);
        canvas_layer = canvas_layer.child(
            el().key("editor-frozen-backdrop")
                .absolute(back_x, back_y)
                .size(back_w, back_h)
                .pixels(backdrop),
        );
    }
    canvas_layer = canvas_layer.child(preview_grid(state, layout));

    // 2. Dark scrim outside selection / crop
    canvas_layer = add_scrim(
        canvas_layer,
        layout,
        state.selecting && layout.selection_rect.is_none(),
    );

    // 3. Stable crop outline shared between selecting and editing so the first stroke never
    //    changes border thickness or remounts the outline layer.
    if let Some([sx, sy, sw, sh]) = layout.selection_rect {
        let stroke = if (state.selecting && state.intent == CaptureIntent::Translate)
            || has_overlay_or_translation
        {
            theme::hud_crop_stroke()
        } else {
            theme::hud_mint()
        };
        for (key, l, t, w, h) in [
            ("editor-crop-border-top", sx, sy, sw, 2.0),
            ("editor-crop-border-bottom", sx, sy + sh - 2.0, sw, 2.0),
            ("editor-crop-border-left", sx, sy, 2.0, sh),
            ("editor-crop-border-right", sx + sw - 2.0, sy, 2.0, sh),
        ] {
            canvas_layer = canvas_layer.child(el().key(key).absolute(l, t).size(w, h).fill(stroke));
        }
    }

    // 4. Selection handles & PixPin magnifier loupe drawn crisp above the dark scrim
    if state.selecting {
        canvas_layer = canvas_layer
            .child(selection_chrome(state, layout))
            .child(magnifier_loupe(state, layout));
    }

    root = root.child(canvas_layer);
    root = state.long_controls(root, layout);
    if let Some(error) = state.scroll_error
        && state.crop.is_some()
    {
        root = root.child(
            row().absolute(0., 14.).size(vw, 36.).center().child(
                el().radius(10.)
                    .padding(8.)
                    .fill(theme::hud_surface())
                    .child(theme::label(error, 12., 550., Color::WHITE)),
            ),
        );
    }

    // 4. Before selection is drawn: show sleek top-center hint pill + cancel button only
    if state.selecting && state.crop.is_none() {
        let hint = if !state.snap_windows.is_empty() {
            if state.window_only {
                "单击选窗口 · 向下滚动选子级 · Tab 识别控件 · Ctrl+A 全屏 · C 取色"
            } else {
                "滚轮上选父级、下选子级 · Tab 选窗口 · 拖动框选 · Ctrl+A 全屏 · C 取色"
            }
        } else if state.intent == CaptureIntent::Translate {
            "单击翻译全屏 · 拖动框选区域 · 释放后原位覆盖译文 · 右键 / Esc 取消"
        } else {
            "单击截全屏 · 拖动自定义选区 · 按 C 复制色值 · 右键 / Esc 取消"
        };
        let pill_w = 532.0_f32.min((vw - 24.0).max(260.0));
        let pill_x = ((vw - pill_w) * 0.5).max(12.0);
        root = root.child(
            row()
                .key("editor-select-hint")
                .absolute(pill_x, 18.0)
                .size(pill_w, 36.0)
                .radius(18.0)
                .fill(theme::hud_surface().alpha(0.92))
                .border(1., Color::WHITE.alpha(0.16))
                .shadow(8., 22., Color::BLACK.alpha(0.45))
                .center_y()
                .child(el().w(14.))
                .child(theme::logo_tinted(16., theme::hud_mint()))
                .child(el().w(8.))
                .child(
                    theme::label(hint, 12., 500., Color::WHITE)
                        .key("editor-revision")
                        .truncate(),
                )
                .child(el().grow(1.))
                .child(icon_action(
                    "editor-cancel",
                    "取消（Esc）",
                    theme::ICON_CLOSE,
                    theme::hud_ink_secondary(),
                    EditorCommand::Cancel,
                ))
                .child(el().w(6.)),
        );
        if let Some(prompt) = state.discard_prompt {
            root = root.child(build_discard_dialog(prompt, (vw, vh)));
        } else if let Some((path, crop)) = &state.replace_prompt {
            root = root.child(build_replace_dialog(path, *crop, (vw, vh)));
        }
        return root;
    }

    // 5. Floating PixPin toolbar anchored to selection / crop
    let sel = if state.long_image && state.long_position.is_some() {
        // The crop may be thousands of pixels offscreen while panning.
        [layout.grid_x, 0., layout.grid_w, (vh - 114.).max(0.)]
    } else {
        layout.selection_rect.unwrap_or([
            layout.grid_x,
            layout.grid_y,
            layout.grid_w,
            layout.grid_h,
        ])
    };
    let mut stack_y = 0.0_f32;
    let mut placed_above = false;

    let show_main_toolbar = !state.selecting || (state.crop.is_some() && !state.dragging_selection);
    if show_main_toolbar {
        let selecting_crop = if state.selecting { state.crop } else { None };
        let (toolbar, bar_w) =
            build_floating_toolbar(state, selecting_crop, has_overlay_or_translation);
        let (bx, by) = anchor_floating_bar(sel, bar_w, 40.0, (vw, vh));
        // A fullscreen crop puts the toolbar inside its bottom edge. Leave
        // room for the style row above instead of covering the controls.
        placed_above = by < sel[1] || (by + 88. > vh && by >= 48.);
        stack_y = if placed_above { by - 6.0 } else { by + 46.0 };
        root = root.child(toolbar.absolute(bx, by));
    }

    // 6. Floating sub-bars (translation controls, text draft, sticker chooser,
    //    stale notice, or optional Light Card text drawer)
    let mut next_float_y = |height: f32| -> f32 {
        if placed_above {
            let y = (stack_y - height).max(8.0);
            stack_y = y - 6.0;
            y
        } else {
            let y = stack_y.min((vh - height - 8.0).max(8.0));
            stack_y = y + height + 6.0;
            y
        }
    };

    if show_main_toolbar {
        let selected_mark = if !state.selecting {
            state
                .preview_annotations()
                .iter()
                .find(|m| Some(m.id()) == state.selected_mark)
        } else {
            None
        };
        let show_style_bar = matches!(
            state.tool(),
            EditorTool::Rectangle
                | EditorTool::Number
                | EditorTool::Ellipse
                | EditorTool::Arrow
                | EditorTool::Brush
                | EditorTool::Text
        ) || selected_mark.is_some();
        if show_style_bar {
            let is_text_context = state.tool() == EditorTool::Text
                || selected_mark.is_some_and(PreviewAnnotation::is_text);
            let (style_bar, style_w) = build_annotation_style_subbar(state, is_text_context);
            let sx = (sel[0] + sel[2] - style_w).clamp(12.0, (vw - style_w - 12.0).max(12.0));
            let sy = next_float_y(34.0);
            root = root.child(style_bar.absolute(sx, sy));
        } else if state.tool() == EditorTool::Occlusion {
            let (redact_bar, redact_w) = build_redaction_subbar(state);
            let sx = (sel[0] + sel[2] - redact_w).clamp(12.0, (vw - redact_w - 12.0).max(12.0));
            let sy = next_float_y(34.0);
            root = root.child(redact_bar.absolute(sx, sy));
        }
    }

    if has_overlay_or_translation {
        let (subbar, sub_w) = build_translation_subbar(state, vw - 24.0);
        let sx = (sel[0] + sel[2] - sub_w).clamp(12.0, (vw - sub_w - 12.0).max(12.0));
        let sy = next_float_y(34.0);
        root = root.child(subbar.absolute(sx, sy));
    } else if !state.selecting && state.sticker_choices.is_empty() {
        // Keep a compact status indicator pill ("editor-revision") when no translation bar owns it.
        let status_copy = if state.draft_rect.is_some() {
            "按 Enter 确认文字，Esc 取消".to_owned()
        } else if !state.status().is_empty() {
            state.status().to_owned()
        } else {
            "Enter 复制 · Ctrl+S 保存 · Esc 退出".to_owned()
        };
        let status_w = 276.0_f32.min((vw - 24.0).max(140.0));
        let status_x = sel[0].clamp(12.0, (vw - status_w - 12.0).max(12.0));
        let status_y = if sel[1] >= 28.0 {
            sel[1] - 28.0
        } else {
            sel[1] + 6.0
        };
        root = root.child(
            row()
                .absolute(status_x, status_y)
                .size(status_w, 24.0)
                .radius(12.0)
                .fill(theme::hud_surface().alpha(0.88))
                .border(1., Color::WHITE.alpha(0.14))
                .center_y()
                .child(el().w(9.))
                .child(el().size(6., 6.).radius(3.).fill(theme::hud_mint()))
                .child(el().w(6.))
                .child(
                    theme::label(status_copy, 11.5, 450., theme::hud_ink_secondary())
                        .key("editor-revision")
                        .truncate(),
                )
                .child(el().w(9.)),
        );
    }

    if !state.sticker_choices.is_empty() {
        let mut choices = row().center_y().gap(6.);
        for &id in &state.sticker_choices {
            choices = choices.child(
                el().key(format!("sticker-close-{id}"))
                    .role("button")
                    .label(format!("关闭贴图 #{id}"))
                    .help(format!("关闭贴图 #{id}"))
                    .size(54., 28.)
                    .radius(14.)
                    .center()
                    .fill(theme::hud_elevated())
                    .hover_fill(theme::hud_elevated_hover())
                    .border(1., Color::WHITE.alpha(0.12))
                    .cursor(Cursor::Pointer)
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
            bar_button(
                "sticker-limit-back",
                "返回",
                "取消关闭贴图",
                54.,
                28.,
                None,
                PillStyle::Ghost,
            )
            .on_press(|s: &mut EditorSnapshot, _: &mut Tx| s.sticker_choices.clear()),
        );
        let sw = 620.0_f32.min((vw - 24.0).max(320.0));
        let sx = ((vw - sw) * 0.5).max(12.0);
        let sy = next_float_y(44.0);
        root = root.child(
            row()
                .absolute(sx, sy)
                .size(sw, 44.)
                .radius(12.)
                .fill(theme::hud_surface().alpha(0.96))
                .border(1., theme::hud_metric_disk().alpha(0.45))
                .shadow(10., 24., Color::BLACK.alpha(0.45))
                .center_y()
                .child(el().w(14.))
                .child(el().size(8., 8.).radius(4.).fill(theme::hud_metric_disk()))
                .child(el().w(8.))
                .child(
                    theme::label(
                        "贴图已达 5 张上限，关闭一张继续：",
                        12.,
                        550.,
                        theme::hud_metric_disk(),
                    )
                    .key("editor-revision"),
                )
                .child(el().grow(1.))
                .child(choices)
                .child(el().w(10.)),
        );
    }

    if show_drawer {
        let card_w = 560.0_f32.min((vw - 24.0).max(320.0));
        let (card, card_h) = if let Some(value) = state.combined_translation()
            && state.can_translate
        {
            (
                screenshot_translation(state, &value, card_w),
                TRANSLATION_CARD_HEIGHT,
            )
        } else {
            (ocr_only_card(state, card_w), OCR_CARD_HEIGHT)
        };
        let cx_pos = (sel[0] + (sel[2] - card_w) * 0.5).clamp(12.0, (vw - card_w - 12.0).max(12.0));
        let cy_pos = next_float_y(card_h);
        root = root.child(card.absolute(cx_pos, cy_pos));
    }

    if show_stale_notice {
        let notice_w = 540.0_f32.min((vw - 24.0).max(280.0));
        let nx = ((vw - notice_w) * 0.5).max(12.0);
        let ny = next_float_y(42.0);
        root = root.child(
            row()
                .key("editor-stale")
                .absolute(nx, ny)
                .size(notice_w, 42.)
                .radius(12.)
                .fill(theme::hud_notice_bg().alpha(0.96))
                .border(1., theme::hud_metric_disk().alpha(0.42))
                .shadow(8., 22., Color::BLACK.alpha(0.42))
                .center_y()
                .child(el().w(12.))
                .child(el().size(8., 8.).radius(4.).fill(theme::hud_metric_disk()))
                .child(el().w(8.))
                .child(theme::label(
                    "画面遮挡已更新，旧识别与原位译文已清除。",
                    12.,
                    500.,
                    Color::WHITE,
                ))
                .child(el().grow(1.))
                .child(
                    bar_button(
                        "editor-stale-reextract",
                        "重新翻译",
                        "重新提取并翻译",
                        76.,
                        28.,
                        None,
                        PillStyle::Primary,
                    )
                    .on_press(|s: &mut EditorOverlayState, tx: &mut Tx| {
                        if s.can_translate {
                            perform(s, EditorCommand::TranslateSelection, tx);
                        } else {
                            perform(s, EditorCommand::ExtractText, tx);
                        }
                    }),
                )
                .child(el().w(10.)),
        );
    } else {
        root = root.child(el().key("editor-stale").absolute(0.0, 0.0).size(1., 1.));
    }

    if let Some(prompt) = state.discard_prompt {
        root = root.child(build_discard_dialog(prompt, (vw, vh)));
    } else if let Some((path, crop)) = &state.replace_prompt {
        root = root.child(build_replace_dialog(path, *crop, (vw, vh)));
    } else if let Some(dialog) = &state.save_dialog {
        root = root.child(save::view(dialog, (vw, vh)));
    } else if state.output_pending {
        root = root.child(
            el().key("editor-output-pending")
                .absolute(0., 0.)
                .size(vw, vh)
                .hit()
                .center()
                .modal_trap()
                .child(
                    el().padding(12.)
                        .radius(10.)
                        .fill(theme::hud_surface())
                        .child(theme::label("正在输出…", 13., 500., Color::WHITE)),
                ),
        );
    } else if state.pending_draft.is_some() {
        root = root.child(
            el().key("editor-applying-text")
                .absolute(0., 0.)
                .size(vw, vh)
                .hit()
                .center()
                .modal(false, |s: &mut EditorSnapshot| s.cancel_pending_output())
                .child(
                    el().padding(12.)
                        .radius(10.)
                        .fill(theme::hud_surface())
                        .child(theme::label("正在应用文字…", 13., 500., Color::WHITE)),
                ),
        );
    } else if state.canvas_locked() {
        // Include independent text handles, style controls and the OCR drawer.
        root = root.child(
            el().key("editor-awaiting-snapshot")
                .absolute(0., 0.)
                .size(vw, vh)
                .hit()
                .instant_changes(),
        );
    } else if let Some(query) = &state.font_query {
        root = font::menu(root, query, state.annotation_style());
    }

    root
}
