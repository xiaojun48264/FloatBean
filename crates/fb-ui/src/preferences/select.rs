//! Unified self-drawn Popover Select and Searchable Select components for FloatBean Settings.

use super::{
    EDGES, MODES, Menu, PreferencesUi, SCREENS, STYLES, accent, apply_segment_motion, commit,
    general, green, ink, label, mint, muted,
};
use crate::{DesktopAppState, DesktopCommandHandler};
use fb_core::{IslandStyle, Preferences};
use rune::{
    Align, Color, El, LineCap, ScrollSpec, Shape, Side, TextEdit, TextStyle, Tx, canvas, col, el,
    row,
};

pub(super) const SELECT_TRIGGER_WIDTH: f32 = 176.;
const SEARCHABLE_POPOVER_WIDTH: f32 = 276.;
const POPOVER_GAP: f32 = 6.;
const POPOVER_MARGIN: f32 = 10.;
const MAX_SEARCHABLE_LIST_HEIGHT: f32 = 224.;

fn chevron_icon(open: bool) -> El {
    let path = if open {
        "M5 12.5 L10 7.5 L15 12.5"
    } else {
        "M5 7.5 L10 12.5 L15 7.5"
    };
    let color = if open { accent() } else { muted() };
    canvas(
        Shape::new()
            .stroke_svg(path, 1.6, LineCap::Round, color)
            .view_box(20., 20.),
    )
    .size(14., 14.)
}

fn check_icon() -> El {
    canvas(
        Shape::new()
            .stroke_svg(
                "M4.5 10.5 L8.2 14.2 L15.5 6.5",
                1.75,
                LineCap::Round,
                accent(),
            )
            .view_box(20., 20.),
    )
    .size(14., 14.)
}

pub(super) fn ellipsize_label(value: &str, max_units: usize) -> String {
    let mut used = 0usize;
    let mut out = String::new();
    for ch in value.chars() {
        let w = if ch.is_ascii() { 1 } else { 2 };
        if used + w > max_units {
            out.push('…');
            return out;
        }
        used += w;
        out.push(ch);
    }
    out
}

/// Unified Select trigger button for all Select and Searchable Select settings.
pub(super) fn select_trigger<H: DesktopCommandHandler>(
    key: &'static str,
    setting_name: &'static str,
    current_label: impl Into<String>,
    menu: Menu,
    open: bool,
) -> El {
    let current = current_label.into();
    let display = ellipsize_label(&current, 18);
    row()
        .key(key)
        .size(SELECT_TRIGGER_WIDTH, 32.)
        .hit()
        .role("button")
        .label(format!("{setting_name} {current}"))
        .center_y()
        .radius(8.)
        .fill(if open {
            Color::WHITE
        } else {
            Color::srgb(0xF0F4F2)
        })
        .hover_fill(if open { Color::WHITE } else { mint() })
        .border(
            if open { 1.5 } else { 1. },
            if open { green() } else { Color::srgb(0xDFE7E4) },
        )
        .child(el().w(11.))
        .child(label(display, 13.).color(if open { accent() } else { ink() }))
        .child(el().grow(1.))
        .child(chevron_icon(open))
        .child(el().w(10.))
        .on_press(move |s: &mut DesktopAppState<H>, tx: &mut Tx| {
            tx.instant();
            if s.preferences.menu == Some(menu) {
                s.preferences.close_menu();
                tx.blur();
            } else {
                if menu == Menu::Font {
                    s.preferences.ensure_font_catalog();
                    s.preferences.font_query = TextEdit::default();
                }
                s.preferences.menu = Some(menu);
            }
        })
}

fn select_option_row<H: DesktopCommandHandler>(
    key: impl Into<String>,
    primary: impl Into<String>,
    secondary: Option<String>,
    selected: bool,
    on_select: impl Fn(&mut DesktopAppState<H>, &mut Tx) + 'static,
) -> El {
    let primary = primary.into();
    let mut item = row()
        .key(key.into())
        .role("button")
        .label(if selected {
            format!("{primary}，已选中")
        } else {
            primary.clone()
        })
        .w_full()
        .h(32.)
        .radius(8.)
        .center_y()
        .hit()
        .fill(if selected { mint() } else { Color::TRANSPARENT })
        .hover_fill(if selected {
            mint()
        } else {
            Color::srgb(0xEEF4F1)
        })
        .child(el().w(10.))
        .child(label(primary, 13.).color(if selected { accent() } else { ink() }))
        .child(el().grow(1.));
    if let Some(sub) = secondary {
        item = item
            .child(label(ellipsize_label(&sub, 18), 11.5).color(muted()))
            .child(el().w(8.));
    }
    if selected {
        item = item.child(check_icon()).child(el().w(10.));
    } else {
        item = item.child(el().w(10.));
    }
    item.on_press(on_select)
}

fn popover_shell(trigger_key: &'static str, width: f32, padding: f32, gap: f32) -> El {
    col()
        .key("select-popover")
        .w(width)
        .padding(padding)
        .gap(gap)
        .radius(12.)
        .fill(Color::WHITE)
        .border(1., Color::srgb(0xD4E2DC))
        .shadow(10., 26., Color::BLACK.alpha(0.16))
        .anchored_fit(trigger_key, Side::Bottom, Align::End, POPOVER_GAP)
        .anchored_margin(POPOVER_MARGIN)
        .anchored_round()
}

fn simple_options_popover<H: DesktopCommandHandler, T: Copy + PartialEq + 'static>(
    trigger_key: &'static str,
    options: &[(T, &'static str)],
    current: T,
    animate_style: bool,
    apply: fn(&mut Preferences, T),
) -> El {
    let mut panel = popover_shell(trigger_key, SELECT_TRIGGER_WIDTH, 6., 2.);
    for (i, &(value, title)) in options.iter().enumerate() {
        let selected = value == current;
        panel = panel.child(select_option_row::<H>(
            format!("{trigger_key}-{i}"),
            title,
            None,
            selected,
            move |s, tx| {
                if animate_style {
                    if s.preferences.value.island.style == value_as_style(value) {
                        tx.instant();
                        s.preferences.close_menu();
                        return;
                    }
                    apply_segment_motion(s, tx);
                } else {
                    tx.instant();
                }
                commit(s, |p| apply(p, value));
            },
        ));
    }
    panel
}

// Helper for style-specific animation check without requiring trait bounds on T.
fn value_as_style<T: 'static>(value: T) -> IslandStyle {
    let any: &dyn std::any::Any = &value;
    any.downcast_ref::<IslandStyle>()
        .copied()
        .unwrap_or(IslandStyle::DockedNotch)
}

fn searchable_font_popover<H: DesktopCommandHandler>(ui: &PreferencesUi) -> El {
    let catalog = ui.font_catalog.as_deref().unwrap_or(&[]);
    let current = ui.value.general.interface_font.as_deref();
    let (include_default, fonts, truncated) =
        general::filter_fonts(catalog, current, &ui.font_query.text);

    let mut search_bar = row().w_full().center_y().gap(6.).child(
        rune::text_input(&ui.font_query, TextStyle::new(13., 450.))
            .key("general-font-search")
            .label("搜索界面字体")
            .single_line()
            .max_len(64)
            .placeholder("搜索字体（如 微软雅黑、Segoe UI）", muted())
            .grow(1.)
            .h(32.)
            .padding(6.)
            .radius(8.)
            .fill(Color::srgb(0xF6F9F7))
            .border(
                1.,
                if ui.font_query.focused {
                    green()
                } else {
                    Color::srgb(0xD8E3DE)
                },
            )
            .color(ink())
            .on_edit(|s: &mut DesktopAppState<H>| &mut s.preferences.font_query)
            .on_input_key(|s: &mut DesktopAppState<H>, ev, tx| {
                if ev.key != rune::Key::Escape {
                    return false;
                }
                if !s.preferences.font_query.text.is_empty() {
                    s.preferences.font_query = TextEdit::default();
                } else {
                    s.preferences.close_menu();
                }
                tx.blur();
                true
            }),
    );
    if !ui.font_query.text.is_empty() {
        search_bar = search_bar.child(
            row()
                .key("general-font-search-clear")
                .role("button")
                .label("清空搜索")
                .size(44., 32.)
                .center()
                .radius(8.)
                .hit()
                .fill(Color::BLACK.alpha(0.05))
                .hover_fill(mint())
                .child(label("清空", 12.).color(muted()))
                .on_press(|s: &mut DesktopAppState<H>, tx: &mut Tx| {
                    tx.instant();
                    s.preferences.font_query = TextEdit::default();
                }),
        );
    }

    let mut list = col().w_full().gap(2.);
    let mut row_count = 0usize;
    if include_default {
        row_count += 1;
        list = list.child(select_option_row::<H>(
            "general-font-default",
            "系统默认",
            Some("Inter + 系统回退".to_owned()),
            current.is_none(),
            |s, tx| general::select_interface_font(s, None, tx),
        ));
    }
    for (i, family) in fonts.into_iter().enumerate() {
        let family = family.to_owned();
        row_count += 1;
        let selected = current.is_some_and(|c| c.eq_ignore_ascii_case(&family));
        let (primary, secondary) = match general::font_alias(&family) {
            Some(alias) => (alias.to_owned(), Some(family.clone())),
            None => (family.clone(), None),
        };
        list = list.child(select_option_row::<H>(
            format!("general-font-option-{i}"),
            primary,
            secondary,
            selected,
            move |s, tx| general::select_interface_font(s, Some(family.clone()), tx),
        ));
    }
    if row_count == 0 {
        list = list.child(
            row()
                .key("general-font-empty")
                .w_full()
                .h(34.)
                .center()
                .child(label("未找到匹配的已安装字体", 12.5).color(muted())),
        );
    }

    let list_height = ((row_count.max(1) as f32) * 34.0).clamp(38., MAX_SEARCHABLE_LIST_HEIGHT);
    let hint = if truncated {
        "仅作用于界面文字 · 输入关键词可筛选更多字体"
    } else {
        "仅作用于界面文字，选择后立即生效"
    };

    popover_shell("general-interface-font", SEARCHABLE_POPOVER_WIDTH, 8., 6.)
        .child(search_bar)
        .child(el().w_full().h(1.).fill(Color::srgb(0xEDF3F0)))
        .child(
            col()
                .key("general-font-list")
                .scroll(ScrollSpec::default())
                .w_full()
                .h(list_height)
                .shrink()
                .min_h(0.)
                .child(list),
        )
        .child(
            row()
                .w_full()
                .child(el().w(4.))
                .child(label(hint, 11.5).color(muted()).grow(1.).wrap())
                .child(el().w(4.)),
        )
}

/// Mounts the outside-click dismiss backdrop and active Select popover on the Settings root.
pub(super) fn attach_popover<H: DesktopCommandHandler>(
    root: El,
    ui: &PreferencesUi,
    active: Menu,
) -> El {
    let trigger_key = match active {
        Menu::Style => "island-style",
        Menu::Edge => "island-edge",
        Menu::Mode => "island-mode",
        Menu::Placement => "island-screen",
        Menu::Font => "general-interface-font",
    };
    let backdrop = el()
        .key("select-backdrop")
        .w_full()
        .h_full()
        .hit()
        .anchored_backdrop(trigger_key)
        .on_press(|s: &mut DesktopAppState<H>, tx: &mut Tx| {
            tx.instant();
            tx.blur();
            s.preferences.close_menu();
        });
    let popover = match active {
        Menu::Style => simple_options_popover::<H, _>(
            "island-style",
            &STYLES,
            ui.value.island.style,
            true,
            |p, v| p.island.style = v,
        ),
        Menu::Edge => simple_options_popover::<H, _>(
            "island-edge",
            &EDGES,
            ui.value.island.edge,
            false,
            |p, v| {
                if p.island.edge != v {
                    p.island.edge = v;
                    p.island.edge_offset_per_mille = None;
                }
            },
        ),
        Menu::Mode => simple_options_popover::<H, _>(
            "island-mode",
            &MODES,
            ui.value.island.interaction_mode,
            false,
            |p, v| p.island.interaction_mode = v,
        ),
        Menu::Placement => simple_options_popover::<H, _>(
            "island-screen",
            &SCREENS,
            ui.value.island.placement_mode,
            false,
            |p, v| p.island.placement_mode = v,
        ),
        Menu::Font => searchable_font_popover::<H>(ui),
    };
    root.child(backdrop).child(popover)
}
