//! One interaction clock per display. Sampling never starts or restarts a transition.
use fb_core::{
    IslandAnimation, IslandEvent, IslandPreferences, IslandState, IslandStateMachine, IslandTiming,
    MonoTime, SystemMonotonicClock,
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Face {
    #[default]
    Compact,
    Hovered,
    Progress,
    Completed,
    Overview,
}
pub(crate) fn extra_width(prefs: &IslandPreferences) -> f32 {
    prefs.primary_metrics.len().min(5).saturating_sub(2) as f32 * 69.
}
impl Face {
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
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    pub face: Face,
    pub size: (f32, f32),
    pub opacity: f32,
    pub phase: f32,
}
impl Default for Frame {
    fn default() -> Self {
        Self {
            face: Face::Compact,
            size: Face::Compact.size(),
            opacity: 1.,
            phase: 0.,
        }
    }
}
struct Transition {
    extra: f32,
    start: Instant,
    from: Frame,
    target: Face,
    animation: IslandAnimation,
}
impl Transition {
    fn smooth(x: f32) -> f32 {
        let t = x.clamp(0., 1.);
        t * t * (3. - 2. * t)
    }

    fn spring(t: f32, opening: bool) -> f32 {
        // In the film the width reaches 996 before settling at 984, and
        // 448 before returning to 460. Both turns have zero velocity.
        let peak = if opening { 0.77 } else { 0.68 };
        const EXTRA: f32 = 12. / (984. - 460.);
        if t < peak {
            let x = t / peak;
            (1. + EXTRA) * (1. - (1. - x).powi(3) * (1. + 3. * x))
        } else {
            1. + EXTRA * (1. - Self::smooth((t - peak) / (1. - peak)))
        }
    }

    fn sample(&self, now: Instant) -> (Frame, bool) {
        let faded = self.animation == IslandAnimation::Fade;
        let hover = !faded
            && matches!(self.from.face, Face::Compact | Face::Hovered)
            && matches!(self.target, Face::Compact | Face::Hovered)
            && self.from.size.1 <= Face::Hovered.size().1;
        let duration = if faded {
            120.
        } else if hover {
            200.
        } else if self.target == Face::Overview {
            300.
        } else {
            240.
        };
        let t = (now.saturating_duration_since(self.start).as_secs_f32() * 1000. / duration)
            .clamp(0., 1.);
        let target = self.target.sized(self.extra);
        if t >= 1. {
            return (
                Frame {
                    face: self.target,
                    size: target,
                    ..Frame::default()
                },
                true,
            );
        }
        let panel = !faded
            && (self.target == Face::Overview
                || self.from.face == Face::Overview
                || (matches!(self.from.face, Face::Compact | Face::Hovered)
                    && self.from.size.1 > Face::Hovered.size().1)
                || self.from.size.1 > Face::Completed.size().1);
        let mut face = if t < 0.5 { self.from.face } else { self.target };
        let size = if faded {
            face.sized(self.extra)
        } else {
            let f = if panel {
                Self::spring(t, self.target == Face::Overview)
            } else if hover {
                Self::smooth(t)
            } else {
                1. - (1. - t).powi(3)
            };
            let lerp = |a: f32, b: f32| a + (b - a) * f;
            (
                lerp(self.from.size.0, target.0),
                lerp(self.from.size.1, target.1),
            )
        };
        let opacity = if hover {
            1.
        } else if panel {
            // The spring crosses the halfway point well before half-time.
            // Match the face and its fade to the available vertical space,
            // including when Escape reverses a partially opened panel.
            let height = Face::Compact.size().1;
            let p = (size.1 - height) / (Face::Overview.size().1 - height);
            // At film frames 98–100 both readouts approach black but the
            // silhouette never goes completely empty. Switch at low contrast.
            if p >= 0.35 {
                face = Face::Overview;
                Self::smooth((p - 0.26) / 0.49)
            } else {
                face = if self.target == Face::Overview {
                    self.from.face
                } else {
                    self.target
                };
                1. - Self::smooth((p - 0.10) / 0.34)
            }
        } else if t < 0.5 {
            (1. - 2. * t) * self.from.opacity
        } else {
            2. * t - 1.
        };
        (
            Frame {
                face,
                size,
                opacity,
                phase: 0.,
            },
            false,
        )
    }
}

pub(crate) struct Interaction {
    extra: f32,
    origin: Instant,
    machine: IslandStateMachine,
    pub active: bool,
    pub frame: Frame,
    transition: Option<Transition>,
    pub reduced: bool,
}
impl Default for Interaction {
    fn default() -> Self {
        Self {
            extra: 0.,
            origin: Instant::now(),
            machine: IslandStateMachine::from_clock(SystemMonotonicClock::default()),
            active: false,
            frame: Frame::default(),
            transition: None,
            reduced: false,
        }
    }
}
impl Interaction {
    fn time(&self, now: Instant) -> MonoTime {
        MonoTime::from_millis(now.saturating_duration_since(self.origin).as_millis() as u64)
    }
    pub fn configure(&mut self, prefs: &IslandPreferences, system_reduced: bool) {
        let extra = extra_width(prefs);
        if extra != self.extra {
            self.extra = extra;
            self.transition = None;
            self.frame.size = self.frame.face.sized(extra);
            self.frame.opacity = 1.;
        }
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
    pub fn hover_due(&self, now: Instant) -> bool {
        !self.expanded()
            && self.machine.pointer_inside()
            && self
                .machine
                .next_deadline()
                .is_some_and(|at| self.time(now) >= at)
    }
    pub fn showing_overview(&self) -> bool {
        self.expanded()
            || self
                .transition
                .as_ref()
                .is_some_and(|t| t.from.face == Face::Overview)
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
    pub fn reset(&mut self) {
        self.machine.pointer_leave();
        self.machine.dismiss();
        self.active = false;
        self.transition = None;
        self.frame = Frame::default();
        self.frame.size = Face::Compact.sized(self.extra);
    }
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
            // The 460 → 476 px cue happens *during* the hover delay. An
            // aborted hover reverses only this cue without opening the panel.
            Face::Hovered
        } else {
            activity
        };
        let animation = self.machine.animation();
        if self
            .transition
            .as_ref()
            .map(|v| v.target)
            .unwrap_or(self.frame.face)
            != target
        {
            self.transition = Some(Transition {
                extra: self.extra,
                start: now,
                from: self.frame,
                target,
                animation,
            });
        }
        if let Some(anim) = &self.transition {
            let (frame, done) = anim.sample(now);
            self.frame = frame;
            if done {
                self.transition = None;
            }
        }
        let mut next = self
            .machine
            .next_deadline()
            .map(|d| Duration::from_millis(d.saturating_duration_since(at)));
        if self.frame.face == Face::Progress && !self.reduced {
            self.frame.phase = (at.as_millis() % 1100) as f32 / 1100.;
            next = Some(next.unwrap_or(Duration::MAX).min(Duration::from_millis(32)));
        }
        if self.transition.is_some() {
            next = Some(Duration::from_millis(16));
        }
        next
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_widths_include_expansion_and_return_overshoot() {
        let start = Instant::now();
        let mut i = Interaction::default();
        i.open();
        i.tick(start, Face::Compact);
        for (ms, width) in [(16, 476.), (210, 996.), (300, 984.)] {
            i.tick(start + Duration::from_millis(ms), Face::Compact);
            assert!((2. * i.frame.size.0 - width).abs() < 3.);
        }
        i.collapse();
        for (ms, width) in [(310, 984.), (480, 448.), (550, 460.)] {
            i.tick(start + Duration::from_millis(ms), Face::Compact);
            assert!((2. * i.frame.size.0 - width).abs() < 3.);
        }
    }
    #[test]
    fn panel_reversals_preserve_the_anchor_and_never_truncate_the_face() {
        use crate::island::ISLAND_CANVAS;
        for reverse in [16, 35, 65, 87, 105, 137, 175, 210, 300] {
            let mut i = Interaction::default();
            let t = i.origin;
            let at = |ms| t + Duration::from_millis(ms);
            i.open();
            i.tick(t, Face::Compact);
            i.tick(at(reverse), Face::Compact);
            let previous = i.frame;
            i.collapse();
            i.tick(at(reverse), Face::Compact);
            assert_eq!(i.frame, previous);
            for ms in 1..=240 {
                i.tick(at(reverse + ms), Face::Compact);
                let Frame {
                    face,
                    size: (w, h),
                    opacity,
                    ..
                } = i.frame;
                assert!(w < ISLAND_CANVAS.0 && h < ISLAND_CANVAS.1);
                assert!((0.08..=1.0).contains(&opacity));
                assert_eq!(face == Face::Overview, h >= 37. + 260. * 0.35);
                if face == Face::Overview && opacity == 1. {
                    assert!(h > 230.);
                }
            }
            assert_eq!(i.frame, Frame::default());
        }
    }
    #[test]
    fn hover_threshold_return_spring_and_dismiss_are_independent() {
        let mut i = Interaction::default();
        let t = i.origin;
        let at = |ms| t + Duration::from_millis(ms);
        i.hover(true, t);
        i.tick(t, Face::Compact);
        assert_eq!(
            i.tick(at(250), Face::Compact),
            Some(Duration::from_millis(50))
        );
        assert_eq!(i.frame.size, Face::Hovered.size());
        i.hover(false, at(250));
        i.tick(at(250), Face::Compact);
        i.tick(at(310), Face::Compact);
        assert!(!i.expanded());
        assert!(i.frame.size.0 < Face::Hovered.size().0 && i.frame.opacity == 1.);
        i.hover(true, at(400));
        i.tick(at(400), Face::Compact);
        i.tick(at(699), Face::Compact);
        assert!(!i.expanded());
        i.tick(at(700), Face::Compact);
        assert!(i.expanded() && !i.active);
        assert_eq!(i.frame.size, Face::Hovered.size());
        i.tick(at(900), Face::Progress);
        assert!(i.frame.size.0 > Face::Overview.size().0);
        i.tick(at(1000), Face::Completed);
        assert_eq!(i.frame.size, Face::Overview.size());
        i.hover(false, at(1010));
        i.hover(true, at(1210));
        i.tick(at(1510), Face::Compact);
        assert!(i.expanded());
        i.hover(false, at(1600));
        i.tick(at(2049), Face::Compact);
        assert!(i.expanded());
        i.tick(at(2050), Face::Compact);
        assert!(!i.expanded());
        i.tick(at(2290), Face::Compact);
        assert_eq!(i.frame, Frame::default());
    }
    #[test]
    fn active_escape_requires_reentry_and_reduced_motion_never_interpolates_geometry() {
        let mut i = Interaction::default();
        i.configure(&Default::default(), true);
        let t = i.origin;
        i.hover(true, t);
        i.open();
        i.tick(t, Face::Compact);
        for ms in 1..=120 {
            i.tick(t + Duration::from_millis(ms), Face::Compact);
            assert!(i.frame.size == Face::Compact.size() || i.frame.size == Face::Overview.size());
        }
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
