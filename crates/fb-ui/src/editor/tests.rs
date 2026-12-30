//! Editor keyboard navigation and shortcut unit tests.

use super::*;
fn key(s: &mut EditorSnapshot, key: Key, shift: bool) {
    let event = KeyEvent {
        key,
        mods: rune::Mods {
            shift,
            ..Default::default()
        },
    };
    assert!(editor_key(s, &event, &mut Tx::default()));
}
#[test]
fn translated_portrait_is_centered_and_keeps_actions_inside_editor() {
    let mut s = EditorSnapshot::new(240, 640, Revision::new(1));
    s.set_screenshot_available(true);
    s.set_original(Revision::new(1), "Retry.");
    s.set_translation("请重试。".repeat(80));
    s.can_translate = true;
    s.chart_available = [true; 5];
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 2.),
    );
    rt.frame(0.);
    let bounds = |key: &str| rt.presented(key).unwrap().0;
    let [x, y, w, h] = bounds("editor-pixel-grid");
    let [cx, cy, cw, _] = bounds("screenshot-translation-card");
    assert!((x + w / 2. - cx - cw / 2.).abs() < 1.);
    assert!(y + h <= cy);
    let close = bounds("editor-close-language");
    let copy = bounds("copy-language");
    assert!(((close[0] + close[2]) - (copy[0] + copy[2])).abs() < 1.5);
    let [_, top, _, height] = bounds("editor-copy");
    assert!(top + height <= 680.);
}

#[test]
fn screenshot_result_exposes_direct_actions_only_for_valid_pixels() {
    let mut s = EditorSnapshot::new(1920, 1080, Revision::new(1));
    s.set_screenshot_available(true);
    s.set_original(Revision::new(1), "Retry.");
    s.set_translation("请重试。");
    s.can_translate = true;
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    for key in [
        "editor-card",
        "editor-pin",
        "copy-language",
        "editor-close-language",
        "attach-language",
    ] {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        assert!(x < 900. && y < 680.);
    }
    let (x, y) = rt.find("editor-pin").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(rt.state.take_commands(), [EditorCommand::PinTranslation]);
    rt.state.queue(EditorCommand::Undo);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.032);
    assert_eq!(rt.state.take_commands(), [EditorCommand::Undo]);
}

#[test]
fn correction_field_owns_enter_and_delete_and_escape_only_closes_the_result() {
    let mut s = EditorSnapshot::new(10, 10, Revision::new(1));
    s.set_screenshot_available(true);
    s.set_original(Revision::new(1), "原文");
    s.correction.focused = true;
    for key in [Key::Enter, Key::Delete, Key::Command('s')] {
        assert!(!editor_key(
            &mut s,
            &KeyEvent {
                key,
                mods: Default::default()
            },
            &mut Tx::default()
        ));
    }
    key(&mut s, Key::Escape, false);
    assert_eq!(s.take_commands(), [EditorCommand::CloseLanguage]);
}
#[test]
fn keyboard_shortcuts_and_sticker_limit_do_not_conflict() {
    let mut s = EditorSnapshot::new(20, 20, Revision::new(1));
    s.set_screenshot_available(true);
    key(&mut s, Key::Command('z'), false);
    key(&mut s, Key::Command('y'), false);
    assert_eq!(
        s.take_commands(),
        [EditorCommand::Undo, EditorCommand::Redo]
    );
    s.sticker_choices = vec![1, 3, 4, 7, 9];
    key(&mut s, Key::Enter, false);
    assert!(s.take_commands().is_empty());
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (900.0, 680.0),
        rune::Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let (x, y) = rt.find("sticker-close-7").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(rt.state.take_commands(), [EditorCommand::CloseSticker(7)]);
}

#[test]
fn keyboard_selection_never_copies_the_frozen_screen() {
    let mut s = EditorSnapshot::new(100, 50, Revision::new(2));
    s.selecting = true;
    s.set_screenshot_available(true);
    key(&mut s, Key::Enter, false);
    key(&mut s, Key::Right, false);
    key(&mut s, Key::Text(" ".into()), false);
    key(&mut s, Key::Right, true);
    key(&mut s, Key::Down, true);
    key(&mut s, Key::Text(" ".into()), false);
    assert!(s.take_commands().is_empty());
    key(&mut s, Key::Enter, false);
    assert_eq!(
        s.take_commands(),
        [EditorCommand::Select(RectPx::new(1, 0, 10, 10))]
    );
}
#[test]
fn enter_commits_a_text_draft_once_and_escape_only_discards_the_draft() {
    let mut s = EditorSnapshot::new(100, 50, Revision::new(2));
    s.set_screenshot_available(true);
    let rect = RectPx::new(1, 2, 12, 14);
    let host = s.clone();
    s.start_text(rect, &mut Tx::default());
    assert!(host.has_draft());
    s.draft.text = "文字".into();
    key(&mut s, Key::Enter, false);
    assert_eq!(
        s.take_commands(),
        [EditorCommand::AddText {
            rect,
            text: "文字".into()
        }]
    );
    s.start_text(rect, &mut Tx::default());
    key(&mut s, Key::Escape, false);
    assert!(!host.has_draft());
    assert!(s.take_commands().is_empty());
    key(&mut s, Key::Enter, false);
    assert_eq!(s.take_commands(), [EditorCommand::CopyPng]);
}

#[test]
fn ocr_only_card_and_stale_notice_fit_within_editor_at_double_scale() {
    let mut s = EditorSnapshot::new(640, 240, Revision::new(3));
    s.set_screenshot_available(true);
    s.can_translate = false;
    s.set_original(Revision::new(3), "Please check network.");
    s.chart_available = [true; 5];
    let mut rt = rune::Runtime::new(
        s,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 2.),
    );
    rt.frame(0.);
    for key in [
        "screenshot-ocr-card",
        "editor-original",
        "attach-language",
        "copy-language",
        "editor-close-language",
        "editor-copy",
    ] {
        let [x, y, w, h] = rt.presented(key).unwrap().0;
        assert!(
            x >= 0. && y >= 0. && x + w <= 900. && y + h <= 680.,
            "{key}"
        );
    }

    let mut stale = EditorSnapshot::new(640, 240, Revision::new(4));
    stale.set_screenshot_available(true);
    stale.mark_stale(Revision::new(4));
    let mut rt = rune::Runtime::new(
        stale,
        editor_overlay_view,
        (900., 680.),
        rune::Env::new(false, 2.),
    );
    rt.frame(0.);
    let [_, y, _, h] = rt.presented("editor-stale-reextract").unwrap().0;
    assert!(y + h <= 680.);
}
