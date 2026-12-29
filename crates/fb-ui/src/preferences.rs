//! Island preferences. The same capsule renderer and the latest monitor sample
//! are used for the preview. Only the desktop host can register or save a change.
use crate::island::{logo, preview_capsule};
use crate::{DesktopAppState, DesktopCommandHandler, MonitorView, Shortcut, ShortcutAction};
use fb_core::{HotkeyPreferences, IslandMetric, IslandMode, IslandPlacementMode, Preferences};
use rune::{
    Color, Curve, El, Phase, ScrollSpec, Spring, TextEdit, TextStyle, Tx, col, el, row, text,
};

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Mode,
    Placement,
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
    menu: Option<Menu>,
    shortcuts: bool,
    fields: [TextEdit; 4],
    feedback: Option<Feedback>,
    drag_ms: Option<u64>,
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
            menu: None,
            shortcuts: false,
            fields: Default::default(),
            feedback: None,
            drag_ms: None,
        }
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

    pub fn back(&mut self) -> bool {
        if self.menu.take().is_some() {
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
    s.preferences.menu = None;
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
        .h(48.)
        .center_y()
        .border_sides([0., 0., 1., 0.], Color::BLACK.alpha(0.055))
        .child(el().w(16.))
        .child(label(name, 14.))
        .child(el().grow(1.))
        .child(value)
        .child(el().w(16.))
}

fn open_menu<H: DesktopCommandHandler>(
    key: &'static str,
    title: &str,
    width: f32,
    menu: Menu,
) -> El {
    row()
        .key(key)
        .size(width, 32.)
        .hit()
        .label(title)
        .role("button")
        .center_y()
        .radius(8.)
        .fill(Color::srgb(0xF0F4F2))
        .hover_fill(mint())
        .child(el().w(12.))
        .child(label(title, 13.))
        .child(el().grow(1.))
        .child(label("⌄", 16.).color(muted()))
        .child(el().w(12.))
        .on_press(move |s: &mut DesktopAppState<H>, tx: &mut Tx| {
            tx.instant();
            s.preferences.menu = (s.preferences.menu != Some(menu)).then_some(menu);
            if s.preferences.menu.is_some() {
                tx.scroll_into_view("island-options")
            }
        })
}

fn toggle<H: DesktopCommandHandler>(
    key: &'static str,
    title: &'static str,
    enabled: bool,
    field: fn(&mut fb_core::IslandPreferences) -> &mut bool,
) -> El {
    setting(
        title,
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
                el().absolute(if enabled { 22. } else { 2. }, 2.)
                    .size(20., 20.)
                    .radius(10.)
                    .fill(Color::WHITE),
            )
            .on_press(move |s: &mut DesktopAppState<H>, _: &mut Tx| {
                commit(s, |p| *field(&mut p.island) = !enabled);
            }),
    )
}

const METRICS: [(IslandMetric, &str); 5] = [
    (IslandMetric::Cpu, "CPU"),
    (IslandMetric::Gpu, "GPU"),
    (IslandMetric::Memory, "内存"),
    (IslandMetric::Disk, "磁盘"),
    (IslandMetric::Network, "网络"),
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

fn choices<H: DesktopCommandHandler, T: Copy + PartialEq + 'static>(
    key: &str,
    options: &[(T, &'static str)],
    current: T,
    set: fn(&mut Preferences, T),
) -> El {
    let mut menu = row().key("island-options").gap(8.).h(42.).center();
    for (i, &(value, title)) in options.iter().enumerate() {
        menu = menu.child(button::<H>(
            format!("{key}-{i}"),
            title,
            128.,
            value == current,
            move |s, _| {
                commit(s, |p| set(p, value));
            },
        ));
    }
    menu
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

fn preview(ui: &PreferencesUi) -> El {
    thread_local! {
        static WALLPAPER:rune::Pixels = {
            let png=rune::TrayIcon::from_png(include_bytes!("../../../assets/brand/IslandPreview.png")).expect("embedded preview");
            rune::Pixels::from_rgba(png.width,png.height,png.rgba)
        };
    }
    WALLPAPER.with(|pixels| {
        col()
            .key("island-preview")
            .w_full()
            .h(88.)
            .pixels(pixels)
            .clip_rounded(14.)
            .child(el().h(20.))
            .child(
                row()
                    .w_full()
                    .h(46.)
                    .center()
                    .child(preview_capsule(&ui.value.island, &ui.monitor)),
            )
    })
}

fn island<H: DesktopCommandHandler>(ui: &PreferencesUi) -> El {
    let p = &ui.value.island;
    let group = col()
        .w_full()
        .child(preview(ui))
        .child(el().h(10.))
        .child(metrics::<H>(ui))
        .child(el().h(10.));
    let mut options = card().child(setting(
        "展开方式",
        open_menu::<H>(
            "island-mode",
            name(&MODES, &p.interaction_mode),
            150.,
            Menu::Mode,
        ),
    ));
    if ui.menu == Some(Menu::Mode) {
        options = options.child(choices::<H, _>(
            "island-mode",
            &MODES,
            p.interaction_mode,
            |p, v| p.island.interaction_mode = v,
        ));
    }
    options = options
        .child(slider::<H>(ui.drag_ms.unwrap_or(p.hover_delay_ms)))
        .child(toggle::<H>(
            "island-activity",
            "活动提醒",
            p.show_activity,
            |p| &mut p.show_activity,
        ))
        .child(toggle::<H>(
            "island-fullscreen",
            "全屏时隐藏",
            p.hide_in_fullscreen,
            |p| &mut p.hide_in_fullscreen,
        ))
        .child(toggle::<H>(
            "island-reduce",
            "减少动态效果",
            p.reduced_motion,
            |p| &mut p.reduced_motion,
        ))
        .child(setting(
            "多屏位置",
            open_menu::<H>(
                "island-screen",
                name(&SCREENS, &p.placement_mode),
                150.,
                Menu::Placement,
            ),
        ));
    if ui.menu == Some(Menu::Placement) {
        options = options.child(choices::<H, _>(
            "island-screen",
            &SCREENS,
            p.placement_mode,
            |p, v| p.island.placement_mode = v,
        ));
    }
    group.child(options)
}

fn chord(ev: &rune::KeyEvent) -> Option<String> {
    let m = ev.mods;
    if !(m.ctrl || m.cmd || m.alt || m.logo || m.shift) {
        return None;
    }
    let c = match &ev.key {
        rune::Key::Command(c) => *c,
        rune::Key::Text(t) if t.len() == 1 => t.chars().next()?,
        _ => return None,
    };
    if !c.is_ascii_alphanumeric() {
        return None;
    }
    let mut value = String::new();
    for (flag, key) in [
        (m.ctrl || (m.cmd && !m.logo), "Ctrl+"),
        (m.alt, "Alt+"),
        (m.shift, "Shift+"),
        (m.logo, "Meta+"),
    ] {
        if flag {
            value.push_str(key);
        }
    }
    value.push(c);
    Shortcut::parse(&value).ok().map(|key| key.to_string())
}

fn shortcut_icon(action: ShortcutAction) -> El {
    let path = match action {
        ShortcutAction::ToggleIsland => {
            "M6 6 H14 A4 4 0 0 1 14 14 H6 A4 4 0 0 1 6 6 Z M6 9 V11 M9 9 V11"
        }
        ShortcutAction::CaptureRegion => {
            "M2 7 V3 H6 M14 3 H18 V7 M18 13 V17 H14 M6 17 H2 V13 M6 7 H14 V13 H6 Z"
        }
        ShortcutAction::CaptureTranslation => {
            "M2 6 V2 H6 M14 2 H18 V6 M18 14 V18 H14 M6 18 H2 V14 M6 7 H14 M10 7 V14 M8 14 H12"
        }
        ShortcutAction::TranslateSelection => {
            "M2 5 H12 M7 2 V5 M10 5 Q9 12 3 14 M5 8 L10 13 M10 18 L14 8 L18 18 M12 15 H16"
        }
    };
    rune::canvas(
        rune::Shape::new()
            .stroke_svg(path, 1.6, rune::LineCap::Round, accent())
            .view_box(20., 20.),
    )
    .size(18., 18.)
}

fn keycaps(value: &str) -> El {
    let mut keys = row().gap(4.).center_y().absolute(8., 5.).h(28.);
    let narrow = value.split('+').count() >= 5;
    for part in value.split('+') {
        let part = if part == "Meta" { "Win" } else { part };
        keys = keys.child(
            el().h(26.)
                .radius(6.)
                .center()
                .w((part.len() as f32 * 7. + if narrow { 6. } else { 12. }).max(22.))
                .fill(Color::WHITE)
                .border(1., Color::srgb(0xCFDAD5))
                .child(title(part, 12.)),
        );
    }
    keys
}

fn keyboard<H: DesktopCommandHandler>(ui: &PreferencesUi) -> El {
    let mut page = col().w_full().gap(10.).child(
        col()
            .w_full()
            .gap(5.)
            .padding(14.)
            .radius(13.)
            .fill(Color::srgb(0xE0F1E9))
            .child(title("按下组合键来修改", 15.).color(accent()))
            .child(
                label(
                    "点击键位后按下新组合，回车保存，Esc 撤销。也可输入组合键名称。",
                    12.,
                )
                .color(muted())
                .w_full()
                .wrap(),
            ),
    );
    for action in ShortcutAction::ALL {
        let action_name = match action {
            ShortcutAction::ToggleIsland => "打开或收起灵动岛",
            ShortcutAction::CaptureRegion => "区域截图",
            ShortcutAction::CaptureTranslation if ui.translation_enabled => "截图翻译",
            ShortcutAction::CaptureTranslation => "截图提取文字",
            ShortcutAction::TranslateSelection if ui.translation_enabled => "划词翻译",
            ShortcutAction::TranslateSelection => continue,
        };
        let index = action as usize;
        let field = &ui.fields[index];
        let caps = Shortcut::parse(&field.text).ok().filter(|_| !field.focused);
        let input = rune::text_input(&ui.fields[index], TextStyle::new(14., 500.))
            .key(format!("island-shortcut-input-{index}"))
            .label(action_name)
            .single_line()
            .max_len(48)
            .placeholder(
                if ui.current(action).is_some() {
                    "输入新组合"
                } else {
                    "已停用"
                },
                Color::srgb(0x56595C),
            )
            .size(192., 38.)
            .padding(7.)
            .radius(8.)
            .fill(if field.focused {
                Color::WHITE
            } else {
                Color::srgb(0xF0F4F2)
            })
            .border(
                1.,
                if field.focused {
                    green()
                } else {
                    Color::srgb(0xE0E7E3)
                },
            )
            .color(if caps.is_some() {
                Color::TRANSPARENT
            } else {
                ink()
            })
            .on_edit(move |s: &mut DesktopAppState<H>| &mut s.preferences.fields[index])
            .on_input_key(move |s: &mut DesktopAppState<H>, ev, tx| {
                if let Some(value) = chord(ev) {
                    s.preferences.fields[index].replace_text(value);
                    s.preferences.feedback = None;
                    return true;
                }
                if ev.key != rune::Key::Escape {
                    return false;
                }
                s.preferences.refresh_field(action);
                if s.preferences
                    .feedback
                    .as_ref()
                    .is_some_and(|f| f.action == action)
                {
                    s.preferences.feedback = None;
                }
                tx.blur();
                true
            })
            .on_submit(move |s: &mut DesktopAppState<H>, tx| {
                save_binding(s, action);
                if s.preferences
                    .feedback
                    .as_ref()
                    .is_some_and(|f| f.result.is_ok())
                {
                    tx.blur();
                }
            });
        let mut field_box = el().size(192., 38.).child(input);
        if let Some(key) = caps {
            field_box = field_box.child(keycaps(&key.to_string()));
        }
        let changed = field.text != ui.current(action).unwrap_or_default();
        let enabled = ui.current(action).is_some();
        page = page.child(
            card()
                .padding(14.)
                .gap(12.)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(8.)
                        .child(shortcut_icon(action))
                        .child(title(action_name, 15.))
                        .child(el().grow(1.))
                        .child(ui.field_status(action)),
                )
                .child(
                    row()
                        .w_full()
                        .gap(6.)
                        .center_y()
                        .child(field_box)
                        .child(el().grow(1.))
                        .child(button::<H>(
                            format!("island-shortcut-save-{index}"),
                            "保存",
                            54.,
                            changed,
                            move |s, _| save_binding(s, action),
                        ))
                        .child(
                            button::<H>(
                                format!("island-shortcut-disable-{index}"),
                                "停用",
                                54.,
                                false,
                                move |s, _| {
                                    if enabled {
                                        bind(s, action, None)
                                    }
                                },
                            )
                            .opacity(if enabled { 1. } else { 0.4 }),
                        )
                        .child(button::<H>(
                            format!("island-shortcut-default-{index}"),
                            "恢复默认",
                            78.,
                            false,
                            move |s, _| {
                                let v = binding(&mut HotkeyPreferences::default(), action).take();
                                bind(s, action, v)
                            },
                        )),
                ),
        );
    }
    page
}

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
    if s.reduce_island_motion() {
        tx.instant();
    } else {
        tx.color_motion(Spring::from_response(0.12, 1.));
    }
    tx.blur();
    if shortcuts {
        s.preferences.open_shortcuts();
    } else {
        s.preferences.back();
    }
}

fn settings_tabs<H: DesktopCommandHandler>(s: &DesktopAppState<H>) -> El {
    let shortcuts = s.preferences.shortcuts;
    let reduced = s.reduce_island_motion();
    let slide = if reduced {
        Curve::Instant
    } else {
        Curve::Spring(Spring::from_response(0.26, 0.88))
    };
    // Both layers use the same two equal slots. Only the white pill moves.
    let track = || row().w_full().h(40.).padding(4.).gap(4.);
    let slot = || el().w(0.).grow(1.).h(32.).radius(9.);
    let indicator = slot()
        .key("settings-tab-indicator")
        .fill(Color::WHITE)
        .frame_motion(slide);
    let spacer = slot().key("settings-tab-space");
    let (left, right) = if shortcuts {
        (spacer, indicator)
    } else {
        (indicator, spacer)
    };
    let mut buttons = track().absolute(0., 0.);
    for (keys, name, key) in [
        (false, "灵动岛", "island-back"),
        (true, "全局快捷键", "island-hotkeys"),
    ] {
        let selected = keys == shortcuts;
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
                    accent().alpha(0.045)
                })
                .child(title(name, 14.).color(if selected { accent() } else { muted() }))
                .on_press(move |s: &mut DesktopAppState<H>, tx: &mut Tx| {
                    select_tab(s, keys, tx);
                }),
        );
    }
    el().key("settings-tabs")
        .w_full()
        .h(40.)
        .radius(12.)
        .fill(Color::srgb(0xE3EBE7))
        .child(track().child(left).child(right))
        .child(buttons)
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
        if !ui.shortcuts {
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
                island::<H>(ui)
            }),
    );
    col()
        .key("island-settings")
        .w_full()
        .h_full()
        .fill(Color::srgb(0xF4F7F5))
        .child(caption::<H>())
        .child(content)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Handler;
    impl DesktopCommandHandler for Handler {
        fn dispatch(&mut self, _: ShortcutAction) -> String {
            String::new()
        }
        fn poll(&mut self) -> Option<String> {
            None
        }
    }
    type App = DesktopAppState<Handler>;
    fn runtime(height: f32) -> rune::Runtime<App> {
        let mut state = App::new(Handler);
        state.preferences.open = true;
        state.preferences.translation_enabled = false;
        let mut rt = rune::Runtime::new(
            state,
            |app, _| view(app),
            (480., height),
            rune::Env::new(false, 1.),
        );
        rt.frame(0.);
        rt
    }
    fn click(rt: &mut rune::Runtime<App>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        assert!(
            (0.0..480.).contains(&x) && (0.0..640.).contains(&y),
            "clipped {key} at {x},{y}"
        );
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    }
    #[test]
    fn settings_pill_tracks_the_latest_tab_without_moving_buttons() {
        let mut rt = runtime(640.);
        let pill = |rt: &rune::Runtime<App>| rt.presented("settings-tab-indicator").unwrap().0;
        let left = rt.presented("island-back").unwrap().0;
        let right = rt.presented("island-hotkeys").unwrap().0;
        assert_eq!(pill(&rt), left);
        assert_eq!(right[2], left[2]);
        let (x, y) = rt.find("island-hotkeys").unwrap();
        rt.pointer_move(x, y);
        rt.frame(0.1);
        assert_eq!(pill(&rt), left);
        click(&mut rt, "island-hotkeys");
        assert!(rt.find("shortcut-list").is_some());
        rt.frame(0.06);
        let mid = pill(&rt)[0];
        assert!(
            mid > left[0] && mid < right[0],
            "mid {mid}, slots {left:?} {right:?}"
        );
        assert_eq!(rt.presented("island-back").unwrap().0, left);
        assert_eq!(rt.presented("island-hotkeys").unwrap().0, right);
        click(&mut rt, "island-back");
        assert!(pill(&rt)[0] > left[0] && pill(&rt)[0] < right[0]);
        for _ in 0..30 {
            rt.frame(0.016);
        }
        assert_eq!(pill(&rt), left);
        click(&mut rt, "island-hotkeys");
        for _ in 0..30 {
            rt.frame(0.016);
        }
        assert_eq!(pill(&rt), right);
        click(&mut rt, "island-hotkeys");
        assert_eq!(pill(&rt), right);
        rt.update(|s, _| s.preferences.value.island.reduced_motion = true);
        rt.frame(0.016);
        click(&mut rt, "island-back");
        assert_eq!(pill(&rt), left);
        let pixels = rt
            .capture_subtree_pixels("settings-tabs")
            .expect("captured tabs");
        let (width, height) = pixels.size();
        let rgba = pixels.rgba();
        assert_eq!(rgba.len(), width as usize * height as usize * 4);
        let ink = |x: u32, expected: [u8; 3]| {
            let mut count = 0;
            for y in 0..height {
                let offset = ((y * width + x) * 4) as usize;
                let pixel = &rgba[offset..offset + 3];
                if pixel == expected {
                    count += 1;
                }
            }
            count
        };
        let (left_accent, right_muted) = (0..width).fold((0, 0), |(a, m), x| {
            if x < width / 2 {
                (a + ink(x, [0x12, 0x66, 0x4E]), m)
            } else {
                (a, m + ink(x, [0x62, 0x71, 0x6E]))
            }
        });
        assert!(
            left_accent > 20 && right_muted > 20,
            "reduced motion must land label colours immediately: accent {left_accent}, muted {right_muted}"
        );
    }

    #[test]
    fn six_preferences_are_interactive_and_the_preview_follows_the_metric_order() {
        let mut rt = runtime(640.);
        for key in [
            "island-settings-close",
            "island-preview",
            "island-cpu",
            "island-gpu",
            "island-delay",
            "island-hotkeys",
        ] {
            assert!(rt.find(key).is_some(), "missing {key}");
        }
        for key in ["island-metric-3", "island-metric-2", "island-metric-4"] {
            click(&mut rt, key);
        }
        assert_eq!(rt.state.preferences.value.island.primary_metrics.len(), 5);
        for key in [
            "island-cpu",
            "island-gpu",
            "island-disk",
            "island-memory",
            "island-network",
        ] {
            assert!(rt.find(key).is_some(), "missing {key}");
        }
        for key in ["island-metric-0", "island-metric-1", "island-metric-4"] {
            click(&mut rt, key);
        }
        assert!(rt.find("island-cpu").is_none());
        let disk = rt.find("island-disk").unwrap();
        let memory = rt.find("island-memory").unwrap();
        assert!(disk.0 < memory.0);
        for key in [
            "island-mode",
            "island-mode-2",
            "island-activity",
            "island-fullscreen",
            "island-reduce",
            "island-screen",
            "island-screen-2",
        ] {
            click(&mut rt, key);
        }
        let (x, y) = rt.find("island-delay").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        let p = &rt.state.preferences.value.island;
        assert_eq!(
            p.primary_metrics,
            [IslandMetric::Disk, IslandMetric::Memory]
        );
        assert_eq!(p.interaction_mode, IslandMode::LongPress);
        assert_eq!(p.placement_mode, IslandPlacementMode::EveryDisplay);
        assert!(p.reduced_motion && !p.hide_in_fullscreen && !p.show_activity);
        assert_eq!(p.hover_delay_ms, 450);
        click(&mut rt, "island-metric-2");
        click(&mut rt, "island-metric-3");
        assert_eq!(
            rt.state.preferences.value.island.primary_metrics,
            [IslandMetric::Disk]
        );
        assert!(rt.find("island-memory").is_none());
    }
    #[test]
    fn recorded_chord_is_a_draft_until_enter() {
        let mut rt = runtime(640.);
        click(&mut rt, "island-hotkeys");
        click(&mut rt, "island-shortcut-input-1");
        let original = rt.state.preferences.value.hotkeys.clone();
        let mut event = rune::KeyEvent {
            key: rune::Key::Command('q'),
            mods: Default::default(),
        };
        event.mods.ctrl = true;
        event.mods.shift = true;
        rt.key(event);
        rt.frame(0.016);
        assert_eq!(rt.state.preferences.fields[1].text, "Ctrl+Shift+Q");
        assert_eq!(rt.state.preferences.value.hotkeys, original);
        rt.key(rune::KeyEvent {
            key: rune::Key::Enter,
            mods: Default::default(),
        });
        rt.frame(0.016);
        assert_eq!(
            rt.state.preferences.value.hotkeys.capture_region.as_deref(),
            Some("Ctrl+Shift+Q")
        );
    }
    #[test]
    fn escape_discards_only_the_focused_draft_and_blur_never_commits_it() {
        let mut rt = runtime(640.);
        click(&mut rt, "island-hotkeys");
        click(&mut rt, "island-shortcut-input-1");
        let original = rt.state.preferences.value.hotkeys.clone();
        rt.state.preferences.fields[1].text = "Ctrl+Shift+Q".into();
        click(&mut rt, "island-shortcut-input-0");
        assert_eq!(rt.state.preferences.value.hotkeys, original);
        assert_eq!(rt.state.preferences.fields[1].text, "Ctrl+Shift+Q");
        click(&mut rt, "island-shortcut-input-1");
        rt.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: Default::default(),
        });
        rt.frame(0.016);
        assert_eq!(
            rt.state.preferences.fields[1].text,
            original.capture_region.unwrap()
        );
        assert!(!rt.state.preferences.fields[1].focused);
        assert!(rt.state.preferences.shortcuts);
    }

    #[test]
    fn entering_a_chord_updates_the_file_once_and_restores_the_field_on_restart() {
        use fb_core::PreferencesStore;
        struct Local(PreferencesStore);
        impl DesktopCommandHandler for Local {
            fn dispatch(&mut self, _: ShortcutAction) -> String {
                unreachable!()
            }
            fn poll(&mut self) -> Option<String> {
                None
            }
            fn start_preferences(&mut self) -> (Preferences, String) {
                (self.0.load().unwrap().preferences, String::new())
            }
            fn save_preferences(&mut self, value: &Preferences) -> Result<(), String> {
                self.0.save(value).map_err(|e| e.to_string())
            }
        }
        let dir = std::env::temp_dir().join(format!(
            "floatbean-ui-prefs-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("settings.json");
        let start = || {
            let mut app = DesktopAppState::new(Local(PreferencesStore::at(&file)));
            app.preferences.open = true;
            app.preferences.open_shortcuts();
            let mut rt =
                rune::Runtime::new(app, |s, _| view(s), (480., 640.), rune::Env::new(false, 1.));
            rt.frame(0.);
            rt
        };
        let mut rt = start();
        let (x, y) = rt.find("island-shortcut-input-1").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        rt.state.preferences.fields[1].text = "Shift+ctrl+Q".into();
        rt.key(rune::KeyEvent {
            key: rune::Key::Enter,
            mods: Default::default(),
        });
        rt.frame(0.016);
        assert!(rt.find("island-saved-1").is_some());
        assert!(!rt.state.preferences.fields[1].focused);
        assert!(!file.with_extension("bak").exists());
        drop(rt);
        let rt = start();
        assert_eq!(rt.state.preferences.fields[1].text, "Ctrl+Shift+Q");
        assert_eq!(
            rt.state.preferences.value.hotkeys.capture_region.as_deref(),
            Some("Ctrl+Shift+Q")
        );
        drop(rt);
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn a_failed_edit_does_not_replace_startup_warnings_when_returning_to_settings() {
        let mut rt = runtime(640.);
        let startup = "Alt+Shift+A 不可用，请从托盘操作或改绑";
        rt.update(|s, _| s.preferences.notice = startup.into());
        rt.frame(0.016);
        click(&mut rt, "island-conflict");
        rt.state.preferences.fields[1].text = "Alt+Shift+I".into();
        click(&mut rt, "island-shortcut-save-1");
        click(&mut rt, "island-back");
        assert_eq!(rt.state.preferences.notice, startup);
    }

    #[test]
    fn duplicate_keeps_previous_binding_and_disabled_translation_stays_hidden() {
        let mut rt = runtime(640.);
        click(&mut rt, "island-hotkeys");
        assert!(rt.find("island-shortcut-input-3").is_none());
        let old = rt.state.preferences.value.hotkeys.clone();
        rt.state.preferences.fields[1].text = "shift+alt+i".into();
        click(&mut rt, "island-shortcut-save-1");
        assert_eq!(rt.state.preferences.value.hotkeys, old);
        assert!(rt.find("island-error-1").is_some());
        rt.state.preferences.fields[1].text = "shift+ctrl+q".into();
        click(&mut rt, "island-shortcut-save-1");
        assert_eq!(
            rt.state.preferences.value.hotkeys.capture_region.as_deref(),
            Some("Ctrl+Shift+Q")
        );
        click(&mut rt, "island-shortcut-disable-1");
        assert_eq!(rt.state.preferences.value.hotkeys.capture_region, None);
        click(&mut rt, "island-shortcut-default-1");
        assert_eq!(rt.state.preferences.value.hotkeys, old);
        assert!(rt.state.preferences.back());
        assert!(!rt.state.preferences.back());
    }
    #[test]
    fn rejected_system_registration_keeps_the_committed_chord_and_editable_draft() {
        struct Occupied;
        impl DesktopCommandHandler for Occupied {
            fn dispatch(&mut self, _: ShortcutAction) -> String {
                String::new()
            }
            fn poll(&mut self) -> Option<String> {
                None
            }
            fn save_preferences(&mut self, _: &Preferences) -> Result<(), String> {
                Err("该组合已被占用，请换一个".into())
            }
        }
        let mut state = DesktopAppState::new(Occupied);
        state.preferences.open_shortcuts();
        state.preferences.fields[1].text = "Ctrl+Shift+Q".into();
        save_binding(&mut state, ShortcutAction::CaptureRegion);
        assert_eq!(
            state
                .preferences
                .feedback
                .as_ref()
                .unwrap()
                .result
                .as_ref()
                .unwrap_err(),
            "该组合已被占用，请换一个"
        );
        assert_eq!(state.preferences.fields[1].text, "Ctrl+Shift+Q");
        assert_eq!(
            state.preferences.value.hotkeys.capture_region,
            HotkeyPreferences::default().capture_region
        );
    }

    #[test]
    fn desktop_escape_closes_active_menu_then_settings_without_dispatching_a_shortcut() {
        use crate::desktop::{desktop_on_key, desktop_view};
        let mut rt = rune::Runtime::new(
            App::new(Handler),
            desktop_view,
            (480., 640.),
            rune::Env::new(false, 1.),
        );
        rt.frame(0.);
        click(&mut rt, "open-preferences");
        assert!(rt.state.preferences.open);
        click(&mut rt, "island-screen");
        assert!(rt.state.preferences.menu == Some(Menu::Placement));
        let event = rune::KeyEvent {
            key: rune::Key::Escape,
            mods: Default::default(),
        };
        let mut tx = Tx::default();
        assert!(desktop_on_key(&mut rt.state, &event, &mut tx));
        assert!(rt.state.preferences.menu.is_none());
        assert!(rt.state.preferences.open);
        assert!(desktop_on_key(&mut rt.state, &event, &mut tx));
        assert!(!rt.state.preferences.open);
        assert!(!desktop_on_key(&mut rt.state, &event, &mut tx));
    }

    #[test]
    fn compact_window_keeps_close_and_conflict_visible() {
        let mut rt = runtime(320.);
        rt.update(|s, _| s.preferences.notice = "该组合已被占用，请换一个".into());
        rt.frame(0.016);
        for key in ["island-settings-close", "island-notice", "island-conflict"] {
            assert!(rt.find(key).unwrap().1 < 320.);
        }
        click(&mut rt, "island-conflict");
        assert!(rt.find("island-shortcut-input-1").is_some());
    }
}
