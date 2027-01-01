//! Compact Light-Card OCR and translation text drawer inside the fullscreen editor overlay.

use super::*;

#[derive(Clone, Copy)]
enum LightStyle {
    Primary,
    Soft,
    Ghost,
}

fn light_card_button(
    key: &'static str,
    title: &str,
    width: f32,
    icon: Option<&'static str>,
    style: LightStyle,
    action: fn(&mut EditorSnapshot, &mut Tx),
) -> El {
    let (bg, hover, ink, weight) = match style {
        LightStyle::Primary => (
            theme::brand_primary(),
            theme::brand_primary_hover(),
            Color::WHITE,
            600.,
        ),
        LightStyle::Soft => (
            theme::brand_soft(),
            theme::brand_soft_hover(),
            theme::brand_accent_ink(),
            550.,
        ),
        LightStyle::Ghost => (
            Color::BLACK.alpha(0.045),
            Color::BLACK.alpha(0.085),
            theme::card_ink_primary(),
            500.,
        ),
    };
    let mut inner = row().center_y().gap(5.);
    if let Some(d) = icon {
        inner = inner.child(theme::stroke_icon(d, ink, 13.5));
    }
    inner = inner.child(theme::label(title, 12., weight, ink));
    el().key(key)
        .role("button")
        .label(title.to_owned())
        .help(title)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .size(width, 30.)
        .radius(9.)
        .center()
        .fill(bg)
        .hover_fill(hover)
        .hit()
        .child(inner)
        .on_press(move |s: &mut EditorSnapshot, tx: &mut Tx| action(s, tx))
}

fn card_close_button(key: &'static str) -> El {
    el().key(key)
        .role("button")
        .label("关闭")
        .help("关闭（Esc）")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .size(28., 28.)
        .radius(8.)
        .center()
        .hover_fill(Color::BLACK.alpha(0.06))
        .hit()
        .child(theme::stroke_icon(
            theme::ICON_CLOSE,
            theme::card_ink_muted(),
            14.5,
        ))
        .on_press(|s: &mut EditorSnapshot, _: &mut Tx| {
            if s.show_text_drawer && !s.overlay_blocks.is_empty() {
                s.show_text_drawer = false;
            } else {
                s.queue(EditorCommand::CloseLanguage);
            }
        })
}

fn language_card_header(badge: &str, right: El) -> El {
    row()
        .w_full()
        .h(36.)
        .center_y()
        .border_sides([0., 0., 1., 0.], theme::card_divider())
        .child(el().w(12.))
        .child(theme::logo_tinted(17., theme::brand_primary()))
        .child(el().w(6.))
        .child(theme::label("浮豆", 13., 650., theme::card_ink_primary()))
        .child(el().w(8.))
        .child(el().size(1., 13.).fill(theme::card_border()))
        .child(el().w(8.))
        .child(
            el().h(22.)
                .radius(6.)
                .fill(theme::brand_soft())
                .center_y()
                .child(
                    row()
                        .child(el().w(8.))
                        .child(theme::label(badge, 12., 550., theme::brand_accent_ink()))
                        .child(el().w(8.)),
                ),
        )
        .child(el().grow(1.))
        .child(right)
        .child(el().w(10.))
}

pub(super) const OCR_CARD_HEIGHT: f32 = 214.0;
pub(super) const TRANSLATION_CARD_HEIGHT: f32 = 190.0;

#[allow(clippy::too_many_arguments)]
fn scrollable_text_area(
    scroll_key: &'static str,
    bar_key: &'static str,
    thumb_key: &'static str,
    box_h: f32,
    metrics: (f32, f32, f32),
    framed: bool,
    content: El,
    update_metrics: fn(&mut EditorSnapshot, (f32, f32, f32)) -> bool,
) -> El {
    let (offset, max, viewport) = metrics;
    let scrollable = col()
        .key(scroll_key)
        .grow(1.)
        .h_full()
        .min_h(0.)
        .padding(8.)
        .scroll(rune::ScrollSpec::default())
        .on_scroll_offset_state(move |s: &mut EditorSnapshot, pos, tx: &mut Tx| {
            let next = (pos.offset[1], pos.max[1], pos.viewport[1]);
            if !update_metrics(s, next) {
                tx.live_only();
            }
        })
        .child(content);

    let mut inner = row().w_full().h_full().min_h(0.).child(scrollable);
    if max > 0.5 {
        let vp = if viewport > 1.0 { viewport } else { box_h };
        let content_h = (vp + max).max(1.0);
        let pad_y = 4.0_f32;
        let track_h = (box_h - pad_y * 2.0).max(20.0);
        let thumb_h = ((vp / content_h) * track_h).clamp(24.0, track_h);
        let travel = (track_h - thumb_h).max(0.0);
        let ratio = (offset / max).clamp(0.0, 1.0);
        let thumb_y = pad_y + ratio * travel;
        let bar = el()
            .key(bar_key)
            .role("scrollbar")
            .label("滚动条")
            .w(12.)
            .h_full()
            .wheel_scrolls(scroll_key)
            .cursor(Cursor::Pointer)
            .hit()
            .on_drag(move |_: &mut EditorSnapshot, drag, tx: &mut Tx| {
                if drag.cancelled() {
                    return;
                }
                let usable = (drag.h - pad_y * 2.0 - thumb_h).max(1.0);
                let frac = ((drag.y - pad_y - thumb_h * 0.5) / usable).clamp(0.0, 1.0);
                tx.scroll_to_y(scroll_key, frac * max);
            })
            .child(
                el().key(thumb_key)
                    .absolute(3.0, thumb_y)
                    .size(5.0, thumb_h)
                    .radius(2.5)
                    .fill(theme::card_ink_muted().alpha(0.45))
                    .hover_fill(theme::brand_primary().alpha(0.75)),
            );
        inner = inner.child(bar);
    }

    let mut box_el = el().w_full().h(box_h);
    if framed {
        box_el = box_el
            .radius(9.)
            .fill(theme::card_surface_subtle())
            .border(1., theme::brand_primary().alpha(0.48));
    }
    el().w_full()
        .h(box_h + 16.)
        .padding(8.)
        .child(box_el.child(inner))
}

fn update_scroll_slot(slot: &mut (f32, f32, f32), next: (f32, f32, f32)) -> bool {
    let changed = (slot.0 - next.0).abs() >= 0.25
        || (slot.1 - next.1).abs() >= 0.25
        || (slot.2 - next.2).abs() >= 0.25;
    if changed {
        *slot = next;
    }
    changed
}

pub(super) fn screenshot_translation(state: &EditorSnapshot, value: &str, card_w: f32) -> El {
    let direction = if state.target == fb_core::SelectionLanguage::English {
        "中文 → 英文"
    } else {
        "英文 → 简体中文"
    };
    col()
        .key("screenshot-translation-card")
        .w(card_w)
        .radius(14.)
        .fill(theme::card_surface())
        .border(1., theme::card_border())
        .shadow(10., 26., Color::BLACK.alpha(0.32))
        .child(language_card_header(
            direction,
            card_close_button("editor-close-language"),
        ))
        .child(scrollable_text_area(
            "editor-translation-scroll",
            "editor-translation-scrollbar",
            "editor-translation-scrollbar-thumb",
            96.,
            state.translation_scroll,
            false,
            text(value)
                .key("editor-language-result")
                .font(TextStyle::new(14.5, 500.))
                .wrap()
                .w_full()
                .color(theme::card_ink_primary()),
            |s, next| update_scroll_slot(&mut s.translation_scroll, next),
        ))
        .child(
            row()
                .w_full()
                .h(42.)
                .center_y()
                .fill(theme::card_surface_footer())
                .border_sides([1., 0., 0., 0.], theme::card_divider())
                .child(el().w(12.))
                .child(light_card_button(
                    "editor-card",
                    "编辑原文",
                    78.,
                    None,
                    LightStyle::Ghost,
                    |s, _| {
                        if s.text_valid.load(Ordering::Acquire)
                            && s.combined_translation().is_some()
                        {
                            s.queue(EditorCommand::OpenResult(s.correction.text.clone()));
                        }
                    },
                ))
                .child(el().w(6.))
                .child(light_card_button(
                    "attach-language",
                    if state.attached_language {
                        "✓ 已附加译文"
                    } else {
                        "附加底部译文"
                    },
                    if state.attached_language { 98. } else { 96. },
                    None,
                    if state.attached_language {
                        LightStyle::Soft
                    } else {
                        LightStyle::Ghost
                    },
                    |s, _| {
                        if s.text_valid.load(Ordering::Acquire)
                            && s.combined_translation().is_some()
                        {
                            s.queue(EditorCommand::ToggleLanguage(s.correction.text.clone()));
                        }
                    },
                ))
                .child(el().grow(1.))
                .child(light_card_button(
                    "drawer-pin",
                    "钉住",
                    68.,
                    Some(theme::ICON_PIN),
                    LightStyle::Soft,
                    |s, _| {
                        if s.text_valid.load(Ordering::Acquire)
                            && s.combined_translation().is_some()
                        {
                            s.queue(EditorCommand::PinTranslation);
                        }
                    },
                ))
                .child(el().w(6.))
                .child(light_card_button(
                    "drawer-copy-language",
                    "复制译文",
                    92.,
                    Some(theme::ICON_COPY),
                    LightStyle::Primary,
                    |s, tx| {
                        if s.text_valid.load(Ordering::Acquire)
                            && let Some(val) = s.combined_translation()
                        {
                            tx.copy(val);
                        }
                    },
                ))
                .child(el().w(10.)),
        )
}

pub(super) fn ocr_only_card(state: &EditorSnapshot, card_w: f32) -> El {
    let body = if state.attached_language {
        scrollable_text_area(
            "editor-ocr-scroll",
            "editor-ocr-scrollbar",
            "editor-ocr-scrollbar-thumb",
            120.,
            state.ocr_scroll,
            false,
            text(&state.correction.text)
                .key("editor-language-result")
                .font(TextStyle::new(14., 450.))
                .wrap()
                .w_full()
                .color(theme::card_ink_primary()),
            |s, next| update_scroll_slot(&mut s.ocr_scroll, next),
        )
    } else {
        scrollable_text_area(
            "editor-ocr-scroll",
            "editor-ocr-scrollbar",
            "editor-ocr-scrollbar-thumb",
            120.,
            state.ocr_scroll,
            true,
            rune::text_input(&state.correction, TextStyle::new(14., 450.))
                .key("editor-original")
                .label("提取的原文")
                .w_full()
                .reveal_caret_on_focus(true)
                .return_inserts_newline(true)
                .color(theme::card_ink_primary())
                .on_edit(|s: &mut EditorSnapshot| &mut s.correction)
                .on_input_change(|s: &mut EditorSnapshot, _| {
                    s.correction_generation = s.correction_generation.wrapping_add(1)
                }),
            |s, next| update_scroll_slot(&mut s.ocr_scroll, next),
        )
    };
    let mut footer = row()
        .w_full()
        .h(42.)
        .center_y()
        .fill(theme::card_surface_footer())
        .border_sides([1., 0., 0., 0.], theme::card_divider())
        .child(el().w(12.))
        .child(theme::label(
            "可直接修正识别结果",
            12.,
            450.,
            theme::card_ink_muted(),
        ))
        .child(el().grow(1.));
    if state.can_translate {
        footer = footer
            .child(light_card_button(
                "editor-card",
                "结果卡",
                68.,
                None,
                LightStyle::Ghost,
                |s, _| {
                    if s.text_valid.load(Ordering::Acquire) {
                        s.queue(EditorCommand::OpenResult(s.correction.text.clone()));
                    }
                },
            ))
            .child(el().w(6.));
    }
    footer = footer
        .child(light_card_button(
            "attach-language",
            if state.attached_language {
                "✓ 已附加文字"
            } else {
                "附加文字"
            },
            if state.attached_language { 98. } else { 78. },
            None,
            LightStyle::Soft,
            |s, _| s.queue(EditorCommand::ToggleLanguage(s.correction.text.clone())),
        ))
        .child(el().w(6.))
        .child(light_card_button(
            "copy-language",
            "复制文字",
            92.,
            Some(theme::ICON_COPY),
            LightStyle::Primary,
            |s, tx| {
                if !s.output_ready() || s.awaiting_preview.load(Ordering::Acquire) {
                    s.set_status("请先完成当前编辑再复制文字");
                    return;
                }
                if s.text_valid.load(Ordering::Acquire)
                    && s.original.is_some()
                    && !s.has_modal()
                    && !s.correction.is_composing()
                    && !s.correction.text.trim().is_empty()
                {
                    let generation = s.correction_generation;
                    let owner = (s.capture_id, s.revision(), s.original_revision());
                    let queue = Arc::downgrade(&s.command_queue);
                    s.output_pending = true;
                    tx.copy_then(
                        s.correction.text.clone(),
                        move |s: &mut EditorSnapshot, result, _| {
                            if !queue.ptr_eq(&Arc::downgrade(&s.command_queue))
                                || owner.0 != s.capture_id
                                || owner.1 != s.revision()
                            {
                                return;
                            }
                            s.output_pending = false;
                            if owner.2 != s.original_revision()
                                || generation != s.correction_generation
                                || s.correction.is_composing()
                                || s.gesture_active()
                                || s.has_modal()
                                || s.draft_rect.is_some()
                                || !s.text_valid.load(Ordering::Acquire)
                            {
                                return;
                            }
                            if result.is_ok() {
                                s.queue_output(EditorCommand::FinishOcrCopy);
                            } else {
                                s.set_status("文字未复制，请重试");
                            }
                        },
                    );
                }
            },
        ))
        .child(el().w(10.));
    col()
        .key("screenshot-ocr-card")
        .w(card_w)
        .radius(14.)
        .fill(theme::card_surface())
        .border(1., theme::card_border())
        .shadow(10., 26., Color::BLACK.alpha(0.32))
        .child(language_card_header(
            "离线提取文字",
            card_close_button("editor-close-language"),
        ))
        .child(body)
        .child(footer)
}

pub(super) fn has_language_drawer(state: &EditorSnapshot) -> bool {
    if state.selecting {
        return false;
    }
    let valid = state.text_valid.load(Ordering::Acquire);
    if !valid {
        return false;
    }
    if state.show_text_drawer
        && (state.combined_translation().is_some() || state.original.is_some())
    {
        return true;
    }
    // Show OCR-only card automatically when user explicitly extracted text without in-place blocks.
    state.original.is_some() && state.overlay_blocks.is_empty() && state.translation().is_none()
}
