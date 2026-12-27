use fb_core::{IslandAnimation, IslandPlacement, RectPx};
use fb_ui::{IslandSurface, MemoryIslandSurface, RuneIslandSurface};

#[test]
fn sampling_updates_existing_surface_without_rebuilding_or_replaying_animation() {
    let mut surface =
        MemoryIslandSurface::new(IslandPlacement::new(1, RectPx::new(730, 0, 460, 92)));
    surface.begin_expand(IslandAnimation::Spring);
    surface.update_readings("cpu", "42%", "gpu", "7%");
    surface.update_readings("cpu", "43%", "gpu", "8%");
    assert_eq!(surface.window_creations(), 1);
    assert_eq!(surface.animation_starts(), 1);
    assert_eq!(surface.latest_reading("cpu"), Some("43%"));
}

#[test]
fn placement_update_is_deferred_until_next_showing() {
    let mut surface =
        MemoryIslandSurface::new(IslandPlacement::new(1, RectPx::new(730, 0, 460, 92)));
    surface.show();
    surface.defer_placement(IslandPlacement::new(2, RectPx::new(-1625, 0, 690, 138)));
    assert_eq!(surface.placement().display_id(), 1);
    surface.hide();
    surface.show();
    assert_eq!(surface.placement().display_id(), 2);
}

#[test]
fn rune_surface_keeps_one_visible_overlay_while_forwarding_updates() {
    let (_, handle) = rune::OverlayHandle::<fb_ui::IslandOverlayState>::pending();
    let mut surface = RuneIslandSurface::new(
        handle,
        IslandPlacement::new(1, RectPx::new(730, 0, 460, 92)),
    );

    surface.show();
    surface.begin_expand(IslandAnimation::Spring);
    surface.update_readings("cpu", "42%", "gpu", "7%");

    assert!(surface.is_visible());
    assert_eq!(surface.window_creations(), 1);
    assert_eq!(surface.animation_starts(), 1);
}
