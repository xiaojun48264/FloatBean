//! Self-drawn Rune software update card inside FloatBean Settings.

use fb_core::{CURRENT_APP_VERSION, UpdateAction, UpdateStatus};
use rune::{Color, El, Tx, col, el, row};

use super::{PreferencesUi, card, setting, title, toggle_switch};
use crate::{DesktopAppState, DesktopCommandHandler, theme};

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else if bytes >= 1_000 {
        format!("{:.0} KB", bytes as f64 / 1_000.0)
    } else {
        format!("{bytes} B")
    }
}

fn preview_release_notes(notes: &str) -> String {
    notes
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(5)
        .collect::<Vec<_>>()
        .join("\n")
}

fn action_button<H: DesktopCommandHandler>(
    key: &'static str,
    label_text: &'static str,
    width: f32,
    primary: bool,
    on_press: impl Fn(&mut DesktopAppState<H>, &mut Tx) + 'static,
) -> El {
    let (fill, hover, ink, weight) = if primary {
        (
            theme::brand_primary(),
            theme::brand_primary_hover(),
            Color::WHITE,
            600.,
        )
    } else {
        (
            Color::BLACK.alpha(0.05),
            theme::brand_soft_hover(),
            theme::card_ink_primary(),
            500.,
        )
    };
    el().key(key)
        .role("button")
        .label(label_text)
        .size(width, 32.)
        .radius(9.)
        .center()
        .hit()
        .fill(fill)
        .hover_fill(hover)
        .child(theme::label(label_text, 13., weight, ink))
        .on_press(move |s: &mut DesktopAppState<H>, tx: &mut Tx| {
            on_press(s, tx);
            tx.request_poll();
        })
}

pub(super) fn update_card<H: DesktopCommandHandler>(ui: &PreferencesUi, reduced: bool) -> El {
    let has_pending = matches!(
        ui.update,
        UpdateStatus::Available { .. } | UpdateStatus::ReadyToInstall { .. }
    );
    let mut header = row()
        .w_full()
        .h(42.)
        .center_y()
        .border_sides([0., 0., 1., 0.], Color::BLACK.alpha(0.055))
        .child(el().w(16.))
        .child(title("软件更新", 15.))
        .child(el().w(8.))
        .child(
            row()
                .h(22.)
                .radius(6.)
                .center_y()
                .fill(Color::BLACK.alpha(0.05))
                .child(el().w(8.))
                .child(theme::label(
                    format!("v{CURRENT_APP_VERSION}"),
                    12.,
                    500.,
                    theme::card_ink_muted(),
                ))
                .child(el().w(8.)),
        )
        .child(el().grow(1.));
    if has_pending {
        header = header.child(
            row()
                .h(22.)
                .radius(6.)
                .center_y()
                .fill(theme::brand_soft())
                .child(el().w(8.))
                .child(theme::label(
                    "有新版本",
                    11.5,
                    550.,
                    theme::brand_accent_ink(),
                ))
                .child(el().w(8.)),
        );
    }
    header = header.child(el().w(16.));

    let mut body = col().w_full().padding(14.).gap(10.);
    match &ui.update {
        UpdateStatus::Idle => {
            body = body
                .child(theme::label(
                    "通过 GitHub Releases 检查并校验安装包更新",
                    13.,
                    500.,
                    theme::card_ink_muted(),
                ))
                .child(row().gap(8.).child(action_button::<H>(
                    "update-check",
                    "检查更新",
                    96.,
                    false,
                    |s, _| s.dispatch_update(UpdateAction::Check { silent: false }),
                )));
        }
        UpdateStatus::Checking => {
            body = body.child(
                theme::label(
                    "正在连接 GitHub 检查最新版本...",
                    13.,
                    500.,
                    theme::card_ink_muted(),
                )
                .key("update-status-checking"),
            );
        }
        UpdateStatus::UpToDate { current_version } => {
            body = body
                .child(
                    theme::label(
                        format!("当前已是最新版本（v{current_version}）"),
                        13.,
                        500.,
                        theme::brand_accent_ink(),
                    )
                    .key("update-status-uptodate"),
                )
                .child(row().gap(8.).child(action_button::<H>(
                    "update-check",
                    "重新检查",
                    96.,
                    false,
                    |s, _| s.dispatch_update(UpdateAction::Check { silent: false }),
                )));
        }
        UpdateStatus::Available { release } => {
            let size_hint = if release.setup_size > 0 {
                format!(" · {}", format_bytes(release.setup_size))
            } else {
                String::new()
            };
            body = body.child(
                title(format!("发现新版本 v{}{size_hint}", release.version), 14.)
                    .color(theme::brand_accent_ink()),
            );
            let notes = preview_release_notes(&release.notes);
            if !notes.is_empty() {
                body = body.child(
                    el().key("update-notes-box")
                        .w_full()
                        .padding(10.)
                        .radius(9.)
                        .fill(theme::card_surface_subtle())
                        .child(
                            theme::label(notes, 12.5, 450., theme::card_ink_primary())
                                .key("update-notes")
                                .w_full()
                                .wrap_anywhere(),
                        ),
                );
            }
            body = body.child(
                row()
                    .gap(8.)
                    .child(action_button::<H>(
                        "update-download",
                        "下载更新",
                        96.,
                        true,
                        |s, _| s.dispatch_update(UpdateAction::Download),
                    ))
                    .child(action_button::<H>(
                        "update-check",
                        "重新检查",
                        84.,
                        false,
                        |s, _| s.dispatch_update(UpdateAction::Check { silent: false }),
                    )),
            );
        }
        UpdateStatus::Downloading {
            release,
            downloaded_bytes,
            total_bytes,
        } => {
            let known_total = (*total_bytes).max(release.setup_size);
            let progress_label = if known_total > 0 {
                let frac = (*downloaded_bytes as f32 / known_total as f32).clamp(0.0, 1.0);
                let pct = (frac * 100.0).round() as u32;
                format!(
                    "正在下载 v{} · {} / {} ({pct}%)",
                    release.version,
                    format_bytes(*downloaded_bytes),
                    format_bytes(known_total)
                )
            } else {
                format!(
                    "正在下载 v{} · {}",
                    release.version,
                    format_bytes(*downloaded_bytes)
                )
            };
            let fill_weight = if known_total > 0 {
                (*downloaded_bytes as f32 / known_total as f32).clamp(0.0, 1.0)
            } else {
                0.25
            };
            let rest_weight = (1.0 - fill_weight).max(0.0);
            let mut bar = row()
                .w_full()
                .h(8.)
                .radius(4.)
                .fill(Color::BLACK.alpha(0.08));
            if fill_weight > 0.0 {
                bar = bar.child(
                    el().w(0.)
                        .grow(fill_weight)
                        .h(8.)
                        .radius(4.)
                        .fill(theme::brand_primary()),
                );
            }
            if rest_weight > 0.0 {
                bar = bar.child(el().w(0.).grow(rest_weight).h(8.));
            }
            body = body
                .child(theme::label(
                    progress_label,
                    13.,
                    500.,
                    theme::card_ink_primary(),
                ))
                .child(bar)
                .child(row().gap(8.).child(action_button::<H>(
                    "update-cancel",
                    "取消下载",
                    96.,
                    false,
                    |s, _| s.dispatch_update(UpdateAction::Cancel),
                )));
        }
        UpdateStatus::Verifying { release } => {
            body = body.child(theme::label(
                format!("正在校验 v{} 安装包 SHA-256 完整性...", release.version),
                13.,
                500.,
                theme::card_ink_muted(),
            ));
        }
        UpdateStatus::ReadyToInstall { release, .. } => {
            body = body
                .child(
                    theme::label(
                        format!(
                            "v{} 已下载并通过 SHA-256 校验，点击安装后将自动退出并重启浮豆",
                            release.version
                        ),
                        13.,
                        500.,
                        theme::brand_accent_ink(),
                    )
                    .wrap(),
                )
                .child(row().gap(8.).child(action_button::<H>(
                    "update-install",
                    "立即安装并重启",
                    132.,
                    true,
                    |s, _| s.request_update_install(),
                )));
        }
        UpdateStatus::Installing { release } => {
            body = body.child(theme::label(
                format!("正在启动 v{} 安装程序并退出当前实例...", release.version),
                13.,
                500.,
                theme::brand_accent_ink(),
            ));
        }
        UpdateStatus::Failed { message, release } => {
            let mut actions = row().gap(8.);
            if release.is_some() {
                actions = actions.child(action_button::<H>(
                    "update-download",
                    "重试下载",
                    96.,
                    true,
                    |s, _| s.dispatch_update(UpdateAction::Download),
                ));
            }
            actions = actions.child(action_button::<H>(
                "update-check",
                "重新检查",
                96.,
                false,
                |s, _| s.dispatch_update(UpdateAction::Check { silent: false }),
            ));
            body = body
                .child(
                    theme::label(message.clone(), 13., 500., theme::status_error())
                        .key("update-status-failed")
                        .wrap(),
                )
                .child(actions);
        }
    }

    card()
        .key("update-card")
        .child(header)
        .child(setting(
            "启动时自动检查更新",
            toggle_switch::<H>(
                "update-auto-check",
                "启动时自动检查更新",
                ui.value.general.auto_check_updates,
                reduced,
                |p| &mut p.general.auto_check_updates,
            ),
        ))
        .child(body)
}
