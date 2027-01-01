//! UI-side island seam and memory surface.
//!
//! Rune owns the real window.  This module keeps the observable window contract independent from
//! Rune so state and placement tests cannot accidentally create a desktop window.

use fb_core::{IslandAnimation, IslandPlacement};
use rune::{Color, Cx, El, OverlayHandle, ScreenEdge, col, el, row, text};
use std::collections::HashMap;

pub const METRIC_LABELS: [&str; 5] = ["CPU", "内存", "GPU", "磁盘", "网络"];
#[derive(Clone, Debug, Default)]
pub struct MonitorView {
    pub values: [String; 5],
    pub details: [String; 5],
    /// Age in milliseconds relative to the current window, and a unitless
    /// fraction or a byte rate. Missing samples split the rendered line.
    pub trends: [Vec<(u32, Option<f32>)>; 5],
    pub secondary: [Vec<(u32, Option<f32>)>; 5],
    pub rates: [[String; 2]; 2],
    pub devices: [Vec<u64>; 5],
    pub all_disks: bool,
    pub device_names: [Vec<String>; 5],
    pub selected: [Option<usize>; 5],
    pub extra: [String; 5],
    pub detail_values: [String; 5],
    pub shared_gpu_memory: String,
    pub memory_fraction: Option<f32>,
    pub paused: bool,
}
#[derive(Clone, Copy, Debug)]
pub enum MonitorAction {
    Hover(bool),
    Open,
    Settings,
    Escape,
    SelectDevice(usize, u64),
    ViewTranslation,
    Capture(bool),
    Cycle(usize),
    Pause,
    Toggle,
    DragStart,
    DragMove(f32, f32),
    DragEnd(bool),
}
#[derive(Clone, Default)]
struct MonitorControl(Option<std::sync::Arc<dyn Fn(MonitorAction) + Send + Sync>>);
impl std::fmt::Debug for MonitorControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MonitorControl")
    }
}

pub trait IslandSurface {
    fn placement(&self) -> IslandPlacement;
    fn show(&mut self);
    fn hide(&mut self);
    fn defer_placement(&mut self, placement: IslandPlacement);
    fn begin_expand(&mut self, animation: IslandAnimation);
    fn update_readings(
        &mut self,
        cpu_label: &str,
        cpu_value: &str,
        gpu_label: &str,
        gpu_value: &str,
    );
    fn window_creations(&self) -> u32;
    fn animation_starts(&self) -> u32;
    fn latest_reading(&self, label: &str) -> Option<&str>;
    fn set_activity(&mut self, _activity: &str, _progress: Option<u8>) {}
    fn complete_activity(&mut self, _message: &str) {}
}

#[derive(Debug, Clone)]
pub struct MemoryIslandSurface {
    placement: IslandPlacement,
    pending_placement: Option<IslandPlacement>,
    visible: bool,
    window_creations: u32,
    animation_starts: u32,
    readings: HashMap<String, String>,
}

/// State rendered by the Rune island overlay.
///
/// The state lives with the overlay so sampling updates can be sent through `OverlayHandle::update`
/// without rebuilding the native surface or replaying an entrance animation.
#[derive(Debug, Clone)]
pub struct IslandOverlayState {
    control: MonitorControl,
    pub monitor: MonitorView,
    pub expanded: bool,
    pub hovered: bool,
    pub from_overview: bool,
    pub from_hovered: bool,
    pub active: bool,
    pub prefs: fb_core::IslandPreferences,
    pub translation_allowed: bool,
    pub shortcut_warning: bool,
    pub detail: Option<usize>,
    pub device_menu: bool,
    pub frame: Option<(f32, f32)>,
    pub opacity: f32,
    pub ring_phase: f32,
    pub animation: IslandAnimation,
    pub cpu_label: String,
    pub cpu_value: String,
    pub gpu_label: String,
    pub gpu_value: String,
    pub origin_x: i32,
    pub origin_y: i32,
    pub dragging: bool,
    pub activity: String,
    pub progress: Option<u8>,
    pub completion: Option<String>,
}

impl Default for IslandOverlayState {
    fn default() -> Self {
        Self {
            monitor: Default::default(),
            control: Default::default(),
            expanded: false,
            hovered: false,
            from_overview: false,
            from_hovered: false,
            active: false,
            prefs: Default::default(),
            translation_allowed: false,
            shortcut_warning: false,
            detail: None,
            device_menu: false,
            frame: None,
            opacity: 1.,
            ring_phase: 0.,
            animation: IslandAnimation::Spring,
            cpu_label: "CPU".to_owned(),
            cpu_value: "--".to_owned(),
            gpu_label: "GPU".to_owned(),
            gpu_value: "--".to_owned(),
            origin_x: 0,
            origin_y: 0,
            dragging: false,
            activity: String::new(),
            progress: None,
            completion: None,
        }
    }
}

/// The transparent host stays anchored at the top centre. Reserve the spring's
/// full excursion (about 498 × 303) so even its peak fits inside the swapchain.
pub(crate) const ISLAND_CANVAS: (f32, f32) = (502., 306.);

/// The original shifts the readouts 46 px left while the ring adds 86 px
/// at 2x. A transparent right inset supplies the remaining 3 px of movement
/// without widening the pill or its native input regions.
pub fn island_window_size((w, h): (f32, f32)) -> (f32, f32) {
    let (compact, height) = Face::Compact.size();
    let (progress, _) = Face::Progress.size();
    let slide = if h == height && w > compact && w <= progress {
        (w - compact) / (progress - compact)
    } else {
        0.
    };
    (w + 3. * slide, h)
}

fn hover(s: &mut IslandOverlayState, inside: bool, _: &mut rune::Tx) {
    if let Some(cb) = &s.control.0 {
        cb(MonitorAction::Hover(inside));
    }
}

#[path = "island_visual.rs"]
mod visual;
use crate::island_motion::{Face, Interaction};
pub use visual::island_overlay_view;
pub(crate) use visual::{island_key, island_window_view, logo, preview_capsule};
/// Screen-edge margin in points for each island style.
pub const fn island_top_margin(style: fb_core::IslandStyle) -> f32 {
    match style {
        fb_core::IslandStyle::DockedNotch => 0.,
        fb_core::IslandStyle::FloatingPill => 10.,
    }
}

pub(crate) const fn screen_edge(edge: fb_core::IslandEdge) -> ScreenEdge {
    match edge {
        fb_core::IslandEdge::Top => ScreenEdge::Top,
        fb_core::IslandEdge::Left => ScreenEdge::Left,
        fb_core::IslandEdge::Right => ScreenEdge::Right,
    }
}

/// Rune-backed implementation of the `IslandSurface` contract.
///
/// The handle is created once by the desktop shell. All subsequent state and placement changes
/// are sent to that handle, preserving the native window and avoiding animation replays while
/// metrics are sampled.
pub struct RuneIslandSurface {
    pub(crate) on_presented: Option<fn()>,
    pub(crate) motion: Interaction,
    keys: bool,
    style: fb_core::IslandStyle,
    edge: fb_core::IslandEdge,
    last_face: Face,
    last_reduced: bool,
    handle: OverlayHandle<IslandOverlayState>,
    placement: IslandPlacement,
    pending_placement: Option<IslandPlacement>,
    custom_rect: Option<(u64, f32, f32)>,
    visible: bool,
    hidden: std::sync::Arc<std::sync::atomic::AtomicBool>,
    window_creations: u32,
    animation_starts: u32,
    readings: HashMap<String, String>,
}

impl RuneIslandSurface {
    pub(crate) fn bind_monitor(&self, cb: impl Fn(MonitorAction) + Send + Sync + 'static) {
        self.handle
            .update(move |s, _| s.control.0 = Some(std::sync::Arc::new(cb)));
    }
    pub(crate) fn configure(
        &mut self,
        prefs: &fb_core::IslandPreferences,
        reduced: bool,
        translation: bool,
        shortcut_warning: bool,
    ) {
        self.motion.configure(prefs, reduced);
        if self.style != prefs.style || self.edge != prefs.edge {
            self.style = prefs.style;
            self.edge = prefs.edge;
            if self.custom_rect.is_none() {
                self.handle
                    .place(screen_edge(self.edge), island_top_margin(self.style));
            }
        }
        let prefs = prefs.clone();
        let animation = self.motion.animation();
        self.handle.update(move |s, tx| {
            if s.prefs.primary_metrics != prefs.primary_metrics
                || s.prefs.style != prefs.style
                || s.prefs.edge != prefs.edge
            {
                tx.instant();
                s.frame = None;
                s.opacity = 1.;
            }
            s.prefs = prefs;
            s.animation = animation;
            s.translation_allowed = translation;
            s.shortcut_warning = shortcut_warning;
        });
    }
    pub(crate) fn retire(&mut self) {
        self.hide();
        self.handle.close();
    }
    pub(crate) fn tick(&mut self, now: std::time::Instant, activity: Face, tx: &mut rune::Tx) {
        if !self.visible {
            return;
        }
        if let Some(delay) = self.motion.tick(now, activity) {
            tx.wake_after(delay);
        }
        let face = self.motion.face;
        let prev_face = self.motion.prev_face;
        let active = self.motion.active;
        let reduced = self.motion.reduced;
        let face_changed = face != self.last_face;
        if !face_changed && self.keys == active && self.last_reduced == reduced {
            return;
        }
        self.last_face = face;
        self.last_reduced = reduced;
        if self.keys != active {
            if active {
                self.handle.request_keys();
            } else {
                self.handle.release_keys();
            }
            self.keys = active;
        }
        self.handle.update(move |s, tx| {
            // Semantic face changes animate on Rune's VSync-paced spring engine.
            // Unprompted periodic metric refreshes stay instant without touching running tracks.
            if face_changed {
                tx.animated();
            }
            s.frame = None;
            s.opacity = 1.;
            s.hovered = face == Face::Hovered;
            s.from_overview = prev_face == Face::Overview;
            s.from_hovered = prev_face == Face::Hovered;
            s.active = active;
            s.animation = if reduced {
                IslandAnimation::Fade
            } else {
                IslandAnimation::Spring
            };
            s.expanded = face == Face::Overview;
            if !s.expanded {
                s.detail = None;
                s.device_menu = false;
            }
            s.activity = if face == Face::Progress {
                "翻译中".into()
            } else {
                String::new()
            };
            s.completion = (face == Face::Completed).then(|| "翻译完成".into());
        });
    }
    pub(crate) fn update_monitor(&self, monitor: MonitorView) {
        self.handle.update(move |s, _| {
            let display = |i: usize| {
                if monitor.paused {
                    "已暂停".into()
                } else if monitor.values[i].is_empty() {
                    "--".into()
                } else {
                    monitor.values[i].clone()
                }
            };
            s.cpu_value = display(0);
            s.gpu_value = display(2);
            s.monitor = monitor;
        });
    }
    pub(crate) fn hide_confirmed(&mut self, done: impl FnOnce() + Send + 'static) {
        if self.hidden.load(std::sync::atomic::Ordering::Acquire) {
            done();
            return;
        }
        self.hide();
        self.handle.after_hidden(move |_, _| done());
    }

    pub fn new(handle: OverlayHandle<IslandOverlayState>, placement: IslandPlacement) -> Self {
        Self {
            handle,
            on_presented: None,
            motion: Default::default(),
            keys: false,
            style: fb_core::IslandStyle::default(),
            edge: fb_core::IslandEdge::default(),
            last_face: Face::Compact,
            last_reduced: false,
            placement,
            pending_placement: None,
            custom_rect: None,
            visible: false,
            hidden: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            window_creations: 1,
            animation_starts: 0,
            readings: HashMap::new(),
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    #[cfg(test)]
    pub(crate) fn style(&self) -> fb_core::IslandStyle {
        self.style
    }

    #[cfg(test)]
    pub(crate) fn edge(&self) -> fb_core::IslandEdge {
        self.edge
    }

    #[cfg(test)]
    pub(crate) fn custom_rect(&self) -> Option<(u64, f32, f32)> {
        self.custom_rect
    }

    pub(crate) fn set_edge_placement(&mut self, placement: IslandPlacement, x_pt: f32, y_pt: f32) {
        let next_rect = Some((placement.display_id(), x_pt, y_pt));
        let changed = self.placement != placement || self.custom_rect != next_rect;
        self.placement = placement;
        self.custom_rect = next_rect;
        if !changed {
            return;
        }
        self.apply_placement(placement);
    }

    pub(crate) fn clear_edge_placement(&mut self, placement: IslandPlacement) {
        let was_custom = self.custom_rect.is_some();
        let display_changed = self.placement != placement;
        self.placement = placement;
        self.custom_rect = None;
        if !was_custom && !display_changed {
            return;
        }
        self.apply_placement(placement);
    }

    pub fn toggle(&mut self) {
        if self.visible {
            self.hide();
        } else {
            self.show();
        }
    }

    fn apply_placement(&self, placement: IslandPlacement) {
        if let Some((display_id, x_pt, y_pt)) = self.custom_rect {
            self.handle
                .set_display(rune::DisplayTarget::Native(rune::NativeDisplayId::Windows(
                    display_id as isize,
                )));
            self.handle
                .set_placement(Some(rune::OverlayPlacement::Rect {
                    x: x_pt,
                    y: y_pt,
                    width: ISLAND_CANVAS.0,
                    height: ISLAND_CANVAS.1,
                }));
            let rect = placement.rect();
            self.handle.update(move |state, _| {
                state.origin_x = rect.x;
                state.origin_y = rect.y;
            });
            return;
        }
        self.handle
            .set_display(rune::DisplayTarget::Native(rune::NativeDisplayId::Windows(
                placement.display_id() as isize,
            )));
        self.handle.set_placement(None);
        self.handle
            .place(screen_edge(self.edge), island_top_margin(self.style));
        let rect = placement.rect();
        self.handle.update(move |state, _| {
            state.origin_x = rect.x;
            state.origin_y = rect.y;
        });
    }
}

impl IslandSurface for RuneIslandSurface {
    fn placement(&self) -> IslandPlacement {
        self.placement
    }

    fn show(&mut self) {
        if let Some(placement) = self.pending_placement.take() {
            self.placement = placement;
        }
        self.motion.reset();
        self.last_face = Face::Compact;
        self.apply_placement(self.placement);
        self.handle.update(|state, tx| {
            tx.settle();
            state.expanded = false;
            state.hovered = false;
            state.from_overview = false;
            state.from_hovered = false;
            state.frame = None;
            state.opacity = 1.;
            state.detail = None;
            state.device_menu = false;
            state.active = false;
            state.dragging = false;
            state.activity.clear();
            state.progress = None;
            state.completion = None;
        });
        self.hidden = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.handle.show();
        if let Some(ready) = self.on_presented {
            self.handle.after_presented(move |_, surface, _| {
                if surface.is_presented() {
                    ready();
                }
            });
        }
        self.visible = true;
    }

    fn hide(&mut self) {
        self.motion.reset();
        self.last_face = Face::Compact;
        if self.keys {
            self.handle.release_keys();
            self.keys = false;
        }
        if self.visible {
            let hidden = self.hidden.clone();
            self.handle.hide();
            self.handle.after_hidden(move |_, _| {
                hidden.store(true, std::sync::atomic::Ordering::Release);
            });
        } else {
            self.handle.hide();
        }
        self.handle.update(|state, tx| {
            tx.settle();
            state.expanded = false;
            state.hovered = false;
            state.from_overview = false;
            state.from_hovered = false;
            state.frame = None;
            state.opacity = 1.;
            state.detail = None;
            state.device_menu = false;
            state.active = false;
            state.dragging = false;
            state.activity.clear();
            state.progress = None;
            state.completion = None;
        });
        self.visible = false;
    }

    fn defer_placement(&mut self, placement: IslandPlacement) {
        if self.visible {
            self.pending_placement = Some(placement);
        } else {
            self.placement = placement;
            self.pending_placement = None;
            self.apply_placement(placement);
        }
    }

    fn begin_expand(&mut self, animation: IslandAnimation) {
        self.animation_starts = self.animation_starts.saturating_add(1);
        self.last_face = Face::Overview;
        self.handle.update(move |state, tx| {
            tx.animated();
            state.expanded = true;
            state.hovered = false;
            state.from_overview = false;
            state.from_hovered = false;
            state.frame = None;
            state.animation = animation;
        });
    }

    fn update_readings(
        &mut self,
        cpu_label: &str,
        cpu_value: &str,
        gpu_label: &str,
        gpu_value: &str,
    ) {
        self.readings
            .insert(cpu_label.to_owned(), cpu_value.to_owned());
        self.readings
            .insert(gpu_label.to_owned(), gpu_value.to_owned());
        let cpu_label = cpu_label.to_owned();
        let cpu_value = cpu_value.to_owned();
        let gpu_label = gpu_label.to_owned();
        let gpu_value = gpu_value.to_owned();
        self.handle.update(move |state, _| {
            state.cpu_label = cpu_label;
            state.monitor.values[0] = cpu_value.clone();
            state.cpu_value = cpu_value;
            state.gpu_label = gpu_label;
            state.monitor.values[2] = gpu_value.clone();
            state.gpu_value = gpu_value;
        });
    }

    fn window_creations(&self) -> u32 {
        self.window_creations
    }

    fn animation_starts(&self) -> u32 {
        self.animation_starts
    }

    fn latest_reading(&self, label: &str) -> Option<&str> {
        self.readings.get(label).map(String::as_str)
    }
    fn set_activity(&mut self, activity: &str, progress: Option<u8>) {
        let activity = activity.to_owned();
        self.handle.update(move |state, _| {
            state.activity = activity;
            state.progress = progress;
            state.completion = None;
        });
    }
    fn complete_activity(&mut self, message: &str) {
        let message = message.to_owned();
        self.handle.update(move |state, _| {
            state.completion = Some(message);
            state.activity.clear();
            state.progress = None;
        });
    }
}
impl MemoryIslandSurface {
    pub fn new(placement: IslandPlacement) -> Self {
        Self {
            placement,
            pending_placement: None,
            visible: false,
            window_creations: 1,
            animation_starts: 0,
            readings: HashMap::new(),
        }
    }
    pub fn is_visible(&self) -> bool {
        self.visible
    }
}
impl IslandSurface for MemoryIslandSurface {
    fn placement(&self) -> IslandPlacement {
        self.placement
    }
    fn show(&mut self) {
        if let Some(placement) = self.pending_placement.take() {
            self.placement = placement;
        }
        self.visible = true;
    }
    fn hide(&mut self) {
        self.visible = false;
    }
    fn defer_placement(&mut self, placement: IslandPlacement) {
        if self.visible {
            self.pending_placement = Some(placement);
        } else {
            self.placement = placement;
            self.pending_placement = None;
        }
    }
    fn begin_expand(&mut self, _animation: IslandAnimation) {
        self.animation_starts = self.animation_starts.saturating_add(1);
    }
    fn update_readings(
        &mut self,
        cpu_label: &str,
        cpu_value: &str,
        gpu_label: &str,
        gpu_value: &str,
    ) {
        self.readings
            .insert(cpu_label.to_owned(), cpu_value.to_owned());
        self.readings
            .insert(gpu_label.to_owned(), gpu_value.to_owned());
    }
    fn window_creations(&self) -> u32 {
        self.window_creations
    }
    fn animation_starts(&self) -> u32 {
        self.animation_starts
    }
    fn latest_reading(&self, label: &str) -> Option<&str> {
        self.readings.get(label).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_core::RectPx;

    #[test]
    fn island_top_margin_matches_style_contract() {
        assert_eq!(island_top_margin(fb_core::IslandStyle::DockedNotch), 0.);
        assert_eq!(island_top_margin(fb_core::IslandStyle::FloatingPill), 10.);
    }

    #[test]
    fn hidden_surface_applies_deferred_placement_on_show() {
        let mut surface =
            MemoryIslandSurface::new(IslandPlacement::new(1, RectPx::new(0, 0, 1, 1)));
        surface.show();
        surface.defer_placement(IslandPlacement::new(2, RectPx::new(1, 0, 1, 1)));
        assert_eq!(surface.placement().display_id(), 1);
        surface.hide();
        surface.show();
        assert_eq!(surface.placement().display_id(), 2);
    }

    #[test]
    fn rune_view_exposes_stable_capsule_elements() {
        let mut runtime = rune::Runtime::new(
            IslandOverlayState::default(),
            island_overlay_view,
            (460.0, 92.0),
            rune::Env::new(false, 1.0),
        );
        runtime.frame(0.0);
        assert!(runtime.find("island-surface").is_some());
        assert!(runtime.find("island-cpu").is_some());
        assert!(runtime.find("island-gpu").is_some());
        assert!(runtime.find("island-logo").is_some());
        assert!(runtime.find("island-divider").is_some());
        assert!(runtime.find("island-activity").is_none());
        assert!(runtime.find("island-completion").is_none());
        runtime.update(|s, _| s.activity = "翻译中".into());
        runtime.frame(0.016);
        assert!(runtime.find("island-activity").is_some());
        assert!(runtime.find("island-progress").is_some());
        assert!(runtime.find("island-cpu").is_some());
        assert!(runtime.find("island-gpu").is_some());
        runtime.update(|s, _| s.completion = Some("翻译完成".into()));
        runtime.frame(0.016);
        assert!(runtime.find("island-completion").is_some());
        assert!(runtime.find("island-progress").is_none());
    }
}
