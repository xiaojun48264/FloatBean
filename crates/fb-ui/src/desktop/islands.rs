use super::*;
use crate::island::{ISLAND_CANVAS, island_top_margin};
use crate::island_motion::Face;
use fb_core::{IslandEdge, IslandPlacementMode, IslandPreferences, Preferences};
#[cfg(test)]
use rune::{App, AppSpec};
#[cfg(test)]
use std::sync::mpsc;
use std::time::Instant;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IslandEnvironment {
    pub displays: Vec<DisplayInfo>,
    pub work_offsets: Vec<(u64, i32, i32)>,
    pub pointer: Option<u64>,
    pub foreground: Option<u64>,
    pub fullscreen: Option<u64>,
    pub reduced_motion: bool,
}
impl IslandEnvironment {
    fn valid_displays(&self) -> Vec<DisplayInfo> {
        self.displays
            .iter()
            .filter(|d| d.bounds.width > 0 && d.bounds.height > 0 && d.scale_percent > 0)
            .cloned()
            .collect()
    }

    fn work_offset(&self, display_id: u64) -> (i32, i32) {
        self.work_offsets
            .iter()
            .find(|&&(id, _, _)| id == display_id)
            .map_or((0, 0), |&(_, ox, oy)| (ox, oy))
    }

    fn display_by_id(&self, display_id: u64) -> Option<&DisplayInfo> {
        self.displays.iter().find(|d| {
            d.id == display_id && d.bounds.width > 0 && d.bounds.height > 0 && d.scale_percent > 0
        })
    }

    fn placements(&self, mode: IslandPlacementMode) -> Vec<IslandPlacement> {
        let displays = self.valid_displays();
        PlacementResolver::resolve(mode, &displays, self.pointer)
    }
}

fn compact_capsule_size(prefs: &IslandPreferences) -> (f32, f32) {
    Face::Compact.sized_for(prefs)
}

fn overlay_rect_for(
    display: &DisplayInfo,
    work_offset: (i32, i32),
    prefs: &IslandPreferences,
    offset_per_mille: u16,
    clamp_face: Face,
) -> (f32, f32) {
    let scale = (display.scale_percent.max(100) as f32) / 100.0;
    let work_w = display.bounds.width as f32 / scale;
    let work_h = display.bounds.height as f32 / scale;
    let (compact_w, compact_h) = compact_capsule_size(prefs);
    let (fw, fh) = clamp_face.sized_for(prefs);
    let margin = island_top_margin(prefs.style);
    let t = offset_per_mille.min(1000) as f32 / 1000.0;

    let (mut win_x, mut win_y) = match prefs.edge {
        IslandEdge::Top => {
            let compact_inset_x = (ISLAND_CANVAS.0 - compact_w) * 0.5;
            let travel_x = (work_w - compact_w).max(0.0);
            let mut x = travel_x * t - compact_inset_x;
            let mut y = margin;
            let extra = crate::island_motion::extra_width(prefs);
            let rendered_w = extra + crate::island::island_window_size((fw - extra, fh)).0;
            let f_inset_x = (ISLAND_CANVAS.0 - rendered_w) * 0.5;
            let min_x = -f_inset_x;
            let max_x = (work_w - fw - f_inset_x).max(min_x);
            x = x.clamp(min_x, max_x);
            y = y.clamp(0.0, (work_h - fh).max(0.0));
            (x, y)
        }
        IslandEdge::Left | IslandEdge::Right => {
            let compact_inset_y = (ISLAND_CANVAS.1 - compact_h) * 0.5;
            let travel_y = (work_h - compact_h).max(0.0);
            let f_inset_y = (ISLAND_CANVAS.1 - fh) * 0.5;
            let min_y = -f_inset_y;
            let max_y = (work_h - fh - f_inset_y).max(min_y);
            let y = (travel_y * t - compact_inset_y).clamp(min_y, max_y);
            let x = if prefs.edge == IslandEdge::Left {
                margin.clamp(0.0, (work_w - fw).max(0.0))
            } else {
                let f_inset_x = ISLAND_CANVAS.0 - fw;
                let min_x = -f_inset_x;
                let max_x = (work_w - fw - f_inset_x).max(min_x);
                (work_w - margin - ISLAND_CANVAS.0).clamp(min_x, max_x)
            };
            (x, y)
        }
    };

    let off_x = work_offset.0 as f32 / scale;
    let off_y = work_offset.1 as f32 / scale;
    win_x += off_x;
    win_y += off_y;
    (win_x, win_y)
}

fn effective_clamp_face(surface: &RuneIslandSurface) -> Face {
    if surface.motion.showing_overview() {
        Face::Overview
    } else {
        surface.motion.face
    }
}

fn pill_axis_px(
    display: &DisplayInfo,
    prefs: &IslandPreferences,
    offset_per_mille: Option<u16>,
) -> i32 {
    let scale = (display.scale_percent.max(100) as f32) / 100.0;
    let (compact_w, compact_h) = compact_capsule_size(prefs);
    let t = offset_per_mille.unwrap_or(500).min(1000) as f32 / 1000.0;
    if prefs.edge.is_vertical() {
        let work_h = display.bounds.height as f32 / scale;
        let travel_y = (work_h - compact_h).max(0.0);
        display
            .bounds
            .y
            .saturating_add((travel_y * t * scale).round() as i32)
    } else {
        let work_w = display.bounds.width as f32 / scale;
        let travel_x = (work_w - compact_w).max(0.0);
        display
            .bounds
            .x
            .saturating_add((travel_x * t * scale).round() as i32)
    }
}

#[derive(Clone, Copy, Debug)]
struct ActiveIslandDrag {
    display_id: u64,
    start_cursor_px: Option<(i32, i32)>,
    start_axis_px: i32,
    started_expanded: bool,
    previous_offset: Option<u16>,
    latest: Option<u16>,
    moved: bool,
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
    drag: Option<ActiveIslandDrag>,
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
        self.drag = None;
        for surface in &mut self.windows {
            surface.hide();
        }
        self.temporary = None;
        self.clear_activity();
    }
    pub(super) fn hide_confirmed(&mut self, request: DesktopSurfaceRequest) {
        self.drag = None;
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
        if next.island.edge != self.preferences.value.island.edge
            || next.island.placement_mode != self.preferences.value.island.placement_mode
        {
            self.islands.drag = None;
        }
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
                // The always-visible island should not keep a GPU device alive in tray mode.
                .renderer(rune::RendererKind::Cpu)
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
    pub(crate) fn reset_island_position(&mut self) {
        self.islands.drag = None;
        if self
            .preferences
            .value
            .island
            .edge_offset_per_mille
            .is_none()
        {
            return;
        }
        let mut next = self.preferences.value.clone();
        next.island.edge_offset_per_mille = None;
        if let Err(error) = self.apply_preferences(next) {
            self.preferences.notice = error;
        }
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
        // While dragging on a still-present display (e.g. PointerDisplay mode),
        // keep that display pinned until DragEnd instead of jumping monitors mid-drag.
        // A detached or hidden display must never keep a stale surface or stuck drag.
        self.islands.placement_pending = false;
        if let Some(drag) = self.islands.drag {
            let verified = self
                .islands
                .environment
                .placements(IslandPlacementMode::EveryDisplay);
            if let Some(pinned) = verified
                .iter()
                .copied()
                .find(|p| p.display_id() == drag.display_id)
                && self.islands.allowed(drag.display_id, prefs)
            {
                if !placements.iter().any(|p| p.display_id() == drag.display_id) {
                    placements = vec![pinned];
                    self.islands.placement_pending = true;
                }
            } else {
                self.islands.drag = None;
            }
        }
        if self.islands.drag.is_none()
            && self.islands.windows.iter().any(|s| {
                s.motion.showing_overview()
                    && self.islands.allowed(s.placement().display_id(), prefs)
                    && !placements.contains(&s.placement())
            })
        {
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
                if self
                    .islands
                    .drag
                    .is_some_and(|d| d.display_id == surface.placement().display_id())
                {
                    self.islands.drag = None;
                }
                surface.retire();
            }
            keep
        });
        let saved_offset = prefs.edge_offset_per_mille;
        for placement in placements {
            let id = placement.display_id();
            let enabled = self.islands.allowed(id, prefs);
            if !enabled && self.islands.drag.is_some_and(|d| d.display_id == id) {
                self.islands.drag = None;
            }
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
            let effective_offset = self
                .islands
                .drag
                .filter(|d| d.display_id == id)
                .and_then(|d| d.latest)
                .or(saved_offset);
            if let Some(offset) = effective_offset
                && let Some(display) = self.islands.environment.display_by_id(id)
            {
                let (x_pt, y_pt) = overlay_rect_for(
                    display,
                    self.islands.environment.work_offset(id),
                    prefs,
                    offset,
                    effective_clamp_face(surface),
                );
                surface.set_edge_placement(placement, x_pt, y_pt);
            } else {
                surface.clear_edge_placement(placement);
            }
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
        match action {
            MonitorAction::DragStart => {
                if let Some(display) = self.islands.environment.display_by_id(id).cloned() {
                    let prefs = self.preferences.value.island.clone();
                    let started_expanded = self
                        .islands
                        .windows
                        .iter_mut()
                        .find(|s| s.placement().display_id() == id)
                        .is_some_and(|surface| {
                            if !surface.motion.expanded() {
                                surface.motion.cancel_hover_for_drag(now);
                                false
                            } else {
                                true
                            }
                        });
                    let cursor = H::cursor_position();
                    let start_axis_px = if started_expanded && let Some((cx, cy)) = cursor {
                        let scale = (display.scale_percent.max(100) as f32) / 100.0;
                        let (compact_w_pt, compact_h_pt) = compact_capsule_size(&prefs);
                        if prefs.edge.is_vertical() {
                            cy.saturating_sub((compact_h_pt * 0.5 * scale).round() as i32)
                        } else {
                            cx.saturating_sub((compact_w_pt * 0.5 * scale).round() as i32)
                        }
                    } else {
                        pill_axis_px(&display, &prefs, prefs.edge_offset_per_mille)
                    };
                    self.islands.drag = Some(ActiveIslandDrag {
                        display_id: id,
                        start_cursor_px: cursor,
                        start_axis_px,
                        started_expanded,
                        previous_offset: prefs.edge_offset_per_mille,
                        latest: prefs.edge_offset_per_mille,
                        moved: false,
                    });
                }
                return;
            }
            MonitorAction::DragMove(dx_pt, dy_pt) => {
                self.handle_island_drag_move(id, dx_pt, dy_pt, now, tx);
                tx.request_poll();
                return;
            }
            MonitorAction::DragEnd(cancelled) => {
                self.handle_island_drag_end(cancelled);
                tx.request_poll();
                return;
            }
            _ => {}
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
                if self.islands.drag.is_some() {
                    return;
                }
                // Windows can activate the HWND before a click callback runs.
                if inside {
                    self.handler.overlay_focus(OverlayFocus::Remember);
                }
                island.motion.hover(inside, now);
            }
            MonitorAction::Open => {
                if self.islands.drag.is_some() {
                    return;
                }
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
    fn handle_island_drag_move(
        &mut self,
        id: u64,
        dx_pt: f32,
        dy_pt: f32,
        now: Instant,
        tx: &mut Tx,
    ) {
        let Some(mut drag) = self.islands.drag else {
            return;
        };
        let prefs = self.preferences.value.island.clone();
        let Some(display) = self
            .islands
            .environment
            .display_by_id(drag.display_id)
            .cloned()
        else {
            return;
        };
        let scale = (display.scale_percent.max(100) as f32) / 100.0;
        let (compact_w_pt, compact_h_pt) = compact_capsule_size(&prefs);
        let cursor_now = H::cursor_position();
        let delta_px = if prefs.edge.is_vertical() {
            match (drag.start_cursor_px, cursor_now) {
                (Some((_, sy)), Some((_, cy))) => cy.saturating_sub(sy),
                _ => (dy_pt * scale).round() as i32,
            }
        } else {
            match (drag.start_cursor_px, cursor_now) {
                (Some((sx, _)), Some((cx, _))) => cx.saturating_sub(sx),
                _ => (dx_pt * scale).round() as i32,
            }
        };
        let target_axis_px = drag.start_axis_px.saturating_add(delta_px);
        let (rel_px, max_px) = if prefs.edge.is_vertical() {
            let compact_h_px = (compact_h_pt * scale).round() as i32;
            let max_y_px = (display.bounds.height as i32)
                .saturating_sub(compact_h_px)
                .max(0);
            let rel_y_px = target_axis_px
                .saturating_sub(display.bounds.y)
                .clamp(0, max_y_px);
            (rel_y_px, max_y_px)
        } else {
            let compact_w_px = (compact_w_pt * scale).round() as i32;
            let max_x_px = (display.bounds.width as i32)
                .saturating_sub(compact_w_px)
                .max(0);
            let rel_x_px = target_axis_px
                .saturating_sub(display.bounds.x)
                .clamp(0, max_x_px);
            (rel_x_px, max_x_px)
        };
        let offset = if max_px > 0 {
            ((rel_px as u64 * 1000 + (max_px as u64 / 2)) / max_px as u64).min(1000) as u16
        } else {
            500
        };
        let (x_pt, y_pt) = overlay_rect_for(
            &display,
            self.islands.environment.work_offset(display.id),
            &prefs,
            offset,
            Face::Compact,
        );
        if let Some(surface) = self.islands.windows.iter_mut().find(|s| {
            s.placement().display_id() == drag.display_id || s.placement().display_id() == id
        }) {
            if surface.motion.expanded() || drag.started_expanded {
                let was_active = surface.motion.active;
                surface.motion.collapse_for_drag();
                surface.tick(now, Face::Compact, tx);
                if was_active {
                    self.handler.overlay_focus(OverlayFocus::Return);
                }
                drag.started_expanded = false;
            } else {
                surface.motion.cancel_hover_for_drag(now);
            }
            let placement = surface.placement();
            surface.set_edge_placement(placement, x_pt, y_pt);
        }
        drag.latest = Some(offset);
        drag.moved = true;
        self.islands.drag = Some(drag);
    }

    fn handle_island_drag_end(&mut self, cancelled: bool) {
        let Some(drag) = self.islands.drag.take() else {
            return;
        };
        if cancelled {
            let mut next = self.preferences.value.clone();
            next.island.edge_offset_per_mille = drag.previous_offset;
            self.preferences.value = next;
            self.reconcile_islands();
            return;
        }
        if !drag.moved {
            if self.islands.placement_pending {
                self.reconcile_islands();
            }
            return;
        }
        let mut next = self.preferences.value.clone();
        next.island.edge_offset_per_mille = drag.latest;
        if let Err(error) = self.apply_preferences(next) {
            self.preferences.notice = error;
            self.reconcile_islands();
        }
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
        let prefs = &self.preferences.value.island;
        let saved_offset = prefs.edge_offset_per_mille;
        for surface in &mut self.islands.windows {
            let was_active = surface.motion.active;
            let before_face = effective_clamp_face(surface);
            if surface.motion.hover_due(now)
                && !H::island_pointer_hit(surface.placement().display_id())
            {
                surface.motion.hover(false, now);
            }
            surface.tick(now, face, tx);
            let after_face = effective_clamp_face(surface);
            let being_dragged = self
                .islands
                .drag
                .is_some_and(|d| d.display_id == surface.placement().display_id());
            if before_face != after_face
                && !being_dragged
                && let Some(offset) = saved_offset
                && let Some(display) = self
                    .islands
                    .environment
                    .display_by_id(surface.placement().display_id())
            {
                let placement = surface.placement();
                let (x_pt, y_pt) = overlay_rect_for(
                    display,
                    self.islands.environment.work_offset(placement.display_id()),
                    prefs,
                    offset,
                    after_face,
                );
                surface.set_edge_placement(placement, x_pt, y_pt);
            }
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

    #[test]
    fn top_edge_drag_slides_horizontally_only_stays_on_monitor_and_resets() {
        let mut s = desktop();
        let t = Instant::now();
        let mut tx = Tx::default();
        assert_eq!(visible(&s), [11]);
        assert_eq!(s.islands.windows[0].edge(), IslandEdge::Top);
        assert_eq!(s.preferences.value.island.edge_offset_per_mille, None);

        // Drag diagonally: only X moves along the top edge, Y stays pinned to top margin (0 pt).
        s.monitor_event(11, MonitorAction::DragStart, t, &mut tx);
        s.monitor_event(11, MonitorAction::DragMove(240.0, 320.0), t, &mut tx);
        let rect = s.islands.windows[0]
            .custom_rect()
            .expect("edge placement active");
        assert_eq!(rect.0, 11);
        assert_eq!(rect.2, 0.0, "top-edge drag must keep y pinned to top edge");
        s.monitor_event(11, MonitorAction::DragEnd(false), t, &mut tx);
        let saved = s
            .preferences
            .value
            .island
            .edge_offset_per_mille
            .expect("top offset persisted");
        assert!(saved > 500 && saved < 1000, "saved={saved}");

        // Dragging far past the left edge stays on display 11 (no cross-monitor) and clamps to 0.
        s.monitor_event(11, MonitorAction::DragStart, t, &mut tx);
        s.monitor_event(11, MonitorAction::DragMove(-2500.0, 200.0), t, &mut tx);
        s.monitor_event(11, MonitorAction::DragEnd(false), t, &mut tx);
        assert_eq!(visible(&s), [11]);
        assert_eq!(s.preferences.value.island.edge_offset_per_mille, Some(0));

        // Reset returns to centered default along the top edge.
        s.reset_island_position();
        assert_eq!(s.preferences.value.island.edge_offset_per_mille, None);
        assert_eq!(s.islands.windows[0].custom_rect(), None);
    }

    #[test]
    fn left_and_right_edge_drags_slide_vertically_only_and_pin_to_side_edge() {
        let mut s = desktop();
        let t = Instant::now();
        let mut tx = Tx::default();

        for edge in [IslandEdge::Left, IslandEdge::Right] {
            let mut prefs = s.preferences.value.clone();
            prefs.island.edge = edge;
            prefs.island.edge_offset_per_mille = None;
            s.apply_preferences(prefs).unwrap();
            assert_eq!(s.islands.windows[0].edge(), edge);

            // Drag diagonally: only Y moves along the vertical side edge; X stays pinned to the edge.
            s.monitor_event(11, MonitorAction::DragStart, t, &mut tx);
            s.monitor_event(11, MonitorAction::DragMove(300.0, 220.0), t, &mut tx);
            let (_, x_pt, _) = s.islands.windows[0]
                .custom_rect()
                .expect("side-edge placement active");
            if edge == IslandEdge::Left {
                assert_eq!(x_pt, 0.0, "left edge must keep x pinned at 0");
            } else {
                assert!(
                    (x_pt - (1920.0 - ISLAND_CANVAS.0)).abs() < 0.5,
                    "right edge must keep right side pinned to screen edge: x_pt={x_pt}"
                );
            }
            s.monitor_event(11, MonitorAction::DragEnd(false), t, &mut tx);
            let saved = s
                .preferences
                .value
                .island
                .edge_offset_per_mille
                .expect("vertical offset persisted");
            assert!(saved > 500 && saved <= 1000, "edge={edge}, saved={saved}");

            // Dragging far past the bottom clamps to 1000 on the same monitor.
            s.monitor_event(11, MonitorAction::DragStart, t, &mut tx);
            s.monitor_event(11, MonitorAction::DragMove(-900.0, 2000.0), t, &mut tx);
            s.monitor_event(11, MonitorAction::DragEnd(false), t, &mut tx);
            assert_eq!(visible(&s), [11]);
            assert_eq!(s.preferences.value.island.edge_offset_per_mille, Some(1000));
        }
    }

    #[test]
    fn activity_and_completion_faces_clamp_inside_work_area_and_suspend_clears_drag() {
        let display = DisplayInfo::new(11, RectPx::new(0, 0, 1920, 1080), 100, true);
        let mut prefs = IslandPreferences::default();

        // Top edge at offset=0 and 1000: Progress and Completed faces must not clip past [0, 1920].
        for offset in [0u16, 1000] {
            for face in [Face::Progress, Face::Completed, Face::Overview] {
                let (fw, fh) = face.sized_for(&prefs);
                let (wx, wy) = overlay_rect_for(&display, (0, 0), &prefs, offset, face);
                let extra = crate::island_motion::extra_width(&prefs);
                let rendered_w = extra + crate::island::island_window_size((fw - extra, fh)).0;
                let inset_x = (ISLAND_CANVAS.0 - rendered_w) * 0.5;
                assert!(
                    wx + inset_x >= -0.01 && wx + inset_x + fw <= 1920.01,
                    "top offset={offset} face={face:?} clipped x: wx={wx}"
                );
                assert!(
                    wy >= -0.01 && wy + fh <= 1080.01,
                    "top offset={offset} face={face:?} clipped y: wy={wy}"
                );
            }
        }

        // Left & Right edges at offset=0 and 1000: Progress and Overview must stay inside [0, 1080].
        for edge in [IslandEdge::Left, IslandEdge::Right] {
            prefs.edge = edge;
            for offset in [0u16, 1000] {
                for face in [Face::Progress, Face::Completed, Face::Overview] {
                    let (_, fh) = face.sized_for(&prefs);
                    let (_, wy) = overlay_rect_for(&display, (0, 0), &prefs, offset, face);
                    let inset_y = (ISLAND_CANVAS.1 - fh) * 0.5;
                    assert!(
                        wy + inset_y >= -0.01 && wy + inset_y + fh <= 1080.01,
                        "edge={edge} offset={offset} face={face:?} clipped y: wy={wy}"
                    );
                }
            }
        }

        // Suspending mid-drag clears drag state so subsequent hover expands normally.
        let mut s = desktop();
        let t = Instant::now();
        let mut tx = Tx::default();
        s.monitor_event(11, MonitorAction::DragStart, t, &mut tx);
        assert!(s.islands.drag.is_some());
        s.islands.suspend();
        assert!(s.islands.drag.is_none());
        s.reconcile_islands();
        s.monitor_event(11, MonitorAction::Hover(true), t, &mut tx);
        s.tick_islands(t + Duration::from_millis(fb_core::HOVER_DELAY_MS), &mut tx);
        assert!(s.islands.windows[0].motion.expanded());
    }

    #[test]
    fn pointer_display_drag_pins_monitor_until_release_and_detach_clears_drag() {
        let mut s = desktop();
        let mut prefs = s.preferences.value.clone();
        prefs.island.placement_mode = IslandPlacementMode::PointerDisplay;
        s.apply_preferences(prefs).unwrap();
        assert_eq!(visible(&s), [22]);

        let t = Instant::now();
        let mut tx = Tx::default();
        s.monitor_event(22, MonitorAction::DragStart, t, &mut tx);
        s.monitor_event(22, MonitorAction::DragMove(120.0, 0.0), t, &mut tx);
        // Long-press Open must be ignored while dragging.
        s.monitor_event(22, MonitorAction::Open, t, &mut tx);
        assert!(!s.islands.windows[0].motion.expanded());

        // Cursor crossing onto display 11 mid-drag must NOT retire display 22's island.
        let mut crossed = topology();
        crossed.pointer = Some(11);
        s.environment_changed(Some(crossed));
        assert_eq!(visible(&s), [22]);
        assert!(s.islands.drag.is_some());

        // Finishing the drag persists offset and reconciles to pointer display 11.
        s.monitor_event(22, MonitorAction::DragEnd(false), t, &mut tx);
        assert!(s.islands.drag.is_none());
        assert_eq!(visible(&s), [11]);

        // Unplugging the actively dragged display clears drag so hover works on remaining display.
        s.monitor_event(11, MonitorAction::DragStart, t, &mut tx);
        assert!(s.islands.drag.is_some());
        let mut detached = topology();
        detached.displays.remove(0);
        detached.displays[0].primary = true;
        detached.pointer = Some(22);
        s.environment_changed(Some(detached));
        assert!(s.islands.drag.is_none());
        assert_eq!(visible(&s), [22]);
        let t2 = Instant::now();
        s.monitor_event(22, MonitorAction::Hover(true), t2, &mut tx);
        s.tick_islands(t2 + Duration::from_millis(fb_core::HOVER_DELAY_MS), &mut tx);
        assert!(s.islands.windows[0].motion.expanded());
    }
}
