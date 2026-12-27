use fb_ui::{
    CleanupAdapter, EscapeOutcome, FocusLayer, HotkeyError, HotkeyManager, InstanceStart,
    MemoryInstanceBroker, MemoryShortcutRegistry, MemoryTray, RegistrationToken, ShellAction,
    ShellLifecycle, ShellState, Shortcut, ShortcutAction, ShortcutBindings, ShortcutRegistrar,
    TrayAction,
};

#[derive(Debug)]
struct FailingCleanup {
    calls: usize,
}

impl CleanupAdapter for FailingCleanup {
    fn cleanup(&mut self) -> Result<(), HotkeyError> {
        self.calls += 1;
        Err(HotkeyError::CleanupFailed)
    }
}

#[derive(Debug, Default)]
struct FailingUnregisterRegistry {
    next: u64,
    active: Vec<RegistrationToken>,
    unregister_calls: usize,
}

impl ShortcutRegistrar for FailingUnregisterRegistry {
    fn register(
        &mut self,
        _shortcut: Shortcut,
        _action: ShortcutAction,
    ) -> Result<RegistrationToken, HotkeyError> {
        self.next += 1;
        let token = RegistrationToken::new(self.next);
        self.active.push(token);
        Ok(token)
    }

    fn unregister(&mut self, _token: RegistrationToken) -> Result<(), HotkeyError> {
        self.unregister_calls += 1;
        Err(HotkeyError::CleanupFailed)
    }
}

#[test]
fn defaults_expose_the_four_product_shortcuts() {
    let bindings = ShortcutBindings::default();
    assert_eq!(
        bindings.get(ShortcutAction::ToggleIsland),
        Some(Shortcut::parse("Alt+Shift+I").unwrap())
    );
    assert_eq!(
        bindings.get(ShortcutAction::CaptureRegion),
        Some(Shortcut::parse("Alt+Shift+A").unwrap())
    );
    assert_eq!(
        bindings.get(ShortcutAction::CaptureTranslation),
        Some(Shortcut::parse("Alt+Shift+T").unwrap())
    );
    assert_eq!(
        bindings.get(ShortcutAction::TranslateSelection),
        Some(Shortcut::parse("Alt+Shift+D").unwrap())
    );
    assert_eq!(bindings.len(), 4);
}

#[test]
fn failed_rebind_keeps_the_old_registration_and_reports_conflict() {
    let registry = MemoryShortcutRegistry::new();
    let mut manager = HotkeyManager::new(registry);
    let old = manager.shortcut(ShortcutAction::ToggleIsland).unwrap();
    let occupied = Shortcut::parse("Ctrl+Shift+P").unwrap();
    manager.registry_mut().occupy(occupied);

    let error = manager
        .rebind(ShortcutAction::ToggleIsland, occupied)
        .unwrap_err();
    assert_eq!(error, HotkeyError::Conflict(occupied));
    assert_eq!(manager.shortcut(ShortcutAction::ToggleIsland), Some(old));
    assert_eq!(manager.trigger(old), Some(ShellAction::ToggleIsland));
    assert_eq!(manager.trigger(occupied), None);
}

#[test]
fn new_registration_succeeds_before_old_binding_is_removed() {
    let mut manager = HotkeyManager::new(MemoryShortcutRegistry::new());
    let old = manager.shortcut(ShortcutAction::CaptureRegion).unwrap();
    let replacement = Shortcut::parse("Ctrl+Alt+R").unwrap();
    manager
        .rebind(ShortcutAction::CaptureRegion, replacement)
        .unwrap();
    assert_eq!(
        manager.shortcut(ShortcutAction::CaptureRegion),
        Some(replacement)
    );
    assert_eq!(manager.trigger(old), None);
    assert_eq!(
        manager.trigger(replacement),
        Some(ShellAction::CaptureRegion)
    );
    let events = manager.registry().events();
    let register = events
        .iter()
        .position(|e| e == &format!("register:{replacement}"))
        .unwrap();
    let unregister = events
        .iter()
        .position(|e| e == &format!("unregister:{old}"))
        .unwrap();
    assert!(register < unregister);
}

#[test]
fn passive_hover_passes_escape_to_the_foreground_program() {
    let mut state = ShellState::default();
    state.hover();
    assert_eq!(state.on_escape(), EscapeOutcome::PassThrough);
}

#[test]
fn active_editor_consumes_escape_from_the_deepest_input_layer() {
    let mut state = ShellState::default();
    state.open_editor();
    state.open_subpanel();
    state.begin_selection();
    state.begin_text_input();
    assert_eq!(
        state.on_escape(),
        EscapeOutcome::Handled(FocusLayer::TextInput)
    );
    assert_eq!(
        state.on_escape(),
        EscapeOutcome::Handled(FocusLayer::Selection)
    );
    assert_eq!(
        state.on_escape(),
        EscapeOutcome::Handled(FocusLayer::Subpanel)
    );
    assert_eq!(
        state.on_escape(),
        EscapeOutcome::Handled(FocusLayer::Editor)
    );
    assert!(!state.has_focus());
    assert_eq!(state.on_escape(), EscapeOutcome::PassThrough);
}

#[test]
fn second_launch_returns_existing_instance_and_wakes_it() {
    let broker = MemoryInstanceBroker::new();
    let first = broker.start("floatbean");
    assert!(matches!(first, InstanceStart::Primary(_)));
    let second = broker.start("floatbean");
    assert_eq!(second, InstanceStart::Secondary { awakened: true });
    assert_eq!(broker.wake_count("floatbean"), 1);
}

#[test]
fn tray_actions_remain_available_when_a_hotkey_is_unavailable() {
    let mut tray = MemoryTray::new();
    tray.emit(TrayAction::CaptureRegion);
    assert_eq!(tray.drain(), vec![TrayAction::CaptureRegion]);
}

#[test]
fn shutdown_cleans_all_replaceable_resources_once() {
    let mut lifecycle = fb_ui::ShellLifecycle::new(
        fb_ui::MemoryCleanupAdapter::named("tray"),
        fb_ui::MemoryCleanupAdapter::named("hotkeys"),
        fb_ui::MemoryCleanupAdapter::named("windows"),
        fb_ui::MemoryCleanupAdapter::named("background"),
    );
    lifecycle.shutdown().unwrap();
    assert!(lifecycle.is_stopped());
    assert!(lifecycle.tray.cleaned);
    assert!(lifecycle.hotkeys.cleaned);
    assert!(lifecycle.windows.cleaned);
    assert!(lifecycle.background.cleaned);
    lifecycle.shutdown().unwrap();
}

#[test]
fn shutdown_attempts_every_phase_and_aggregates_failures_idempotently() {
    let mut lifecycle = ShellLifecycle::new(
        FailingCleanup { calls: 0 },
        FailingCleanup { calls: 0 },
        FailingCleanup { calls: 0 },
        FailingCleanup { calls: 0 },
    );

    let error = lifecycle.shutdown().unwrap_err();
    assert!(matches!(error, HotkeyError::CleanupErrors(ref errors) if errors.len() == 4));
    assert_eq!(lifecycle.tray.calls, 1);
    assert_eq!(lifecycle.hotkeys.calls, 1);
    assert_eq!(lifecycle.windows.calls, 1);
    assert_eq!(lifecycle.background.calls, 1);
    assert!(lifecycle.is_stopped());
    lifecycle.shutdown().unwrap();
    assert_eq!(lifecycle.tray.calls, 1);
}

#[test]
fn hotkey_cleanup_reports_unregister_failures() {
    let mut manager = HotkeyManager::new(FailingUnregisterRegistry::default());
    let error = manager.cleanup().unwrap_err();
    assert!(matches!(error, HotkeyError::CleanupErrors(ref errors) if errors.len() == 4));
    assert_eq!(manager.registry().unregister_calls, 4);
}

#[test]
fn rebind_reports_unregister_failure_and_retains_token_for_cleanup() {
    let mut manager = HotkeyManager::new(FailingUnregisterRegistry::default());
    let replacement = Shortcut::parse("Ctrl+Alt+R").unwrap();
    assert_eq!(
        manager.rebind(ShortcutAction::ToggleIsland, replacement),
        Err(HotkeyError::CleanupFailed)
    );
    let cleanup = manager.cleanup().unwrap_err();
    assert!(matches!(cleanup, HotkeyError::CleanupErrors(ref errors) if errors.len() == 5));
    assert_eq!(manager.registry().unregister_calls, 6);
}

#[test]
fn one_default_registration_failure_does_not_disable_other_shortcuts() {
    let mut registry = MemoryShortcutRegistry::new();
    let blocked = Shortcut::parse("Alt+Shift+T").unwrap();
    registry.occupy(blocked);
    let manager = HotkeyManager::new(registry);
    assert_eq!(manager.shortcut(ShortcutAction::CaptureTranslation), None);
    assert_eq!(
        manager.registration_error(ShortcutAction::CaptureTranslation),
        Some(&HotkeyError::Conflict(blocked))
    );
    assert_eq!(
        manager.shortcut(ShortcutAction::CaptureRegion),
        Some(Shortcut::parse("Alt+Shift+A").unwrap())
    );
}

#[test]
fn failed_rebind_records_conflict_for_visible_shortcut_status() {
    let mut registry = MemoryShortcutRegistry::new();
    let occupied = Shortcut::parse("Ctrl+Shift+P").unwrap();
    registry.occupy(occupied);
    let mut manager = HotkeyManager::new(registry);

    assert_eq!(
        manager.rebind(ShortcutAction::ToggleIsland, occupied),
        Err(HotkeyError::Conflict(occupied))
    );
    assert_eq!(
        manager.registration_error(ShortcutAction::ToggleIsland),
        Some(&HotkeyError::Conflict(occupied))
    );
}
