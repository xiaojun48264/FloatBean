//! One lazy geometry query per hovered window per frozen frame. Never block
//! pointer handling on accessibility providers in another process.
use super::*;
use fb_core::ControlBounds;
use std::sync::{Mutex, OnceLock};

type Query = Box<dyn FnOnce() -> Vec<ControlBounds> + Send>;

pub struct SnapWindow {
    bounds: RectPx,
    query: Mutex<Option<Query>>,
    elements: Arc<OnceLock<Vec<ControlBounds>>>,
    // Only the Rune poll that requests a redraw publishes completed geometry.
    // A provider finishing between a paint and a press must not change the hit.
    published: OnceLock<()>,
}

impl std::fmt::Debug for SnapWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SnapWindow").field(&self.bounds).finish()
    }
}

impl SnapWindow {
    pub fn new(
        bounds: RectPx,
        query: impl FnOnce() -> Vec<ControlBounds> + Send + 'static,
    ) -> Self {
        Self {
            bounds,
            query: Mutex::new(Some(Box::new(query))),
            elements: Arc::default(),
            published: OnceLock::new(),
        }
    }

    fn load(&self) {
        if let Some(query) = self.query.lock().unwrap().take() {
            let result = self.elements.clone();
            if std::thread::Builder::new()
                .name("capture-geometry".into())
                .spawn(move || {
                    let _ = result.set(query());
                })
                .is_err()
            {
                let _ = self.elements.set(Vec::new());
            }
        }
    }

    /// Only traverse ancestors of the hit control. Overlapping siblings and
    /// identical wrappers are not additional selection levels.
    fn path(&self, point: (i32, i32)) -> Vec<RectPx> {
        let mut path = Vec::new();
        if self.published.get().is_some()
            && let Some(nodes) = self.elements.get()
        {
            let mut current = nodes
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, node)| inside(node.rect, point))
                .min_by_key(|(_, node)| u64::from(node.rect.width) * u64::from(node.rect.height))
                .map(|(i, _)| i);
            while let Some(index) = current {
                let node = nodes[index];
                let r = node.rect;
                if inside(r, point) && r != self.bounds && !path.contains(&r) {
                    path.push(r);
                }
                current = node.parent.filter(|&p| p < index);
            }
        }
        path.push(self.bounds);
        path
    }
}

fn inside(r: RectPx, (x, y): (i32, i32)) -> bool {
    x >= r.x && y >= r.y && x < r.x + r.width as i32 && y < r.y + r.height as i32
}

#[test]
fn a_wheel_step_before_the_first_tree_arrives_selects_the_windows_immediate_child() {
    let root = RectPx::new(0, 0, 640, 400);
    let panel = RectPx::new(30, 30, 540, 230);
    let button = RectPx::new(80, 80, 60, 30);
    let mut s = EditorSnapshot::new(640, 400, Revision::new(1));
    s.selecting = true;
    s.window_only = true;
    s.pointer_px = Some((90, 90));
    s.snap_windows = Arc::from([SnapWindow::new(root, Vec::new)]);
    s.snap_windows[0]
        .elements
        .set(vec![
            ControlBounds {
                rect: panel,
                parent: None,
            },
            ControlBounds {
                rect: button,
                parent: Some(0),
            },
        ])
        .unwrap();
    let mut tx = Tx::default();
    assert!(s.wheel_level(rune::WheelEvent::new(0., -90.), &mut tx));
    assert_eq!(s.hover_rect(), Some(root));
    assert!(poll(&mut s, 0., &mut tx));
    assert_eq!(s.hover_rect(), Some(panel));
    assert!(s.wheel_level(rune::WheelEvent::new(0., -90.), &mut tx));
    assert_eq!(s.hover_rect(), Some(button));
}

#[test]
fn completed_controls_do_not_retarget_a_press_before_redraw() {
    let win = RectPx::new(10, 10, 100, 80);
    let control = RectPx::new(20, 20, 30, 30);
    let mut state = EditorSnapshot::new(180, 120, Revision::new(4));
    state.selecting = true;
    state.pointer_px = Some((25, 25));
    state.snap_windows = Arc::from([SnapWindow::new(win, Vec::new)]);
    state.waiting_for_controls = true;
    assert_eq!(state.hover_rect(), Some(win));
    state.snap_windows[0]
        .elements
        .set(vec![ControlBounds {
            rect: control,
            parent: None,
        }])
        .unwrap();
    assert_eq!(state.snap_at((25, 25)), Some(win));
    assert!(poll(&mut state, 0., &mut Tx::default()));
    assert_eq!(state.hover_rect(), Some(control));
}

impl EditorSnapshot {
    fn window_at(&self, point: (i32, i32)) -> Option<&SnapWindow> {
        self.snap_windows
            .iter()
            .find(|window| inside(window.bounds, point))
    }

    pub(super) fn snap_at(&self, point: (i32, i32)) -> Option<RectPx> {
        let window = self.window_at(point)?;
        if self.window_only {
            return Some(window.bounds);
        }
        let path = window.path(point);
        self.chosen_level
            .filter(|r| path.contains(r))
            .or_else(|| path.first().copied())
    }

    pub(super) fn wheel_level(&mut self, ev: rune::WheelEvent, tx: &mut Tx) -> bool {
        if !self.selecting
            || self.crop.is_some()
            || self.long_image
            || self.canvas_locked()
            || self.gesture_active()
            || ev.cancelled
            || ev.dy == 0.
            || ev.momentum
        {
            return false;
        }
        let Some(point) = self.pointer_px else {
            return false;
        };
        let Some(window) = self.window_at(point) else {
            return false;
        };
        let loading = window.published.get().is_none();
        let path = window.path(point);
        let index = if self.window_only {
            path.len() - 1
        } else {
            self.chosen_level
                .and_then(|chosen| path.iter().position(|r| *r == chosen))
                .unwrap_or(0)
        };
        if ev.precise {
            if self.level_scroll.signum() != ev.dy.signum() {
                self.level_scroll = 0.;
            }
            self.level_scroll += ev.dy;
            if self.level_scroll.abs() < 30. {
                return true;
            }
        }
        self.level_scroll = 0.;
        self.window_only = false;
        if loading {
            // Until the UIA tree is published the visible level is the window.
            // Preserve wheel intent relative to that level, not the future leaf.
            let depth = self
                .pending_level
                .filter(|(p, _)| *p == point)
                .map_or(0, |(_, d)| d);
            self.pending_level = Some((
                point,
                if ev.dy > 0. {
                    depth.saturating_sub(1)
                } else {
                    depth.saturating_add(1)
                },
            ));
            self.probe_hover(tx);
            return true;
        }
        let index = if ev.dy > 0. {
            (index + 1).min(path.len() - 1)
        } else {
            index.saturating_sub(1)
        };
        self.chosen_level = (index > 0).then_some(path[index]);
        self.probe_hover(tx);
        tx.instant();
        true
    }

    pub(super) fn hover_rect(&self) -> Option<RectPx> {
        if self.dragging_selection || self.anchor.is_some() {
            return None;
        }
        self.snap_at(self.pointer_px?)
    }

    pub(super) fn probe_hover(&mut self, tx: &mut Tx) {
        if self
            .pending_level
            .is_some_and(|(point, _)| Some(point) != self.pointer_px)
            || self.crop.is_some()
            || self.dragging_selection
        {
            self.pending_level = None;
        }
        if self
            .chosen_level
            .is_some_and(|level| self.pointer_px.and_then(|pt| self.snap_at(pt)) != Some(level))
        {
            self.chosen_level = None;
            self.level_scroll = 0.;
        }
        self.waiting_for_controls = false;
        if self.selecting
            && self.crop.is_none()
            && !self.dragging_selection
            && !self.window_only
            && let Some(window) = self.pointer_px.and_then(|p| self.window_at(p))
            && window.published.get().is_none()
        {
            window.load();
            self.waiting_for_controls = true;
            tx.wake_after(std::time::Duration::from_millis(40));
        }
    }
}

pub(crate) fn poll(s: &mut EditorSnapshot, time: f64, tx: &mut Tx) -> bool {
    if s.waiting_for_controls {
        if let Some(w) = s.pointer_px.and_then(|p| s.window_at(p))
            && w.elements.get().is_some()
        {
            let _ = w.published.set(());
            if let Some((point, depth)) = s.pending_level
                && Some(point) == s.pointer_px
                && !s.gesture_active()
                && s.crop.is_none()
            {
                let path = w.path(point);
                let index = (path.len() - 1).saturating_sub(depth);
                s.chosen_level = (index > 0).then_some(path[index]);
            }
            s.pending_level = None;
        }
        s.probe_hover(tx);
        if !s.waiting_for_controls {
            tx.instant();
            return true;
        }
    }
    save::poll(s, time, tx)
}
