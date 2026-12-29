//! Island preferences. The same capsule renderer and the latest monitor sample
//! are used for the preview. Only the desktop host can register or save a change.
use crate::island::{logo, preview_capsule};
use crate::{DesktopAppState, DesktopCommandHandler, MonitorView, Shortcut, ShortcutAction};
use fb_core::{HotkeyPreferences, IslandMetric, IslandMode, IslandPlacementMode, Preferences};
use rune::{Color, El, Phase, ScrollSpec, TextEdit, TextStyle, Tx, col, el, row, text};

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Metric(usize),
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

fn set_metric(metrics: &mut Vec<IslandMetric>, index: usize, metric: Option<IslandMetric>) {
    let Some(metric) = metric else {
        metrics.truncate(1);
        return;
    };
    if let Some(pos) = metrics.iter().position(|m| *m == metric) {
        if index < metrics.len() {
            metrics.swap(index, pos);
        }
    } else if index == metrics.len() {
        metrics.push(metric);
    } else {
        metrics[index] = metric;
    }
}

fn ink() -> Color {
    Color::srgb(0x1B1D1E)
}
fn mint() -> Color {
    Color::srgb(0xD7F3DD)
}
fn green() -> Color {
    Color::srgb(0x4ACD7A)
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
        .radius(11.)
        .fill(if selected {
            mint()
        } else {
            Color::BLACK.alpha(0.04)
        })
        .child(label(title, 14.))
        .on_press(move |s: &mut DesktopAppState<H>, tx: &mut Tx| {
            // Keep menu hit targets in sync with the newly inserted row.
            tx.instant();
            f(s, tx);
        })
}

fn setting(name: &'static str, value: El) -> El {
    row()
        .w_full()
        .h(54.)
        .center_y()
        .border_sides([0., 0., 1., 0.], Color::BLACK.alpha(0.095))
        .child(el().w(8.))
        .child(label(name, 16.))
        .child(el().grow(1.))
        .child(value)
        .child(el().w(6.))
}

fn open_menu<H: DesktopCommandHandler>(
    key: &'static str,
    title: &str,
    width: f32,
    menu: Menu,
) -> El {
    let metric = matches!(menu, Menu::Metric(_));
    let mut control = row()
        .key(key)
        .size(width, 32.)
        .hit()
        .label(title)
        .center_y();
    if metric {
        control = control.fill(mint()).radius(11.).child(el().w(15.));
    } else {
        control = control.child(el().grow(1.));
    }
    control
        .child(label(title, 15.))
        .child(if metric { el().grow(1.) } else { el().w(10.) })
        .child(label("﹀", 14.))
        .child(el().w(if metric { 12. } else { 5. }))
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
    let mut fields = row().gap(8.).center_y();
    for (i, key) in ["island-first", "island-second"].into_iter().enumerate() {
        let title = values.get(i).map_or("无", |m| name(&METRICS, m));
        fields = fields.child(open_menu::<H>(key, title, 92., Menu::Metric(i)));
    }
    let mut group = col().w_full().child(setting("常驻指标", fields));
    if let Some(Menu::Metric(index)) = ui.menu {
        let mut menu = row().key("island-options").gap(5.).h(42.).center();
        for (i, &(metric, title)) in METRICS.iter().enumerate() {
            if values.len() == 1 && index == 1 && metric == values[0] {
                continue;
            }
            menu = menu.child(button::<H>(
                format!("island-metric-{i}"),
                title,
                64.,
                values.get(index) == Some(&metric),
                move |s, _| {
                    commit(s, |p| {
                        set_metric(&mut p.island.primary_metrics, index, Some(metric))
                    });
                },
            ));
        }
        if index == 1 {
            menu = menu.child(button::<H>(
                "island-single",
                "无",
                64.,
                values.len() == 1,
                move |s, _| {
                    commit(s, |p| set_metric(&mut p.island.primary_metrics, 1, None));
                },
            ));
        }
        group = group.child(menu);
    }
    group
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
        "悬停延迟",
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
            .h(92.)
            .pixels(pixels)
            .clip_rounded(14.)
            .child(el().h(12.))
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
    let mut group = col()
        .w_full()
        .child(preview(ui))
        .child(el().h(7.))
        .child(metrics::<H>(ui))
        .child(setting(
            "展开方式",
            open_menu::<H>(
                "island-mode",
                name(&MODES, &p.interaction_mode),
                150.,
                Menu::Mode,
            ),
        ));
    if ui.menu == Some(Menu::Mode) {
        group = group.child(choices::<H, _>(
            "island-mode",
            &MODES,
            p.interaction_mode,
            |p, v| p.island.interaction_mode = v,
        ));
    }
    group = group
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
        group = group.child(choices::<H, _>(
            "island-screen",
            &SCREENS,
            p.placement_mode,
            |p, v| p.island.placement_mode = v,
        ));
    }
    group.child(setting(
        "全局快捷键",
        button::<H>(
            "island-hotkeys",
            "设置快捷键　›",
            150.,
            false,
            |s, _| s.preferences.open_shortcuts(),
        ),
    ))
}

fn keyboard<H: DesktopCommandHandler>(ui: &PreferencesUi) -> El {
    let mut page = col()
        .w_full()
        .gap(10.)
        .child(label(
            "输入组合键名称，如 Ctrl+Shift+Q，按回车或点保存。",
            14.,
        ))
        .child(label("Esc 撤销当前输入。注册失败时保留原键。", 14.).color(Color::srgb(0x575C60)));
    for action in ShortcutAction::ALL {
        let title = match action {
            ShortcutAction::ToggleIsland => "打开或收起灵动岛",
            ShortcutAction::CaptureRegion => "区域截图",
            ShortcutAction::CaptureTranslation if ui.translation_enabled => "截图翻译",
            ShortcutAction::CaptureTranslation => "截图提取文字",
            ShortcutAction::TranslateSelection if ui.translation_enabled => "划词翻译",
            ShortcutAction::TranslateSelection => continue,
        };
        let index = action as usize;
        page = page.child(
            col()
                .gap(6.)
                .w_full()
                .h(89.)
                .child(
                    row()
                        .center_y()
                        .gap(12.)
                        .child(label(title, 15.))
                        .child(ui.field_status(action)),
                )
                .child(
                    row()
                        .gap(7.)
                        .center_y()
                        .child(
                            rune::text_input(&ui.fields[index], TextStyle::new(14., 500.))
                                .key(format!("island-shortcut-input-{index}"))
                                .label(title)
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
                                .size(190., 36.)
                                .padding(7.)
                                .radius(8.)
                                .fill(Color::WHITE)
                                .color(ink())
                                .on_edit(move |s: &mut DesktopAppState<H>| {
                                    &mut s.preferences.fields[index]
                                })
                                .on_input_key(move |s: &mut DesktopAppState<H>, ev, tx| {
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
                                }),
                        )
                        .child(button::<H>(
                            format!("island-shortcut-save-{index}"),
                            "保存",
                            62.,
                            true,
                            move |s, _| save_binding(s, action),
                        ))
                        .child(button::<H>(
                            format!("island-shortcut-disable-{index}"),
                            "停用",
                            62.,
                            false,
                            move |s, _| bind(s, action, None),
                        ))
                        .child(button::<H>(
                            format!("island-shortcut-default-{index}"),
                            "恢复默认",
                            86.,
                            false,
                            move |s, _| {
                                let v = binding(&mut HotkeyPreferences::default(), action).take();
                                bind(s, action, v)
                            },
                        )),
                ),
        );
    }
    page.child(button::<H>(
        "island-back",
        "返回灵动岛设置",
        160.,
        true,
        |s, _| {
            s.preferences.back();
        },
    ))
}

pub(crate) fn view<H: DesktopCommandHandler>(s: &DesktopAppState<H>) -> El {
    let ui = &s.preferences;
    let mut header = row()
        .w_full()
        .h(46.)
        .center_y()
        .gap(10.)
        .child(logo(34.))
        .child(
            text(if ui.shortcuts {
                "全局快捷键"
            } else {
                "灵动岛设置"
            })
            .font(TextStyle::new(21., 700.))
            .color(ink()),
        )
        .child(el().grow(1.));
    if !ui.notice.is_empty() && !ui.shortcuts {
        header = header.child(button::<H>(
            "island-conflict",
            "设置快捷键",
            104.,
            true,
            |s, _| s.preferences.open_shortcuts(),
        ));
    }
    header = header.child(
        el().key("island-settings-close")
            .label("关闭设置")
            .size(36., 36.)
            .hit()
            .center()
            .child(label("×", 24.))
            .on_press(|s: &mut DesktopAppState<H>, _: &mut Tx| {
                while s.preferences.back() {}
                s.close_preferences();
            }),
    );
    let mut panel = col()
        .key("island-settings")
        .w_full()
        .h_full()
        .padding(18.)
        .gap(8.)
        .fill(Color::srgb(0xF2F1EF))
        .radius(22.)
        .child(header);
    if !ui.notice.is_empty() {
        panel = panel.child(
            label(&ui.notice, 14.)
                .key("island-notice")
                .color(Color::srgb(0xAB341D))
                .w_full()
                .wrap(),
        );
    }
    panel.child(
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
    )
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
        for key in [
            "island-first",
            "island-metric-3",
            "island-second",
            "island-metric-2",
        ] {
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
        click(&mut rt, "island-second");
        click(&mut rt, "island-single");
        assert_eq!(
            rt.state.preferences.value.island.primary_metrics,
            [IslandMetric::Disk]
        );
        assert!(rt.find("island-memory").is_none());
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
