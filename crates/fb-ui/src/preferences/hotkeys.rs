//! Shortcut binding tab view and key chord capture for Island preferences.

use super::*;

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

pub(super) fn keyboard<H: DesktopCommandHandler>(ui: &PreferencesUi) -> El {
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
