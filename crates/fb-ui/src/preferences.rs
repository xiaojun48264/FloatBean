//! Island preferences. The same capsule renderer and the latest monitor sample
//! are used for the preview. Only the desktop host can register or save a change.
use crate::island::{island_top_margin, logo, preview_capsule};
use crate::{DesktopAppState, DesktopCommandHandler, MonitorView, Shortcut, ShortcutAction};
use fb_core::{
    HotkeyPreferences, IslandEdge, IslandMetric, IslandMode, IslandPlacementMode,
    IslandPreferences, IslandStyle, Preferences, UpdateStatus,
};
use rune::{
    Color, Curve, El, Phase, ScrollSpec, Spring, TextEdit, TextStyle, Tx, col, el, row, text,
};

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Style,
    Edge,
    Mode,
    Placement,
    Font,
}
struct Feedback {
    action: ShortcutAction,
    text: String,
    result: Result<(), String>,
}

pub(crate) struct PreferencesUi {
    pub open: bool,
    pub value: Preferences,
    pub notice: String,
    pub monitor: MonitorView,
    pub translation_enabled: bool,
    pub update: UpdateStatus,
    menu: Option<Menu>,
    shortcuts: bool,
    fields: [TextEdit; 4],
    feedback: Option<Feedback>,
    drag_ms: Option<u64>,
    pub(super) font_query: TextEdit,
    pub(super) font_catalog: Option<Vec<String>>,
}

fn binding(keys: &mut HotkeyPreferences, action: ShortcutAction) -> &mut Option<String> {
    match action {
        ShortcutAction::ToggleIsland => &mut keys.toggle_island,
        ShortcutAction::CaptureRegion => &mut keys.capture_region,
        ShortcutAction::CaptureTranslation => &mut keys.capture_translation,
        ShortcutAction::TranslateSelection => &mut keys.translate_selection,
    }
}

impl PreferencesUi {
    pub fn new(value: Preferences) -> Self {
        Self {
            open: false,
            value,
            notice: String::new(),
            monitor: MonitorView::default(),
            translation_enabled: false,
            update: UpdateStatus::Idle,
            menu: None,
            shortcuts: false,
            fields: Default::default(),
            feedback: None,
            drag_ms: None,
            font_query: TextEdit::default(),
            font_catalog: None,
        }
    }

    pub(super) fn ensure_font_catalog(&mut self) {
        if self.font_catalog.is_none() {
            self.font_catalog = Some(general::system_font_catalog());
        }
    }

    #[cfg(test)]
    pub(super) fn set_font_catalog_for_test(&mut self, fonts: Vec<String>) {
        self.font_catalog = Some(general::collect_font_catalog(fonts));
    }

    fn refresh_field(&mut self, action: ShortcutAction) {
        let field = TextEdit::new(self.current(action).unwrap_or_default());
        self.fields[action as usize] = field;
    }

    fn open_shortcuts(&mut self) {
        self.feedback = None;
        for action in ShortcutAction::ALL {
            self.refresh_field(action);
        }
        self.menu = None;
        self.shortcuts = true;
    }

    pub(super) fn close_menu(&mut self) {
        if self.menu.take() == Some(Menu::Font) {
            self.font_query = TextEdit::default();
        }
    }

    pub fn back(&mut self) -> bool {
        if self.menu.is_some() {
            self.close_menu();
            return true;
        }
        if std::mem::take(&mut self.shortcuts) {
            self.fields = Default::default();
            self.feedback = None;
            return true;
        }
        false
    }

    fn current(&self, action: ShortcutAction) -> Option<&str> {
        let keys = &self.value.hotkeys;
        match action {
            ShortcutAction::ToggleIsland => keys.toggle_island.as_deref(),
            ShortcutAction::CaptureRegion => keys.capture_region.as_deref(),
            ShortcutAction::CaptureTranslation => keys.capture_translation.as_deref(),
            ShortcutAction::TranslateSelection => keys.translate_selection.as_deref(),
        }
    }

    fn field_status(&self, action: ShortcutAction) -> El {
        let index = action as usize;
        let draft = &self.fields[index].text;
        let current = self.current(action);
        if let Some(message) = &self.feedback
            && message.action == action
            && message.text == *draft
        {
            return match &message.result {
                Ok(()) => label(
                    if current.is_some() {
                        "已保存"
                    } else {
                        "已停用"
                    },
                    13.,
                )
                .key(format!("island-saved-{index}"))
                .color(Color::srgb(0x13753C)),
                Err(error) => label(error, 13.)
                    .key(format!("island-error-{index}"))
                    .color(Color::srgb(0xAB341D)),
            };
        }
        if current.unwrap_or_default() != draft {
            return label(
                format!("未保存 · 原设置 {}", current.unwrap_or("已停用")),
                13.,
            )
            .key(format!("island-draft-{index}"))
            .color(Color::srgb(0x6B4B12));
        }
        el()
    }
}

fn commit<H: DesktopCommandHandler>(
    s: &mut DesktopAppState<H>,
    change: impl FnOnce(&mut Preferences),
) {
    let mut next = s.preferences.value.clone();
    change(&mut next);
    s.preferences.close_menu();
    if let Err(error) = s.apply_preferences(next) {
        s.preferences.notice = error;
    }
}

fn bind<H: DesktopCommandHandler>(
    s: &mut DesktopAppState<H>,
    action: ShortcutAction,
    value: Option<String>,
) {
    // Registration errors belong to this row, not the persistent host notice.
    // Keep the draft editable and leave the actual value untouched on failure.
    let mut next = s.preferences.value.clone();
    *binding(&mut next.hotkeys, action) = value;
    let unchanged = next == s.preferences.value;
    let result = next
        .validate()
        .map_err(|_| "该组合已被占用，请换一个".to_owned())
        .and_then(|()| s.apply_preferences(next));
    if result.is_ok() {
        s.preferences.refresh_field(action);
        if unchanged && !s.preferences.notice.is_empty() {
            s.preferences.feedback = None;
            return;
        }
    }
    s.preferences.feedback = Some(Feedback {
        action,
        text: s.preferences.fields[action as usize].text.clone(),
        result,
    });
}

fn save_binding<H: DesktopCommandHandler>(s: &mut DesktopAppState<H>, action: ShortcutAction) {
    let field = &s.preferences.fields[action as usize];
    let Ok(key) = Shortcut::parse(&field.text) else {
        s.preferences.feedback = Some(Feedback {
            action,
            text: field.text.clone(),
            result: Err("请输入修饰键及一个字母或数字，如 Alt+Shift+Q".into()),
        });
        return;
    };
    bind(s, action, Some(key.to_string()));
}

fn muted() -> Color {
    Color::srgb(0x62716E)
}
fn accent() -> Color {
    Color::srgb(0x12664E)
}
fn title(value: impl Into<String>, size: f32) -> El {
    text(value.into())
        .font(TextStyle::new(size, 650.))
        .color(ink())
}
fn card() -> El {
    col()
        .w_full()
        .radius(15.)
        .fill(Color::WHITE)
        .border(1., Color::srgb(0xDFE7E4))
}
fn ink() -> Color {
    Color::srgb(0x192C28)
}
fn mint() -> Color {
    Color::srgb(0xD8F4E6)
}
fn green() -> Color {
    Color::srgb(0x239B71)
}
fn label(title: impl Into<String>, size: f32) -> El {
    text(title.into())
        .font(TextStyle::new(size, 500.))
        .color(ink())
}
fn button<H: DesktopCommandHandler>(
    key: impl Into<String>,
    title: impl Into<String>,
    width: f32,
    selected: bool,
    f: impl Fn(&mut DesktopAppState<H>, &mut Tx) + 'static,
) -> El {
    let title = title.into();
    row()
        .key(key.into())
        .size(width, 32.)
        .hit()
        .role("button")
        .label(if selected {
            format!("{title}，已选中")
        } else {
            title.clone()
        })
        .center()
        .radius(9.)
        .hover_fill(Color::srgb(0xC9ECDD))
        .fill(if selected {
            mint()
        } else {
            Color::BLACK.alpha(0.04)
        })
        .child(label(title, 13.).color(if selected { accent() } else { ink() }))
        .on_press(move |s: &mut DesktopAppState<H>, tx: &mut Tx| {
            let was_shortcuts = s.preferences.shortcuts;
            f(s, tx);
            // In-page edits must not move hit targets. The conflict banner,
            // however, opens the other tab through this same button helper.
            if was_shortcuts == s.preferences.shortcuts {
                tx.instant();
            }
        })
}

fn setting(name: &'static str, value: El) -> El {
    row()
        .w_full()
        .h(42.)
        .center_y()
        .border_sides([0., 0., 1., 0.], Color::BLACK.alpha(0.055))
        .child(el().w(16.))
        .child(label(name, 14.))
        .child(el().grow(1.))
        .child(value)
        .child(el().w(16.))
}

pub(super) fn toggle_switch<H: DesktopCommandHandler>(
    key: &'static str,
    title: &'static str,
    enabled: bool,
    reduced: bool,
    field: impl Fn(&mut Preferences) -> &mut bool + 'static,
) -> El {
    let slide = if reduced {
        Curve::Instant
    } else {
        Curve::Spring(Spring::new(0.20, 0.12))
    };
    el().key(key)
        .size(44., 24.)
        .radius(12.)
        .hit()
        .label(format!("{title} {}", if enabled { "开" } else { "关" }))
        .fill(if enabled {
            green()
        } else {
            Color::srgb(0xC2C2C2)
        })
        .child(
            el().key(format!("{key}-thumb"))
                .absolute(if enabled { 22. } else { 2. }, 2.)
                .size(20., 20.)
                .radius(10.)
                .fill(Color::WHITE)
                .frame_motion(slide),
        )
        .on_press(move |s: &mut DesktopAppState<H>, tx: &mut Tx| {
            let was_reduced = s.reduce_island_motion();
            commit(s, |p| *field(p) = !enabled);
            if was_reduced || s.reduce_island_motion() {
                tx.instant();
            } else {
                tx.color_motion(Spring::from_response(0.14, 1.));
            }
        })
}

fn toggle<H: DesktopCommandHandler>(
    key: &'static str,
    title: &'static str,
    enabled: bool,
    reduced: bool,
    field: fn(&mut IslandPreferences) -> &mut bool,
) -> El {
    setting(
        title,
        toggle_switch::<H>(key, title, enabled, reduced, move |p| field(&mut p.island)),
    )
}

const METRICS: [(IslandMetric, &str); 5] = [
    (IslandMetric::Cpu, "CPU"),
    (IslandMetric::Gpu, "GPU"),
    (IslandMetric::Memory, "内存"),
    (IslandMetric::Disk, "磁盘"),
    (IslandMetric::Network, "网络"),
];
const STYLES: [(IslandStyle, &str); 2] = [
    (IslandStyle::DockedNotch, "贴边刘海"),
    (IslandStyle::FloatingPill, "悬浮药丸"),
];
const EDGES: [(IslandEdge, &str); 3] = [
    (IslandEdge::Top, "顶部"),
    (IslandEdge::Left, "左侧"),
    (IslandEdge::Right, "右侧"),
];
const MODES: [(IslandMode, &str); 3] = [
    (IslandMode::HoverAndLongPress, "悬停或长按"),
    (IslandMode::Hover, "仅悬停"),
    (IslandMode::LongPress, "仅长按"),
];
const SCREENS: [(IslandPlacementMode, &str); 3] = [
    (IslandPlacementMode::PrimaryDisplay, "主显示器"),
    (IslandPlacementMode::PointerDisplay, "指针所在屏"),
    (IslandPlacementMode::EveryDisplay, "每个显示器"),
];

fn name<T: PartialEq>(options: &[(T, &'static str)], value: &T) -> &'static str {
    options
        .iter()
        .find(|(id, _)| id == value)
        .map_or("无", |(_, title)| title)
}

fn metrics<H: DesktopCommandHandler>(ui: &PreferencesUi) -> El {
    let values = &ui.value.island.primary_metrics;
    let mut fields = row().w_full().gap(6.);
    for (i, &(metric, name)) in METRICS.iter().enumerate() {
        let position = values.iter().position(|m| *m == metric);
        let selected = position.is_some();
        let mut chip = row()
            .key(format!("island-metric-{i}"))
            .role("button")
            .hit()
            .label(match position {
                Some(n) => format!("{name}，第 {} 项", n + 1),
                None => format!("添加{name}"),
            })
            .grow(1.)
            .h(34.)
            .radius(9.)
            .center()
            .gap(5.)
            .fill(if selected {
                mint()
            } else {
                Color::srgb(0xF0F3F2)
            })
            .hover_fill(Color::srgb(0xC8EADC));
        if let Some(n) = position {
            chip = chip.child(
                el().size(17., 17.)
                    .radius(9.)
                    .center()
                    .fill(accent())
                    .child(label((n + 1).to_string(), 11.).color(Color::WHITE)),
            );
        }
        fields = fields.child(
            chip.child(title(name, 13.).color(if selected { accent() } else { muted() }))
                .on_press(move |s: &mut DesktopAppState<H>, tx: &mut Tx| {
                    tx.instant();
                    if position.is_some() && s.preferences.value.island.primary_metrics.len() == 1 {
                        return;
                    }
                    commit(s, |p| {
                        let list = &mut p.island.primary_metrics;
                        if let Some(n) = list.iter().position(|m| *m == metric) {
                            list.remove(n);
                        } else {
                            list.push(metric);
                        }
                    });
                }),
        );
    }
    card()
        .padding(13.)
        .gap(10.)
        .child(
            row()
                .center_y()
                .w_full()
                .child(title("常驻指标", 15.))
                .child(el().grow(1.))
                .child(
                    label(
                        format!("按选择顺序显示，至少保留一项   {} / 5", values.len()),
                        12.,
                    )
                    .color(muted()),
                ),
        )
        .child(fields)
}

// A logarithmic track gives the common 100–500 ms range room for fine changes.
// The thumb follows the drag immediately, but a gesture only commits once.
fn slider<H: DesktopCommandHandler>(ms: u64) -> El {
    const TRACK: f32 = 166.;
    let pos = (ms as f32 / 100.).log(20.) * TRACK;
    let control = el()
        .key("island-delay")
        .label("悬停延迟")
        .size(TRACK + 18., 34.)
        .hit()
        .child(
            el().absolute(9., 15.)
                .size(TRACK, 4.)
                .radius(2.)
                .fill(Color::BLACK.alpha(0.15)),
        )
        .child(
            el().absolute(9., 15.)
                .size(pos, 4.)
                .radius(2.)
                .fill(green()),
        )
        .child(
            el().absolute(pos, 8.)
                .size(18., 18.)
                .radius(9.)
                .fill(Color::WHITE)
                .border(1., Color::BLACK.alpha(0.2)),
        )
        .on_drag(|s: &mut DesktopAppState<H>, d, tx| {
            tx.instant();
            if d.cancelled() {
                s.preferences.drag_ms = None;
                return;
            }
            let t = ((d.x - 9.) / TRACK).clamp(0., 1.);
            let ms = (20_f32.powf(t) * 2.).round() as u64 * 50;
            if d.phase == Phase::Up {
                s.preferences.drag_ms = None;
                commit(s, |p| p.island.hover_delay_ms = ms);
            } else {
                s.preferences.drag_ms = Some(ms);
            }
        });
    setting(
        "悬停展开延迟",
        row().gap(12.).center_y().child(control).child(
            label(format!("{ms} ms"), 14.)
                .w(72.)
                .color(Color::srgb(0x56595C)),
        ),
    )
}

fn slide_curve(reduced: bool) -> Curve {
    if reduced {
        Curve::Instant
    } else {
        Curve::Spring(Spring::from_response(0.26, 0.88))
    }
}

fn apply_segment_motion<H: DesktopCommandHandler>(s: &DesktopAppState<H>, tx: &mut Tx) {
    if s.reduce_island_motion() {
        tx.instant();
    } else {
        tx.color_motion(Spring::from_response(0.12, 1.));
    }
}

struct SegmentedSpec {
    key: &'static str,
    indicator_key: &'static str,
    spacer_key: &'static str,
    width: Option<f32>,
    height: f32,
    padding: f32,
    outer_radius: f32,
    inner_radius: f32,
    track_fill: Color,
    pill_fill: Color,
    hover_fill: Color,
    font_size: f32,
    bold: bool,
}

fn segmented_switch<H: DesktopCommandHandler, T: Copy + PartialEq + 'static>(
    spec: SegmentedSpec,
    items: [(T, &'static str, &'static str); 2],
    current: T,
    reduced: bool,
    on_select: fn(&mut DesktopAppState<H>, T, &mut Tx),
) -> El {
    let slide = slide_curve(reduced);
    let inner_h = spec.height - spec.padding * 2.;
    let track = || row().w_full().h(spec.height).padding(spec.padding).gap(4.);
    let slot = || el().w(0.).grow(1.).h(inner_h).radius(spec.inner_radius);
    let indicator = slot()
        .key(spec.indicator_key)
        .fill(spec.pill_fill)
        .frame_motion(slide);
    let spacer = slot().key(spec.spacer_key);
    let (left, right) = if current == items[1].0 {
        (spacer, indicator)
    } else {
        (indicator, spacer)
    };
    let mut buttons = track().absolute(0., 0.);
    for (value, name, key) in items {
        let selected = value == current;
        let caption = if spec.bold {
            title(name, spec.font_size)
        } else {
            label(name, spec.font_size)
        };
        buttons = buttons.child(
            slot()
                .key(key)
                .role("button")
                .label(if selected {
                    format!("{name}，已选中")
                } else {
                    name.to_owned()
                })
                .hit()
                .center()
                .fill(Color::TRANSPARENT)
                .hover_fill(if selected {
                    Color::TRANSPARENT
                } else {
                    spec.hover_fill
                })
                .child(caption.color(if selected { accent() } else { muted() }))
                .on_press(move |s: &mut DesktopAppState<H>, tx: &mut Tx| {
                    on_select(s, value, tx);
                }),
        );
    }
    let container = el().key(spec.key).h(spec.height);
    let container = match spec.width {
        Some(width) => container.w(width),
        None => container.w_full(),
    };
    container
        .radius(spec.outer_radius)
        .fill(spec.track_fill)
        .child(track().child(left).child(right))
        .child(buttons)
}

fn preview(ui: &PreferencesUi, reduced: bool) -> El {
    thread_local! {
        static WALLPAPER:rune::Pixels = {
            let png=rune::TrayIcon::from_png(include_bytes!("../../../assets/brand/IslandPreview.png")).expect("embedded preview");
            rune::Pixels::from_rgba(png.width,png.height,png.rgba)
        };
    }
    let slide = slide_curve(reduced);
    let margin = island_top_margin(ui.value.island.style);
    let edge = ui.value.island.edge;
    WALLPAPER.with(|pixels| match edge {
        IslandEdge::Top => el()
            .key("island-preview")
            .w_full()
            .h(80.)
            .pixels(pixels)
            .clip_rounded(14.)
            .child(
                row()
                    .key("island-preview-capsule")
                    .w_full()
                    .h(37.)
                    .center()
                    .absolute(0., margin)
                    .frame_motion(slide)
                    .child(preview_capsule(&ui.value.island, &ui.monitor)),
            ),
        IslandEdge::Left | IslandEdge::Right => {
            let cap_h = crate::island_motion::vertical_compact_height(&ui.value.island);
            let scale = (136. / cap_h).min(1.);
            let capsule = preview_capsule(&ui.value.island, &ui.monitor)
                .origin(if edge == IslandEdge::Left { 0. } else { 1. }, 0.5)
                .scale(scale);
            let content = if edge == IslandEdge::Left {
                row()
                    .key("island-preview-capsule")
                    .w_full()
                    .h(156.)
                    .center_y()
                    .child(el().w(margin).frame_motion(slide))
                    .child(capsule)
                    .child(el().grow(1.))
            } else {
                row()
                    .key("island-preview-capsule")
                    .w_full()
                    .h(156.)
                    .center_y()
                    .child(el().grow(1.))
                    .child(capsule)
                    .child(el().w(margin).frame_motion(slide))
            };
            el().key("island-preview")
                .w_full()
                .h(156.)
                .pixels(pixels)
                .clip_rounded(14.)
                .child(content)
        }
    })
}

fn island<H: DesktopCommandHandler>(ui: &PreferencesUi, reduced: bool) -> El {
    let p = &ui.value.island;
    let group = col()
        .w_full()
        .child(preview(ui, reduced))
        .child(el().h(10.))
        .child(metrics::<H>(ui))
        .child(el().h(10.));
    let position_status = if p.edge_offset_per_mille.is_some() {
        "已沿边缘调整"
    } else {
        match p.edge {
            IslandEdge::Top => "默认顶部居中",
            IslandEdge::Left => "默认左侧居中",
            IslandEdge::Right => "默认右侧居中",
        }
    };
    let options = card()
        .child(setting(
            "外观造型",
            select::select_trigger::<H>(
                "island-style",
                "外观造型",
                name(&STYLES, &p.style),
                Menu::Style,
                ui.menu == Some(Menu::Style),
            ),
        ))
        .child(setting(
            "展开方式",
            select::select_trigger::<H>(
                "island-mode",
                "展开方式",
                name(&MODES, &p.interaction_mode),
                Menu::Mode,
                ui.menu == Some(Menu::Mode),
            ),
        ))
        .child(slider::<H>(ui.drag_ms.unwrap_or(p.hover_delay_ms)))
        .child(toggle::<H>(
            "island-activity",
            "活动提醒",
            p.show_activity,
            reduced,
            |p| &mut p.show_activity,
        ))
        .child(toggle::<H>(
            "island-fullscreen",
            "全屏时隐藏",
            p.hide_in_fullscreen,
            reduced,
            |p| &mut p.hide_in_fullscreen,
        ))
        .child(toggle::<H>(
            "island-hide-capture",
            "截图时隐藏",
            p.hide_during_capture,
            reduced,
            |p| &mut p.hide_during_capture,
        ))
        .child(toggle::<H>(
            "island-reduce",
            "减少动态效果",
            p.reduced_motion,
            reduced,
            |p| &mut p.reduced_motion,
        ))
        .child(setting(
            "多屏位置",
            select::select_trigger::<H>(
                "island-screen",
                "多屏位置",
                name(&SCREENS, &p.placement_mode),
                Menu::Placement,
                ui.menu == Some(Menu::Placement),
            ),
        ))
        .child(setting(
            "灵动岛位置",
            select::select_trigger::<H>(
                "island-edge",
                "灵动岛位置",
                name(&EDGES, &p.edge),
                Menu::Edge,
                ui.menu == Some(Menu::Edge),
            ),
        ))
        .child(setting(
            "拖拽位置",
            row()
                .center_y()
                .gap(8.)
                .child(
                    label(position_status, 13.)
                        .key("island-position-status")
                        .color(muted()),
                )
                .child(button::<H>(
                    "island-reset-position",
                    "重置默认位置",
                    104.,
                    p.edge_offset_per_mille.is_some(),
                    |s, _| s.reset_island_position(),
                )),
        ));
    group
        .child(options)
        .child(el().h(10.))
        .child(general_card::<H>(ui, reduced))
        .child(el().h(10.))
        .child(update_card::<H>(ui, reduced))
}

mod general;
pub(crate) use general::apply_interface_font;
mod hotkeys;
mod select;
use general::general_card;
use hotkeys::keyboard;
mod update;
use update::update_card;

fn caption<H: DesktopCommandHandler>() -> El {
    let mut bar = row()
        .key("settings-caption")
        .w_full()
        .h(48.)
        .center_y()
        .child(
            row()
                .h(48.)
                .grow(1.)
                .center_y()
                .gap(9.)
                .window_drag()
                .child(el().w(9.))
                .child(
                    el().size(28., 28.)
                        .radius(9.)
                        .center()
                        .fill(ink())
                        .child(logo(21.)),
                )
                .child(title("浮豆设置", 16.)),
        );
    for (i, (key, name, icon)) in [
        ("settings-minimize", "最小化", "M3 10 H17"),
        ("settings-maximize", "最大化或还原", "M4 4 H16 V16 H4 Z"),
        (
            "island-settings-close",
            "关闭设置",
            "M4 4 L16 16 M4 16 L16 4",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let shape = rune::Shape::new()
            .stroke_svg(icon, 1.5, rune::LineCap::Round, ink())
            .view_box(20., 20.);
        bar = bar.child(
            el().key(key)
                .role("button")
                .label(name)
                .size(39., 32.)
                .radius(8.)
                .center()
                .hit()
                .fill(Color::TRANSPARENT)
                .hover_fill(if i == 2 {
                    Color::srgb(0xFFDAD6)
                } else {
                    Color::BLACK.alpha(0.06)
                })
                .child(rune::canvas(shape).size(16., 16.))
                .on_press(move |s: &mut DesktopAppState<H>, tx: &mut Tx| match i {
                    0 => tx.minimize(),
                    1 => tx.toggle_maximized(),
                    _ => {
                        while s.preferences.back() {}
                        s.close_preferences();
                    }
                }),
        );
    }
    bar.child(el().w(10.))
}

fn select_tab<H: DesktopCommandHandler>(s: &mut DesktopAppState<H>, shortcuts: bool, tx: &mut Tx) {
    if shortcuts == s.preferences.shortcuts {
        return;
    }
    apply_segment_motion(s, tx);
    tx.blur();
    if shortcuts {
        s.preferences.open_shortcuts();
    } else {
        s.preferences.back();
    }
}

fn settings_tabs<H: DesktopCommandHandler>(s: &DesktopAppState<H>) -> El {
    segmented_switch::<H, bool>(
        SegmentedSpec {
            key: "settings-tabs",
            indicator_key: "settings-tab-indicator",
            spacer_key: "settings-tab-space",
            width: None,
            height: 40.,
            padding: 4.,
            outer_radius: 12.,
            inner_radius: 9.,
            track_fill: Color::srgb(0xE3EBE7),
            pill_fill: Color::WHITE,
            hover_fill: accent().alpha(0.045),
            font_size: 14.,
            bold: true,
        },
        [
            (false, "灵动岛", "island-back"),
            (true, "全局快捷键", "island-hotkeys"),
        ],
        s.preferences.shortcuts,
        s.reduce_island_motion(),
        select_tab::<H>,
    )
}

pub(crate) fn view<H: DesktopCommandHandler>(s: &DesktopAppState<H>) -> El {
    let ui = &s.preferences;
    let tabs = settings_tabs(s);
    let mut panel = col().w_full().grow(1.).padding(16.).gap(12.).child(tabs);
    if !ui.notice.is_empty() {
        let mut warning = row().w_full().center_y().gap(8.).child(
            label(&ui.notice, 13.)
                .key("island-notice")
                .color(Color::srgb(0xAB341D))
                .grow(1.)
                .wrap(),
        );
        if !ui.shortcuts && is_hotkey_notice(&ui.notice) {
            warning = warning.child(button::<H>(
                "island-conflict",
                "修改快捷键",
                94.,
                true,
                |s, tx| select_tab(s, true, tx),
            ));
        }
        panel = panel.child(warning);
    }
    let content = panel.child(
        col()
            .key(if ui.shortcuts {
                "shortcut-list"
            } else {
                "island-options-list"
            })
            .scroll(ScrollSpec::default())
            .w_full()
            .grow(1.)
            .child(if ui.shortcuts {
                keyboard::<H>(ui)
            } else {
                island::<H>(ui, s.reduce_island_motion())
            }),
    );
    let mut root = col()
        .key("island-settings")
        .w_full()
        .h_full()
        .fill(Color::srgb(0xF4F7F5))
        .child(caption::<H>())
        .child(content);
    if !ui.shortcuts
        && let Some(active) = ui.menu
    {
        root = select::attach_popover::<H>(root, ui, active);
    }
    root
}

fn is_hotkey_notice(notice: &str) -> bool {
    notice.contains("快捷键")
        || notice.contains("改绑")
        || notice.contains("组合")
        || notice.contains("不可用")
}

#[cfg(test)]
mod tests;
