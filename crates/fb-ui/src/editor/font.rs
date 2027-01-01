//! Per-mark fonts. Both the inline editor and the composited annotation use Rune's text layout.

use super::*;
use crate::preferences::general::{filter_fonts, font_alias, system_font_catalog};
use rune::{Align, Family, ScrollSpec, Side, TextEdit};
use std::sync::OnceLock;

const DEFAULT: &str = "Microsoft YaHei UI";
const TRIGGER: &str = "editor-font";

pub(super) fn text_style(style: AnnotationStyle, size: f32) -> TextStyle {
    TextStyle::new(size, 500.).family(Family::Named(style.font_family.unwrap_or(DEFAULT)))
}

pub(super) fn padding(scale_percent: u32) -> u32 {
    (6. * (scale_percent as f32 / 100.).clamp(1., 4.)).round() as u32
}

/// Work in physical crop pixels so the editor and PNG rasterizer wrap at the
/// same width. The empty editor needs only a caret and one line of space.
pub fn fit(
    value: &str,
    style: AnnotationStyle,
    scale_percent: u32,
    origin: RectPx,
    bounds: RectPx,
) -> RectPx {
    let font = text_style(style, style.thickness.metrics(scale_percent).font_px);
    let inset = padding(scale_percent) * 2;
    let caret = (font.size / 10.).ceil() as u32;
    let (_, line_height) = rune::text::measure("M", &[], font, None);
    let (natural, height) = rune::text::measure(value, &[], font, None);
    let desired = (natural.ceil() as u32).saturating_add(caret);
    let right = bounds.x + bounds.width as i32;
    let bottom = bounds.y + bounds.height as i32;
    let available = (right - origin.x).max(0) as u32;
    // A click immediately beside the right edge still leaves room for a glyph.
    let limit = available
        .max(font.size.ceil() as u32 + inset + caret)
        .min(bounds.width);
    let mut width = desired.saturating_add(inset).min(limit);
    let inner = width.saturating_sub(inset).max(1);
    let height = if desired > inner {
        let (longest, wrapped) = rune::text::measure_with(
            value,
            &[],
            font,
            Some(inner as f32),
            rune::text::RichLayoutOptions::new().wrap_anywhere(),
        );
        width = width.min((longest.ceil() as u32).saturating_add(inset + caret));
        wrapped
    } else {
        height
    };
    let height = (height.max(line_height).ceil() as u32)
        .saturating_add(inset)
        .min(bounds.height);
    RectPx::new(
        origin.x.clamp(bounds.x, right - width as i32),
        origin.y.clamp(bounds.y, bottom - height as i32),
        width,
        height,
    )
}

pub(super) fn minimum_size(
    style: AnnotationStyle,
    scale_percent: u32,
    bounds: RectPx,
) -> (u32, u32) {
    let empty = fit("", style, scale_percent, bounds, bounds);
    (empty.width, empty.height)
}

fn name(family: Option<&str>) -> &str {
    family
        .map(|f| font_alias(f).unwrap_or(f))
        .unwrap_or("默认字体")
}

pub(super) fn close(s: &mut EditorSnapshot, tx: &mut Tx) {
    s.font_query = None;
    tx.instant();
    if s.draft_rect.is_some() {
        tx.focus("editor-draft", true);
    } else {
        tx.blur();
    }
}

pub(super) fn trigger(style: AnnotationStyle) -> El {
    let label = name(style.font_family);
    row()
        .key(TRIGGER)
        .role("button")
        .label(format!("标注字体：{label}"))
        .help(format!("标注字体：{label}"))
        .focusable(true)
        .size(116., 26.)
        .center_y()
        .hit()
        .cursor(Cursor::Pointer)
        .radius(7.)
        .fill(theme::hud_elevated())
        .hover_fill(theme::hud_elevated_hover())
        .child(el().w(8.))
        .child(
            theme::label(label, 12., 500., Color::WHITE)
                .grow(1.)
                .truncate(),
        )
        .child(theme::label("▾", 12., 500., theme::hud_mint()))
        .child(el().w(7.))
        .on_press(|s: &mut EditorSnapshot, tx: &mut Tx| {
            tx.instant();
            s.font_query = Some(TextEdit::default());
            tx.focus("editor-font-search", true);
        })
}

pub(super) fn menu(root: El, query: &TextEdit, style: AnnotationStyle) -> El {
    // Only installed names can enter a style. The catalog owns the strings
    // for the process lifetime; typing into the filter never interns a name.
    static CATALOG: OnceLock<Vec<String>> = OnceLock::new();
    let catalog = CATALOG.get_or_init(system_font_catalog);
    let (default, matches, truncated) = filter_fonts(catalog, style.font_family, &query.text);
    let mut list = col().w_full().gap(2.);
    let mut count = 0;
    for (i, family) in default
        .then_some(None)
        .into_iter()
        .chain(matches.into_iter().map(Some))
        .enumerate()
    {
        count += 1;
        let active = family == style.font_family;
        let label = name(family);
        let caption = match family {
            Some(f) if f != label => format!("{label}  ·  {f}"),
            _ => label.to_owned(),
        };
        list = list.child(
            row()
                .key(format!("editor-font-option-{i}"))
                .role("button")
                .label(caption.clone())
                .w_full()
                .h(30.)
                .center_y()
                .hit()
                .cursor(Cursor::Pointer)
                .radius(6.)
                .fill(if active {
                    theme::hud_mint().alpha(0.17)
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(Color::WHITE.alpha(0.12))
                .child(el().w(8.))
                .child(
                    theme::label(
                        caption,
                        12.5,
                        500.,
                        if active {
                            theme::hud_mint()
                        } else {
                            Color::WHITE
                        },
                    )
                    .grow(1.)
                    .truncate(),
                )
                .on_press(move |s: &mut EditorSnapshot, tx: &mut Tx| {
                    let mut style = s.annotation_style();
                    if style.font_family != family {
                        style.font_family = family;
                        s.apply_style_selection(style);
                    }
                    close(s, tx);
                }),
        );
    }
    if count == 0 {
        list = list.child(theme::label(
            "未找到匹配的字体",
            12.,
            450.,
            theme::hud_ink_secondary(),
        ));
    }
    let backdrop = el()
        .key("editor-font-backdrop")
        .w_full()
        .h_full()
        .hit()
        .anchored_backdrop(TRIGGER)
        .on_press(close);
    let mut popup = col()
        .key("editor-font-menu")
        .w(256.)
        .padding(8.)
        .gap(6.)
        .radius(12.)
        .fill(theme::hud_surface())
        .border(1., Color::WHITE.alpha(0.2))
        .shadow(8., 24., Color::BLACK.alpha(0.45))
        .anchored_fit(TRIGGER, Side::Bottom, Align::Start, 6.)
        .anchored_margin(8.)
        .anchored_round()
        .child(
            rune::text_input(query, TextStyle::new(13., 450.))
                .key("editor-font-search")
                .label("搜索标注字体")
                .single_line()
                .max_len(64)
                .w_full()
                .h(32.)
                .radius(7.)
                .padding(6.)
                .fill(theme::hud_elevated())
                .color(Color::WHITE)
                .border(1., theme::hud_mint().alpha(0.6))
                .placeholder("搜索字体，如 楷体、Arial", theme::hud_ink_secondary())
                .on_edit(|s: &mut EditorSnapshot| s.font_query.get_or_insert_default())
                .on_input_key(|s: &mut EditorSnapshot, ev, tx| {
                    if ev.key != Key::Escape {
                        return false;
                    }
                    close(s, tx);
                    true
                }),
        )
        .child(
            col()
                .key("editor-font-list")
                .w_full()
                .h((count as f32 * 32.).clamp(34., 192.))
                .scroll(ScrollSpec::default())
                .child(list),
        );
    if truncated {
        popup = popup.child(theme::label(
            "输入关键词查找更多字体",
            11.,
            450.,
            theme::hud_ink_secondary(),
        ));
    }
    root.child(backdrop).child(popup)
}

/// Rasterize only the foreground text. No screenshot pixels enter the offscreen layout.
pub fn rasterize_annotation(
    value: &str,
    width: u32,
    height: u32,
    style: AnnotationStyle,
    font_px: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    if width == 0 || height == 0 {
        return None;
    }
    let text_style = text_style(style, font_px as f32);
    let mut rt = rune::Runtime::new(
        (value.to_owned(), text_style),
        |(value, font), cx| {
            col().w_full().h_full().child(
                text(value)
                    .key("annotation-mask")
                    .font(*font)
                    .w_full()
                    .max_h(cx.window_size().1)
                    .wrap_anywhere()
                    .color(Color::WHITE),
            )
        },
        (width as f32, height as f32),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    fb_core::zeroize_string(&mut rt.state.0);
    let pixels = rt.capture_subtree_pixels("annotation-mask").ok()?;
    let (w, h) = pixels.size();
    let alpha = pixels
        .rgba()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[3])
        .collect();
    Some((w, h, alpha))
}

#[test]
fn annotation_mask_wraps_and_stays_inside_the_text_box() {
    let style = AnnotationStyle {
        font_family: Some("Arial"),
        ..Default::default()
    };
    let (w, h, alpha) = rasterize_annotation("FloatBean 测试文字", 90, 72, style, 20).unwrap();
    assert!(w <= 90 && h <= 72);
    assert!(alpha[..25 * w as usize].iter().any(|a| *a > 0));
    assert!(alpha[25 * w as usize..].iter().any(|a| *a > 0));
    let (_, h, _) = rasterize_annotation(&"测试\n".repeat(200), 90, 32, style, 20).unwrap();
    assert!(h <= 32);
}
