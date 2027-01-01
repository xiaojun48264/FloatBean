//! Shortcut binding tab view and key chord capture for Island preferences.

use super::*;
use rune::{Key, KeyEvent, Mods, PhysicalInput};

fn modifier_prefix(m: Mods) -> String {
    let mut value = String::new();
    for (flag, key) in [
        (m.alt, "Alt+"),
        (m.ctrl || (m.cmd && !m.logo), "Ctrl+"),
        (m.shift, "Shift+"),
        (m.logo, "Meta+"),
    ] {
        if flag {
            value.push_str(key);
        }
    }
    value
}

fn chord(ev: &KeyEvent, tx: &Tx) -> Option<Shortcut> {
    let typed = match &ev.key {
        Key::Command(c) => *c,
        Key::Text(t) if t.chars().count() == 1 => t.chars().next()?,
        _ => return None,
    };
    // Shift can turn the digit in Ctrl+Shift+7 into '&' in the logical event.
    let mut value = modifier_prefix(ev.mods);
    value.push(
        tx.key_base()
            .filter(char::is_ascii_alphanumeric)
            .unwrap_or(typed),
    );
    Shortcut::parse(&value).ok()
}

impl PreferencesUi {
    pub(super) fn is_recording(&self, action: ShortcutAction) -> bool {
        self.recording.as_ref().is_some_and(|r| r.action == action)
    }

    fn listen(&mut self, action: ShortcutAction, tx: &mut Tx) {
        self.recording = Some(Recording {
            action,
            held: Mods::NONE,
        });
        tx.focus(format!("island-shortcut-input-{}", action as usize), false);
    }

    fn cancel_recording(&mut self, action: ShortcutAction, tx: &mut Tx) {
        self.recording = None;
        self.fields[action as usize] = ShortcutField::default();
        tx.blur();
    }

    fn record(&mut self, action: ShortcutAction, key: Shortcut) {
        self.fields[action as usize] = ShortcutField {
            draft: Some(key),
            feedback: None,
        };
    }

    // Windows sends our registered chords to the hotkey queue instead of the
    // focused control. Preview the binding without running its normal action.
    pub(crate) fn record_registered(&mut self, source: ShortcutAction) -> bool {
        let Some(recording) = &self.recording else {
            return false;
        };
        if let Some(key) = self.current(source).and_then(|s| Shortcut::parse(s).ok()) {
            self.record(recording.action, key);
        }
        true
    }
}

fn save_binding<H: DesktopCommandHandler>(
    s: &mut DesktopAppState<H>,
    action: ShortcutAction,
    tx: &mut Tx,
) {
    let Some(key) = s.preferences.fields[action as usize].draft else {
        return;
    };
    if bind(s, action, Some(key.to_string())) {
        s.preferences.recording = None;
        tx.blur();
    } else {
        s.preferences.listen(action, tx);
    }
}

fn recorder_key<H: DesktopCommandHandler>(
    s: &mut DesktopAppState<H>,
    action: ShortcutAction,
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if !s.preferences.is_recording(action) || tx.key_fallback().is_some() || ev.key == Key::Tab {
        return false;
    }
    if tx.key_repeat() {
        return true;
    }
    match ev.key {
        Key::Escape => s.preferences.cancel_recording(action, tx),
        Key::Enter if ev.mods.is_empty() => save_binding(s, action, tx),
        Key::Modifier { .. } => {}
        _ => {
            if let Some(key) = chord(ev, tx) {
                s.preferences.record(action, key);
            } else {
                // Enter must never commit a previous attempt after an invalid key.
                s.preferences.fields[action as usize] = ShortcutField {
                    draft: None,
                    feedback: Some(Err("请按住修饰键，再按字母或数字".into())),
                };
            }
        }
    }
    tx.instant();
    true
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
    let mut keys = row().gap(3.).center_y().h(28.);
    let narrow = value.split('+').count() >= 5;
    for part in value.split('+') {
        let part = if part == "Meta" { "Win" } else { part };
        keys = keys.child(
            el().h(26.)
                .radius(6.)
                .center()
                .w((part.len() as f32 * 7. + if narrow { 5. } else { 12. }).max(22.))
                .fill(Color::WHITE)
                .border(1., Color::srgb(0xCFDAD5))
                .child(title(part, 12.)),
        );
    }
    keys
}

fn recorder<H: DesktopCommandHandler>(
    ui: &PreferencesUi,
    action: ShortcutAction,
    name: &str,
) -> El {
    let index = action as usize;
    let recording = ui.recording.as_ref().filter(|r| r.action == action);
    let active = recording.is_some();
    let draft = ui.fields[index].draft;
    let (preview, description) = if let Some(r) = recording
        && draft.is_none()
    {
        if r.held.is_empty() {
            (
                label("请按下组合键…", 14.).color(accent()),
                "等待按键".to_owned(),
            )
        } else {
            let keys = format!("{}…", modifier_prefix(r.held));
            (
                keycaps(&keys).key(format!("island-shortcut-held-{index}")),
                keys,
            )
        }
    } else if let Some(key) =
        draft.or_else(|| ui.current(action).and_then(|s| Shortcut::parse(s).ok()))
    {
        let keys = key.to_string();
        (keycaps(&keys), keys)
    } else {
        (label("已停用", 14.).color(muted()), "已停用".to_owned())
    };
    let command = if active { "取消" } else { "录制" };
    row()
        .key(format!("island-shortcut-input-{index}"))
        .role("button")
        .label(format!(
            "{name}，{}，{command}",
            description.replace("Meta", "Win")
        ))
        .hit()
        .focusable(true)
        .press_on_return()
        .focus_ring(2., 2., green())
        .h(38.)
        .w(0.)
        .grow(1.)
        .center_y()
        .radius(8.)
        .fill(if active {
            mint()
        } else {
            Color::srgb(0xF0F4F2)
        })
        .hover_fill(mint())
        .border(
            1.,
            if active {
                green()
            } else {
                Color::srgb(0xE0E7E3)
            },
        )
        .child(el().w(8.))
        .child(preview)
        .child(el().grow(1.))
        .child(
            title(command, 13.)
                .color(accent())
                .key(format!("island-shortcut-record-{index}")),
        )
        .child(el().w(10.))
        .on_press(move |s: &mut DesktopAppState<H>, tx: &mut Tx| {
            if s.preferences.is_recording(action) {
                s.preferences.cancel_recording(action, tx);
            } else {
                s.preferences.fields[index].feedback = None;
                s.preferences.listen(action, tx);
            }
            tx.instant();
        })
        .on_focus_lost(move |s: &mut DesktopAppState<H>, _| {
            if s.preferences.is_recording(action) {
                s.preferences.recording = None;
                if s.preferences.fields[index].draft.is_none() {
                    s.preferences.fields[index].feedback = None;
                }
            }
        })
        .on_physical_input(move |s: &mut DesktopAppState<H>, event, _| {
            if let PhysicalInput::Modifiers(mods) = event
                && let Some(r) = &mut s.preferences.recording
                && r.action == action
            {
                r.held = *mods;
                if !mods.is_empty() && s.preferences.fields[index].draft.is_none() {
                    s.preferences.fields[index].feedback = None;
                }
                return true;
            }
            false
        })
        .on_key(move |s, ev, tx| recorder_key::<H>(s, action, ev, tx))
}

pub(super) fn keyboard<H: DesktopCommandHandler>(ui: &PreferencesUi) -> El {
    let mut page = col().w_full().gap(10.).child(
        col()
            .w_full()
            .gap(5.)
            .padding(14.)
            .radius(13.)
            .fill(Color::srgb(0xE0F1E9))
            .child(
                row()
                    .w_full()
                    .center_y()
                    .child(title("录制快捷键", 15.).color(accent()))
                    .child(el().grow(1.))
                    .child(label("回车保存 · Esc 取消", 12.).color(accent())),
            )
            .child(
                label(
                    "点击「录制」，按住 Ctrl、Alt、Shift 或 Win，再按一个字母或数字。",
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
        let recorded = ui.fields[index].draft.is_some();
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
                        .child(recorder::<H>(ui, action, action_name))
                        .child(
                            button::<H>(
                                format!("island-shortcut-save-{index}"),
                                "保存",
                                54.,
                                recorded,
                                move |s, tx| save_binding(s, action, tx),
                            )
                            .disabled(!recorded)
                            .opacity(if recorded { 1. } else { 0.4 }),
                        )
                        .child(
                            button::<H>(
                                format!("island-shortcut-disable-{index}"),
                                "停用",
                                54.,
                                false,
                                move |s, _| {
                                    if enabled {
                                        bind(s, action, None);
                                    }
                                },
                            )
                            .disabled(!enabled)
                            .opacity(if enabled { 1. } else { 0.4 }),
                        )
                        .child(button::<H>(
                            format!("island-shortcut-default-{index}"),
                            "恢复默认",
                            78.,
                            false,
                            move |s, _| {
                                let v = binding(&mut HotkeyPreferences::default(), action).take();
                                bind(s, action, v);
                            },
                        )),
                ),
        );
    }
    page
}
