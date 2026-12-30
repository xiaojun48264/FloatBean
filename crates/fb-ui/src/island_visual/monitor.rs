//! Expanded monitor overview, metric tabs, device switcher, and sparkline plots.

use super::*;

pub(super) fn plot_fraction(v: f32, peak: f32, compress: bool) -> f32 {
    let scale = |v: f32| if compress { (v / 1_000.).ln_1p() } else { v };
    (scale(v) / scale(peak)).clamp(0., 1.)
}

fn plot(s: &IslandOverlayState, i: usize, w: f32, h: f32, grid: bool) -> El {
    let a = &s.monitor.trends[i];
    let b = &s.monitor.secondary[i];
    let peak = if i < 3 {
        1.
    } else {
        a.iter()
            .chain(b)
            .filter_map(|(_, value)| *value)
            .fold(1_f32, f32::max)
    };
    // Both lanes share a log1p scale during large bursts, including zero.
    let compress = i >= 3 && peak > 100_000.;
    let mut shape = Shape::new();
    if grid {
        for j in 0..=3 {
            let y = h * j as f32 / 3.;
            shape = shape.line(
                [0., y],
                [w, y],
                0.65,
                LineCap::Butt,
                Color::WHITE.alpha(0.10),
            );
        }
    }
    for (series, ink) in [(a, if i == 2 { blue() } else { mint() }), (b, orange())] {
        let line = |shape: Shape, points: &[[f32; 2]]| {
            if points.is_empty() {
                return shape;
            }
            if points.len() == 1 {
                return shape.line(
                    points[0],
                    [points[0][0] + 0.1, points[0][1]],
                    2.,
                    LineCap::Round,
                    ink,
                );
            }
            // Interpolate only between contiguous samples. The controls stay
            // within the interval, so a rounded peak never exceeds its reading.
            let mut path = Path::new().move_to(points[0]);
            for pair in points.windows(2) {
                let ([x0, y0], [x1, y1]) = (pair[0], pair[1]);
                let dx = (x1 - x0) * 0.32;
                path = path.cubic_to([x0 + dx, y0], [x1 - dx, y1], pair[1]);
            }
            let area = path
                .clone()
                .line_to([points.last().unwrap()[0], h])
                .line_to([points[0][0], h])
                .close();
            shape
                .fill_path_gradient(
                    &area,
                    ShapeGradient::linear(
                        [0., 0.],
                        [0., h],
                        [(0., ink.alpha(0.25)), (1., ink.alpha(0.0))],
                    ),
                )
                .stroke_path(&path, if grid { 1.9 } else { 1.6 }, LineCap::Round, ink)
        };
        let mut segment = Vec::new();
        let mut previous = None;
        for &(age, value) in series {
            if value.is_none() || previous.is_some_and(|last: u32| last.saturating_sub(age) > 2_000)
            {
                shape = line(shape, &segment);
                segment.clear();
            }
            if let Some(v) = value {
                let x = (w - 3.) * (1. - age as f32 / 60_000.);
                segment.push([x, (1. - plot_fraction(v, peak, compress)) * h]);
            }
            previous = Some(age);
        }
        shape = line(shape, &segment);
        if let Some(&p) = segment.last() {
            let dot = [p[0] + 0.05, p[1]];
            shape = shape
                .line(p, dot, 10., LineCap::Round, ink.alpha(0.16))
                .line(p, dot, 5.5, LineCap::Round, ink);
        }
    }
    let chart = canvas(shape.view_box(w, h)).size(w, h);
    if grid && compress {
        el().size(w, h)
            .child(chart)
            .child(label("对数刻度", 10., 450., secondary()).absolute(w - 48., 3.))
    } else {
        chart
    }
}
fn metric_button(i: usize, w: f32, h: f32) -> El {
    el().key(format!("monitor-{i}"))
        .role("button")
        .label(format!("查看{}详情", METRIC_LABELS[i]))
        .size(w, h)
        .hit()
        .radius(8.)
        .hover_fill(Color::WHITE.alpha(0.06))
        .on_press(move |s: &mut IslandOverlayState, _: &mut Tx| {
            s.detail = Some(i);
            s.device_menu = false;
            // A deliberate click upgrades passive hover to keyboard navigation.
            if !s.active {
                send(s, MonitorAction::Open);
            }
        })
}
fn caption(s: &IslandOverlayState) -> El {
    let oldest = s
        .monitor
        .trends
        .iter()
        .enumerate()
        .filter(|(i, _)| s.detail.is_none_or(|index| index == *i))
        .flat_map(|(i, a)| a.iter().chain(&s.monitor.secondary[i]))
        .filter_map(|&(age, v)| v.map(|_| age))
        .max();
    let t = match oldest {
        _ if s.monitor.paused => "已暂停".to_owned(),
        Some(age) if age < 59_000 => format!("已记录 {} 秒", age / 1_000 + 1),
        _ => "最近 60 秒".to_owned(),
    };
    action("monitor-pause", 84., 30., MonitorAction::Pause)
        .label(if s.monitor.paused {
            "恢复采样"
        } else {
            "暂停采样"
        })
        .child(label(&t, 13., 430., secondary()))
}
fn collapse() -> El {
    action("monitor-collapse", 32., 32., MonitorAction::Toggle)
        .label("收起灵动岛")
        .child(stroke("M4 13 L10 7 L16 13", secondary(), 19.))
        .absolute(437., 14.)
}
fn reduced_motion(s: &IslandOverlayState) -> bool {
    s.animation == IslandAnimation::Fade || s.prefs.reduced_motion
}

// The detail sheet travels the full width over the dimming overview, which
// moves only 35% as far. Keep both inside the island's existing rounded clip.
pub(super) fn monitor_page(s: &IslandOverlayState, page: El) -> El {
    let slide = Curve::tween(0.39, Easing::cubic(0.33, 0., 0.67, 1.));
    let page = if reduced_motion(s) {
        let fade = Curve::ease_in_out(0.14);
        page.transition(Transition::opacity())
            .transition_motion(fade, fade)
    } else if s.detail.is_some_and(|i| i < METRIC_LABELS.len()) {
        page.paint_order(1)
            .transition(Transition::offset(492., 0.).fade_last(0.02))
            .transition_motion(slide, slide)
    } else {
        page.transition(Transition::offset(-172., 0.).combined(Transition::opacity()))
            .transition_motion(slide, slide)
            .transition_opacity_motion(
                Curve::tween(0.39, Easing::EASE_OUT),
                // Dim the outgoing hover tint early while keeping the full slide duration.
                Curve::tween(0.39, Easing::EASE_OUT),
            )
    };
    el().key("monitor-pages")
        .size(492., 297.)
        .mount_whole()
        .child(page.absolute(0., 0.))
}

pub(super) fn overview(s: &IslandOverlayState) -> El {
    let m = &s.monitor;
    let mut panel = el().key("monitor-overview").size(492.,297.)
        .child(logo(29.).absolute(28.5,15.5))
        .child(label("浮豆",18.,600.,Color::WHITE).absolute(66.5,17.5))
        .child(caption(s).absolute(111.,16.))
        .child(action("monitor-settings",32.,32.,MonitorAction::Settings).label("灵动岛设置").absolute(401.,14.)
            .child(stroke("M8 3 L8.5 1 H11.5 L12 3 14 4 16 3 18 5 17 7 18 9 19.5 9 V12 L17.5 12.5 16.5 14.5 17.5 16 15.5 18 13.5 17 11.8 17.5 11 19 H8.5 L8 17 6 16.5 4 17.5 2 15.5 3 13.5 2.3 11.5 0.7 11 V8.5 L3 8 3.5 6 2.7 4.2 4.7 2.2 6.5 3.3 Z M13 10 A3 3 0 1 1 7 10 A3 3 0 1 1 13 10", secondary(),17.)))
        .child(collapse());
    if s.shortcut_warning {
        panel = panel.child(
            action("shortcut-conflict", 144., 30., MonitorAction::Settings)
                .absolute(254., 14.)
                .child(label("快捷键不可用 · 改绑", 12., 550., orange())),
        );
    }
    let enter = Curve::tween_proportional(0.10, Easing::EASE_OUT);
    let leave = Curve::tween_proportional(0.08, Easing::EASE_OUT);
    for (i, x, ink) in [(0, 18., mint()), (2, 248., blue())] {
        let v = reading(m, i);
        panel = panel.child(
            metric_button(i, 226., 85.5)
                .absolute(x, 50.5)
                .radius(13.)
                .fill(ink.alpha(0.))
                .hover_fill(ink.alpha(0.14))
                .hover_motion(enter, leave)
                .child(label(METRIC_LABELS[i], 15., 700., ink).absolute(11.5, 13.))
                .child(
                    reading_label(v, if v.len() > 6 { 18. } else { 24.5 }, 710.)
                        .absolute(63.5, 4.5),
                )
                .child(plot(s, i, 205., 36., false).absolute(11., 40.5)),
        );
    }
    let mut track = el()
        .size(296., 10.)
        .radius(5.)
        .fill(Color::srgb(0x262626))
        .absolute(68., 11.);
    if let Some(v) = m.memory_fraction.filter(|_| !m.paused) {
        track = track.child(
            el().size(296. * v.clamp(0., 1.), 10.)
                .radius(5.)
                .fill(mint()),
        );
    }
    panel = panel.child(
        metric_button(1, 436., 31.)
            .absolute(29., 136.)
            .child(label("内存", 15., 425., Color::WHITE).absolute(0., 6.))
            .child(track)
            .child(el().size(56., 31.).absolute(390., 0.).center().child(label(
                reading(m, 1),
                14.,
                500.,
                Color::WHITE,
            ))),
    );
    for (i, first, second, y) in [(3, "读", "写", 167.), (4, "↓", "↑", 198.)] {
        let mut metric = metric_button(i, 436., 30.)
            .absolute(29., y)
            .child(label(METRIC_LABELS[i], 15., 425., Color::WHITE).absolute(0., 6.));
        for (j, title, x) in [(0, first, 69.), (1, second, 247.)] {
            let rate = &m.rates[i - 3][j];
            let value = if m.paused || rate.is_empty() {
                reading(m, i)
            } else {
                rate
            };
            metric = metric
                .child(label(title, 14., 420., secondary()).absolute(x + 1., 7.))
                .child(reading_label(value, 14., 410.).absolute(x + 24., 7.5));
        }
        panel = panel.child(metric);
    }
    let capture = action("monitor-capture", 212., 36., MonitorAction::Capture(false))
        .label("截图")
        .radius(18.)
        .fill(Color::srgb(0x242426))
        .hover_fill(Color::srgb(0x333335))
        .child(
            row()
                .gap(8.)
                .center_y()
                .child(stroke(
                    "M1 5 H13 Q15 5 15 7 V19 M5 1 V13 Q5 15 7 15 H19",
                    Color::WHITE,
                    21.,
                ))
                .child(label("截图", 15., 650., Color::WHITE)),
        );
    let title = if s.translation_allowed {
        "截图翻译"
    } else {
        "截图提取文字"
    };
    let extraction=action("monitor-extract",212.,36.,MonitorAction::Capture(true)).label(title).radius(18.)
        .fill(mint()).hover_fill(Color::srgb(0xbbffc1))
        .child(row().gap(8.).center_y()
            .child(stroke("M7 14 H2 V2 H13 V6 M4 6 H9 M6 4 V6 M8 6 Q7 9 4 11 M5 8 L7 10 M8 7 H19 V18 H8 Z M11 15 L13.5 10 L16 15 M12 13.5 H15",Color::BLACK,21.))
            .child(label(title,15.,650.,Color::BLACK)));
    monitor_page(
        s,
        panel
            .child(
                el().absolute(28., 233.)
                    .size(436., 1.)
                    .fill(Color::WHITE.alpha(0.13)),
            )
            .child(capture.absolute(28., 246.))
            .child(extraction.absolute(251., 246.)),
    )
}
fn device_title(m: &MonitorView, i: usize, index: usize) -> String {
    if let Some(name) = m.device_names[i].get(index) {
        return name.clone();
    }
    format!("{} {index}", METRIC_LABELS[i])
}
fn device_menu(s: &IslandOverlayState, i: usize) -> El {
    let choices = &s.monitor.devices[i];
    // Keep the popup in the same hover tree as the panel, including its scroll region.
    let mut menu = col()
        .key("monitor-devices")
        .absolute(51., 47.)
        .w(164.)
        .h((choices.len().clamp(1, 5) as f32) * 32. + 8.)
        .padding(4.)
        .radius(13.)
        .fill(Color::srgb(0x242426))
        .scroll(rune::ScrollSpec::default());
    if choices.is_empty() {
        return menu.child(label("暂无可用设备", 14., 550., secondary()));
    }
    for (index, generation) in choices.iter().copied().enumerate() {
        let selected = Some(index) == s.monitor.selected[i];
        menu = menu.child(
            el().key(format!("monitor-device-{index}"))
                .role("button")
                .label(format!(
                    "{}{}",
                    device_title(&s.monitor, i, index),
                    if selected { "，已选中" } else { "" }
                ))
                .size(156., 32.)
                .hit()
                .center()
                .radius(9.)
                .fill(Color::WHITE.alpha(if selected { 0.10 } else { 0.0 }))
                .hover_fill(Color::WHITE.alpha(0.14))
                .child(label(
                    &device_title(&s.monitor, i, index),
                    14.,
                    550.,
                    if selected { mint() } else { Color::WHITE },
                ))
                .on_press(move |s: &mut IslandOverlayState, _: &mut Tx| {
                    s.device_menu = false;
                    send(s, MonitorAction::SelectDevice(i, generation));
                }),
        );
    }
    menu
}

fn monitor_tabs(s: &IslandOverlayState, selected: usize) -> El {
    const ORDER: [usize; 5] = [0, 2, 1, 3, 4];
    let slot = ORDER.iter().position(|&i| i == selected).unwrap_or(0);
    // One persistent highlight, below all five labels. Frames 418–443 show
    // a continuous flight with 2.3% overshoot, even across the middle tab.
    let (slide, label_motion) = if reduced_motion(s) {
        (Curve::Instant, Curve::linear(0.08).into())
    } else {
        (
            Curve::Spring(Spring::from_response(0.303, 0.77)),
            Curve::linear(0.017).delay(0.14),
        )
    };
    let mut tabs = el()
        .key("monitor-tabs")
        .absolute(29., 53.)
        .size(434., 32.)
        .radius(16.)
        .clip_rounded(16.)
        .fill(Color::srgb(0x19191b))
        .child(
            el().key("monitor-tab-indicator")
                .absolute(2. + slot as f32 * 86., 2.5)
                .size(86., 27.)
                .radius(13.5)
                .fill(Color::srgb(0x38393c))
                .frame_motion(slide),
        );
    for (slot, i) in ORDER.into_iter().enumerate() {
        tabs = tabs.child(
            el().key(format!("monitor-tab-{i}"))
                .role("button")
                .label(METRIC_LABELS[i])
                .absolute(2. + slot as f32 * 86., 2.)
                .size(86., 28.)
                .hit()
                .center()
                .child(
                    label(METRIC_LABELS[i], 13.5, 600., Color::WHITE)
                        .opacity(if i == selected { 1. } else { 0.68 })
                        .opacity_motion(label_motion),
                )
                .on_press(move |s: &mut IslandOverlayState, _: &mut Tx| {
                    s.detail = Some(i);
                    s.device_menu = false;
                }),
        );
    }
    tabs
}

pub(super) fn details(s: &IslandOverlayState, i: usize) -> El {
    let m = &s.monitor;
    let page = el()
        .key("monitor-details")
        .size(492., 297.)
        .mount_whole()
        .child(
            el().key("monitor-back")
                .role("button")
                .label("返回性能总览")
                .absolute(21., 14.)
                .size(32., 32.)
                .center()
                .hit()
                .child(stroke("M13 2 L5 10 L13 18", Color::WHITE, 19.))
                .on_press(|s: &mut IslandOverlayState, _: &mut Tx| {
                    s.detail = None;
                    s.device_menu = false;
                }),
        )
        .child(caption(s).absolute(345., 15.5))
        .child(collapse());
    let title = m.selected[i]
        .filter(|_| i >= 2)
        .map_or_else(|| METRIC_LABELS[i].to_owned(), |n| device_title(m, i, n));
    let mut head = row()
        .key("monitor-device")
        .absolute(59., 14.5)
        .size(160., 32.)
        .gap(10.)
        .center_y()
        .child(
            label(&title, 17., 700., Color::WHITE)
                .key(format!("monitor-title-{i}"))
                .transition(Transition::opacity())
                .exit_delay(0.04)
                .enter_delay(0.12)
                .transition_motion(
                    Curve::tween(0.08, Easing::EASE_OUT),
                    Curve::tween(0.08, Easing::EASE_IN),
                ),
        );
    if i >= 2 {
        head = head
            .role("button")
            .label(format!(
                "{}，{}设备列表",
                title,
                if s.device_menu { "收起" } else { "展开" }
            ))
            .hit()
            .child(stroke("M3 7 L10 14 L17 7", secondary(), 14.))
            .on_press(|s: &mut IslandOverlayState, _: &mut Tx| s.device_menu = !s.device_menu);
    }
    let mut page = page
        .child(head)
        .child(monitor_tabs(s, i))
        .child(detail_readings(s, i));
    if s.device_menu && i >= 2 {
        page = page.child(device_menu(s, i));
    }
    monitor_page(
        s,
        el().key("monitor-detail-sheet")
            .size(492., 297.)
            .fill(Color::BLACK)
            .child(page),
    )
}

fn detail_readings(s: &IslandOverlayState, i: usize) -> El {
    let m = &s.monitor;
    // Keep the chart, figures and footer together as the previous readings
    // fade out, so layout interpolation cannot move old values into new rows.
    let mut panel = el()
        .key(format!("monitor-readings-{i}"))
        .absolute(0., 0.)
        .size(492., 297.)
        .transition(Transition::opacity())
        .exit_delay(0.04)
        .enter_delay(0.16)
        .transition_motion(
            Curve::tween(0.12, Easing::EASE_OUT),
            Curve::tween(0.12, Easing::EASE_IN),
        );
    if i < 3 {
        let name = ["CPU 占用率", "内存使用率", "GPU 占用率"][i];
        let value = if m.paused || m.detail_values[i].is_empty() {
            reading(m, i)
        } else {
            &m.detail_values[i]
        };
        panel = panel
            .child(
                label(name, 14.5, 600., if i == 2 { blue() } else { mint() }).absolute(30., 110.5),
            )
            .child(reading_label(value, 25.5, 725.).absolute(134., 101.));
    } else {
        for (j, x, ink) in [(0, 30., mint()), (1, 264., orange())] {
            let title = if i == 3 {
                ["读取", "写入"][j]
            } else {
                ["下载", "上传"][j]
            };
            let value = &m.rates[i - 3][j];
            let value = if m.paused || value.is_empty() {
                reading(m, i)
            } else {
                value
            };
            panel = panel
                .child(el().absolute(x, 115.).size(8., 8.).radius(4.).fill(ink))
                .child(label(title, 14.5, 600., ink).absolute(x + 18., 110.))
                .child(
                    reading_label(value, if value.len() > 10 { 15. } else { 19. }, 710.)
                        .absolute(x + 64., 107.),
                );
        }
    }
    panel = panel.child(plot(s, i, 430., 92., true).absolute(30., 144.));
    let value = |v: &str| {
        if m.paused {
            "已暂停".to_owned()
        } else if v.is_empty() {
            "不可用".to_owned()
        } else {
            v.to_owned()
        }
    };
    let detail = value(&m.details[i]);
    let extra = value(&m.extra[i]);
    if i == 0 {
        panel = panel.child(
            action("monitor-cpu-next", 432., 32., MonitorAction::Cycle(0))
                .label(format!("{extra}，{detail}，查看下一组逻辑处理器"))
                .absolute(29., 247.)
                .child(
                    row()
                        .gap(18.)
                        .center_y()
                        .child(label(&extra, 13., 500., secondary()))
                        .child(label(&detail, 14., 600., Color::WHITE))
                        .child(stroke("M7 4 L13 10 L7 16", secondary(), 14.)),
                ),
        );
    } else if i == 2 {
        // Keep both memory classes independent even when only one counter is available.
        let shared = value(&m.shared_gpu_memory);
        for (x, name, reading, key) in [
            (30., "专用显存", detail, "gpu-dedicated"),
            (222., "共享显存", shared, "gpu-shared"),
            (375., "温度", extra, "gpu-temperature"),
        ] {
            panel = panel.child(
                row()
                    .key(key)
                    .absolute(x, 250.)
                    .h(28.)
                    .center_y()
                    .gap(7.)
                    .child(label(name, 13., 430., secondary()))
                    .child(reading_label(
                        &reading,
                        if reading.len() > 14 { 11. } else { 13.5 },
                        700.,
                    )),
            );
        }
    } else {
        let (a, b) = match i {
            1 => ("已用 / 总计", "可用"),
            3 if m.all_disks => ("最高活动", ""),
            3 => ("活动时间", ""),
            _ => ("下载峰值", "上传峰值"),
        };
        panel = panel.child(
            row()
                .absolute(30., 250.)
                .size(228., 28.)
                .center_y()
                .gap(19.)
                .child(label(a, 13.5, 430., secondary()).w(59.))
                .child(reading_label(&detail, 15., 700.)),
        );
        if i == 3 {
            let mut volumes = col()
                .key("monitor-volume-space")
                .absolute(256., 250.)
                .size(208., 32.)
                .scroll(rune::ScrollSpec::default());
            // Show one volume at a time without eliding the label or its unit.
            for line in extra.split("    ") {
                let content = if let Some((name, free)) = line.split_once("  ") {
                    row()
                        .center_y()
                        .gap(18.)
                        .child(label(name, 13.5, 430., secondary()).w(54.))
                        .child(reading_label(
                            free,
                            if free.len() > 13 { 12.5 } else { 15. },
                            690.,
                        ))
                } else {
                    label(
                        if line == "不可用" {
                            "卷空间不可用"
                        } else {
                            line
                        },
                        14.,
                        450.,
                        secondary(),
                    )
                };
                volumes = volumes.child(el().size(208., 28.).center_y().child(content));
            }
            panel = panel.child(volumes);
        } else {
            panel = panel.child(
                row()
                    .absolute(285., 250.)
                    .size(179., 28.)
                    .center_y()
                    .gap(20.)
                    .child(label(b, 13.5, 430., secondary()).w(if i == 4 { 56. } else { 30. }))
                    .child(reading_label(&extra, 15., 700.)),
            );
        }
    }
    panel
}
