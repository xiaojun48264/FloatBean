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
        .child(
            col()
                .w_full()
                .h(56.)
                .padding(10.)
                .scroll(rune::ScrollSpec::default())
                .child(
                    text(value)
                        .key("editor-language-result")
                        .font(TextStyle::new(14.5, 500.))
                        .wrap()
                        .w_full()
                        .color(theme::card_ink_primary()),
                ),
        )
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
        col()
            .w_full()
            .h(52.)
            .padding(10.)
            .scroll(rune::ScrollSpec::default())
            .child(
                text(&state.correction.text)
                    .key("editor-language-result")
                    .font(TextStyle::new(14., 450.))
                    .wrap()
                    .w_full()
                    .color(theme::card_ink_primary()),
            )
    } else {
        el().w_full().h(54.).padding(8.).child(
            rune::text_input(&state.correction, TextStyle::new(14., 450.))
                .key("editor-original")
                .label("提取的原文")
                .w_full()
                .h(36.)
                .padding(8.)
                .radius(9.)
                .fill(theme::card_surface_subtle())
                .border(1., theme::brand_primary().alpha(0.48))
                .color(theme::card_ink_primary())
                .on_edit(|s: &mut EditorSnapshot| &mut s.correction),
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
                if s.text_valid.load(Ordering::Acquire) && s.original.is_some() {
                    tx.copy(s.correction.text.clone());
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
