//! General settings card (launch at login + searchable UI font Select) and live Rune font sync.

use super::{Menu, PreferencesUi, card, commit, select, setting, title, toggle_switch};
use crate::{DesktopAppState, DesktopCommandHandler};
use rune::{Color, El, TextEdit, Tx, el, row};

pub(crate) const DEFAULT_SANS_FAMILY: &str = "Inter";
pub(crate) const DEFAULT_MONO_FAMILY: &str = "ui-monospace";
const MAX_VISIBLE_FONT_OPTIONS: usize = 80;

const RECOMMENDED_FONTS: &[&str] = &[
    "Microsoft YaHei UI",
    "Microsoft YaHei",
    "Segoe UI",
    "DengXian",
    "PingFang SC",
    "HarmonyOS Sans SC",
    "MiSans",
    "Noto Sans SC",
    "Source Han Sans SC",
    "LXGW WenKai",
    "Sarasa UI SC",
    "Sarasa Gothic SC",
    "SimHei",
    "SimSun",
    "KaiTi",
    "FangSong",
    "Cascadia Mono",
    "Consolas",
];

fn escape_css_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch == '\\' || ch == '"' {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Resolves the CSS `font-family` stack for Rune's `Family::Sans` slot.
pub(crate) fn resolved_sans_family(interface_font: Option<&str>) -> String {
    match interface_font.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => format!("\"{}\", {DEFAULT_SANS_FAMILY}", escape_css_string(name)),
        None => DEFAULT_SANS_FAMILY.to_owned(),
    }
}

/// Applies the user's selected UI font family across every Rune window and overlay.
pub(crate) fn apply_interface_font(interface_font: Option<&str>, tx: &mut Tx) {
    tx.set_font_families(resolved_sans_family(interface_font), DEFAULT_MONO_FAMILY);
}

pub(crate) fn font_alias(family: &str) -> Option<&'static str> {
    match family.to_ascii_lowercase().as_str() {
        "microsoft yahei ui" => Some("微软雅黑 UI"),
        "microsoft yahei" => Some("微软雅黑"),
        "dengxian" => Some("等线"),
        "simhei" => Some("黑体"),
        "simsun" => Some("宋体"),
        "nsimsun" => Some("新宋体"),
        "kaiti" => Some("楷体"),
        "fangsong" => Some("仿宋"),
        "youyuan" => Some("幼圆"),
        "stxihei" => Some("华文细黑"),
        "stkaiti" => Some("华文楷体"),
        "stsong" => Some("华文宋体"),
        "pingfang sc" => Some("苹方"),
        "harmonyos sans sc" => Some("鸿蒙黑体"),
        "noto sans sc" | "noto sans cjk sc" | "source han sans sc" | "source han sans cn" => {
            Some("思源黑体")
        }
        "noto serif sc" | "source han serif sc" | "source han serif cn" => Some("思源宋体"),
        "lxgw wenkai" => Some("霞鹜文楷"),
        "sarasa ui sc" => Some("更纱黑体 UI"),
        "sarasa gothic sc" => Some("更纱黑体"),
        _ => None,
    }
}

fn font_trigger_label(font: Option<&str>) -> String {
    match font {
        None => "系统默认".to_owned(),
        Some(name) => font_alias(name).map_or_else(|| name.to_owned(), str::to_owned),
    }
}

fn is_symbol_only_font(family: &str) -> bool {
    let lower = family.to_ascii_lowercase();
    lower.starts_with("wingdings")
        || lower.starts_with("webdings")
        || lower == "marlett"
        || lower == "symbol"
        || lower == "mt extra"
        || lower == "segoe mdl2 assets"
        || lower == "segoe fluent icons"
        || lower == "hololens mdl2 assets"
}

pub(super) fn collect_font_catalog(installed: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut unique = Vec::new();
    let mut seen = Vec::new();
    for raw in installed {
        let name = raw.trim();
        if name.is_empty()
            || name.starts_with('.')
            || name.starts_with('@')
            || name.chars().any(char::is_control)
            || name.chars().count() > 128
        {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if seen.contains(&lower) {
            continue;
        }
        seen.push(lower);
        unique.push(name.to_owned());
    }

    let mut ordered = Vec::with_capacity(unique.len());
    for &recommended in RECOMMENDED_FONTS {
        if let Some(pos) = unique
            .iter()
            .position(|item| item.eq_ignore_ascii_case(recommended))
        {
            ordered.push(unique.remove(pos));
        }
    }
    ordered.extend(unique);
    ordered
}

pub(crate) fn system_font_catalog() -> Vec<String> {
    collect_font_catalog(
        rune::text::installed_families()
            .iter()
            .map(|family| family.name().to_owned()),
    )
}

fn matches_font_query(family: &str, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    if family.to_ascii_lowercase().contains(query_lower) {
        return true;
    }
    font_alias(family).is_some_and(|alias| alias.to_ascii_lowercase().contains(query_lower))
}

pub(crate) fn filter_fonts<'a>(
    catalog: &'a [String],
    current: Option<&'a str>,
    query: &str,
) -> (bool, Vec<&'a str>, bool) {
    let q = query.trim().to_ascii_lowercase();
    let include_default = q.is_empty()
        || "系统默认".contains(&q)
        || "默认".contains(&q)
        || "default".contains(&q)
        || "inter".contains(&q);

    let mut matched = Vec::new();
    if let Some(active) = current
        && !catalog.iter().any(|f| f.eq_ignore_ascii_case(active))
        && matches_font_query(active, &q)
    {
        matched.push(active);
    }

    for family in catalog {
        let is_selected = current.is_some_and(|c| c.eq_ignore_ascii_case(family));
        if q.is_empty() && !is_selected && is_symbol_only_font(family) {
            continue;
        }
        if matches_font_query(family, &q) {
            matched.push(family.as_str());
            if matched.len() > MAX_VISIBLE_FONT_OPTIONS {
                break;
            }
        }
    }

    let truncated = matched.len() > MAX_VISIBLE_FONT_OPTIONS;
    matched.truncate(MAX_VISIBLE_FONT_OPTIONS);
    (include_default, matched, truncated)
}

pub(super) fn select_interface_font<H: DesktopCommandHandler>(
    s: &mut DesktopAppState<H>,
    next_font: Option<String>,
    tx: &mut Tx,
) {
    tx.instant();
    tx.blur();
    commit(s, |p| p.general.interface_font = next_font);
    s.preferences.font_query = TextEdit::default();
    s.sync_interface_font(tx);
}

pub(super) fn general_card<H: DesktopCommandHandler>(ui: &PreferencesUi, reduced: bool) -> El {
    let g = &ui.value.general;
    let current_font = font_trigger_label(g.interface_font.as_deref());
    let font_select = select::select_trigger::<H>(
        "general-interface-font",
        "界面字体",
        current_font,
        Menu::Font,
        ui.menu == Some(Menu::Font),
    );

    card()
        .key("general-card")
        .child(
            row()
                .w_full()
                .h(42.)
                .center_y()
                .border_sides([0., 0., 1., 0.], Color::BLACK.alpha(0.055))
                .child(el().w(16.))
                .child(title("常规设置", 15.))
                .child(el().grow(1.))
                .child(el().w(16.)),
        )
        .child(setting(
            "开机自启动",
            toggle_switch::<H>(
                "general-launch-at-login",
                "开机自启动",
                g.launch_at_login,
                reduced,
                |p| &mut p.general.launch_at_login,
            ),
        ))
        .child(setting("界面字体", font_select))
        .child(setting(
            "截图时隐藏设置窗口",
            toggle_switch::<H>(
                "general-hide-settings-during-capture",
                "截图时隐藏设置窗口",
                ui.value.capture.hide_windows_during_capture,
                reduced,
                |p| &mut p.capture.hide_windows_during_capture,
            ),
        ))
}
