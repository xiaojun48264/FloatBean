//! One interaction clock per display. Semantic face transitions are handed off to Rune's
//! VSync-paced spring and transition runtime instead of polling on a 16 ms timer.
use fb_core::{
    IslandAnimation, IslandEvent, IslandPreferences, IslandState, IslandStateMachine, IslandTiming,
    MonoTime, SystemMonotonicClock,
};
use rune::Spring;
use std::time::{Duration, Instant};

/// Elastic, immediate-launch spring for opening the island overview.
/// ~2% overshoot peaks around 497 × 302 inside ISLAND_CANVAS (502 × 306).
pub(crate) const SPRING_EXPAND: Spring = Spring::new(0.28, 0.22);
/// Shorter, critically damped spring for crisp zero-bounce collapse.
pub(crate) const SPRING_COLLAPSE: Spring = Spring::new(0.22, 0.0);
/// Snappy sub-100ms-feel hover anticipation cue.
pub(crate) const SPRING_HOVER: Spring = Spring::new(0.14, 0.0);
/// Lively spring for revealing the translation progress ring or completion capsule.
pub(crate) const SPRING_ACTIVITY_ENTER: Spring = Spring::new(0.26, 0.16);
/// Critically damped spring for returning from activity / completion to compact.
pub(crate) const SPRING_ACTIVITY_EXIT: Spring = Spring::new(0.22, 0.0);

const COLLAPSE_HANDOFF_MS: u64 = 230;
const REDUCED_HANDOFF_MS: u64 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Face {
    #[default]
    Compact,
    Hovered,
    Progress,
    Completed,
    Overview,
}

pub(crate) const VERTICAL_COMPACT_W: f32 = 64.;
pub(crate) const VERTICAL_HOVERED_W: f32 = 66.;

pub(crate) fn extra_width(prefs: &IslandPreferences) -> f32 {
    prefs.primary_metrics.len().min(5).saturating_sub(2) as f32 * 69.
}

pub(crate) const fn vertical_cell_height(count: usize) -> f32 {
    match count {
        0..=3 => 42.,
        4 => 40.,
        _ => 38.,
    }
}

pub(crate) fn vertical_compact_height(prefs: &IslandPreferences) -> f32 {
    let count = prefs.primary_metrics.len().clamp(1, 5);
    36. + count as f32 * vertical_cell_height(count) + 10.
}

impl Face {
    pub fn sized_for(self, prefs: &IslandPreferences) -> (f32, f32) {
        if !prefs.edge.is_vertical() {
            return self.sized(extra_width(prefs));
        }
        let compact_h = vertical_compact_height(prefs);
        match self {
            Self::Compact => (VERTICAL_COMPACT_W, compact_h),
            Self::Hovered => (VERTICAL_HOVERED_W, compact_h + 8.),
            Self::Progress => (VERTICAL_COMPACT_W, compact_h + 43.),
            Self::Completed => (265., 46.),
            Self::Overview => (492., 297.),
        }
    }

    pub fn sized(self, extra: f32) -> (f32, f32) {
        let (w, h) = self.size();
        match self {
            Self::Compact | Self::Hovered | Self::Progress => (w + extra, h),
            _ => (w, h),
        }
    }

    pub fn size(self) -> (f32, f32) {
        match self {
            Face::Compact => (230., 37.),
            Face::Hovered => (238., 38.),
            Face::Progress => (273., 37.),
            Face::Completed => (265., 46.),
            Face::Overview => (492., 297.),
        }
    }
}

pub(crate) struct Interaction {
    origin: Instant,
    machine: IslandStateMachine,
    pub active: bool,
    pub face: Face,
    pub prev_face: Face,
    pub reduced: bool,
    closing_until: Option<Instant>,
}

impl Default for Interaction {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
            machine: IslandStateMachine::from_clock(SystemMonotonicClock::default()),
            active: false,
            face: Face::Compact,
            prev_face: Face::Compact,
            reduced: false,
            closing_until: None,
        }
    }
}

impl Interaction {
    fn time(&self, now: Instant) -> MonoTime {
        MonoTime::from_millis(now.saturating_duration_since(self.origin).as_millis() as u64)
    }

    pub fn configure(&mut self, prefs: &IslandPreferences, system_reduced: bool) {
        if self.machine.mode() != prefs.interaction_mode {
            self.machine.set_mode(prefs.interaction_mode);
        }
        self.machine.set_timing(IslandTiming {
            hover_ms: prefs.hover_delay_ms,
            ..Default::default()
        });
        self.reduced = prefs.reduced_motion || system_reduced;
        self.machine.set_reduced_motion(self.reduced);
    }

    pub fn expanded(&self) -> bool {
        self.machine.state() == IslandState::Expanded
    }

    pub fn animation(&self) -> IslandAnimation {
        self.machine.animation()
    }

    pub fn hover_due(&self, now: Instant) -> bool {
        !self.expanded()
            && self.machine.pointer_inside()
            && self
                .machine
                .next_deadline()
                .is_some_and(|at| self.time(now) >= at)
    }

    pub fn showing_overview(&self) -> bool {
        self.expanded() || self.closing_until.is_some()
    }

    pub fn hover(&mut self, inside: bool, now: Instant) {
        if self.machine.pointer_inside() != inside {
            self.machine.handle(
                if inside {
                    IslandEvent::PointerEnter
                } else {
                    IslandEvent::PointerLeave
                },
                self.time(now),
            );
        }
    }

    pub fn open(&mut self) {
        self.machine.open();
        self.active = true;
    }

    pub fn collapse(&mut self) {
        self.machine.escape();
        self.active = false;
    }

    /// Cancel any pending hover or long-press expansion while the user is pressing/dragging.
    pub fn cancel_hover_for_drag(&mut self, now: Instant) {
        if !self.expanded() {
            self.machine
                .handle(IslandEvent::PointerLeave, self.time(now));
            if self.face == Face::Hovered {
                self.prev_face = Face::Hovered;
                self.face = Face::Compact;
            }
        }
    }

    /// Collapse an expanded island immediately when the user begins dragging it.
    pub fn collapse_for_drag(&mut self) {
        self.machine.pointer_leave();
        self.machine.dismiss();
        self.active = false;
        self.prev_face = self.face;
        self.face = Face::Compact;
        self.closing_until = None;
    }

    pub fn reset(&mut self) {
        self.machine.pointer_leave();
        self.machine.dismiss();
        self.active = false;
        self.face = Face::Compact;
        self.prev_face = Face::Compact;
        self.closing_until = None;
    }

    /// Advance the interaction state machine and return the next discrete deadline (hover,
    /// long-press, dismiss, or multi-monitor collapse handoff). Never requests per-frame polling;
    /// Rune animates every face transition on its VSync render clock.
    pub fn tick(&mut self, now: Instant, activity: Face) -> Option<Duration> {
        let at = self.time(now);
        self.machine.tick_at(at);
        if !self.expanded() {
            self.active = false;
        }
        let target = if self.expanded() {
            Face::Overview
        } else if !self.reduced
            && activity == Face::Compact
            && self.machine.pointer_inside()
            && self.machine.next_deadline().is_some()
        {
            // Subtle hover anticipation cue while waiting for hover_delay_ms.
            Face::Hovered
        } else {
            activity
        };
        if target != self.face {
            let previous = self.face;
            self.prev_face = previous;
            self.face = target;
            if previous == Face::Overview {
                let handoff_ms = if self.reduced {
                    REDUCED_HANDOFF_MS
                } else {
                    COLLAPSE_HANDOFF_MS
                };
                self.closing_until = Some(now + Duration::from_millis(handoff_ms));
            } else if target == Face::Overview {
                self.closing_until = None;
            }
        }
        if self.closing_until.is_some_and(|until| now >= until) {
            self.closing_until = None;
        }
        let mut next = self
            .machine
            .next_deadline()
            .map(|d| Duration::from_millis(d.saturating_duration_since(at)));
        if let Some(until) = self.closing_until {
            let rem = until.saturating_duration_since(now);
            next = Some(next.map_or(rem, |d| d.min(rem)));
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::island::{ISLAND_CANVAS, IslandOverlayState, island_window_view};
    use rune::{Env, Runtime};

    fn window_runtime(reduced: bool) -> Runtime<IslandOverlayState> {
        let mut state = IslandOverlayState::default();
        if reduced {
            state.animation = IslandAnimation::Fade;
            state.prefs.reduced_motion = true;
        }
        let mut rt = Runtime::new(state, island_window_view, ISLAND_CANVAS, Env::new(true, 1.));
        rt.set_system_reduced_motion(reduced);
        rt.frame(0.);
        rt
    }

    fn body_rect(rt: &Runtime<IslandOverlayState>) -> [f32; 4] {
        rt.presented("island-body").unwrap().0
    }

    #[test]
    fn rune_spring_launches_immediately_overshoots_within_canvas_and_collapses_critically() {
        let mut rt = window_runtime(false);
        let compact = body_rect(&rt);
        assert!((compact[2] - 230.).abs() < 0.5 && (compact[3] - 37.).abs() < 0.5);
        let center_x = compact[0] + compact[2] / 2.;
        assert!((center_x - ISLAND_CANVAS.0 / 2.).abs() < 0.5);

        rt.update(|s, tx| {
            tx.animated();
            s.expanded = true;
            s.from_overview = false;
            s.from_hovered = false;
        });
        rt.frame(0.);
        let commits_after_open = rt.stats.commits;

        let mut max_w = 0_f32;
        let mut max_h = 0_f32;
        let mut width_at_50ms = 0_f32;
        for step in 1..=72 {
            rt.frame(1. / 120.);
            let r = body_rect(&rt);
            // Midpoint stays anchored at the canvas centre throughout the spring.
            assert!(((r[0] + r[2] / 2.) - center_x).abs() < 1.0);
            assert!(r[2] < ISLAND_CANVAS.0 && r[3] < ISLAND_CANVAS.1);
            // Content anchor stays pinned at (502 - 492) / 2 = 5.0 so text never drifts sideways.
            let anchor = rt.presented("island-anchor").unwrap().0;
            assert!((anchor[0] - 5.0).abs() < 1.0, "anchor drifted: {anchor:?}");
            max_w = max_w.max(r[2]);
            max_h = max_h.max(r[3]);
            if step == 6 {
                width_at_50ms = r[2];
            }
        }
        // Zero view commits while Rune animates at 120 Hz.
        assert_eq!(rt.stats.commits, commits_after_open);
        // Immediate launch: already well past 30% of travel at 50 ms.
        assert!(
            width_at_50ms > 230. + (492. - 230.) * 0.30,
            "sluggish launch: w@50ms={width_at_50ms}"
        );
        // Gentle elastic overshoot on expand, bounded inside ISLAND_CANVAS.
        assert!(max_w > 494. && max_w < ISLAND_CANVAS.0, "max_w={max_w}");
        assert!(max_h > 299. && max_h < ISLAND_CANVAS.1, "max_h={max_h}");
        let settled = body_rect(&rt);
        assert!((settled[2] - 492.).abs() < 0.5 && (settled[3] - 297.).abs() < 0.5);

        // Collapse uses critically damped spring: crisp settle, zero undershoot below 230.
        rt.update(|s, tx| {
            tx.animated();
            s.expanded = false;
            s.from_overview = true;
        });
        rt.frame(0.);
        let commits_after_close = rt.stats.commits;
        let mut min_w = f32::MAX;
        let mut width_at_close_100ms = 492_f32;
        for step in 1..=60 {
            rt.frame(1. / 120.);
            let r = body_rect(&rt);
            assert!(((r[0] + r[2] / 2.) - center_x).abs() < 1.0);
            min_w = min_w.min(r[2]);
            if step == 12 {
                width_at_close_100ms = r[2];
            }
        }
        assert_eq!(rt.stats.commits, commits_after_close);
        assert!(
            width_at_close_100ms < 492. - (492. - 230.) * 0.65,
            "sluggish collapse: w@100ms={width_at_close_100ms}"
        );
        assert!(min_w >= 229.5, "unexpected collapse undershoot: {min_w}");
        let closed = body_rect(&rt);
        assert!((closed[2] - 230.).abs() < 0.5 && (closed[3] - 37.).abs() < 0.5);
    }

    #[test]
    fn mid_flight_reversal_preserves_center_and_velocity_without_snapping() {
        for reverse_steps in [3, 6, 12, 20] {
            let mut rt = window_runtime(false);
            let center_x = ISLAND_CANVAS.0 / 2.;
            rt.update(|s, tx| {
                tx.animated();
                s.expanded = true;
            });
            rt.frame(0.);
            for _ in 0..reverse_steps {
                rt.frame(1. / 120.);
            }
            let before_reverse = body_rect(&rt);
            rt.update(|s, tx| {
                tx.animated();
                s.expanded = false;
                s.from_overview = true;
            });
            rt.frame(0.);
            let at_reverse = body_rect(&rt);
            // Retargeting never teleports geometry.
            assert!((at_reverse[2] - before_reverse[2]).abs() < 1.0);
            assert!((at_reverse[3] - before_reverse[3]).abs() < 1.0);
            for _ in 0..72 {
                rt.frame(1. / 120.);
                let r = body_rect(&rt);
                assert!(((r[0] + r[2] / 2.) - center_x).abs() < 1.0);
                assert!(r[2] < ISLAND_CANVAS.0 && r[3] < ISLAND_CANVAS.1);
            }
            let final_r = body_rect(&rt);
            assert!((final_r[2] - 230.).abs() < 0.5 && (final_r[3] - 37.).abs() < 0.5);
        }
    }

    #[test]
    fn compact_readings_settle_after_one_frame() {
        for edge in [
            fb_core::IslandEdge::Top,
            fb_core::IslandEdge::Left,
            fb_core::IslandEdge::Right,
        ] {
            let mut rt = window_runtime(false);
            rt.update(|s, tx| {
                tx.instant();
                s.prefs.edge = edge;
                s.prefs.primary_metrics = vec![
                    fb_core::IslandMetric::Cpu,
                    fb_core::IslandMetric::Gpu,
                    fb_core::IslandMetric::Memory,
                ];
            });
            rt.frame(0.);
            for value in ["9%", "16%", "17%", "100%", "--", "已暂停"] {
                rt.update(|s, _| {
                    s.monitor.values[2] = value.into();
                });
                assert!(
                    !rt.frame(1. / 120.),
                    "metric update started motion on {edge:?}: {value}"
                );
            }
        }
    }

    #[test]
    fn unprompted_monitor_updates_mid_flight_never_snap_running_spring() {
        let mut rt = window_runtime(false);
        rt.update(|s, tx| {
            tx.animated();
            s.expanded = true;
        });
        rt.frame(0.);
        for _ in 0..6 {
            rt.frame(1. / 120.);
        }
        let mid = body_rect(&rt);
        assert!(mid[2] > 260. && mid[2] < 460.);
        // Periodic 1 Hz metric refresh (unprompted commit, no tx.animated()).
        rt.update(|s, _| {
            s.cpu_value = "42%".into();
            s.monitor.values[0] = "42%".into();
        });
        rt.frame(1. / 120.);
        let after_metric = body_rect(&rt);
        assert!(
            after_metric[2] < 480.,
            "unprompted update snapped running spring: {after_metric:?}"
        );
    }

    #[test]
    fn island_faces_paint_on_the_layered_cpu_surface() {
        use rune::render::cpu_boot::{CpuPainter, Scene, Target};

        let mut rt = window_runtime(false);
        rt.set_renderer_kind(rune::RendererKind::Cpu);
        let mut painter = CpuPainter::new(1);
        let size = (ISLAND_CANVAS.0 as u32, ISLAND_CANVAS.1 as u32);
        let stride = size.0 as usize * 4;
        let mut pixels = vec![0; stride * size.1 as usize];
        let mut paint = |rt: &mut Runtime<IslandOverlayState>, pixels: &mut [u8]| {
            let core = rt.core_mut();
            painter.fill_masks(&mut core.text.atlas);
            let scene = Scene::new(
                &core.instances,
                &core.text.atlas,
                &core.images,
                size,
                [0.; 4],
            )
            .lcd(false)
            .srgb_blend(core.srgb_blend())
            .font_smoothing(core.font_smoothing())
            .spatial_nodes(core.spatial_nodes());
            painter
                .paint(
                    &scene,
                    &mut Target::with_stride(pixels, size.0, size.1, stride),
                )
                .unwrap();
            assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[3] == 255));
        };
        rt.update(|s, tx| {
            tx.instant();
            s.monitor.values[0] = "42%".into();
            s.monitor.trends[0] = vec![(1000, Some(0.3)), (0, Some(0.42))];
        });
        rt.frame(0.);
        paint(&mut rt, &mut pixels);
        rt.update(|s, tx| {
            tx.animated();
            s.expanded = true;
        });
        for _ in 0..12 {
            rt.frame(1. / 120.);
        }
        paint(&mut rt, &mut pixels);
        for _ in 0..120 {
            rt.frame(1. / 120.);
        }
        paint(&mut rt, &mut pixels);
        rt.update(|s, tx| {
            tx.instant();
            s.detail = Some(0);
        });
        rt.frame(0.);
        paint(&mut rt, &mut pixels);
        rt.update(|s, tx| {
            tx.instant();
            s.expanded = false;
            s.detail = None;
            s.activity = "翻译中".into();
        });
        rt.frame(0.);
        rt.frame(0.19);
        paint(&mut rt, &mut pixels);
        let first = pixels.clone();
        let commits = rt.stats.commits;
        rt.frame(0.25);
        paint(&mut rt, &mut pixels);
        assert!(first != pixels, "translation ring stopped moving");
        assert_eq!(rt.stats.commits, commits);
    }

    #[test]
    fn progress_ring_rotates_on_rune_clock_without_view_commits() {
        let mut rt = window_runtime(false);
        rt.update(|s, tx| {
            tx.animated();
            s.activity = "翻译中".into();
        });
        rt.frame(0.);
        let commits = rt.stats.commits;
        let phase_at = |rt: &Runtime<IslandOverlayState>| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("island-progress"))
                .and_then(|e| e.loop_phase)
        };
        assert!(rt.frame(0.25));
        let p1 = phase_at(&rt).expect("rotation loop phase");
        assert!(rt.frame(0.25));
        let p2 = phase_at(&rt).expect("rotation loop phase");
        assert!(p2 != p1, "ring did not rotate: p1={p1}, p2={p2}");
        assert_eq!(rt.stats.commits, commits);
    }

    #[test]
    fn reduced_motion_never_interpolates_geometry() {
        let mut rt = window_runtime(true);
        rt.update(|s, tx| {
            tx.animated();
            s.expanded = true;
        });
        rt.frame(0.);
        assert_eq!(body_rect(&rt)[2], 492.);
        assert_eq!(body_rect(&rt)[3], 297.);
        rt.update(|s, tx| {
            tx.animated();
            s.expanded = false;
            s.from_overview = true;
        });
        rt.frame(0.);
        assert_eq!(body_rect(&rt)[2], 230.);
        assert_eq!(body_rect(&rt)[3], 37.);
    }

    #[test]
    fn hover_threshold_dismiss_and_no_16ms_polling() {
        let mut i = Interaction::default();
        let t = i.origin;
        let at = |ms| t + Duration::from_millis(ms);

        i.hover(true, t);
        let first_wake = i.tick(t, Face::Compact);
        assert_eq!(i.face, Face::Hovered);
        // Schedules only the discrete hover deadline (100 ms), never 16 ms polling.
        assert_eq!(first_wake, Some(Duration::from_millis(100)));

        assert_eq!(
            i.tick(at(70), Face::Compact),
            Some(Duration::from_millis(30))
        );
        assert_eq!(i.face, Face::Hovered);

        // Aborted hover cancels cleanly with no further wakeups.
        i.hover(false, at(70));
        assert_eq!(i.tick(at(70), Face::Compact), None);
        assert_eq!(i.face, Face::Compact);
        assert!(!i.expanded());

        // Full hover dwell expands to Overview.
        i.hover(true, at(200));
        assert_eq!(
            i.tick(at(200), Face::Compact),
            Some(Duration::from_millis(100))
        );
        i.tick(at(299), Face::Compact);
        assert!(!i.expanded());
        assert_eq!(i.tick(at(300), Face::Compact), None);
        assert!(i.expanded() && !i.active);
        assert_eq!(i.face, Face::Overview);

        // Pointer leave schedules the 150 ms dismiss deadline; re-entry cancels it.
        i.hover(false, at(500));
        i.hover(true, at(580));
        assert_eq!(i.tick(at(700), Face::Compact), None);
        assert!(i.expanded());

        // Full leave collapses and holds showing_overview() until the collapse handoff window.
        i.hover(false, at(800));
        assert_eq!(
            i.tick(at(949), Face::Compact),
            Some(Duration::from_millis(1))
        );
        assert!(i.expanded());
        assert_eq!(
            i.tick(at(950), Face::Compact),
            Some(Duration::from_millis(COLLAPSE_HANDOFF_MS))
        );
        assert!(!i.expanded());
        assert!(i.showing_overview());
        assert_eq!(i.face, Face::Compact);
        assert_eq!(i.tick(at(950 + COLLAPSE_HANDOFF_MS), Face::Compact), None);
        assert!(!i.showing_overview());
    }

    #[test]
    fn active_escape_requires_reentry_and_reduced_motion_skips_hover_cue() {
        let mut i = Interaction::default();
        i.configure(&Default::default(), true);
        let t = i.origin;
        i.hover(true, t);
        i.tick(t, Face::Compact);
        assert_eq!(i.face, Face::Compact);
        i.open();
        i.tick(t, Face::Compact);
        assert_eq!(i.face, Face::Overview);
        assert!(i.active);
        i.collapse();
        i.hover(true, t + Duration::from_millis(125));
        i.tick(t + Duration::from_secs(1), Face::Compact);
        assert!(!i.expanded());
        i.hover(false, t + Duration::from_secs(2));
        i.hover(true, t + Duration::from_secs(3));
        i.tick(t + Duration::from_secs(4), Face::Compact);
        assert!(i.expanded());
    }
}
