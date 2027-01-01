use super::*;
use rune::{Key, Mods};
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
fn click<H: DesktopCommandHandler>(rt: &mut rune::Runtime<DesktopAppState<H>>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    assert!(
        (0.0..480.).contains(&x) && (0.0..640.).contains(&y),
        "clipped {key} at {x},{y}"
    );
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
}

fn press<H: DesktopCommandHandler>(
    rt: &mut rune::Runtime<DesktopAppState<H>>,
    mods: rune::Mods,
    key: rune::Key,
) {
    rt.key(rune::KeyEvent { key, mods });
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

fn update_release(notes: String) -> fb_core::UpdateRelease {
    fb_core::UpdateRelease {
        version: "0.2.0".into(),
        notes,
        setup_name: "floatbean-0.2.0-windows-x64-setup.exe".into(),
        setup_url: "https://github.com/xiaojun48264/FloatBean/releases/download/v0.2.0/floatbean-0.2.0-windows-x64-setup.exe".into(),
        setup_size: 24_500_000,
        checksums_url: "https://github.com/xiaojun48264/FloatBean/releases/download/v0.2.0/SHA256SUMS.txt".into(),
    }
}

#[test]
fn update_notes_wrap_inside_the_padded_card_and_push_down_the_actions() {
    let mut rt = runtime(1800.);
    for notes in [
        "优化截图时设置窗口的显示效果".repeat(10),
        format!("https://example.com/{}", "W".repeat(160)),
    ] {
        rt.update(|s, tx| {
            tx.instant();
            s.preferences.update = fb_core::UpdateStatus::Available {
                release: update_release(notes),
            };
        });
        rt.frame(0.016);
        let [bx, by, bw, bh] = rt.presented("update-notes-box").unwrap().0;
        let [x, y, w, h] = rt.presented("update-notes").unwrap().0;
        assert!(
            bx + bw <= 480. && x >= bx + 10. && x + w <= bx + bw - 10.,
            "notes {x}+{w} outside box {bx}+{bw}"
        );
        assert!(
            h > 40. && y + h <= by + bh - 10.,
            "notes height {h}, box height {bh}"
        );
        assert!(rt.presented("update-download").unwrap().0[1] >= by + bh);
    }
}

#[test]
fn update_card_exposes_auto_check_toggle_scrolls_into_view_and_guards_install_exit() {
    let mut rt = runtime(1200.);
    assert!(rt.state.preferences.value.general.auto_check_updates);
    assert!(rt.find("update-card").is_some());
    assert!(rt.find("update-check").is_some());
    let (tx, ty) = rt.find("update-auto-check").expect("update-auto-check");
    assert!((0.0..480.).contains(&tx) && (0.0..1200.).contains(&ty));
    rt.pointer_down(tx, ty);
    rt.pointer_up(tx, ty);
    rt.frame(0.016);
    assert!(!rt.state.preferences.value.general.auto_check_updates);

    let release = update_release("- 优化灵动岛弹簧动效".into());
    rt.update(|s, _| {
        s.preferences.update = fb_core::UpdateStatus::Available {
            release: release.clone(),
        };
    });
    rt.frame(0.016);
    assert!(rt.find("update-download").is_some());

    rt.update(|s, _| {
        s.preferences.update = fb_core::UpdateStatus::Downloading {
            release: release.clone(),
            downloaded_bytes: 12_250_000,
            total_bytes: 24_500_000,
        };
    });
    rt.frame(0.016);
    assert!(rt.find("update-cancel").is_some());

    rt.update(|s, _| {
        s.preferences.update = fb_core::UpdateStatus::ReadyToInstall {
            release: release.clone(),
            installer_path: std::path::PathBuf::from(
                "C:\\Temp\\floatbean-0.2.0-windows-x64-setup.exe",
            ),
            sha256: "a".repeat(64),
        };
    });
    rt.frame(0.016);
    assert!(rt.find("update-install").is_some());

    // Tray "检查更新" at default 660 px window height scrolls the update card into view.
    let mut tray_rt = runtime(660.);
    tray_rt.update(|s, tx| {
        s.preferences.open_shortcuts();
        s.open_update_check(tx);
        s.preferences.update = fb_core::UpdateStatus::Checking;
    });
    for _ in 0..3 {
        tray_rt.frame(0.016);
    }
    let (_, status_y) = tray_rt
        .find("update-status-checking")
        .expect("checking status should be visible after tray check-update");
    assert!(
        (0.0..660.0).contains(&status_y),
        "update card status must scroll into default 660px viewport: y={status_y}"
    );
}

#[test]
fn update_install_confirms_unsaved_editor_and_locked_session_still_exits_after_spawn() {
    use crate::desktop::DesktopConfirm;
    struct GuardHandler {
        actions: Vec<fb_core::UpdateAction>,
        exit_requested: bool,
    }
    impl DesktopCommandHandler for GuardHandler {
        fn dispatch(&mut self, _: ShortcutAction) -> String {
            String::new()
        }
        fn poll(&mut self) -> Option<String> {
            None
        }
        fn dispatch_update(&mut self, action: fb_core::UpdateAction) {
            self.actions.push(action);
        }
        fn take_update_exit_requested(&mut self) -> bool {
            std::mem::take(&mut self.exit_requested)
        }
    }

    let mut state = DesktopAppState::new(GuardHandler {
        actions: Vec::new(),
        exit_requested: false,
    });
    // Opening update check while locked must not dispatch a network check.
    let mut tx = Tx::default();
    state.set_locked_for_test(true);
    state.open_update_check(&mut tx);
    assert!(state.handler_for_test().actions.is_empty());

    // Even if the session locks after the installer spawns, drain_commands must still exit.
    state.handler_mut_for_test().exit_requested = true;
    assert!(state.drain_commands_for_test());
    assert!(state.take_quit_requested());

    // Confirming InstallUpdate dispatches UpdateAction::Install only upon acceptance.
    state.set_locked_for_test(false);
    state.confirm = Some(DesktopConfirm::InstallUpdate {
        unsaved_editor: true,
        stickers: 1,
    });
    state.dismiss_confirm();
    assert!(state.handler_for_test().actions.is_empty());

    state.confirm = Some(DesktopConfirm::InstallUpdate {
        unsaved_editor: false,
        stickers: 2,
    });
    state.accept_confirm(&mut tx);
    assert_eq!(
        state.handler_for_test().actions,
        vec![fb_core::UpdateAction::Install]
    );

    // Tray "检查更新" preserves an already-verified ReadyToInstall state instead of re-checking.
    let before_count = state.handler_for_test().actions.len();
    state.preferences.update = fb_core::UpdateStatus::ReadyToInstall {
        release: fb_core::UpdateRelease {
            version: "0.2.0".into(),
            notes: String::new(),
            setup_name: "floatbean-0.2.0-windows-x64-setup.exe".into(),
            setup_url: "https://github.com/xiaojun48264/FloatBean/releases/download/v0.2.0/floatbean-0.2.0-windows-x64-setup.exe".into(),
            setup_size: 100,
            checksums_url: "https://github.com/xiaojun48264/FloatBean/releases/download/v0.2.0/SHA256SUMS.txt".into(),
        },
        installer_path: std::path::PathBuf::from("C:\\Temp\\setup.exe"),
        sha256: "a".repeat(64),
    };
    state.open_update_check(&mut tx);
    assert_eq!(state.handler_for_test().actions.len(), before_count);
}

#[test]
fn settings_toggle_thumb_springs_smoothly_and_snaps_under_reduced_motion() {
    let mut rt = runtime(640.);
    let thumb_x = |rt: &rune::Runtime<App>| rt.presented("island-activity-thumb").unwrap().0[0];
    let on_x = thumb_x(&rt);
    click(&mut rt, "island-activity");
    rt.frame(0.04);
    let mid_x = thumb_x(&rt);
    assert!(
        mid_x < on_x && mid_x > on_x - 20.,
        "expected mid-flight thumb slide, got on_x={on_x}, mid_x={mid_x}"
    );
    for _ in 0..30 {
        rt.frame(0.016);
    }
    let off_x = thumb_x(&rt);
    assert!((off_x - (on_x - 20.)).abs() < 0.1);

    rt.update(|s, _| s.preferences.value.island.reduced_motion = true);
    rt.frame(0.016);
    click(&mut rt, "island-activity");
    assert!((thumb_x(&rt) - on_x).abs() < 0.1);
}

#[test]
fn style_select_popover_animates_preview_without_reflow_and_dismisses_outside() {
    let mut rt = runtime(640.);
    let preview_offset = |rt: &rune::Runtime<App>| {
        rt.presented("island-preview-capsule").unwrap().0[1]
            - rt.presented("island-preview").unwrap().0[1]
    };
    let mode_rect_before = rt.presented("island-mode").unwrap().0;
    assert!((preview_offset(&rt) - crate::island_top_margin(IslandStyle::DockedNotch)).abs() < 0.1);
    assert!(rt.find("select-popover").is_none());

    // Opening the Select popover floats above the layout without pushing rows below.
    click(&mut rt, "island-style");
    assert!(rt.find("select-popover").is_some());
    assert!(rt.find("select-backdrop").is_some());
    assert_eq!(rt.presented("island-mode").unwrap().0, mode_rect_before);

    click(&mut rt, "island-style-1");
    assert_eq!(
        rt.state.preferences.value.island.style,
        IslandStyle::FloatingPill
    );
    assert!(rt.find("select-popover").is_none());
    rt.frame(0.04);
    let mid_y = preview_offset(&rt);
    assert!(
        mid_y > crate::island_top_margin(IslandStyle::DockedNotch)
            && mid_y < crate::island_top_margin(IslandStyle::FloatingPill),
        "expected mid-flight preview capsule slide, got mid_y={mid_y}"
    );
    for _ in 0..30 {
        rt.frame(0.016);
    }
    assert!(
        (preview_offset(&rt) - crate::island_top_margin(IslandStyle::FloatingPill)).abs() < 0.1
    );

    // Clicking outside on the backdrop closes the popover without mutating the value.
    click(&mut rt, "island-style");
    assert!(rt.find("select-popover").is_some());
    rt.pointer_down(20., 20.);
    rt.pointer_up(20., 20.);
    rt.frame(0.016);
    assert!(rt.find("select-popover").is_none());
    assert_eq!(
        rt.state.preferences.value.island.style,
        IslandStyle::FloatingPill
    );

    // Reduced motion snaps the preview immediately when switching back via Select.
    rt.update(|s, _| s.preferences.value.island.reduced_motion = true);
    rt.frame(0.016);
    click(&mut rt, "island-style");
    click(&mut rt, "island-style-0");
    assert_eq!(
        rt.state.preferences.value.island.style,
        IslandStyle::DockedNotch
    );
    assert!((preview_offset(&rt) - crate::island_top_margin(IslandStyle::DockedNotch)).abs() < 0.1);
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
        "island-style",
        "island-style-1",
        "island-mode",
        "island-mode-2",
        "island-activity",
        "island-fullscreen",
        "island-hide-capture",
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
    assert_eq!(p.style, IslandStyle::FloatingPill);
    assert_eq!(p.interaction_mode, IslandMode::LongPress);
    assert_eq!(p.placement_mode, IslandPlacementMode::EveryDisplay);
    assert!(p.reduced_motion && !p.hide_in_fullscreen && p.hide_during_capture && !p.show_activity);
    assert_eq!(p.hover_delay_ms, 450);
    click(&mut rt, "island-style");
    click(&mut rt, "island-style-0");
    assert_eq!(
        rt.state.preferences.value.island.style,
        IslandStyle::DockedNotch
    );
    click(&mut rt, "island-metric-2");
    click(&mut rt, "island-metric-3");
    assert_eq!(
        rt.state.preferences.value.island.primary_metrics,
        [IslandMetric::Disk]
    );
    assert!(rt.find("island-memory").is_none());
}
#[test]
fn recording_requires_a_chord_and_uses_the_unshifted_number_key() {
    use rune::{PhysicalInput, PhysicalKeyCode};
    let mut rt = runtime(640.);
    click(&mut rt, "island-hotkeys");
    let original = rt.state.preferences.value.hotkeys.clone();
    click(&mut rt, "island-shortcut-record-1");
    assert!(rt.find("island-recording-1").is_some());
    for key in [
        Key::Text("q".into()),
        Key::Text("Ctrl+Q".into()),
        Key::Backspace,
    ] {
        press(&mut rt, Mods::NONE, key);
        assert!(rt.find("island-error-1").is_some());
        assert!(rt.find("island-draft-1").is_none());
    }
    press(&mut rt, Mods::NONE, Key::Enter);
    assert_eq!(rt.state.preferences.value.hotkeys, original);
    press(&mut rt, Mods::CTRL, Key::Command('b'));
    press(&mut rt, Mods::ALT, Key::Function(3));
    press(&mut rt, Mods::NONE, Key::Enter);
    assert!(rt.find("island-error-1").is_some());
    assert_eq!(rt.state.preferences.value.hotkeys, original);
    let mods = Mods::CTRL | Mods::CMD | Mods::SHIFT;
    rt.physical_input(PhysicalInput::Modifiers(mods));
    rt.frame(0.016);
    assert!(rt.find("island-shortcut-held-1").is_some());
    rt.key_with(
        rune::KeyEvent {
            key: Key::Command('&'),
            mods,
        },
        PhysicalKeyCode::Digit7,
        Some('7'),
    );
    rt.frame(0.016);
    assert!(rt.find("island-draft-1").is_some());
    assert_eq!(rt.state.preferences.value.hotkeys, original);
    click(&mut rt, "island-shortcut-save-1");
    assert_eq!(
        rt.state.preferences.value.hotkeys.capture_region.as_deref(),
        Some("Ctrl+Shift+7")
    );
    assert!(rt.find("island-recording-1").is_none());
}

#[test]
fn recording_can_be_cancelled_and_reenabled_without_typing_a_name() {
    let mut rt = runtime(640.);
    click(&mut rt, "island-hotkeys");
    click(&mut rt, "island-shortcut-disable-1");
    click(&mut rt, "island-shortcut-record-1");
    press(&mut rt, Mods::CTRL | Mods::CMD, Key::Command('v'));
    assert!(rt.find("island-draft-1").is_some());
    click(&mut rt, "island-shortcut-record-1");
    assert!(rt.find("island-draft-1").is_none());
    assert!(rt.state.preferences.recording.is_none());
    assert_eq!(rt.state.preferences.value.hotkeys.capture_region, None);

    rt.update(|_, tx| tx.focus("island-shortcut-input-1", true));
    rt.frame(0.016);
    press(&mut rt, Mods::CTRL, Key::Command('q'));
    assert!(rt.find("island-draft-1").is_none());
    press(&mut rt, Mods::NONE, Key::Enter);
    assert!(rt.find("island-recording-1").is_some());
    press(&mut rt, Mods::LOGO | Mods::ALT, Key::Text("j".into()));
    press(&mut rt, Mods::NONE, Key::Enter);
    assert_eq!(
        rt.state.preferences.value.hotkeys.capture_region.as_deref(),
        Some("Alt+Meta+J")
    );
}

#[test]
fn changing_tabs_discards_unconfirmed_shortcut_recordings() {
    let mut rt = runtime(640.);
    let original = rt.state.preferences.value.hotkeys.clone();
    click(&mut rt, "island-hotkeys");
    click(&mut rt, "island-shortcut-record-0");
    press(&mut rt, Mods::ALT, Key::Text("k".into()));
    click(&mut rt, "island-back");
    click(&mut rt, "island-hotkeys");
    assert!(rt.state.preferences.recording.is_none());
    assert!(rt.find("island-draft-0").is_none());
    assert_eq!(rt.state.preferences.value.hotkeys, original);
}

#[test]
fn recorded_chord_is_a_draft_until_enter() {
    let mut rt = runtime(640.);
    click(&mut rt, "island-hotkeys");
    click(&mut rt, "island-shortcut-input-1");
    let original = rt.state.preferences.value.hotkeys.clone();
    press(&mut rt, Mods::CTRL | Mods::SHIFT, Key::Command('q'));
    assert!(rt.find("island-draft-1").is_some());
    assert_eq!(rt.state.preferences.value.hotkeys, original);
    press(&mut rt, Mods::NONE, Key::Enter);
    assert!(rt.state.preferences.recording.is_none());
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
    press(&mut rt, Mods::CTRL | Mods::SHIFT, Key::Command('q'));
    click(&mut rt, "island-shortcut-input-0");
    press(&mut rt, Mods::ALT, Key::Text("B".into()));
    assert_eq!(rt.state.preferences.value.hotkeys, original);
    assert!(rt.find("island-draft-1").is_some());
    click(&mut rt, "island-shortcut-input-1");
    press(&mut rt, Mods::NONE, Key::Escape);
    assert!(rt.find("island-draft-1").is_none());
    assert!(rt.find("island-draft-0").is_some());
    assert_eq!(rt.state.preferences.value.hotkeys, original);
    assert!(rt.state.preferences.recording.is_none());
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
    click(&mut rt, "island-shortcut-record-1");
    press(&mut rt, Mods::SHIFT | Mods::CTRL, Key::Command('q'));
    assert!(!file.exists());
    press(&mut rt, Mods::NONE, Key::Enter);
    assert!(rt.find("island-saved-1").is_some());
    assert!(rt.state.preferences.recording.is_none());
    assert!(!file.with_extension("bak").exists());
    drop(rt);
    let rt = start();
    assert!(rt.find("island-draft-1").is_none());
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
    click(&mut rt, "island-shortcut-record-1");
    press(&mut rt, Mods::ALT | Mods::SHIFT, Key::Text("I".into()));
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
    click(&mut rt, "island-shortcut-record-1");
    press(&mut rt, Mods::SHIFT | Mods::ALT, Key::Text("I".into()));
    click(&mut rt, "island-shortcut-save-1");
    assert_eq!(rt.state.preferences.value.hotkeys, old);
    assert!(rt.find("island-error-1").is_some());
    press(&mut rt, Mods::SHIFT | Mods::CTRL, Key::Command('q'));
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
    let mut rt = rune::Runtime::new(
        state,
        |s, _| view(s),
        (480., 640.),
        rune::Env::new(false, 1.),
    );
    rt.frame(0.);
    click(&mut rt, "island-shortcut-record-1");
    press(&mut rt, Mods::CTRL | Mods::SHIFT, Key::Command('q'));
    press(&mut rt, Mods::NONE, Key::Enter);
    let field = &rt.state.preferences.fields[1];
    assert_eq!(field.feedback, Some(Err("该组合已被占用，请换一个".into())));
    assert_eq!(field.draft.unwrap().to_string(), "Ctrl+Shift+Q");
    assert_eq!(
        rt.state.preferences.value.hotkeys.capture_region,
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

#[test]
fn settings_capture_switch_keeps_the_panel_opaque_and_is_independent_of_the_island() {
    let mut rt = runtime(1200.);
    let hide_settings = |app: &App| app.preferences.value.capture.hide_windows_during_capture;
    assert!(hide_settings(&rt.state));
    let (x, y) = rt.find("general-hide-settings-during-capture").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(!hide_settings(&rt.state));
    assert!(!rt.state.preferences.value.island.hide_during_capture);
    let panel = rt.capture_subtree_pixels("island-settings").unwrap();
    let rgba = panel.rgba();
    assert!(rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255));
}

#[test]
fn general_settings_toggles_launch_at_login_and_switches_interface_font_live() {
    let mut rt = runtime(1200.);
    rt.update(|s, _| {
        s.preferences.set_font_catalog_for_test(vec![
            "@SimSun".into(),
            ".SF NS".into(),
            "Wingdings".into(),
            "Arial".into(),
            "Segoe UI".into(),
            "Microsoft YaHei UI".into(),
            "Cascadia Mono".into(),
        ]);
    });
    rt.frame(0.016);

    assert!(rt.find("general-card").is_some());
    assert!(!rt.state.preferences.value.general.launch_at_login);
    assert_eq!(rt.state.preferences.value.general.interface_font, None);

    // Toggle launch at login on and off.
    let (tx, ty) = rt
        .find("general-launch-at-login")
        .expect("general-launch-at-login");
    rt.pointer_down(tx, ty);
    rt.pointer_up(tx, ty);
    rt.frame(0.016);
    assert!(rt.state.preferences.value.general.launch_at_login);

    let (tx, ty) = rt
        .find("general-launch-at-login")
        .expect("general-launch-at-login");
    rt.pointer_down(tx, ty);
    rt.pointer_up(tx, ty);
    rt.frame(0.016);
    assert!(!rt.state.preferences.value.general.launch_at_login);

    // Open searchable interface font Select popover without moving the update card below.
    let update_rect_before = rt.presented("update-card").unwrap().0;
    let (fx, fy) = rt
        .find("general-interface-font")
        .expect("general-interface-font");
    rt.pointer_down(fx, fy);
    rt.pointer_up(fx, fy);
    rt.frame(0.016);
    assert!(rt.find("select-popover").is_some());
    assert!(rt.find("general-font-search").is_some());
    assert!(rt.find("general-font-default").is_some());
    assert_eq!(rt.presented("update-card").unwrap().0, update_rect_before);
    // Recommended fonts come first: option 0 = Microsoft YaHei UI, 1 = Segoe UI, 2 = Cascadia Mono, 3 = Arial.
    assert!(rt.find("general-font-option-0").is_some());
    assert!(rt.find("general-font-option-3").is_some());
    assert!(rt.find("general-font-option-4").is_none());

    // Search by Chinese alias "微软雅黑" narrows list to Microsoft YaHei UI.
    rt.update(|s, _| {
        s.preferences.font_query.replace_text("微软雅黑");
    });
    rt.frame(0.016);
    assert!(rt.find("general-font-option-0").is_some());
    assert!(rt.find("general-font-option-1").is_none());
    let (ox, oy) = rt.find("general-font-option-0").unwrap();
    rt.pointer_down(ox, oy);
    rt.pointer_up(ox, oy);
    rt.frame(0.016);

    assert_eq!(
        rt.state.preferences.value.general.interface_font.as_deref(),
        Some("Microsoft YaHei UI")
    );
    assert!(rt.find("select-popover").is_none());
    assert_eq!(
        rt.font_families(),
        ("\"Microsoft YaHei UI\", Inter", "ui-monospace")
    );

    // Reopen and restore system default font.
    let (fx, fy) = rt
        .find("general-interface-font")
        .expect("general-interface-font");
    rt.pointer_down(fx, fy);
    rt.pointer_up(fx, fy);
    rt.frame(0.016);
    let (dx, dy) = rt.find("general-font-default").unwrap();
    rt.pointer_down(dx, dy);
    rt.pointer_up(dx, dy);
    rt.frame(0.016);

    assert_eq!(rt.state.preferences.value.general.interface_font, None);
    assert_eq!(rt.font_families(), ("Inter", "ui-monospace"));
}

#[test]
fn non_hotkey_notice_does_not_show_shortcut_conflict_button() {
    let mut rt = runtime(640.);
    rt.update(|s, _| s.preferences.notice = "开机自启动已在 Windows 启动应用中被禁用".into());
    rt.frame(0.016);
    assert!(rt.find("island-notice").is_some());
    assert!(rt.find("island-conflict").is_none());
}

#[test]
fn edge_selector_switches_between_top_left_right_and_updates_preview_layout() {
    let mut rt = runtime(1000.);
    let press = |rt: &mut rune::Runtime<App>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        assert!((0.0..480.).contains(&x) && (0.0..1000.).contains(&y));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    };
    rt.update(|s, _| s.preferences.value.island.edge_offset_per_mille = Some(250));
    rt.frame(0.016);

    // Default Top preview has CPU left of GPU.
    assert!(rt.find("island-cpu").unwrap().0 < rt.find("island-gpu").unwrap().0);

    // Switch to Left edge: offset resets and preview switches to vertical stack (CPU above GPU).
    press(&mut rt, "island-edge");
    press(&mut rt, "island-edge-1");
    assert_eq!(rt.state.preferences.value.island.edge, IslandEdge::Left);
    assert_eq!(
        rt.state.preferences.value.island.edge_offset_per_mille,
        None
    );
    assert!(rt.find("island-cpu").unwrap().1 < rt.find("island-gpu").unwrap().1);

    // Switch to Right edge: preview stays vertical and aligns to the right side of the preview box.
    press(&mut rt, "island-edge");
    press(&mut rt, "island-edge-2");
    assert_eq!(rt.state.preferences.value.island.edge, IslandEdge::Right);
    let preview_box = rt.presented("island-preview").unwrap().0;
    let cpu_x = rt.find("island-cpu").unwrap().0;
    assert!(
        cpu_x > preview_box[0] + preview_box[2] * 0.5,
        "right-edge preview must align to right side: cpu_x={cpu_x}, preview={preview_box:?}"
    );
}
