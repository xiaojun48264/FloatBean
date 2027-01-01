use super::monitor::plot_fraction;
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
    // Docked flat-top notch fills top corners; only bottom corners and ring margins pass through.
    assert!(hit(1., 1.) && hit(229., 1.));
    assert!(!hit(1., 36.) && !hit(229., 36.) && !hit(233., 18.) && !hit(272., 1.));

    // Floating pill rounds all four corners, so top corners also pass through.
    let mut pill = IslandOverlayState {
        activity: "翻译中".into(),
        ..Default::default()
    };
    pill.prefs.style = IslandStyle::FloatingPill;
    let (pill_rt, _) = render(pill);
    let pill_hit = |x: f32, y: f32| {
        pill_rt
            .hit_regions()
            .iter()
            .any(|r| x >= r[0] && x < r[2] && y >= r[1] && y < r[3])
    };
    assert!(pill_hit(50., 18.) && pill_hit(250., 18.));
    assert!(
        !pill_hit(1., 1.)
            && !pill_hit(229., 1.)
            && !pill_hit(1., 36.)
            && !pill_hit(229., 36.)
            && !pill_hit(233., 18.)
            && !pill_hit(272., 1.)
    );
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
        rt.elements()
            .iter()
            .all(|e| { e.key.as_deref() != Some("monitor-tab-3") || e.effective_fill.is_none() })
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
    advance(&mut rt, 5);
    let sheet_x = rt.presented("monitor-detail-sheet").unwrap().0[0];
    let ([overview_x, ..], opacity) = rt.presented("monitor-overview").unwrap();
    assert!(
        opacity > 0.1 && opacity < 0.7,
        "mid-slide opacity {opacity}"
    );
    assert!(
        (80.0..320.0).contains(&sheet_x),
        "mid-slide sheet_x {sheet_x}"
    );
    assert!(
        (-135.0..-35.0).contains(&overview_x),
        "mid-slide overview_x {overview_x}"
    );
    assert_eq!(rt.presented("island-body").unwrap().0, [0., 0., 492., 297.]);
    advance(&mut rt, 24);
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
#[test]
fn pointer_drag_emits_drag_actions_on_all_edges_in_compact_and_expanded_states() {
    let (cw, ch) = super::super::ISLAND_CANVAS;
    let cases = [
        (IslandEdge::Top, false, cw / 2., 18., 24., 0.),
        (IslandEdge::Top, true, cw / 2., 22., 24., 0.),
        (IslandEdge::Left, false, 32., ch / 2., 0., 28.),
        (IslandEdge::Left, true, 250., 26., 0., 28.),
        (IslandEdge::Right, false, cw - 32., ch / 2., 0., 28.),
        (IslandEdge::Right, true, 260., 26., 0., 28.),
    ];
    for (edge, expanded, start_x, start_y, dx, dy) in cases {
        let (tx, actions) = mpsc::channel();
        let mut state = IslandOverlayState {
            expanded,
            ..Default::default()
        };
        state.prefs.edge = edge;
        state.control.0 = Some(Arc::new(move |action| {
            let _ = tx.send(action);
        }));
        let mut rt = Runtime::new(state, island_window_view, (cw, ch), Env::new(true, 1.));
        rt.frame(0.);
        rt.pointer_down(start_x, start_y);
        rt.frame(0.016);
        rt.pointer_move(start_x + dx, start_y + dy);
        rt.frame(0.016);
        rt.pointer_up(start_x + dx, start_y + dy);
        rt.frame(0.016);
        let events: Vec<_> = actions.try_iter().collect();
        assert!(
            events.iter().any(|a| matches!(a, MonitorAction::DragStart)),
            "edge={edge} expanded={expanded}: missing DragStart in {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|a| matches!(a, MonitorAction::DragMove(..))),
            "edge={edge} expanded={expanded}: missing DragMove in {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|a| matches!(a, MonitorAction::DragEnd(false))),
            "edge={edge} expanded={expanded}: missing DragEnd in {events:?}"
        );
    }
}

#[test]
fn clicking_without_dragging_never_emits_drag_actions() {
    let (cw, ch) = super::super::ISLAND_CANVAS;
    for (edge, x, y) in [
        (IslandEdge::Top, cw / 2., 18.),
        (IslandEdge::Left, 32., ch / 2.),
        (IslandEdge::Right, cw - 32., ch / 2.),
    ] {
        let (tx, actions) = mpsc::channel();
        let mut state = IslandOverlayState::default();
        state.prefs.edge = edge;
        state.control.0 = Some(Arc::new(move |action| {
            let _ = tx.send(action);
        }));
        let mut rt = Runtime::new(state, island_window_view, (cw, ch), Env::new(true, 1.));
        rt.frame(0.);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_move(x + 2., y + 2.);
        rt.frame(0.016);
        rt.pointer_up(x + 2., y + 2.);
        rt.frame(0.016);
        let events: Vec<_> = actions.try_iter().collect();
        assert!(
            !events.iter().any(|a| matches!(
                a,
                MonitorAction::DragStart | MonitorAction::DragMove(..) | MonitorAction::DragEnd(..)
            )),
            "edge={edge}: non-drag click must not emit drag actions: {events:?}"
        );
    }
}

#[test]
fn side_edges_render_vertical_compact_layout_with_edge_docked_corners() {
    let (cw, ch) = super::super::ISLAND_CANVAS;
    for edge in [IslandEdge::Left, IslandEdge::Right] {
        let mut state = IslandOverlayState {
            activity: "翻译中".into(),
            ..Default::default()
        };
        state.prefs.edge = edge;
        state.prefs.primary_metrics = vec![
            IslandMetric::Cpu,
            IslandMetric::Gpu,
            IslandMetric::Memory,
            IslandMetric::Disk,
            IslandMetric::Network,
        ];
        let mut rt = Runtime::new(state, island_window_view, (cw, ch), Env::new(true, 1.));
        rt.frame(0.);

        let body = rt.presented("island-body").unwrap().0;
        assert!(
            body[3] > body[2] * 3.0,
            "edge={edge}: side capsule must be vertical, got {body:?}"
        );
        if edge == IslandEdge::Left {
            assert!(
                body[0].abs() < 0.5,
                "left edge must anchor at x=0: {body:?}"
            );
        } else {
            assert!(
                (body[0] + body[2] - cw).abs() < 0.5,
                "right edge must anchor at x=canvas_w: {body:?}"
            );
        }

        // Metrics must be stacked vertically in configured order.
        let ys: Vec<f32> = [
            "island-cpu",
            "island-gpu",
            "island-memory",
            "island-disk",
            "island-network",
        ]
        .iter()
        .map(|k| rt.presented(k).unwrap().0[1])
        .collect();
        for pair in ys.windows(2) {
            assert!(pair[0] < pair[1], "vertical stack order broken: {ys:?}");
        }

        // Progress ring is stacked below the vertical pill inside ISLAND_CANVAS.
        let ring = rt.presented("island-activity").unwrap().0;
        assert!(
            ring[1] > body[1] + body[3] && ring[1] + ring[3] <= ch,
            "ring must sit below vertical pill within canvas: body={body:?}, ring={ring:?}"
        );

        // DockedNotch keeps outer side edge flat while rounding inner corners.
        let hit = |x: f32, y: f32| {
            rt.hit_regions()
                .iter()
                .any(|r| x >= r[0] && x < r[2] && y >= r[1] && y < r[3])
        };
        if edge == IslandEdge::Left {
            assert!(hit(body[0] + 1., body[1] + 1.));
            assert!(hit(body[0] + 1., body[1] + body[3] - 1.));
            assert!(!hit(body[0] + body[2] - 1., body[1] + 1.));
            assert!(!hit(body[0] + body[2] - 1., body[1] + body[3] - 1.));
        } else {
            assert!(hit(body[0] + body[2] - 1., body[1] + 1.));
            assert!(hit(body[0] + body[2] - 1., body[1] + body[3] - 1.));
            assert!(!hit(body[0] + 1., body[1] + 1.));
            assert!(!hit(body[0] + 1., body[1] + body[3] - 1.));
        }
    }
}
