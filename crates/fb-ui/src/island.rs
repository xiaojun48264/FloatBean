//! UI-side island seam and memory surface.
//!
//! Rune owns the real window.  This module keeps the observable window contract independent from
//! Rune so state and placement tests cannot accidentally create a desktop window.

use fb_core::{IslandAnimation, IslandPlacement};
use rune::{Color, Cx, El, OverlayHandle, ScreenEdge, col, el, row, text};
use std::collections::HashMap;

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
    pub expanded: bool,
    pub animation: IslandAnimation,
    pub cpu_label: String,
    pub cpu_value: String,
    pub gpu_label: String,
    pub gpu_value: String,
    pub origin_x: i32,
    pub origin_y: i32,
    pub activity: String,
    pub progress: Option<u8>,
    pub completion: Option<String>,
}

impl Default for IslandOverlayState {
    fn default() -> Self {
        Self {
            expanded: false,
            animation: IslandAnimation::Spring,
            cpu_label: "CPU".to_owned(),
            cpu_value: "--".to_owned(),
            gpu_label: "GPU".to_owned(),
            gpu_value: "--".to_owned(),
            origin_x: 0,
            origin_y: 0,
            activity: String::new(),
            progress: None,
            completion: None,
        }
    }
}

/// Rune view for the always-on-top capsule. Stable keys are used by R1 layout and snapshot tests.
pub fn island_overlay_view(state: &IslandOverlayState, _: &mut Cx<IslandOverlayState>) -> El {
    let width = if state.expanded { 984.0 } else { 460.0 };
    let height = if state.expanded { 180.0 } else { 92.0 };
    row()
        .key("island-surface")
        .size(width, height)
        .radius(height / 2.0)
        .padding(18.0)
        .gap(14.0)
        .center_y()
        .fill(Color::BLACK.alpha(0.96))
        .child(
            el().key("island-logo")
                .size(18.0, 18.0)
                .radius(9.0)
                .fill(Color {
                    r: 0.596,
                    g: 0.965,
                    b: 0.38,
                    a: 1.0,
                }),
        )
        .child(
            col().key("island-cpu").gap(2.0).child(
                text(format!("{} {}", state.cpu_label, state.cpu_value)).color(Color::WHITE),
            ),
        )
        .child(
            el().key("island-divider")
                .size(1.0, 28.0)
                .fill(Color::WHITE.alpha(0.22)),
        )
        .child(
            col().key("island-gpu").gap(2.0).child(
                text(format!("{} {}", state.gpu_label, state.gpu_value)).color(Color::WHITE),
            ),
        )
        .child(
            text(if state.activity.is_empty() {
                ""
            } else {
                state.activity.as_str()
            })
            .key("island-activity"),
        )
        .child(
            text(
                state
                    .progress
                    .map_or_else(|| "".to_owned(), |progress| format!("进度 {progress}%")),
            )
            .key("island-progress"),
        )
        .child(text(state.completion.as_deref().unwrap_or("")).key("island-completion"))
}

/// Rune-backed implementation of the `IslandSurface` contract.
///
/// The handle is created once by the desktop shell. All subsequent state and placement changes
/// are sent to that handle, preserving the native window and avoiding animation replays while
/// metrics are sampled.
pub struct RuneIslandSurface {
    handle: OverlayHandle<IslandOverlayState>,
    placement: IslandPlacement,
    pending_placement: Option<IslandPlacement>,
    visible: bool,
    window_creations: u32,
    animation_starts: u32,
    readings: HashMap<String, String>,
}

impl RuneIslandSurface {
    pub fn new(handle: OverlayHandle<IslandOverlayState>, placement: IslandPlacement) -> Self {
        Self {
            handle,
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

    pub fn toggle(&mut self) {
        if self.visible {
            self.hide();
        } else {
            self.show();
        }
    }

    fn apply_placement(&self, placement: IslandPlacement) {
        self.handle.set_edge(ScreenEdge::Top);
        self.handle.resize((
            placement.rect().width as f32,
            placement.rect().height as f32,
        ));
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
        self.apply_placement(self.placement);
        self.handle.update(|state, _| {
            state.expanded = false;
            state.activity.clear();
            state.progress = None;
            state.completion = None;
        });
        self.handle.show();
        self.visible = true;
    }

    fn hide(&mut self) {
        self.handle.hide();
        self.handle.update(|state, _| {
            state.expanded = false;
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
        self.handle.update(move |state, _| {
            state.expanded = true;
            state.animation = animation;
        });
        self.handle.resize((984.0, 180.0));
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
            state.cpu_value = cpu_value;
            state.gpu_label = gpu_label;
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
        assert!(runtime.find("island-activity").is_some());
        assert!(runtime.find("island-progress").is_some());
        assert!(runtime.find("island-completion").is_some());
    }
}
