//! Desktop shell, translation panel, and capture-failure Rune views.

use rune::{AppSpec, Cx, El, Key, KeyEvent, col, text};

use super::*;

fn translation_view<H: DesktopCommandHandler>(state: &DesktopAppState<H>) -> El {
    use crate::theme;
    use rune::{Color, TextStyle, el, row};
    let panel = &state.panel;
    let enabled = state.handler.translation_directions()[usize::from(panel.english)];
    let has_output = panel.output().is_some();
    let card_btn = |key: &'static str,
                    title: &'static str,
                    width: f32,
                    primary: bool,
                    soft: bool,
                    action: fn(&mut DesktopAppState<H>, &mut Tx)| {
        let (bg, hover, ink, weight) = if primary {
            (
                theme::brand_primary(),
                theme::brand_primary_hover(),
                Color::WHITE,
                600.,
            )
        } else if soft {
            (
                theme::brand_soft(),
                theme::brand_soft_hover(),
                theme::brand_accent_ink(),
                550.,
            )
        } else {
            (
                Color::BLACK.alpha(0.045),
                Color::BLACK.alpha(0.085),
                theme::card_ink_primary(),
                500.,
            )
        };
        el().key(key)
            .role("button")
            .label(title)
            .size(width, 32.)
            .radius(9.)
            .center()
            .hit()
            .fill(bg)
            .hover_fill(hover)
            .child(theme::label(title, 12., weight, ink))
            .on_press(action)
    };
    let mut left_footer = row().center_y().gap(8.);
    if enabled {
        let submit_label = if panel.pending.is_some() {
            "取消"
        } else if panel.reply.is_some() {
            "重新翻译"
        } else {
            "翻译"
        };
        left_footer = left_footer.child(card_btn(
            "card-submit",
            submit_label,
            if submit_label == "重新翻译" {
                82.
            } else {
                72.
            },
            !has_output && panel.pending.is_none(),
            false,
            |s, tx| {
                if s.panel.pending.take().is_some() {
                    s.handler.submit_translation(None);
                    s.panel.message = "已取消，原文已保留";
                } else if s.panel.edit.text.trim().is_empty() {
                    s.panel.message = "请先输入原文";
                } else if s.panel.edit.text.len() > 8192 {
                    s.panel.message = "文字过长，请分段翻译";
                } else {
                    s.selection_pending = false;
                    s.invalidate_translation_edit();
                    let request = s.panel.begin();
                    if !s.handler.submit_translation(Some(request)) {
                        s.panel.pending = None;
                        s.panel.message = "服务繁忙，请重试";
                    }
                }
                tx.request_poll();
            },
        ));
    }
    let mut right_footer = row().center_y().gap(8.);
    if has_output {
        right_footer = right_footer
            .child(card_btn(
                "card-pin",
                "钉住译文",
                82.,
                false,
                true,
                |s, _| s.panel.pin_result(),
            ))
            .child(card_btn(
                "card-copy",
                "复制译文",
                88.,
                true,
                false,
                |s, tx| {
                    if let Some(text) = s.panel.output() {
                        tx.copy(text.to_owned());
                    }
                },
            ));
    }
    let status_text = if enabled {
        panel.message
    } else {
        "离线翻译资源不可用"
    };
    let status_ink = if !enabled
        || status_text.contains("受保护")
        || status_text.contains("未能")
        || status_text.contains("繁忙")
        || status_text.contains("过长")
    {
        theme::status_error()
    } else if has_output {
        theme::status_ok()
    } else {
        theme::card_ink_muted()
    };
    col()
        .key("translation-panel")
        .fill(theme::card_surface())
        .w_full()
        .h_full()
        .padding(14.)
        .gap(7.)
        .child(
            row()
                .w_full()
                .h(40.)
                .center_y()
                .border_sides([0., 0., 1., 0.], theme::card_divider())
                .child(theme::logo_tinted(18., theme::brand_primary()))
                .child(el().w(7.))
                .child(theme::label(
                    "离线翻译",
                    14.5,
                    650.,
                    theme::card_ink_primary(),
                ))
                .child(el().grow(1.))
                .child(card_btn(
                    "card-direction",
                    if panel.english {
                        "中文 → 英文"
                    } else {
                        "英文 → 中文"
                    },
                    104.,
                    false,
                    true,
                    |s, _| {
                        s.panel.english = !s.panel.english;
                        s.invalidate_translation_edit();
                    },
                ))
                .child(el().w(6.))
                .child(
                    el().key("card-close")
                        .role("button")
                        .label("关闭")
                        .size(28., 28.)
                        .radius(8.)
                        .center()
                        .hover_fill(Color::BLACK.alpha(0.06))
                        .hit()
                        .child(theme::stroke_icon(
                            theme::ICON_CLOSE,
                            theme::card_ink_muted(),
                            14.5,
                        ))
                        .on_press(|s: &mut DesktopAppState<H>, _: &mut Tx| s.dismiss_result()),
                ),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .child(theme::label(
                    "原文 · 可编辑或粘贴",
                    12.,
                    500.,
                    theme::card_ink_muted(),
                ))
                .child(el().grow(1.))
                .child(
                    el().h(20.)
                        .radius(10.)
                        .fill(theme::brand_soft().alpha(0.75))
                        .center_y()
                        .child(
                            row()
                                .child(el().w(8.))
                                .child(theme::label(
                                    "离线本地处理",
                                    11.,
                                    550.,
                                    theme::brand_accent_ink(),
                                ))
                                .child(el().w(8.)),
                        ),
                ),
        )
        .child(
            rune::text_input(&panel.edit, TextStyle::new(14., 450.))
                .key("card-input")
                .label("待翻译原文")
                .fill(theme::card_surface_subtle())
                .border(1., theme::card_input_border())
                .color(theme::card_ink_primary())
                .radius(10.)
                .padding(8.)
                .w_full()
                .h(52.)
                .on_edit(|s: &mut DesktopAppState<H>| &mut s.panel.edit),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .child(theme::label("译文", 12., 500., theme::card_ink_muted()))
                .child(el().grow(1.))
                .child(theme::label(status_text, 12., 550., status_ink).key("card-status")),
        )
        .child(
            col()
                .key("card-output")
                .w_full()
                .grow(1.)
                .h(56.)
                .padding(10.)
                .radius(10.)
                .fill(theme::card_surface())
                .border(1., theme::card_border())
                .scroll(rune::ScrollSpec::default())
                .child(
                    text(panel.output().unwrap_or(""))
                        .font(TextStyle::new(14.5, 500.))
                        .color(theme::card_ink_primary())
                        .wrap()
                        .w_full(),
                ),
        )
        .child(
            row()
                .w_full()
                .h(34.)
                .center_y()
                .child(left_footer)
                .child(el().grow(1.))
                .child(right_footer),
        )
}

pub(super) fn showing_preferences<H: DesktopCommandHandler>(state: &DesktopAppState<H>) -> bool {
    state.preferences.open
        && !state.locked
        && state.capture_failure.is_none()
        && state.confirm.is_none()
}

pub(crate) fn desktop_view<H: DesktopCommandHandler>(
    state: &DesktopAppState<H>,
    cx: &mut Cx<DesktopAppState<H>>,
) -> El {
    if showing_preferences(state) {
        cx.set_titlebar(rune::Titlebar::new(48.).controls(false));
        return crate::preferences::view(state);
    }
    let light_shell = !state.locked
        && (state.panel.open || state.capture_failure.is_some() || state.confirm.is_some());
    let (bar_fill, bar_ink, bar_border) = if light_shell {
        (
            crate::theme::card_surface_subtle(),
            crate::theme::card_ink_primary(),
            crate::theme::card_divider(),
        )
    } else {
        (
            rune::Color::srgb(0x14171A),
            rune::Color::WHITE,
            rune::Color::WHITE.alpha(0.08),
        )
    };
    // Other views share the main window. Leave room for Rune's caption buttons.
    rune::col()
        .w_full()
        .h_full()
        .fill(if light_shell {
            crate::theme::card_surface()
        } else {
            rune::Color::srgb(0x0B0D0F)
        })
        .child(
            rune::row()
                .h(36.)
                .w_full()
                .fill(bar_fill)
                .border_sides([0., 0., 1., 0.], bar_border)
                .window_drag()
                .center_y()
                .child(rune::el().w(14.))
                .child(crate::theme::logo_tinted(
                    16.,
                    if light_shell {
                        crate::theme::brand_primary()
                    } else {
                        crate::theme::hud_mint()
                    },
                ))
                .child(rune::el().w(7.))
                .child(crate::theme::label("浮豆", 13., 600., bar_ink)),
        )
        .child(rune::el().w_full().grow(1.).child(main_content(state)))
}

fn main_content<H: DesktopCommandHandler>(state: &DesktopAppState<H>) -> El {
    if !state.locked
        && let Some(confirm) = &state.confirm
    {
        use crate::theme;
        use rune::{Color, el, row};
        let (title, body, cancel_label, accept_label) = match confirm {
            DesktopConfirm::ExitStickers { count } => (
                "确定退出并清除贴图？",
                format!("退出将关闭 {count} 张贴图，且不会在下次启动时恢复。"),
                "取消",
                "退出并清除",
            ),
            DesktopConfirm::ReplaceStickerPng { path, .. } => (
                "确认替换已有 PNG？",
                format!(
                    "文件已存在：{}\n选择“保留原文件”可再次另存。",
                    path.display()
                ),
                "保留原文件",
                "替换文件",
            ),
            DesktopConfirm::InstallUpdate {
                unsaved_editor,
                stickers,
            } => {
                let detail = match (*unsaved_editor, *stickers) {
                    (true, 0) => "安装更新将退出浮豆并丢弃当前未保存的截图编辑。".to_owned(),
                    (false, count) => {
                        format!("安装更新将退出浮豆并关闭 {count} 张贴图，且不会在重启后恢复。")
                    }
                    (true, count) => {
                        format!("安装更新将退出浮豆，并丢弃未保存的截图编辑与 {count} 张贴图。")
                    }
                };
                ("退出并安装更新？", detail, "返回", "退出并安装")
            }
        };
        let button = |key: &'static str, title: &'static str, width: f32, danger: bool| {
            el().key(key)
                .role("button")
                .label(title)
                .size(width, 36.)
                .radius(9.)
                .center()
                .hit()
                .fill(if danger {
                    theme::status_error()
                } else {
                    Color::BLACK.alpha(0.05)
                })
                .hover_fill(if danger {
                    theme::status_error().alpha(0.88)
                } else {
                    Color::BLACK.alpha(0.09)
                })
                .child(theme::label(
                    title,
                    13.,
                    if danger { 600. } else { 500. },
                    if danger {
                        Color::WHITE
                    } else {
                        theme::card_ink_primary()
                    },
                ))
        };
        return col()
            .key("desktop-confirm-view")
            .w_full()
            .h_full()
            .padding(20.)
            .center()
            .fill(theme::card_surface_subtle())
            .child(
                col()
                    .key("desktop-confirm-dialog")
                    .role("dialog")
                    .label(title)
                    .w_full()
                    .radius(16.)
                    .padding(20.)
                    .gap(16.)
                    .fill(theme::card_surface())
                    .border(1., theme::card_border())
                    .shadow(10., 28., Color::BLACK.alpha(0.10))
                    .child(
                        row()
                            .gap(14.)
                            .child(
                                el().size(40., 40.)
                                    .radius(12.)
                                    .fill(theme::status_error_bg())
                                    .center()
                                    .child(theme::stroke_icon(
                                        theme::ICON_WARN,
                                        theme::status_error(),
                                        20.,
                                    )),
                            )
                            .child(
                                col()
                                    .grow(1.)
                                    .gap(6.)
                                    .child(
                                        theme::label(title, 15., 650., theme::card_ink_primary())
                                            .key("desktop-confirm-title"),
                                    )
                                    .child(
                                        text(body)
                                            .font(rune::TextStyle::new(13., 450.))
                                            .color(theme::card_ink_muted())
                                            .wrap()
                                            .w_full()
                                            .key("desktop-confirm-body"),
                                    ),
                            ),
                    )
                    .child(
                        row()
                            .w_full()
                            .child(el().grow(1.))
                            .child(button("confirm-cancel", cancel_label, 96., false).on_press(
                                |s: &mut DesktopAppState<H>, _: &mut Tx| {
                                    s.dismiss_confirm();
                                },
                            ))
                            .child(el().w(10.))
                            .child(button("confirm-accept", accept_label, 108., true).on_press(
                                |s: &mut DesktopAppState<H>, tx: &mut Tx| {
                                    s.accept_confirm(tx);
                                    tx.request_poll();
                                },
                            )),
                    ),
            );
    }

    if !state.locked
        && let Some(failure) = &state.capture_failure
    {
        use crate::theme;
        use rune::{Color, el, row};
        let action = failure.action;
        let button = |key: &'static str, title: &'static str, primary: bool| {
            el().key(key)
                .role("button")
                .label(title)
                .size(if primary { 108. } else { 82. }, 36.)
                .radius(9.)
                .center()
                .hit()
                .fill(if primary {
                    theme::brand_primary()
                } else {
                    Color::BLACK.alpha(0.05)
                })
                .hover_fill(if primary {
                    theme::brand_primary_hover()
                } else {
                    Color::BLACK.alpha(0.09)
                })
                .child(theme::label(
                    title,
                    13.,
                    if primary { 600. } else { 500. },
                    if primary {
                        Color::WHITE
                    } else {
                        theme::card_ink_primary()
                    },
                ))
        };
        return col()
            .w_full()
            .h_full()
            .padding(20.)
            .center()
            .fill(theme::card_surface_subtle())
            .child(
                col()
                    .w_full()
                    .radius(16.)
                    .padding(20.)
                    .gap(16.)
                    .fill(theme::card_surface())
                    .border(1., theme::card_border())
                    .shadow(10., 28., Color::BLACK.alpha(0.10))
                    .child(
                        row()
                            .gap(14.)
                            .child(
                                el().size(40., 40.)
                                    .radius(12.)
                                    .fill(theme::status_error_bg())
                                    .center()
                                    .child(theme::stroke_icon(
                                        theme::ICON_WARN,
                                        theme::status_error(),
                                        20.,
                                    )),
                            )
                            .child(
                                col()
                                    .grow(1.)
                                    .gap(6.)
                                    .child(
                                        theme::label(
                                            "无法获取当前画面",
                                            15.,
                                            650.,
                                            theme::card_ink_primary(),
                                        )
                                        .key("capture-error-title"),
                                    )
                                    .child(
                                        text(&failure.message)
                                            .font(rune::TextStyle::new(13., 450.))
                                            .color(theme::card_ink_muted())
                                            .wrap()
                                            .w_full()
                                            .key("capture-error"),
                                    )
                                    .child(theme::label(
                                        "原焦点与剪贴板均未受影响，请检查权限后重试。",
                                        12.,
                                        450.,
                                        theme::card_ink_muted(),
                                    )),
                            ),
                    )
                    .child(
                        row()
                            .w_full()
                            .child(el().grow(1.))
                            .child(button("capture-dismiss", "返回", false).on_press(
                                |s: &mut DesktopAppState<H>, _: &mut Tx| {
                                    s.capture_failure = None;
                                },
                            ))
                            .child(el().w(10.))
                            .child(button("capture-retry", "重新取景", true).on_press(
                                move |s: &mut DesktopAppState<H>, tx: &mut Tx| {
                                    s.enqueue(action);
                                    tx.request_poll();
                                },
                            )),
                    ),
            );
    }

    if state.panel.open && !state.locked {
        return translation_view(state);
    }
    let action_button = |key: &'static str, label: &'static str, action: ShellAction| {
        rune::el()
            .key(key)
            .role("button")
            .label(label)
            .w_full()
            .h(34.0)
            .hit()
            .on_press(move |s: &mut DesktopAppState<H>, tx: &mut Tx| {
                if action != ShellAction::TranslateSelection {
                    s.restore();
                }
                s.enqueue(action);
                tx.request_poll();
            })
            .child(text(label))
    };

    col()
        .w_full()
        .h_full()
        .padding(18.0)
        .gap(10.0)
        .child(
            rune::row().gap(28.).child(text("浮豆").key("title")).child(
                rune::el()
                    .key("open-preferences")
                    .role("button")
                    .label("灵动岛设置")
                    .w(156.)
                    .h(28.)
                    .hit()
                    .child(text("灵动岛设置"))
                    .on_press(|s: &mut DesktopAppState<H>, _: &mut Tx| s.open_preferences()),
            ),
        )
        .child(text(state.status()).key("status"))
        .child(
            text(&state.preferences.notice)
                .key("shortcut-notice")
                .wrap()
                .w_full(),
        )
        .child(action_button(
            "island",
            "切换灵动岛",
            ShellAction::ToggleIsland,
        ))
        .child(action_button(
            "capture",
            "取景截图",
            ShellAction::CaptureRegion,
        ))
        .child(action_button(
            "capture-translation",
            if state.handler.translation_available() {
                "截图并翻译"
            } else {
                "截图提取文字"
            },
            ShellAction::CaptureTranslation,
        ))
        .child(if state.handler.translation_available() {
            action_button(
                "translate-selection",
                "翻译当前选区",
                ShellAction::TranslateSelection,
            )
        } else {
            text("离线翻译资源不可用，可提取和复制原文")
        })
        .child(
            rune::el()
                .key("open-editor")
                .role("button")
                .label("取景或返回当前编辑")
                .w_full()
                .h(34.0)
                .hit()
                .on_press(|s: &mut DesktopAppState<H>, tx: &mut Tx| {
                    s.enqueue(ShellAction::CaptureRegion);
                    tx.request_poll();
                })
                .child(text("取景或返回当前编辑")),
        )
        .child(if state.handler.translation_available() {
            rune::el()
                .key("open-translation")
                .role("button")
                .label(if state.panel.reply.is_some() {
                    "查看译文"
                } else {
                    "手动输入或粘贴"
                })
                .h(30.)
                .hit()
                .child(text(if state.panel.reply.is_some() {
                    "查看译文"
                } else {
                    "手动输入或粘贴"
                }))
                .on_press(|s: &mut DesktopAppState<H>, _: &mut Tx| {
                    if s.selection_pending {
                        s.close_translation();
                    }
                    s.panel.open = true;
                })
        } else {
            text(format!("事件循环已运行 {} 次", state.tick_count())).key("ticks")
        })
}

pub(super) fn desktop_poll<H: DesktopCommandHandler>(
    state: &mut DesktopAppState<H>,
    _: f64,
    tx: &mut Tx,
) -> bool {
    state.ticks = state.ticks.saturating_add(1);
    let mut recorded = false;
    while let Some(action) = state.handler.poll_shortcut() {
        if state.is_visible()
            && showing_preferences(state)
            && state.preferences.record_registered(action)
        {
            recorded = true;
        } else if action == ShellAction::ToggleIsland {
            state.activate_island();
        } else {
            state.enqueue(action);
        }
    }
    let changed = state.drain_commands() || recorded;
    state.sync_interface_font(tx);
    if state.take_quit_requested() {
        tx.quit();
        return true;
    }
    state.tick_islands(std::time::Instant::now(), tx);
    changed
}

pub(crate) fn desktop_on_key<H: DesktopCommandHandler>(
    state: &mut DesktopAppState<H>,
    event: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if event.key != Key::Escape {
        return false;
    }
    if state.confirm.is_some() {
        state.dismiss_confirm();
        return true;
    }
    if state.capture_failure.take().is_some() {
        if !state.preferences.open && !state.panel.open {
            state.hide();
        }
        return true;
    }
    if state.preferences.open {
        if !state.preferences.back() {
            state.close_preferences();
        }
        return true;
    }
    if state.panel.open {
        state.dismiss_result();
        return true;
    }
    match state.shell.on_escape() {
        EscapeOutcome::Handled(crate::FocusLayer::Editor) => {
            state.close_editor();
            tx.request_poll();
            true
        }
        EscapeOutcome::Handled(_) => true,
        EscapeOutcome::PassThrough => false,
    }
}

#[doc(hidden)]
pub fn snap_surface_fixture(kind: &str) {
    struct FixtureHandler;
    impl DesktopCommandHandler for FixtureHandler {
        fn dispatch(&mut self, _: ShellAction) -> String {
            String::new()
        }
        fn poll(&mut self) -> Option<String> {
            None
        }
        fn translation_directions(&self) -> [bool; 2] {
            [true, true]
        }
        fn translation_available(&self) -> bool {
            true
        }
    }
    match kind {
        "standalone" => rune::run(AppSpec::new(
            "独立翻译预览",
            (500., 400.),
            || {
                let mut s = DesktopAppState::new(FixtureHandler);
                s.panel.receive(crate::TranslationReply {
                    input: crate::TranslationInput {
                        id: 0,
                        text: "The request timed out. Please try again later.".into(),
                        target: fb_core::SelectionLanguage::Chinese,
                    },
                    output: Some("请求超时，请稍后重试。".into()),
                });
                s.panel.open = true;
                s
            },
            desktop_view::<FixtureHandler>,
        )),
        "standalone-protected" => rune::run(AppSpec::new(
            "受保护选区兜底预览",
            (500., 380.),
            || {
                let mut s = DesktopAppState::new(FixtureHandler);
                s.panel.clear();
                s.panel.message = "受保护输入框无法读取，请手动粘贴或框选";
                s.panel.open = true;
                s
            },
            desktop_view::<FixtureHandler>,
        )),
        "failure" => rune::run(AppSpec::new(
            "取景失败预览",
            (480., 320.),
            || {
                let mut s = DesktopAppState::new(FixtureHandler);
                s.capture_failure = Some(CaptureFailure {
                    action: ShellAction::CaptureRegion,
                    message: "取景超时或目标窗口受内容保护。".into(),
                });
                s
            },
            desktop_view::<FixtureHandler>,
        )),
        "pin" => rune::run(AppSpec::new(
            "钉住译文预览",
            crate::theme::PIN_WINDOW_SIZE,
            || {
                crate::translation::Pin::preview(
                    "请求超时，请稍后重试。如果问题持续出现，请检查本地代理或服务日志。",
                    true,
                )
            },
            crate::translation::pin_view,
        )),
        "sticker" => rune::run(AppSpec::new(
            "桌面贴图预览",
            (420., 220.),
            || crate::sticker::View::preview(420, 220, true),
            crate::sticker::view,
        )),
        _ => {}
    }
}
