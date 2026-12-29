//! The compact view, activity and detail pages share one surface and one time series.
use super::*;
use crate::island_motion::extra_width;
use fb_core::{IslandMetric, IslandMode, IslandPreferences};
use rune::{
    AnimExt, Curve, Easing, FillRule, LineCap, Path, Shape, ShapeGradient, Spring, TextStyle,
    Transition, Tx, canvas,
};
use std::f32::consts::{FRAC_PI_2, TAU};

fn mint() -> Color {
    Color::srgb(0x98f6a1)
}
fn blue() -> Color {
    Color::srgb(0x90b3ff)
}
fn orange() -> Color {
    Color::srgb(0xffbe70)
}
fn secondary() -> Color {
    Color::srgb(0xb6b6bc)
}
fn label(value: &str, size: f32, weight: f32, ink: Color) -> El {
    text(value).font(TextStyle::new(size, weight)).color(ink)
}
fn reading_label(value: &str, size: f32, weight: f32) -> El {
    label(value, size, weight, Color::WHITE).font_features([(*b"tnum", 1)])
}
fn send(s: &IslandOverlayState, action: MonitorAction) {
    if let Some(cb) = &s.control.0 {
        cb(action);
    }
}
pub(crate) fn island_key(s: &mut IslandOverlayState, key: &rune::KeyEvent, _: &mut Tx) -> bool {
    // The native keyboard grant can arrive before the opening animation
    // swaps the compact content for the overview.
    if key.key != rune::Key::Escape || !s.active {
        return false;
    }
    if !std::mem::take(&mut s.device_menu) && s.detail.take().is_none() {
        send(s, MonitorAction::Escape);
    }
    true
}

pub(crate) fn logo(size: f32) -> El {
    // Use the original vector outline and cut-out, scaled to the visible ink.
    const SVG: &str = include_str!("../../../assets/brand/FloatBean.svg");
    let path = SVG
        .split_once(" d=\"")
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0;
    let shape = Shape::new()
        .fill_svg_with(path, FillRule::EvenOdd, mint())
        .view_box(48., 36.);
    el().size(size, size)
        .child(
            canvas(shape)
                .size(size, size * 0.75)
                .absolute(0., size * 0.15),
        )
        .child(
            el().size(size * 0.1375, size * 0.1375)
                .absolute(size * 0.848, size * 0.12)
                .radius(size * 0.07)
                .fill(mint()),
        )
}

fn metric_id(metric: IslandMetric) -> usize {
    match metric {
        IslandMetric::Cpu => 0,
        IslandMetric::Memory => 1,
        IslandMetric::Gpu => 2,
        IslandMetric::Disk => 3,
        IslandMetric::Network => 4,
    }
}
fn reading(m: &MonitorView, index: usize) -> &str {
    if m.paused {
        "已暂停"
    } else if m.values[index].is_empty() {
        "--"
    } else {
        &m.values[index]
    }
}
fn capsule(prefs: &IslandPreferences, m: &MonitorView) -> El {
    let total = 230. + extra_width(prefs);
    let mut body = el()
        .size(total, 37.)
        .child(logo(24.).absolute(15.5, 7.).key("island-logo"));
    let count = prefs.primary_metrics.len();
    let pair = count > 1;
    for (pos, metric) in prefs.primary_metrics.iter().copied().take(5).enumerate() {
        let i = metric_id(metric);
        let tint = [mint(), mint(), blue(), orange(), blue()][i];
        let value = reading(m, i);
        let (x, width) = match count {
            1 => (73., 133.),
            2 => (50. + pos as f32 * 94., 76.),
            _ => {
                let step = (total - 47.) / count as f32;
                (47. + pos as f32 * step, step - 6.)
            }
        };
        if pos > 0 {
            let key = if pos == 1 {
                "island-divider".into()
            } else {
                format!("island-divider-{pos}")
            };
            body = body.child(
                el().key(key)
                    .absolute(x - if count == 2 { 11. } else { 4. }, 12.)
                    .size(1., 13.)
                    .fill(Color::WHITE.alpha(0.24)),
            );
        }
        let size = if pair && i == 4 && value.len() >= 7 {
            9.5
        } else if !pair {
            14.
        } else if value.len() > 5 {
            10.5
        } else if value.len() >= 4 {
            12.5
        } else {
            14.
        };
        let key = [
            "island-cpu",
            "island-memory",
            "island-gpu",
            "island-disk",
            "island-network",
        ][i];
        body = body.child(
            row()
                .key(key)
                .absolute(x, 0.5)
                .size(width, 37.)
                .center_y()
                .gap(if i == 4 || count > 2 { 3. } else { 7. })
                .child(label(
                    METRIC_LABELS[i],
                    if count > 2 { 12. } else { 13.7 },
                    720.,
                    tint,
                ))
                .child(
                    reading_label(value, size, 415.)
                        .key(format!("{key}-value"))
                        .truncate(),
                ),
        );
    }
    body
}
pub(crate) fn preview_capsule(prefs: &IslandPreferences, monitor: &MonitorView) -> El {
    capsule(prefs, monitor).fill(Color::BLACK).radius(18.5)
}
fn action(key: &str, width: f32, height: f32, action: MonitorAction) -> El {
    el().key(key.to_owned())
        .role("button")
        .hit()
        .size(width, height)
        .center()
        .radius(9.)
        .hover_fill(Color::WHITE.alpha(0.10))
        .on_press(move |s: &mut IslandOverlayState, _: &mut Tx| send(s, action))
}
fn stroke(d: &str, ink: Color, size: f32) -> El {
    canvas(
        Shape::new()
            .stroke_svg(d, 1.65, LineCap::Round, ink)
            .view_box(20., 20.),
    )
    .size(size, size)
}

fn plot_fraction(v: f32, peak: f32, compress: bool) -> f32 {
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
fn monitor_page(s: &IslandOverlayState, page: El) -> El {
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

fn overview(s: &IslandOverlayState) -> El {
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

fn details(s: &IslandOverlayState, i: usize) -> El {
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

fn progress(s: &IslandOverlayState, diameter: f32) -> El {
    let start = -FRAC_PI_2
        + if s.progress.is_none() {
            s.ring_phase * TAU
        } else {
            0.
        };
    // The rotating indeterminate arc in the reference spans about 260°.
    // A known job percentage always supersedes this decorative sweep.
    let sweep = s.progress.map_or(260. / 360., |p| p.min(100) as f32 / 100.) * TAU;
    let arc = Shape::new()
        .stroke_path(
            &Path::arc([14., 14.], 12., 0., TAU),
            1.4,
            LineCap::Round,
            mint().alpha(0.11),
        )
        .stroke_path(
            &Path::arc([14., 14.], 12., start, start + sweep),
            1.65,
            LineCap::Round,
            mint(),
        );
    let k = diameter / 37.;
    rounded_surface(diameter, diameter, diameter / 2.)
        .key("island-activity")
        .child(
            canvas(arc.view_box(28., 28.))
                .key("island-progress")
                .size(28. * k, 28. * k)
                .absolute(4.5 * k, 4.5 * k),
        )
        .child(
            el().size(diameter, diameter)
                .absolute(0., 0.5 * k)
                .center()
                .child(label("译", 11. * k, 500., Color::WHITE)),
        )
}
fn completion(message: &str) -> El {
    let mut content = el().size(265., 46.).key("island-completion").child(
        el().absolute(20.5, 13.)
            .size(20., 20.)
            .radius(10.)
            .fill(mint())
            .center()
            .child(stroke("M3 10 L8 15 L17 5", Color::BLACK, 15.)),
    );
    if message == "翻译完成" {
        content = content
            .child(label(message, 15., 600., Color::WHITE).absolute(54., 14.))
            .child(
                action(
                    "island-view-translation",
                    103.,
                    34.,
                    MonitorAction::ViewTranslation,
                )
                .label("查看译文")
                .absolute(149., 6.)
                .child(
                    row()
                        .center_y()
                        .gap(8.)
                        .child(label("查看译文", 12.75, 550., mint()))
                        .child(stroke("M5 13 L15 3 M6 3 H15 V12", mint(), 16.)),
                ),
            );
    } else {
        content = content.child(
            label(message, 14., 600., Color::WHITE)
                .absolute(54., 12.)
                .w(193.)
                .truncate(),
        );
    }
    content
}
// Rune's native overlay input uses rectangles. Narrow the ends of each band so
// the transparent corners and the gap before the progress ring stay pass-through.
fn rounded_surface(w: f32, h: f32, r: f32) -> El {
    let mut root = el().size(w, h).radius(r).clip_rounded(r).fill(Color::BLACK);
    let bands = 10;
    for i in 0..bands {
        let y = r * i as f32 / bands as f32;
        let inset = r - (r * r - (r - y).powi(2)).max(0.).sqrt();
        for offset in [y, h - y - r / bands as f32] {
            root = root.child(
                el().absolute(inset, offset)
                    .size((w - 2. * inset).max(1.), r / bands as f32)
                    .hit(),
            );
        }
    }
    if h > 2. * r {
        root = root.child(el().absolute(0., r).size(w, h - 2. * r).hit());
    }
    root
}

pub(crate) fn island_window_view(s: &IslandOverlayState, _: &mut Cx<IslandOverlayState>) -> El {
    let (width, height) = super::ISLAND_CANVAS;
    let (surface, size) = island_surface(s);
    let extra = extra_width(&s.prefs);
    let inset = (width - extra - super::island_window_size((size.0 - extra, size.1)).0) / 2.;
    // Only the rounded surface contributes native input regions.
    let mut host = el().size(width, height).child(surface.absolute(inset, 0.));
    if s.frame.is_none() && !s.expanded {
        // Rune resolves Windows fallback fonts asynchronously. Shape the
        // Chinese title at initial layout, while only the Latin readings are
        // visible, so the first panel frame already has its glyphs.
        host = host.child(
            label("浮豆", 18., 600., Color::WHITE)
                .absolute(width / 2., 0.)
                .opacity(0.),
        );
    }
    host
}

pub fn island_overlay_view(s: &IslandOverlayState, _: &mut Cx<IslandOverlayState>) -> El {
    island_surface(s).0
}

fn island_surface(s: &IslandOverlayState) -> (El, (f32, f32)) {
    use crate::island_motion::Face;
    let complete = s
        .completion
        .as_deref()
        .filter(|_| s.prefs.show_activity && !s.expanded);
    let busy = complete.is_none() && !s.expanded && s.prefs.show_activity && !s.activity.is_empty();
    let face = if s.expanded {
        Face::Overview
    } else if busy {
        Face::Progress
    } else if complete.is_some() {
        Face::Completed
    } else {
        Face::Compact
    };
    let extra = extra_width(&s.prefs);
    let (w, h) = s.frame.unwrap_or_else(|| face.sized(extra));
    // Both the normal and completed capsules have semicircular ends.
    let radius = (h / 2.).min(23. + (h - 46.).max(0.) * (27. / 251.));
    let content = if let Some(value) = complete {
        completion(value)
    } else if s.expanded {
        if let Some(i) = s.detail.filter(|&i| i < 5) {
            details(s, i)
        } else {
            overview(s)
        }
    } else {
        capsule(&s.prefs, &s.monitor)
    };
    let fade = s.animation == IslandAnimation::Fade;
    // A progress transition only changes the space beside the readouts.
    // Never stretch or blank the main capsule while the ring arrives.
    let sliding = s.prefs.show_activity
        && !fade
        && !s.expanded
        && complete.is_none()
        && h == Face::Compact.sized(extra).1
        && w > Face::Compact.sized(extra).0
        && w <= Face::Progress.sized(extra).0;
    let body_w = if sliding {
        Face::Compact.sized(extra).0
    } else if busy {
        w - 43. * s.opacity
    } else {
        w
    };
    let (content_w, content_h) = if busy {
        Face::Compact.sized(extra)
    } else {
        face.sized(extra)
    };
    // Keep every row in the silhouette as the panel recedes. The upper
    // midpoint, including the scale pivot, stays on the capsule's axis.
    let fit = (body_w / content_w).min(h / content_h);
    let zoom = if s.expanded { fit } else { fit.min(1.) };
    let body = rounded_surface(body_w, h, radius).key("island-body").child(
        content
            .absolute((body_w - content_w) / 2., 0.)
            .origin(0.5, 0.)
            .scale(zoom)
            .opacity(if fade || sliding { 1. } else { s.opacity }),
    );
    let mut root = el()
        .key("island-surface")
        .size(w, h)
        .on_hover_change(hover)
        .opacity(if fade { s.opacity } else { 1. })
        .child(body.absolute(0., 0.));
    let scale = if sliding {
        ((w - body_w) / 43.).clamp(0., 1.)
    } else if busy {
        1.
    } else {
        0.
    };
    if scale > 0.15 {
        let diameter = 37. * scale;
        root = root.child(
            progress(s, diameter)
                .absolute(w - diameter, (37. - diameter) / 2.)
                .opacity(if sliding {
                    scale
                } else if fade {
                    1.
                } else {
                    s.opacity
                }),
        );
    }
    if !s.expanded && s.prefs.interaction_mode != IslandMode::Hover {
        root = root
            .on_long_press(|s: &mut IslandOverlayState, _, _: &mut Tx| send(s, MonitorAction::Open))
            .long_press_delay(std::time::Duration::from_millis(
                fb_core::LONG_PRESS_DELAY_MS,
            ));
    }
    (root, (w, h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};
    use std::sync::{
        Arc,
        mpsc::{self, Receiver},
    };

    type App = Runtime<IslandOverlayState>;
    fn render(mut state: IslandOverlayState) -> (App, Receiver<MonitorAction>) {
        let (tx, rx) = mpsc::channel();
        state.control.0 = Some(Arc::new(move |action| {
            let _ = tx.send(action);
        }));
        let mut rt = Runtime::new(state, island_overlay_view, (492., 297.), Env::new(true, 1.));
        rt.frame(0.);
        (rt, rx)
    }
    fn click(rt: &mut App, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        assert!(x > 0. && x < 492. && y > 0. && y < 297., "clipped {key}");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    }
    fn advance(rt: &mut App, frames: usize) {
        for _ in 0..frames {
            rt.frame(1. / 60.);
        }
    }
    #[test]
    fn revealing_the_ring_keeps_readings_fixed_and_completion_has_its_own_footprint() {
        let mut state = IslandOverlayState::default();
        state.monitor.values[0] = "100%".into();
        state.monitor.values[2] = "100%".into();
        let (reference, _) = render(state.clone());
        let [left, _, width, _] = reference.presented("island-cpu-value").unwrap().0;
        let [divider, _, line, _] = reference.presented("island-divider").unwrap().0;
        let right = reference.presented("island-gpu").unwrap().0[0];
        assert!(divider - left - width >= 6. && right - divider - line >= 6.);
        for width in [240., 251.5, 273.] {
            state.frame = Some((width, 37.));
            state.opacity = 0.2;
            state.activity = "翻译中".into();
            let (rt, _) = render(state.clone());
            for key in [
                "island-body",
                "island-cpu-value",
                "island-divider",
                "island-gpu-value",
            ] {
                assert_eq!(
                    rt.presented(key).unwrap().0,
                    reference.presented(key).unwrap().0
                );
            }
            let [x, _, w, h] = rt.presented("island-activity").unwrap().0;
            assert!(x > 230. && (w - h).abs() < 0.1 && (x + w - width).abs() < 0.1);
        }
        state.prefs.show_activity = false;
        let (rt, _) = render(state.clone());
        assert!(rt.find("island-activity").is_none());
        state.prefs.show_activity = true;
        state.completion = Some("翻译完成".into());
        state.frame = None;
        state.opacity = 1.;
        let (rt, _) = render(state);
        assert_eq!(rt.presented("island-body").unwrap().0, [0., 0., 265., 46.]);
        assert!(rt.find("island-activity").is_none());
    }
    #[test]
    fn pointer_visits_emit_one_enter_and_one_leave_even_across_descendants() {
        for expanded in [false, true] {
            let (mut rt, rx) = render(IslandOverlayState {
                expanded,
                ..Default::default()
            });
            rt.pointer_move(72., 18.);
            rt.frame(0.016);
            for (x, y) in if expanded {
                [(330., 100.), (415., 32.), (324., 265.)]
            } else {
                [(150., 20.), (200., 23.), (80., 17.)]
            } {
                rt.pointer_move(x, y);
                rt.frame(0.016);
            }
            rt.pointer_leave();
            rt.frame(0.016);
            assert!(matches!(
                rx.try_iter().collect::<Vec<_>>()[..],
                [MonitorAction::Hover(true), MonitorAction::Hover(false)]
            ));
        }
    }
    #[test]
    fn transparent_corners_and_ring_gap_have_no_native_hit_region() {
        let (rt, _) = render(IslandOverlayState {
            activity: "翻译中".into(),
            ..Default::default()
        });
        let hit = |x: f32, y: f32| {
            rt.hit_regions()
                .iter()
                .any(|r| x >= r[0] && x < r[2] && y >= r[1] && y < r[3])
        };
        assert!(hit(50., 18.) && hit(250., 18.));
        assert!(!hit(1., 1.) && !hit(233., 18.) && !hit(272., 1.));
    }
    #[test]
    fn burst_scale_keeps_quiet_traffic_visible_without_lifting_zero() {
        let peak = 100_000_000.;
        assert_eq!(plot_fraction(0., peak, true), 0.);
        assert_eq!(plot_fraction(peak, peak, true), 1.);
        assert!(plot_fraction(1000., peak, true) * 92. > 5.);
        assert_eq!(plot_fraction(0.25, 1., false), 0.25);
    }

    #[test]
    fn overview_tints_immediately_and_reverses_on_crossing() {
        let (mut rt, _) = render(IslandOverlayState {
            expanded: true,
            ..Default::default()
        });
        let fill = |rt: &App, key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .effective_fill
                .unwrap_or(Color::TRANSPARENT)
        };
        for (key, x, color) in [("monitor-0", 18., mint()), ("monitor-2", 248., blue())] {
            assert_eq!(rt.presented(key).unwrap().0, [x, 50.5, 226., 85.5]);
            rt.pointer_move(x + 4., 94.);
            advance(&mut rt, 1);
            assert!(fill(&rt, key).a > 0.);
            advance(&mut rt, 6);
            assert_eq!(fill(&rt, key), color.alpha(0.14));
            rt.pointer_move(246., 94.);
            advance(&mut rt, 16);
            assert_eq!(fill(&rt, key).a, 0.);
        }
        rt.pointer_move(120., 88.);
        advance(&mut rt, 2);
        rt.pointer_move(300., 88.);
        advance(&mut rt, 2);
        assert!(fill(&rt, "monitor-2").a > 0.);
        rt.pointer_leave();
        advance(&mut rt, 6);
        assert_eq!(fill(&rt, "monitor-2").a, 0.);
        assert_eq!(fill(&rt, "monitor-0").a, 0.);
    }

    #[test]
    fn tab_hover_does_not_select_and_click_slides_one_highlight_then_replaces_readings() {
        let (mut rt, _) = render(IslandOverlayState {
            expanded: true,
            detail: Some(2),
            ..Default::default()
        });
        let indicator = |rt: &App| rt.presented("monitor-tab-indicator").unwrap().0[0];
        rt.pointer_move(332., 69.);
        advance(&mut rt, 30);
        assert_eq!(indicator(&rt), 117.);
        assert_eq!(rt.state.detail, Some(2));
        assert!(
            rt.elements().iter().all(|e| {
                e.key.as_deref() != Some("monitor-tab-3") || e.effective_fill.is_none()
            })
        );
        click(&mut rt, "monitor-tab-3");
        advance(&mut rt, 4);
        assert!((175.0..235.0).contains(&indicator(&rt)));
        assert!(rt.presented("monitor-readings-2").unwrap().1 > 0.5);
        assert!(rt.presented("monitor-readings-3").unwrap().1 < 0.01);
        advance(&mut rt, 9);
        assert!((290.0..295.0).contains(&indicator(&rt)));
        assert!(rt.presented("monitor-readings-3").unwrap().1 > 0.5);
        advance(&mut rt, 20);
        assert!((indicator(&rt) - 289.).abs() < 0.1);

        // A second activation while the first one is in flight must land on
        // the latest tab, without starting another sheet transition.
        click(&mut rt, "monitor-tab-0");
        advance(&mut rt, 3);
        click(&mut rt, "monitor-tab-2");
        advance(&mut rt, 40);
        assert_eq!(rt.state.detail, Some(2));
        assert!((indicator(&rt) - 117.).abs() < 0.1);
        assert_eq!(rt.presented("monitor-readings-2").unwrap().1, 1.);
    }

    #[test]
    fn gpu_detail_exposes_both_memory_classes_and_temperature_at_double_scale() {
        let mut state = IslandOverlayState {
            expanded: true,
            detail: Some(2),
            ..Default::default()
        };
        state.monitor.details[2] = "3.1 / 8.0 GB".into();
        state.monitor.shared_gpu_memory = "0.8 GB".into();
        state.monitor.extra[2] = "不可用".into();
        let mut rt = Runtime::new(state, island_overlay_view, (492., 297.), Env::new(true, 2.));
        advance(&mut rt, 30);
        for key in ["gpu-dedicated", "gpu-shared", "gpu-temperature"] {
            let (x, y) = rt.find(key).unwrap();
            assert!((0.0..492.).contains(&x) && (0.0..297.).contains(&y));
        }
    }

    #[test]
    fn switching_tabs_never_paints_two_device_titles_on_top_of_each_other() {
        let (mut rt, _) = render(IslandOverlayState {
            expanded: true,
            detail: Some(2),
            ..Default::default()
        });
        click(&mut rt, "monitor-tab-3");
        let visible = |rt: &App, key: &str| rt.presented(key).is_some_and(|(_, a)| a > 0.01);
        for _ in 0..20 {
            assert!(!visible(&rt, "monitor-title-2") || !visible(&rt, "monitor-title-3"));
            advance(&mut rt, 1);
        }
        assert!(visible(&rt, "monitor-title-3"));
    }

    #[test]
    fn reduced_motion_avoids_sheet_and_indicator_travel() {
        let (mut rt, _) = render(IslandOverlayState {
            expanded: true,
            animation: IslandAnimation::Fade,
            ..Default::default()
        });
        click(&mut rt, "monitor-2");
        assert_eq!(rt.presented("monitor-detail-sheet").unwrap().0[0], 0.);
        advance(&mut rt, 10);
        click(&mut rt, "monitor-tab-3");
        assert_eq!(rt.presented("monitor-tab-indicator").unwrap().0[0], 289.);
    }

    #[test]
    fn overview_tabs_and_device_menu_select_only_the_chosen_generation() {
        let mut state = IslandOverlayState {
            expanded: true,
            ..Default::default()
        };
        state.monitor.devices[2] = vec![211, 302];
        state.monitor.selected[2] = Some(0);
        let (mut rt, actions) = render(state);
        for key in [
            "island-surface",
            "monitor-overview",
            "monitor-settings",
            "monitor-collapse",
            "monitor-extract",
            "monitor-capture",
        ] {
            assert!(rt.find(key).is_some(), "missing {key}");
        }
        click(&mut rt, "monitor-2");
        assert_eq!(rt.state.detail, Some(2));
        advance(&mut rt, 11);
        let sheet_x = rt.presented("monitor-detail-sheet").unwrap().0[0];
        let ([overview_x, ..], opacity) = rt.presented("monitor-overview").unwrap();
        assert!(
            opacity > 0.2 && opacity < 0.4,
            "mid-slide opacity {opacity}"
        );
        assert!((190.0..290.0).contains(&sheet_x));
        assert!((-110.0..-65.0).contains(&overview_x));
        assert_eq!(rt.presented("island-body").unwrap().0, [0., 0., 492., 297.]);
        advance(&mut rt, 16);
        click(&mut rt, "monitor-device");
        assert!(rt.state.device_menu);
        click(&mut rt, "monitor-device-1");
        assert!(!rt.state.device_menu);
        assert!(
            actions
                .try_iter()
                .any(|a| matches!(a, MonitorAction::SelectDevice(2, 302)))
        );
        for index in [3, 4, 1, 0] {
            click(&mut rt, &format!("monitor-tab-{index}"));
            assert_eq!(rt.state.detail, Some(index));
        }
        click(&mut rt, "monitor-back");
        assert_eq!(rt.state.detail, None);
        advance(&mut rt, 28);
        for key in [
            "monitor-settings",
            "monitor-capture",
            "monitor-extract",
            "monitor-collapse",
        ] {
            click(&mut rt, key);
        }
        let calls = actions
            .try_iter()
            .filter(|a| !matches!(a, MonitorAction::Hover(_)))
            .collect::<Vec<_>>();
        assert!(matches!(
            calls[..],
            [
                MonitorAction::Settings,
                MonitorAction::Capture(false),
                MonitorAction::Capture(true),
                MonitorAction::Toggle
            ]
        ));
    }
    #[test]
    fn long_press_requires_a_continuous_400_ms_and_obeys_hover_only() {
        for (mode, accepted) in [
            (IslandMode::LongPress, true),
            (IslandMode::HoverAndLongPress, true),
            (IslandMode::Hover, false),
        ] {
            let mut state = IslandOverlayState::default();
            state.prefs.interaction_mode = mode;
            let (mut rt, actions) = render(state);
            rt.pointer_down(83., 18.);
            rt.frame(0.25);
            rt.frame(0.125);
            rt.pointer_up(83., 18.);
            rt.frame(0.1);
            assert!(
                !actions
                    .try_iter()
                    .any(|a| matches!(a, MonitorAction::Open | MonitorAction::Toggle))
            );
            rt.pointer_down(83., 18.);
            rt.frame(0.25);
            rt.frame(0.125);
            assert!(!actions.try_iter().any(|a| matches!(a, MonitorAction::Open)));
            rt.frame(0.025);
            rt.pointer_up(83., 18.);
            rt.frame(0.016);
            assert_eq!(
                actions
                    .try_iter()
                    .filter(|a| matches!(a, MonitorAction::Open))
                    .count(),
                usize::from(accepted)
            );
        }
    }
    #[test]
    fn progress_retains_chosen_metrics_and_completion_routes_once() {
        let mut state = IslandOverlayState {
            activity: "翻译中".into(),
            progress: Some(55),
            ..Default::default()
        };
        state.prefs.primary_metrics = vec![IslandMetric::Disk, IslandMetric::Memory];
        let (rt, _) = render(state.clone());
        assert!(rt.find("island-progress").is_some());
        assert!(rt.find("island-cpu").is_none());
        assert!(rt.find("island-disk").unwrap().0 < rt.find("island-memory").unwrap().0);
        state.completion = Some("翻译完成".into());
        let (mut rt, actions) = render(state.clone());
        assert!(rt.find("island-progress").is_none());
        click(&mut rt, "island-view-translation");
        assert_eq!(
            actions
                .try_iter()
                .filter(|a| matches!(a, MonitorAction::ViewTranslation))
                .count(),
            1
        );
        state.prefs.show_activity = false;
        state.prefs.primary_metrics.pop();
        let (rt, _) = render(state.clone());
        for key in [
            "island-divider",
            "island-progress",
            "island-completion",
            "island-memory",
        ] {
            assert!(rt.find(key).is_none());
        }
        state.prefs.show_activity = true;
        state.expanded = true;
        state.detail = Some(3);
        let (rt, _) = render(state);
        assert!(rt.find("monitor-details").is_some() && rt.find("island-completion").is_none());
    }
    #[test]
    fn escape_while_opening_does_not_wait_for_the_overview_content() {
        let (mut rt, actions) = render(IslandOverlayState {
            active: true,
            ..Default::default()
        });
        let key = rune::KeyEvent {
            key: rune::Key::Escape,
            mods: Default::default(),
        };
        assert!(!rt.state.expanded);
        assert!(island_key(&mut rt.state, &key, &mut Tx::default()));
        assert!(matches!(actions.try_recv(), Ok(MonitorAction::Escape)));
    }
    #[test]
    fn escape_requires_active_keys_and_dismisses_one_layer_at_a_time() {
        let (mut rt, actions) = render(IslandOverlayState {
            expanded: true,
            detail: Some(2),
            device_menu: true,
            ..Default::default()
        });
        let escape = |s: &mut IslandOverlayState| {
            island_key(
                s,
                &rune::KeyEvent {
                    key: rune::Key::Escape,
                    mods: Default::default(),
                },
                &mut Tx::default(),
            )
        };
        assert!(!escape(&mut rt.state));
        assert!(rt.state.device_menu);
        rt.state.active = true;
        assert!(escape(&mut rt.state) && !rt.state.device_menu && rt.state.detail.is_some());
        assert!(escape(&mut rt.state) && rt.state.detail.is_none());
        assert!(escape(&mut rt.state));
        assert_eq!(
            actions
                .try_iter()
                .filter(|a| matches!(a, MonitorAction::Escape))
                .count(),
            1
        );
    }
}
