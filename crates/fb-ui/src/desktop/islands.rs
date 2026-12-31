use super::*;
use crate::island_motion::Face;
use fb_core::{IslandPlacementMode, IslandPreferences, Preferences};
#[cfg(test)]
use rune::{App, AppSpec};
#[cfg(test)]
use std::sync::mpsc;
use std::time::Instant;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IslandEnvironment {
    pub displays: Vec<DisplayInfo>,
    pub pointer: Option<u64>,
    pub foreground: Option<u64>,
    pub fullscreen: Option<u64>,
    pub reduced_motion: bool,
}
impl IslandEnvironment {
    fn placements(&self, mode: IslandPlacementMode) -> Vec<IslandPlacement> {
        let displays: Vec<_> = self
            .displays
            .iter()
            .filter(|d| d.bounds.width > 0 && d.bounds.height > 0 && d.scale_percent > 0)
            .cloned()
            .collect();
        PlacementResolver::resolve(mode, &displays, self.pointer)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ResultOwner {
    Panel,
    Editor(fb_core::CaptureId, fb_core::Revision),
}
#[derive(Default)]
pub(super) struct Islands {
    pub(super) windows: Vec<RuneIslandSurface>,
    environment: IslandEnvironment,
    placement_pending: bool,
    manual_hide: bool,
    temporary: Option<u64>,
    // The tray must still find the owning surface after the notice expires.
    // Neither the source text nor the translation is copied into the island.
    last_result: Option<ResultOwner>,
    notice_until: Option<Instant>,
}

impl Islands {
    pub(super) fn pointer_scale(&self) -> u32 {
        let env = &self.environment;
        env.displays
            .iter()
            .find(|d| Some(d.id) == env.pointer)
            .or_else(|| env.displays.iter().find(|d| d.primary))
            .filter(|d| d.scale_percent > 0)
            .map_or(100, |d| d.scale_percent)
    }
    fn allowed(&self, id: u64, prefs: &IslandPreferences) -> bool {
        !self.manual_hide
            && (!prefs.hide_in_fullscreen
                || self.environment.fullscreen != Some(id)
                || self.temporary == Some(id))
    }
    pub(super) fn suspend(&mut self) {
        for surface in &mut self.windows {
            surface.hide();
        }
        self.temporary = None;
        self.clear_activity();
    }
    pub(super) fn hide_confirmed(&mut self, request: DesktopSurfaceRequest) {
        let count = self.windows.len();
        if count == 0 {
            request.respond(Ok(()));
            return;
        }
        let barrier = Arc::new(Mutex::new((count, Some(request))));
        for island in &mut self.windows {
            let barrier = barrier.clone();
            island.hide_confirmed(move || {
                let mut b = barrier.lock().unwrap();
                b.0 -= 1;
                if b.0 == 0
                    && let Some(request) = b.1.take()
                {
                    request.respond(Ok(()));
                }
            });
        }
    }
    pub(super) fn clear_activity(&mut self) {
        self.last_result = None;
        self.notice_until = None;
    }
    pub(super) fn clear_panel_activity(&mut self) {
        if self.last_result == Some(ResultOwner::Panel) {
            self.clear_activity();
        }
    }
    fn completed(&mut self, owner: ResultOwner, now: Instant) {
        self.last_result = Some(owner);
        self.notice_until = Some(now + Duration::from_millis(fb_core::COMPLETION_DELAY_MS));
    }
    pub(super) fn panel_completed(&mut self, now: Instant) {
        self.completed(ResultOwner::Panel, now);
    }
    pub(super) fn editor_changed(
        &mut self,
        snapshot: &EditorSnapshot,
        old: Option<&EditorSnapshot>,
        now: Instant,
    ) {
        if let Some(rev) = snapshot.original_revision()
            && snapshot.translation().is_some()
            && !old.is_some_and(|s| {
                s.capture_id == snapshot.capture_id
                    && s.original_revision() == Some(rev)
                    && s.translation() == snapshot.translation()
            })
        {
            self.completed(ResultOwner::Editor(snapshot.capture_id, rev), now);
        } else if snapshot.translation().is_none()
            && matches!(self.last_result, Some(ResultOwner::Editor(..)))
        {
            self.clear_activity();
        }
    }
    fn activity(&mut self, now: Instant, pending: bool, enabled: bool, tx: &mut Tx) -> Face {
        if !enabled || pending {
            self.notice_until = None;
            return if enabled {
                Face::Progress
            } else {
                Face::Compact
            };
        }
        if let Some(until) = self.notice_until {
            if now < until {
                tx.wake_after(until - now);
                return Face::Completed;
            }
            self.notice_until = None;
        }
        Face::Compact
    }
}

impl<H: DesktopCommandHandler> DesktopAppState<H> {
    pub(crate) fn reduce_island_motion(&self) -> bool {
        self.preferences.value.island.reduced_motion || self.islands.environment.reduced_motion
    }
    pub(crate) fn apply_preferences(&mut self, next: Preferences) -> Result<(), String> {
        self.handler.save_preferences(&next)?;
        self.preferences.value = next;
        self.preferences.notice = self.handler.shortcut_warning();
        self.reconcile_islands();
        Ok(())
    }
    pub(super) fn open_preferences(&mut self) {
        if !self.locked && self.hidden.is_empty() {
            if !self.preferences.open {
                self.handler.overlay_focus(OverlayFocus::Remember);
                while self.preferences.back() {}
            }
            self.preferences.open = true;
            self.restore();
        }
    }
    pub(crate) fn close_preferences(&mut self) {
        self.preferences.open = false;
        self.handler.overlay_focus(OverlayFocus::ReturnMain);
        self.hide();
    }
    pub(super) fn environment_changed(&mut self, env: Option<IslandEnvironment>) {
        let next = env.unwrap_or_default();
        if next == self.islands.environment {
            return;
        }
        if next.fullscreen != self.islands.environment.fullscreen {
            self.islands.temporary = None;
        }
        self.islands.environment = next;
        self.reconcile_islands();
    }
    fn make_island(&self, placement: IslandPlacement) -> Option<RuneIslandSurface> {
        let handle = self.island_host.as_ref()?.clone();
        let id = placement.display_id();
        let overlay = handle.overlay(move || {
            (
                OverlaySpec::new(
                    "floatbean-island",
                    crate::island::ISLAND_CANVAS,
                    crate::island::island_window_view,
                )
                .options(rune::OverlayOptions {
                    keys: rune::KeyPolicy::OnDemand,
                    input: rune::OverlayInput::Regions,
                    ..Default::default()
                })
                .on_key(crate::island::island_key)
                .interactive(true),
                IslandOverlayState::default(),
            )
        });
        let mut surface = RuneIslandSurface::new(overlay, placement);
        surface.on_presented = Some(H::island_presented);
        surface.bind_monitor(move |action| {
            handle.update(move |state, tx| state.monitor_event(id, action, Instant::now(), tx));
        });
        surface.update_monitor(self.preferences.monitor.clone());
        Some(surface)
    }
    pub(super) fn reconcile_islands(&mut self) {
        if self.locked || !self.hidden.is_empty() {
            return;
        }
        if self.editor_visible() && self.preferences.value.island.hide_during_capture {
            self.resume_islands = true;
            return;
        }
        let prefs = &self.preferences.value.island;
        let mut placements = self.islands.environment.placements(prefs.placement_mode);
        // Crossing a monitor boundary is still a normal pointer leave. Let the
        // user return to the open panel before moving the next compact island.
        // A detached or resized display must never keep a stale surface.
        self.islands.placement_pending = false;
        if self.islands.windows.iter().any(|s| {
            s.motion.showing_overview()
                && self.islands.allowed(s.placement().display_id(), prefs)
                && !placements.contains(&s.placement())
        }) {
            let verified = self
                .islands
                .environment
                .placements(IslandPlacementMode::EveryDisplay);
            if self
                .islands
                .windows
                .iter()
                .all(|s| verified.contains(&s.placement()))
            {
                self.islands.placement_pending = true;
                placements = self
                    .islands
                    .windows
                    .iter()
                    .map(IslandSurface::placement)
                    .collect();
            }
        }
        let translation = self.handler.translation_available();
        // A detached display is never re-targeted by Rune to its fallback primary display.
        self.islands.windows.retain_mut(|surface| {
            let keep = placements.iter().any(|p| *p == surface.placement());
            if !keep {
                surface.retire();
            }
            keep
        });
        for placement in placements {
            let id = placement.display_id();
            let enabled = self.islands.allowed(id, prefs);
            if !self
                .islands
                .windows
                .iter()
                .any(|s| s.placement() == placement)
                && let Some(surface) = self.make_island(placement)
            {
                self.islands.windows.push(surface);
            }
            let Some(surface) = self
                .islands
                .windows
                .iter_mut()
                .find(|s| s.placement() == placement)
            else {
                continue;
            };
            surface.configure(
                prefs,
                self.islands.environment.reduced_motion,
                translation,
                !self.handler.shortcut_warning().is_empty(),
            );
            match (enabled, surface.is_visible()) {
                (true, false) => surface.show(),
                (false, true) => surface.hide(),
                _ => {}
            }
        }
    }
    pub(super) fn toggle_islands(&mut self) {
        if self.locked || !self.hidden.is_empty() {
            return;
        }
        if self.island_host.is_none() {
            for island in &mut self.islands.windows {
                island.toggle();
            }
            return;
        }
        self.islands.manual_hide = !self.islands.manual_hide;
        self.islands.temporary = None;
        if !self.islands.manual_hide {
            self.islands.environment = H::island_environment().unwrap_or_default();
        }
        self.reconcile_islands();
        if !self.islands.manual_hide && !self.island_visible() {
            self.activate_island();
        }
    }
    pub(super) fn activate_island(&mut self) {
        if self.locked || !self.hidden.is_empty() {
            return;
        }
        if self.islands.manual_hide {
            self.status = "灵动岛已手动隐藏，请从托盘恢复".into();
            self.restore();
            return;
        }
        let env = &self.islands.environment;
        let target = [env.pointer, env.foreground]
            .into_iter()
            .flatten()
            .find(|id| {
                self.islands
                    .windows
                    .iter()
                    .any(|s| s.placement().display_id() == *id)
            })
            .or_else(|| {
                self.islands
                    .windows
                    .first()
                    .map(|s| s.placement().display_id())
            });
        if let Some(id) = target
            && let Some(s) = self
                .islands
                .windows
                .iter_mut()
                .find(|s| s.placement().display_id() == id)
        {
            if !s.is_visible() {
                self.islands.temporary = Some(id);
                s.show();
            }
            if s.motion.expanded() {
                s.motion.collapse();
                self.handler.overlay_focus(OverlayFocus::Return);
            } else {
                self.handler.overlay_focus(OverlayFocus::Remember);
                s.motion.open();
            }
        }
    }
    pub(super) fn view_result(&mut self) {
        if self.locked || !self.hidden.is_empty() {
            return;
        }
        self.islands.notice_until = None;
        match self.islands.last_result {
            Some(ResultOwner::Panel) | None => {
                self.handler.overlay_focus(OverlayFocus::Remember);
                self.panel.open = true;
                self.preferences.open = false;
                self.restore();
            }
            Some(ResultOwner::Editor(id, revision))
                if self.editor_snapshot().is_some_and(|s| {
                    s.capture_id == id
                        && s.original_revision() == Some(revision)
                        && s.translation().is_some()
                }) =>
            {
                self.show_editor();
            }
            _ => {}
        }
    }
    pub(super) fn monitor_event(
        &mut self,
        id: u64,
        action: crate::MonitorAction,
        now: Instant,
        tx: &mut Tx,
    ) {
        use crate::MonitorAction;
        if self.locked || !self.hidden.is_empty() {
            return;
        }
        let Some(island) = self
            .islands
            .windows
            .iter_mut()
            .find(|i| i.placement().display_id() == id && i.is_visible())
        else {
            return;
        };
        match action {
            MonitorAction::Hover(inside) => {
                // Windows can activate the HWND before a click callback runs.
                if inside {
                    self.handler.overlay_focus(OverlayFocus::Remember);
                }
                island.motion.hover(inside, now);
            }
            MonitorAction::Open => {
                self.handler.overlay_focus(OverlayFocus::Remember);
                island.motion.open();
            }
            MonitorAction::Escape if !island.motion.active => return,
            MonitorAction::Toggle | MonitorAction::Escape => {
                island.motion.collapse();
                self.handler.overlay_focus(OverlayFocus::Return);
            }
            MonitorAction::Settings => {
                island.motion.collapse();
                self.open_preferences();
            }
            MonitorAction::Capture(extract) => {
                island.motion.collapse();
                self.enqueue(if extract {
                    ShellAction::CaptureTranslation
                } else {
                    ShellAction::CaptureRegion
                });
            }
            MonitorAction::ViewTranslation => {
                if self.islands.notice_until.is_some_and(|until| now < until) {
                    self.view_result();
                }
            }
            _ => self.handler.monitor_action(action),
        }
        tx.request_poll();
    }
    pub(super) fn tick_islands(&mut self, now: Instant, tx: &mut Tx) {
        if self.locked || !self.hidden.is_empty() {
            return;
        }
        let pending = self.handler.selection_running()
            || self.panel.pending.is_some()
            || self.editor_snapshot().is_some_and(|s| s.translating);
        let face = self.islands.activity(
            now,
            pending,
            self.preferences.value.island.show_activity && self.handler.translation_available(),
            tx,
        );
        for surface in &mut self.islands.windows {
            let was_active = surface.motion.active;
            if surface.motion.hover_due(now)
                && !H::island_pointer_hit(surface.placement().display_id())
            {
                surface.motion.hover(false, now);
            }
            surface.tick(now, face, tx);
            if was_active && !surface.motion.active {
                self.handler.overlay_focus(OverlayFocus::Return);
            }
            if self.islands.temporary == Some(surface.placement().display_id())
                && !surface.motion.expanded()
            {
                self.islands.temporary = None;
                surface.hide();
            }
        }
        if self.islands.placement_pending
            && !self
                .islands
                .windows
                .iter()
                .any(|s| s.motion.showing_overview())
        {
            self.reconcile_islands();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MonitorAction;
    #[derive(Default)]
    struct Fake {
        pending: bool,
        reply: Option<crate::TranslationReply>,
        focus: Vec<OverlayFocus>,
    }
    #[test]
    fn manual_hide_survives_fullscreen_exit_and_unplug_until_tray_rechecks_topology() {
        let mut s = desktop();
        let mut env = topology();
        env.displays[0].primary = false;
        env.displays[1].primary = true;
        env.fullscreen = Some(22);
        s.environment_changed(Some(env.clone()));
        assert!(visible(&s).is_empty());
        s.toggle_islands();
        env.fullscreen = None;
        s.environment_changed(Some(env.clone()));
        assert!(visible(&s).is_empty());
        env.displays.pop();
        env.displays[0].primary = true;
        env.pointer = Some(11);
        s.environment_changed(Some(env));
        assert!(visible(&s).is_empty());
        assert_eq!(s.islands.windows[0].placement().display_id(), 11);
        s.toggle_islands();
        assert_eq!(visible(&s), [11]);
    }
    fn topology() -> IslandEnvironment {
        IslandEnvironment {
            displays: vec![
                DisplayInfo::new(11, RectPx::new(0, 0, 1920, 1080), 100, true),
                DisplayInfo::new(22, RectPx::new(-2560, -360, 2560, 1440), 150, false),
            ],
            pointer: Some(22),
            foreground: Some(11),
            ..Default::default()
        }
    }
    impl DesktopCommandHandler for Fake {
        fn overlay_focus(&mut self, action: OverlayFocus) {
            self.focus.push(action);
        }
        fn dispatch(&mut self, _: ShellAction) -> String {
            String::new()
        }
        fn poll(&mut self) -> Option<String> {
            None
        }
        fn selection_running(&self) -> bool {
            self.pending
        }
        fn take_translation(&mut self) -> Option<crate::TranslationReply> {
            self.reply.take()
        }
        fn island_environment() -> Option<IslandEnvironment> {
            Some(topology())
        }
    }
    fn desktop() -> DesktopAppState<Fake> {
        let app = App::new(AppSpec::without_init(
            "test",
            (480., 640.),
            desktop_view::<Fake>,
        ))
        .with_state(DesktopAppState::new(Fake::default()))
        .windowless();
        let mut s = DesktopAppState::new(Fake::default());
        s.island_host = Some(app.handle());
        s.environment_changed(Some(topology()));
        s
    }
    fn visible(s: &DesktopAppState<Fake>) -> Vec<u64> {
        s.islands
            .windows
            .iter()
            .filter(|w| w.is_visible())
            .map(|w| w.placement().display_id())
            .collect()
    }
    #[test]
    fn primary_pointer_every_fullscreen_and_unplug_use_only_verified_displays() {
        let mut s = desktop();
        assert_eq!(visible(&s), [11]);
        let mut prefs = s.preferences.value.clone();
        prefs.island.placement_mode = IslandPlacementMode::PointerDisplay;
        s.apply_preferences(prefs.clone()).unwrap();
        assert_eq!(visible(&s), [22]);
        prefs.island.placement_mode = IslandPlacementMode::EveryDisplay;
        s.apply_preferences(prefs).unwrap();
        assert_eq!(visible(&s).len(), 2);
        let mut env = topology();
        env.fullscreen = Some(22);
        s.environment_changed(Some(env.clone()));
        assert_eq!(visible(&s), [11]);
        s.activate_island();
        assert_eq!(visible(&s).len(), 2);
        let mut tx = Tx::default();
        let t = Instant::now();
        s.monitor_event(22, MonitorAction::Escape, t, &mut tx);
        s.tick_islands(t, &mut tx);
        assert_eq!(visible(&s), [11]);
        env.displays.pop();
        s.environment_changed(Some(env));
        assert_eq!(visible(&s), [11]);
        assert_eq!(s.islands.windows.len(), 1);
        s.environment_changed(None);
        assert!(visible(&s).is_empty());
        s.environment_changed(Some(topology()));
        s.toggle_islands();
        assert!(visible(&s).is_empty());
        s.activate_island();
        assert!(visible(&s).is_empty());
        s.toggle_islands();
        assert_eq!(visible(&s).len(), 2);
        s.session_changed(false);
        assert!(visible(&s).is_empty());
        s.session_changed(true);
        assert_eq!(visible(&s).len(), 2);
    }
    #[test]
    fn switching_island_style_updates_active_surface_in_place_without_recreating_window() {
        let mut s = desktop();
        assert_eq!(visible(&s), [11]);
        assert_eq!(
            s.islands.windows[0].style(),
            fb_core::IslandStyle::DockedNotch
        );
        // Seed per-instance state and expand the live surface; retiring and recreating
        // the window on style change would wipe these readings and collapse motion state.
        s.islands.windows[0].update_readings("CPU", "42%", "GPU", "17%");
        let t = Instant::now();
        let mut tx = Tx::default();
        s.monitor_event(11, MonitorAction::Hover(true), t, &mut tx);
        s.tick_islands(t + Duration::from_millis(fb_core::HOVER_DELAY_MS), &mut tx);
        assert!(s.islands.windows[0].motion.expanded());

        let mut prefs = s.preferences.value.clone();
        for expected in [
            fb_core::IslandStyle::FloatingPill,
            fb_core::IslandStyle::DockedNotch,
        ] {
            prefs.island.style = expected;
            s.apply_preferences(prefs.clone()).unwrap();
            assert_eq!(visible(&s), [11]);
            let surface = &s.islands.windows[0];
            assert_eq!(surface.style(), expected);
            assert_eq!(surface.latest_reading("CPU"), Some("42%"));
            assert_eq!(surface.latest_reading("GPU"), Some("17%"));
            assert!(surface.motion.expanded());
            assert_eq!(surface.animation_starts(), 0);
        }
    }
    #[test]
    fn pointer_display_waits_for_dismiss_but_unplug_retires_the_open_island_now() {
        let mut s = desktop();
        let mut prefs = s.preferences.value.clone();
        prefs.island.placement_mode = IslandPlacementMode::PointerDisplay;
        s.apply_preferences(prefs).unwrap();
        let mut tx = Tx::default();
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        s.monitor_event(22, MonitorAction::Hover(true), t, &mut tx);
        s.tick_islands(at(100), &mut tx);
        s.tick_islands(at(400), &mut tx);
        let mut moved = topology();
        moved.pointer = Some(11);
        s.monitor_event(22, MonitorAction::Hover(false), at(410), &mut tx);
        s.environment_changed(Some(moved.clone()));
        assert_eq!(visible(&s), [22]);
        s.environment_changed(Some(topology()));
        s.monitor_event(22, MonitorAction::Hover(true), at(490), &mut tx);
        s.tick_islands(at(620), &mut tx);
        assert!(s.islands.windows[0].motion.expanded());
        s.monitor_event(22, MonitorAction::Hover(false), at(700), &mut tx);
        s.environment_changed(Some(moved));
        s.tick_islands(at(850), &mut tx);
        assert_eq!(visible(&s), [22]);
        s.tick_islands(at(1090), &mut tx);
        assert_eq!(visible(&s), [11]);
        s.activate_island();
        s.tick_islands(at(1100), &mut tx);
        let mut remaining = topology();
        remaining.displays.remove(0);
        remaining.displays[0].primary = true;
        s.environment_changed(Some(remaining));
        assert_eq!(visible(&s), [22]);
        assert!(!s.islands.windows[0].motion.showing_overview());
    }
    #[test]
    fn capture_barrier_defers_new_windows_and_ignores_stale_restore() {
        let mut s = desktop();
        let request = |id| DesktopSurfaceRequest {
            surface: DesktopSurface::Island,
            capture: fb_core::CaptureId::new(id),
            visible: true,
            reply: mpsc::sync_channel(1).0,
        };
        s.islands.suspend();
        s.hidden
            .insert(DesktopSurface::Island, (fb_core::CaptureId::new(9), true));
        let mut env = topology();
        env.displays.remove(0);
        env.displays[0].primary = true;
        s.environment_changed(Some(env));
        s.apply_surface_request(request(8));
        assert!(!s.island_visible());
        s.apply_surface_request(request(9));
        assert_eq!(visible(&s), [22]);
    }
    #[test]
    fn automatic_dismiss_returns_active_focus_once_and_lock_revokes_the_target() {
        let mut s = desktop();
        let t = Instant::now();
        let mut tx = Tx::default();
        s.activate_island();
        s.monitor_event(11, MonitorAction::Hover(true), t, &mut tx);
        s.monitor_event(11, MonitorAction::Hover(false), t, &mut tx);
        s.tick_islands(t + Duration::from_millis(149), &mut tx);
        assert_eq!(s.handler.focus.last(), Some(&OverlayFocus::Remember));
        s.tick_islands(t + Duration::from_millis(150), &mut tx);
        s.tick_islands(t + Duration::from_millis(450), &mut tx);
        assert_eq!(
            s.handler
                .focus
                .iter()
                .filter(|a| **a == OverlayFocus::Return)
                .count(),
            1
        );
        s.activate_island();
        s.session_changed(false);
        assert_eq!(s.handler.focus.last(), Some(&OverlayFocus::Forget));
    }
    #[test]
    fn active_and_passive_escape_follow_different_paths() {
        let mut s = desktop();
        let t = Instant::now();
        let mut tx = Tx::default();
        s.monitor_event(11, MonitorAction::Hover(true), t, &mut tx);
        s.tick_islands(t + Duration::from_millis(100), &mut tx);
        s.monitor_event(11, MonitorAction::Escape, t, &mut tx);
        let m = &s.islands.windows[0].motion;
        assert!(m.expanded() && !m.active);
        s.monitor_event(11, MonitorAction::Open, t, &mut tx);
        assert!(s.islands.windows[0].motion.active);
        s.monitor_event(11, MonitorAction::Escape, t, &mut tx);
        assert!(!s.islands.windows[0].motion.expanded());
    }
    #[test]
    fn completion_routes_to_current_reply_then_expires_without_erasing_it() {
        for click in [false, true] {
            let mut s = desktop();
            let t = Instant::now();
            let mut tx = Tx::default();
            s.handler.pending = true;
            s.selection_pending = true;
            s.tick_islands(t, &mut tx);
            s.tick_islands(t + Duration::from_millis(300), &mut tx);
            assert_eq!(s.islands.windows[0].motion.face, Face::Progress);
            s.handler.pending = false;
            s.handler.reply = Some(crate::TranslationReply {
                input: crate::TranslationInput {
                    id: 0,
                    text: "example".into(),
                    target: fb_core::SelectionLanguage::Chinese,
                },
                output: Some("示例".into()),
            });
            s.drain_commands();
            let until = s.islands.notice_until.unwrap();
            let before = until - Duration::from_millis(1);
            assert_eq!(
                s.islands.activity(before, false, true, &mut tx),
                Face::Completed
            );
            if click {
                s.monitor_event(11, MonitorAction::ViewTranslation, before, &mut tx);
            } else {
                // A delayed timer must not extend the click target.
                s.monitor_event(11, MonitorAction::ViewTranslation, until, &mut tx);
            }
            assert_eq!(s.panel.open, click);
            assert_eq!(
                s.islands.activity(until, false, true, &mut tx),
                Face::Compact
            );
            assert_eq!(s.panel.output(), Some("示例"));
            s.islands.panel_completed(t);
            assert_eq!(s.islands.activity(t, false, false, &mut tx), Face::Compact);
            assert_eq!(s.panel.output(), Some("示例"));
            s.view_result();
            assert!(s.panel.open);
        }
    }
    #[test]
    fn tray_reopens_screenshot_after_timeout_only_for_the_original_revision() {
        let mut s = desktop();
        let mut snap = EditorSnapshot::new(1, 1, fb_core::Revision::new(1));
        snap.set_screenshot_available(true);
        snap.set_original(fb_core::Revision::new(5), "Retry");
        snap.set_translation("重试");
        let (_, handle) = rune::OverlayHandle::pending();
        s.islands.editor_changed(&snap, None, Instant::now());
        s.attach_editor(RuneEditorSurface::new(handle, snap.clone()));
        let until = s.islands.notice_until.unwrap();
        assert_eq!(
            s.islands.activity(until, false, true, &mut Tx::default()),
            Face::Compact
        );
        s.view_result();
        assert!(s.editor_visible() && !s.panel.open);
        let editor = s.editor.as_mut().unwrap();
        editor.hide();
        snap.set_original(fb_core::Revision::new(6), "Next");
        snap.set_translation("下一个");
        editor.update_snapshot(snap);
        s.view_result();
        assert!(!s.editor_visible() && !s.panel.open);
    }
}
