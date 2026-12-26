//! UI-side island seam and memory surface.
//!
//! Rune owns the real window.  This module keeps the observable window contract independent from
//! Rune so state and placement tests cannot accidentally create a desktop window.

use fb_core::{IslandAnimation, IslandPlacement};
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
}
