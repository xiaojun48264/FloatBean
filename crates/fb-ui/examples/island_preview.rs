//! Deterministic Rune snapshots. No native overlay, language worker or desktop input.
//! cargo run -p fb-ui --example island_preview -- --snap artifacts/overview.png --scene overview
use fb_ui::{IslandOverlayState, island_overlay_view};
use rune::{AppSpec, Color, Cx, El, el};

fn sample() -> IslandOverlayState {
    let mut state = IslandOverlayState::default();
    let m = &mut state.monitor;
    m.selected = [Some(0); 5];
    m.devices = std::array::from_fn(|_| vec![1, 2]);
    m.values = ["24%", "58%", "36%", "38%", "3.2M/s"].map(str::to_owned);
    m.details = [
        "0.0  24%    0.1  27%    0.2  19%",
        "18.6 / 32 GB",
        "3.1 / 8 GB",
        "38%",
        "11 MB/s",
    ]
    .map(str::to_owned);
    m.extra = [
        "逻辑处理器  1/4",
        "13.4 GB",
        "54 °C",
        "C 盘可用  316 / 953 GB",
        "3.2 MB/s",
    ]
    .map(str::to_owned);
    m.memory_fraction = Some(0.58);
    m.rates = [
        ["128 MB/s", "42 MB/s"].map(str::to_owned),
        ["3.2 MB/s", "0.6 MB/s"].map(str::to_owned),
    ];
    for (i, series) in m.trends.iter_mut().enumerate() {
        for t in 0..60 {
            let x = t as f32 + i as f32 * 3.4;
            let spike = (1. - (x - 52.).abs() / 3.).max(0.) * 0.46;
            let sample = 0.27
                + (x * 0.94).sin() * 0.06
                + (x * 0.4).sin() * 0.12
                + (x * 2.7).cos() * 0.05
                + spike;
            let age = (59 - t) * 1000;
            series.push((age, Some(sample)));
            if i >= 3 {
                m.secondary[i].push((age, Some((sample * 0.38 + (x * 1.7).sin() * 0.04).max(0.))));
            }
        }
    }
    state
}

fn view(state: &IslandOverlayState, cx: &mut Cx<IslandOverlayState>) -> El {
    let width = if let Some(size) = state.frame {
        fb_ui::island_window_size(size).0
    } else if state.expanded {
        492.
    } else if state.completion.is_some() {
        265.
    } else if !state.activity.is_empty() {
        fb_ui::island_window_size((273., 37.)).0
    } else {
        230.
    };
    let top = fb_ui::island_top_margin(state.prefs.style);
    el().size(550., 340.)
        .fill(Color::srgb(0x56747a))
        .child(island_overlay_view(state, cx).absolute((550. - width) / 2., top))
}

fn main() {
    if !std::env::args_os().any(|arg| arg == "--snap") {
        eprintln!("Use --snap <output.png> --scene <name> to render a preview");
        return;
    }
    rune::run(AppSpec::<IslandOverlayState> {
        scenes: &[
            ("compact", |_| {}),
            ("overview", |s| s.expanded = true),
            ("pill-compact", |s| {
                s.prefs.style = fb_core::IslandStyle::FloatingPill;
            }),
            ("pill-overview", |s| {
                s.prefs.style = fb_core::IslandStyle::FloatingPill;
                s.expanded = true;
            }),
            // Visual fixture matching the design with both action buttons.
            ("reference", |s| {
                s.expanded = true;
                s.translation_allowed = true;
                s.monitor.values[0] = "23%".into();
                s.monitor.values[2] = "35%".into();
            }),
            ("cpu", |s| {
                s.expanded = true;
                s.detail = Some(0);
            }),
            ("memory", |s| {
                s.expanded = true;
                s.detail = Some(1);
            }),
            ("gpu", |s| {
                s.expanded = true;
                s.detail = Some(2);
            }),
            ("devices", |s| {
                s.expanded = true;
                s.detail = Some(2);
                s.device_menu = true;
            }),
            ("disk", |s| {
                s.expanded = true;
                s.detail = Some(3);
            }),
            ("network", |s| {
                s.expanded = true;
                s.detail = Some(4);
            }),
            ("progress", |s| {
                s.activity = "翻译中".into();
                s.monitor.values[0] = "26%".into();
                s.monitor.values[2] = "34%".into();
            }),
            ("progress-mid", |s| {
                s.frame = Some((251.5, 37.));
                s.opacity = 0.2;
            }),
            ("maximum", |s| {
                s.monitor.values[0] = "100%".into();
                s.monitor.values[2] = "100%".into();
            }),
            ("completed", |s| s.completion = Some("翻译完成".into())),
        ],
        ..AppSpec::new("浮豆预览", (550., 340.), sample, view)
    });
}
