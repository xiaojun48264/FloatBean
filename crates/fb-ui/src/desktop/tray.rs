//! System tray setup, reopen lifecycle, and Rune desktop application runner.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use rune::{App, AppSpec, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};

use super::views::{desktop_on_key, desktop_poll, desktop_view};
use super::*;
use crate::editor_overlay_view;

pub(super) fn enqueue_tray_action<H: DesktopCommandHandler>(
    handle: &AppHandle<DesktopAppState<H>>,
    action: ShellAction,
) {
    handle.update(move |state, tx| {
        state.enqueue(action);
        tx.request_poll();
    });
}

fn brand_tray_icon() -> TrayIcon {
    // The supplied ICO contains PNG frames. Give Rune the original sizes so
    // Windows can select the closest match for its small-icon DPI.
    let ico = include_bytes!("../../../../assets/brand/FloatBean-app.ico");
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    ico[6..]
        .as_chunks::<16>()
        .0
        .iter()
        .take(count)
        .filter_map(|entry| {
            let len = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
            let offset = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
            TrayIcon::from_png(ico.get(offset..offset.checked_add(len)?)?).ok()
        })
        .reduce(TrayIcon::with_representation)
        .unwrap_or_else(|| {
            TrayIcon::from_png_resized(
                include_bytes!("../../../../assets/brand/FloatBean-app.png"),
                32,
            )
            .expect("invalid bundled FloatBean icon")
        })
}

#[cfg(test)]
#[test]
fn tray_uses_every_original_icon_size_without_template_tinting() {
    let icon = brand_tray_icon();
    assert!(!icon.template);
    let sizes = std::iter::once(icon.width)
        .chain(icon.variants.iter().map(|v| v.width))
        .collect::<Vec<_>>();
    assert_eq!(sizes, [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]);
    for i in [0, 15, 240, 255] {
        assert_eq!(icon.rgba[i * 4 + 3], 0);
    }
    let large = icon.variants.iter().find(|v| v.width == 256).unwrap();
    assert_eq!(large.rgba[3], 0);
    assert!(
        icon.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] == 255 && px[1].saturating_sub(px[0]) > 40)
    );
}

pub(super) fn tray_spec(id: &'static str, translation: bool) -> TraySpec {
    let icon = brand_tray_icon();
    let mut items = vec![
        TrayItem::Action {
            id: "settings".into(),
            label: "灵动岛设置与快捷键".into(),
            enabled: true,
        },
        TrayItem::Action {
            id: "overview".into(),
            label: "性能总览".into(),
            enabled: true,
        },
        TrayItem::Action {
            id: "pause".into(),
            label: "暂停或恢复采样".into(),
            enabled: true,
        },
        TrayItem::Action {
            id: "toggle-island".to_owned(),
            label: "切换灵动岛".to_owned(),
            enabled: true,
        },
        TrayItem::Action {
            id: "reset-island-position".to_owned(),
            label: "重置灵动岛位置".to_owned(),
            enabled: true,
        },
        TrayItem::Action {
            id: "capture-region".to_owned(),
            label: "取景截图".to_owned(),
            enabled: true,
        },
        TrayItem::Action {
            id: "capture-translation".to_owned(),
            label: if translation {
                "截图并翻译"
            } else {
                "截图提取文字"
            }
            .to_owned(),
            enabled: true,
        },
        TrayItem::Action {
            id: "show".to_owned(),
            label: "打开浮豆窗口".to_owned(),
            enabled: true,
        },
        TrayItem::Action {
            id: "restore-stickers".to_owned(),
            label: "恢复贴图".to_owned(),
            enabled: true,
        },
        TrayItem::Action {
            id: "check-update".to_owned(),
            label: "检查更新".to_owned(),
            enabled: true,
        },
        TrayItem::Action {
            id: "exit".to_owned(),
            label: "退出".to_owned(),
            enabled: true,
        },
    ];
    if translation {
        items.push(TrayItem::Action {
            id: "translation-result".into(),
            label: "翻译任务".into(),
            enabled: true,
        });
        items.insert(
            1,
            TrayItem::Action {
                id: "translate-selection".to_owned(),
                label: "翻译当前选区".to_owned(),
                enabled: true,
            },
        );
    }
    TraySpec::new(id, "浮豆", icon)
        .tooltip("浮豆桌面助手")
        .menu(items)
}

/// Apply the same restore path used by tray and shortcut activation when Rune receives a
/// forwarded launch from its single-instance pipe. Keeping this in one function makes the
/// cross-process handoff observable at the shell seam without exposing Rune's callback ABI.
pub(super) fn reopen_state<H: DesktopCommandHandler>(state: &mut DesktopAppState<H>) {
    state.restore();
}

pub(super) fn desktop_on_reopen<H: DesktopCommandHandler>(
    state: &mut DesktopAppState<H>,
    _has_visible_windows: bool,
    _tx: &mut Tx,
) -> bool {
    if state.locked || !state.hidden.is_empty() {
        return true;
    }
    reopen_state(state);
    // Let Rune's platform default restore and focus the native window after the shell state has
    // recorded the activation. The callback's show request is idempotent with that default.
    false
}

/// Run the native Rune desktop shell until the user exits.
pub fn run_desktop<H: DesktopCommandHandler>(handler: H) -> Result<(), String> {
    // FloatBean has no deep-link or file-open command surface. Registering an empty allowlist
    // keeps arbitrary launch arguments from being interpreted as work while still allowing every
    // duplicate launch to use the single-instance reopen path.
    rune::url_schemes(std::iter::empty::<&str>());
    if matches!(
        single_instance_outcome(rune::single_instance(H::APPLICATION_ID)),
        SingleInstanceOutcome::Forwarded
    ) {
        // Rune's Windows adapter forwards the launch over its per-user named pipe. Linux uses a
        // user-scoped socket and other targets keep their existing fallback semantics. The
        // primary process handles the forwarded launch on its UI thread via `on_reopen` below.
        return Ok(());
    }

    let translation = handler.translation_available();
    let capture_surface_bridge = handler.capture_surface_bridge();
    #[cfg(all(windows, target_env = "msvc"))]
    rune::set_app_icon_resource(1);
    let mut spec = AppSpec::without_init("浮豆", (520.0, 660.0), desktop_view::<H>);
    spec.min_size = Some((480., 320.));
    spec.poll = Some(desktop_poll::<H>);
    spec.on_key = Some(desktop_on_key::<H>);
    let mut initial = DesktopAppState::new(handler);
    let before_menu = initial.handler.before_tray_menu();
    initial.visible = false;
    let mut app = App::new(spec)
        .centered()
        .titlebar(rune::Titlebar::new(36.))
        .on_reopen(desktop_on_reopen::<H>)
        .with_state(initial)
        .windowless();
    let editor_handle = app.overlay(
        OverlaySpec::new("floatbean-editor", (900.0, 680.0), editor_overlay_view)
            .options(rune::OverlayOptions {
                placement: Some(rune::OverlayPlacement::FullScreen),
                level: rune::OverlayLevel::AboveOverlays,
                keys: rune::KeyPolicy::OnDemand,
                input: rune::OverlayInput::All,
                ..Default::default()
            })
            .on_key(crate::editor::editor_key)
            .poll(crate::editor::save::poll)
            .interactive(true)
            .release_gpu_when_hidden(),
        EditorSnapshot::new(0, 0, fb_core::Revision::new(0)),
    );
    let pin = app.overlay(
        OverlaySpec::new(
            "floatbean-translation-pin",
            crate::theme::PIN_WINDOW_SIZE,
            crate::translation::pin_view,
        )
        .interactive(true),
        crate::translation::Pin::default(),
    );
    let handle = app.handle();
    let close = handle.clone();
    let monitor_handle = handle.clone();
    let sticker_handles = [
        "floatbean-sticker-1",
        "floatbean-sticker-2",
        "floatbean-sticker-3",
        "floatbean-sticker-4",
        "floatbean-sticker-5",
    ]
    .into_iter()
    .map(|name| {
        app.overlay(
            OverlaySpec::new(name, (100.0, 100.0), sticker::view).interactive(true),
            sticker::View::default(),
        )
    })
    .collect::<Vec<_>>();
    handle.update(move |state, tx| {
        state.sync_interface_font(tx);
        state.panel.pin = Some(pin);
        state.panel.close_pin = Some(Arc::new(move || close.update(|s, _| s.panel.unpin())));
        state.stickers = Board::new(sticker_handles);
        state.island_host = Some(monitor_handle);
        state.session_changed(H::session_unlocked());
        state.environment_changed(H::island_environment());
        state.attach_editor(RuneEditorSurface::new(
            editor_handle,
            EditorSnapshot::new(0, 0, fb_core::Revision::new(0)),
        ));
    });
    if let Some(bridge) = capture_surface_bridge {
        let capture_handle = handle.clone();
        app = app.on_window(move |window| {
            let window = window.clone();
            capture_handle.update(move |state, _| {
                // A normal hide can leave several DWM fade frames in the screenshot.
                state.capture_hide_callback = Some(Arc::new(move || window.hide_now()));
            });
        });
        let bridge_wake_handle = handle.clone();
        let visibility_handle = handle.clone();
        *bridge.main_visible.lock().unwrap() =
            Some(Arc::new(move || visibility_handle.is_visible()));
        handle.update(move |state, _| {
            bridge.set_waker(Arc::new(move || {
                bridge_wake_handle.update(|_, tx| tx.request_poll())
            }));
            state.attach_surface_bridge(bridge);
        });
    }
    let wake_handle = handle.clone();
    let show_handle = handle.clone();
    let hide_handle = handle.clone();
    handle.update(move |state, _| {
        state.set_waker(Arc::new(move || {
            wake_handle.update(|_, tx| tx.request_poll())
        }));
        state.set_show_callback(Arc::new(move || show_handle.open()));
        state.set_hide_callback(Arc::new(move || hide_handle.hide()));
    });
    let shortcut_monitor_stop = Arc::new(AtomicBool::new(false));
    let shortcut_monitor = {
        let stop = Arc::clone(&shortcut_monitor_stop);
        let monitor_handle = handle.clone();
        thread::Builder::new()
            .name("floatbean-shortcut-monitor".to_owned())
            .spawn(move || {
                let mut previous = None;
                while !stop.load(Ordering::Relaxed) {
                    let unlocked = H::session_unlocked();
                    let env = if unlocked {
                        H::island_environment()
                    } else {
                        None
                    };
                    let observation = (unlocked, env);
                    if previous.as_ref() != Some(&observation) {
                        previous = Some(observation.clone());
                        let (_, env) = observation;
                        monitor_handle.update(move |state, tx| {
                            if !unlocked {
                                state.session_changed(false);
                            }
                            state.environment_changed(env);
                            if unlocked {
                                state.session_changed(true);
                            }
                            tx.request_poll();
                        });
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            })
            .ok()
    };
    let tray = match Tray::new(tray_spec(H::APPLICATION_ID, translation), {
        let handle = handle.clone();
        move |event| match event {
            TrayEvent::MenuOpened => {
                if let Some(remember) = &before_menu {
                    remember();
                }
            }
            TrayEvent::Activate { token } => {
                let activate = handle.clone();
                handle.update(move |state, _| {
                    if state.locked || !state.hidden.is_empty() {
                        return;
                    }
                    if let Some(token) = token {
                        activate.activate(token);
                        state.mark_visible();
                        state.shell.open_editor();
                    } else {
                        state.restore();
                    }
                });
            }
            TrayEvent::Menu(id) => match id.as_str() {
                "settings" => handle.update(|state, _| state.open_preferences()),
                "overview" => handle.update(|state, tx| {
                    state.activate_island();
                    tx.request_poll();
                }),
                "pause" => handle
                    .update(|state, _| state.handler.monitor_action(crate::MonitorAction::Pause)),
                "translation-result" if translation => {
                    handle.update(|state, _| state.view_result())
                }
                "toggle-island" => enqueue_tray_action(&handle, ShellAction::ToggleIsland),
                "reset-island-position" => handle.update(|state, _| state.reset_island_position()),
                "translate-selection" => {
                    enqueue_tray_action(&handle, ShellAction::TranslateSelection)
                }
                "capture-region" => enqueue_tray_action(&handle, ShellAction::CaptureRegion),
                "capture-translation" => {
                    enqueue_tray_action(&handle, ShellAction::CaptureTranslation)
                }
                "show" => handle.update(|state, _| state.restore()),
                "restore-stickers" => handle.update(|state, _| {
                    if !state.locked && state.hidden.is_empty() {
                        state.stickers.restore()
                    }
                }),
                "check-update" => handle.update(|state, tx| {
                    state.open_update_check(tx);
                    tx.request_poll();
                }),
                "exit" => handle.update(|state, tx| {
                    state.request_exit(tx);
                }),
                _ => {}
            },
            _ => {}
        }
    }) {
        Ok(tray) => Some(tray),
        Err(error) => {
            eprintln!("floatbean: tray unavailable: {error}");
            handle.update(|state, _| {
                state.status = "托盘不可用，已保留主窗口和快捷键".into();
                state.restore();
            });
            None
        }
    };

    let result = app.try_run();
    shortcut_monitor_stop.store(true, Ordering::Relaxed);
    if let Some(monitor) = shortcut_monitor {
        let _ = monitor.join();
    }
    drop(tray);
    result
}
