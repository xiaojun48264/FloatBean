//! Light-card OCR and screenshot translation panels inside the editor overlay.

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
        .on_press(|s: &mut EditorSnapshot, _: &mut Tx| s.queue(EditorCommand::CloseLanguage))
}

fn language_card_header(badge: &str, right: El) -> El {
    row()
        .w_full()
        .h(38.)
        .center_y()
        .border_sides([0., 0., 1., 0.], theme::card_divider())
        .child(el().w(14.))
        .child(theme::logo_tinted(18., theme::brand_primary()))
        .child(el().w(7.))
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
        .child(el().w(12.))
}

pub(super) fn screenshot_translation(state: &EditorSnapshot, value: &str) -> El {
    let direction = if state.target == fb_core::SelectionLanguage::English {
        "中文 → 英文"
    } else {
        "英文 → 简体中文"
    };
    col()
        .key("screenshot-translation-card")
        .w(668.)
        .radius(15.)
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
                .h(54.)
                .padding(12.)
                .scroll(rune::ScrollSpec::default())
                .child(
                    text(value)
                        .key("editor-language-result")
                        .font(TextStyle::new(15.5, 500.))
                        .wrap()
                        .w_full()
                        .color(theme::card_ink_primary()),
                ),
        )
        .child(
            row()
                .w_full()
                .h(44.)
                .center_y()
                .fill(theme::card_surface_footer())
                .border_sides([1., 0., 0., 0.], theme::card_divider())
                .child(el().w(14.))
                .child(light_card_button(
                    "editor-card",
                    "编辑原文",
                    82.,
                    None,
                    LightStyle::Ghost,
                    |s, _| {
                        if s.text_valid.load(Ordering::Acquire) && s.translation().is_some() {
                            s.queue(EditorCommand::OpenResult(s.correction.text.clone()));
                        }
                    },
                ))
                .child(el().w(8.))
                .child(light_card_button(
                    "attach-language",
                    if state.attached_language {
                        "✓ 已附加译文"
                    } else {
                        "附加译文"
                    },
                    if state.attached_language { 104. } else { 82. },
                    None,
                    if state.attached_language {
                        LightStyle::Soft
                    } else {
                        LightStyle::Ghost
                    },
                    |s, _| {
                        if s.text_valid.load(Ordering::Acquire) && s.translation().is_some() {
                            s.queue(EditorCommand::ToggleLanguage(s.correction.text.clone()));
                        }
                    },
                ))
                .child(el().grow(1.))
                .child(light_card_button(
                    "editor-pin",
                    "钉住",
                    72.,
                    Some(theme::ICON_PIN),
                    LightStyle::Soft,
                    |s, _| {
                        if s.text_valid.load(Ordering::Acquire) && s.translation().is_some() {
                            s.queue(EditorCommand::PinTranslation);
                        }
                    },
                ))
                .child(el().w(8.))
                .child(light_card_button(
                    "copy-language",
                    "复制译文",
                    96.,
                    Some(theme::ICON_COPY),
                    LightStyle::Primary,
                    |s, tx| {
                        if s.text_valid.load(Ordering::Acquire)
                            && let Some(val) = s.translation()
                        {
                            tx.copy(val.to_owned());
                        }
                    },
                ))
                .child(el().w(12.)),
        )
}

pub(super) fn ocr_only_card(state: &EditorSnapshot) -> El {
    let body = if state.attached_language {
        col()
            .w_full()
            .h(54.)
            .padding(12.)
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
        el().w_full().h(56.).padding(10.).child(
            rune::text_input(&state.correction, TextStyle::new(14., 450.))
                .key("editor-original")
                .label("提取的原文")
                .w_full()
                .h(36.)
                .padding(8.)
                .radius(10.)
                .fill(theme::card_surface_subtle())
                .border(1., theme::brand_primary().alpha(0.48))
                .color(theme::card_ink_primary())
                .on_edit(|s: &mut EditorSnapshot| &mut s.correction),
        )
    };
    let mut footer = row()
        .w_full()
        .h(44.)
        .center_y()
        .fill(theme::card_surface_footer())
        .border_sides([1., 0., 0., 0.], theme::card_divider())
        .child(el().w(14.))
        .child(theme::label(
            "可直接点击上方文本框修正识别结果",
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
                70.,
                None,
                LightStyle::Ghost,
                |s, _| {
                    if s.text_valid.load(Ordering::Acquire) {
                        s.queue(EditorCommand::OpenResult(s.correction.text.clone()));
                    }
                },
            ))
            .child(el().w(8.));
    }
    footer = footer
        .child(light_card_button(
            "attach-language",
            if state.attached_language {
                "✓ 已附加文字"
            } else {
                "附加文字"
            },
            if state.attached_language { 104. } else { 82. },
            None,
            LightStyle::Soft,
            |s, _| s.queue(EditorCommand::ToggleLanguage(s.correction.text.clone())),
        ))
        .child(el().w(8.))
        .child(light_card_button(
            "copy-language",
            "复制文字",
            96.,
            Some(theme::ICON_COPY),
            LightStyle::Primary,
            |s, tx| {
                if s.text_valid.load(Ordering::Acquire) && s.original.is_some() {
                    tx.copy(s.correction.text.clone());
                }
            },
        ))
        .child(el().w(12.));
    col()
        .key("screenshot-ocr-card")
        .w(668.)
        .radius(15.)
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

pub(super) fn recognizing_card(state: &EditorSnapshot) -> El {
    let badge = if state.translating || state.can_translate {
        "正在本地识别并翻译…"
    } else {
        "正在本地提取文字…"
    };
    col()
        .key("screenshot-loading-card")
        .w(668.)
        .radius(15.)
        .fill(theme::card_surface())
        .border(1., theme::card_border())
        .shadow(10., 26., Color::BLACK.alpha(0.32))
        .child(language_card_header(
            badge,
            light_card_button(
                "editor-stop",
                "取消识别",
                78.,
                None,
                LightStyle::Ghost,
                |s, _| s.queue(EditorCommand::CloseLanguage),
            ),
        ))
        .child(
            col()
                .w_full()
                .h(56.)
                .padding(14.)
                .gap(8.)
                .child(el().w(440.).h(10.).radius(5.).fill(Color::srgb(0xE6F1EC)))
                .child(el().w(280.).h(10.).radius(5.).fill(Color::srgb(0xEFF6F3))),
        )
}

pub(super) fn has_language_card(state: &EditorSnapshot) -> bool {
    if state.selecting {
        return false;
    }
    let valid = state.text_valid.load(Ordering::Acquire);
    (state.translation().is_some() && state.can_translate && valid)
        || (state.original.is_some() && state.translation().is_none() && valid)
        || state.recognizing
}
