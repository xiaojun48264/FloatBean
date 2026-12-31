use fb_core::{
    DisplayInfo, IslandEvent, IslandMode, IslandPlacementMode, IslandState, IslandStateMachine,
    MemoryPlacementStore, MonoTime, PlacementResolver, RectPx, TestClock,
};
use std::sync::Arc;

#[test]
fn hover_expands_after_100ms_and_cancelled_hover_never_late_expands() {
    let clock = Arc::new(TestClock::new(10));
    let mut island = IslandStateMachine::new(clock.clone());
    island.pointer_enter();
    assert_eq!(island.state(), IslandState::Compact);
    clock.advance(50);
    island.pointer_leave();
    clock.advance(100);
    island.tick();
    assert_eq!(island.state(), IslandState::Compact);

    island.pointer_enter();
    clock.advance(99);
    island.tick();
    assert_eq!(island.state(), IslandState::Compact);
    clock.advance(1);
    island.tick();
    assert_eq!(island.state(), IslandState::Expanded);

    island.pointer_leave();
    clock.advance(80);
    island.pointer_enter();
    clock.advance(100);
    island.tick();
    assert_eq!(island.state(), IslandState::Expanded);
}

#[test]
fn long_press_requires_400ms_and_release_cancels_early_press() {
    let clock = Arc::new(TestClock::new(0));
    let mut island = IslandStateMachine::with_options(clock.clone(), IslandMode::LongPress);
    island.pointer_enter();
    island.press_started();
    clock.advance(399);
    island.tick();
    assert_eq!(island.state(), IslandState::Compact);
    island.press_released();
    clock.advance(100);
    island.tick();
    assert_eq!(island.state(), IslandState::Compact);

    island.press_started();
    clock.advance(400);
    island.tick();
    assert_eq!(island.state(), IslandState::Expanded);
}

#[test]
fn expanded_dismisses_after_150ms_and_reentry_cancels_old_deadline() {
    let clock = Arc::new(TestClock::new(0));
    let mut island = IslandStateMachine::new(clock.clone());
    island.pointer_enter();
    clock.advance(100);
    island.tick();
    assert_eq!(island.state(), IslandState::Expanded);
    island.pointer_leave();
    clock.advance(80);
    island.pointer_enter();
    clock.advance(100);
    island.tick();
    assert_eq!(island.state(), IslandState::Expanded);
    island.pointer_leave();
    clock.advance(149);
    island.tick();
    assert_eq!(island.state(), IslandState::Expanded);
    clock.advance(1);
    island.tick();
    assert_eq!(island.state(), IslandState::Compact);
}

#[test]
fn activity_and_completion_are_timed_states() {
    let clock = Arc::new(TestClock::new(0));
    let mut island = IslandStateMachine::new(clock.clone());
    island.activity_started();
    assert_eq!(island.state(), IslandState::Active);
    island.activity_completed();
    assert_eq!(island.state(), IslandState::Completed);
    clock.advance(1_999);
    island.tick();
    assert_eq!(island.state(), IslandState::Completed);
    clock.advance(1);
    island.tick();
    assert_eq!(island.state(), IslandState::Compact);
}

#[test]
fn reduced_motion_uses_fade_without_rebound() {
    let clock = Arc::new(TestClock::new(0));
    let mut island = IslandStateMachine::new(clock);
    assert_eq!(island.animation(), fb_core::IslandAnimation::Spring);
    island.set_reduced_motion(true);
    assert_eq!(island.animation(), fb_core::IslandAnimation::Fade);
}

fn displays() -> Vec<DisplayInfo> {
    vec![
        DisplayInfo::new(1, RectPx::new(0, 0, 1920, 1080), 100, true),
        DisplayInfo::new(2, RectPx::new(-2560, 0, 2560, 1440), 150, false),
    ]
}

#[test]
fn placement_modes_resolve_primary_pointer_and_every_display() {
    let d = displays();
    let primary = PlacementResolver::resolve(IslandPlacementMode::PrimaryDisplay, &d, Some(2));
    assert_eq!(primary.len(), 1);
    assert_eq!(primary[0].display_id(), 1);
    assert_eq!(primary[0].rect(), RectPx::new(730, 0, 460, 92));

    let pointer = PlacementResolver::resolve(IslandPlacementMode::PointerDisplay, &d, Some(2));
    assert_eq!(pointer[0].display_id(), 2);
    assert_eq!(pointer[0].rect(), RectPx::new(-1625, 0, 690, 138));

    let every = PlacementResolver::resolve(IslandPlacementMode::EveryDisplay, &d, Some(1));
    assert_eq!(
        every.iter().map(|p| p.display_id()).collect::<Vec<_>>(),
        vec![1, 2]
    );
}

#[test]
fn topology_change_reselects_unavailable_target_without_reusing_old_rect() {
    let d = displays();
    let mut resolver = PlacementResolver::new(IslandPlacementMode::PointerDisplay);
    resolver.update_topology(d.clone(), Some(2));
    let old = resolver.placements().to_vec();
    resolver.update_topology(vec![d[0].clone()], Some(2));
    let current = resolver.placements();
    assert_eq!(current.len(), 1);
    assert_eq!(current[0].display_id(), 1);
    assert_ne!(current[0].rect(), old[0].rect());
    assert!(resolver.topology_generation() > 1);
}

#[test]
fn placement_mode_persists_with_stable_contract() {
    let mut store = MemoryPlacementStore::default();
    assert_eq!(store.load(), IslandPlacementMode::PrimaryDisplay);
    store.save(IslandPlacementMode::EveryDisplay).unwrap();
    assert_eq!(store.load(), IslandPlacementMode::EveryDisplay);
    assert_eq!(store.serialized(), "every-display");
    assert_eq!(
        IslandPlacementMode::parse(store.serialized()).unwrap(),
        IslandPlacementMode::EveryDisplay
    );
}

#[test]
fn event_api_accepts_explicit_monotonic_time() {
    let mut island = IslandStateMachine::from_clock(TestClock::new(0));
    island.handle(IslandEvent::PointerEnter, MonoTime::from_millis(0));
    island.handle(IslandEvent::Tick, MonoTime::from_millis(100));
    assert_eq!(island.state(), IslandState::Expanded);
}
