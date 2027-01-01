use fb_core::{
    DiagnosticLog, DiagnosticRecord, DurationBucket, IslandEdge, IslandMetric, IslandPlacementMode,
    IslandPreferences, IslandStyle, LanguagePreference, OfflineResourceState, Preferences,
    PreferencesStore, SettingsError,
};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_path(name: &str) -> std::path::PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("floatbean-{name}-{nonce}.json"))
}

#[test]
fn defaults_cover_product_settings_and_validate_ranges() {
    let p = Preferences::default();
    assert_eq!(p.schema_version, 1);
    assert_eq!(p.island.placement_mode, IslandPlacementMode::PrimaryDisplay);
    assert_eq!(
        p.island.primary_metrics,
        vec![IslandMetric::Cpu, IslandMetric::Gpu]
    );
    assert_eq!(p.island.style, IslandStyle::DockedNotch);
    assert_eq!(p.island.edge, IslandEdge::Top);
    assert_eq!(p.island.edge_offset_per_mille, None);
    assert_eq!(p.island.hover_delay_ms, fb_core::HOVER_DELAY_MS);
    assert_eq!(p.island.hover_delay_ms, 100);
    assert_eq!(p.language, LanguagePreference::default());
    assert!(!p.island.hide_during_capture);
    assert!(p.validate().is_ok());
}

#[test]
fn island_settings_and_disabled_hotkeys_survive_a_restart() {
    let path = temp_path("island");
    let mut p = Preferences {
        island: IslandPreferences {
            primary_metrics: vec![
                IslandMetric::Disk,
                IslandMetric::Memory,
                IslandMetric::Gpu,
                IslandMetric::Network,
                IslandMetric::Cpu,
            ],
            style: IslandStyle::FloatingPill,
            interaction_mode: fb_core::IslandMode::LongPress,
            hover_delay_ms: 650,
            show_activity: false,
            hide_in_fullscreen: false,
            hide_during_capture: true,
            reduced_motion: true,
            placement_mode: IslandPlacementMode::PointerDisplay,
            edge: IslandEdge::Right,
            edge_offset_per_mille: Some(245),
        },
        ..Default::default()
    };
    p.monitor.disk = false;
    p.hotkeys.capture_region = Some("Alt+Ctrl+Q".into());
    p.hotkeys.toggle_island = None;
    PreferencesStore::at(&path).save(&p).unwrap();
    let loaded = PreferencesStore::at(&path).load().unwrap();
    let _ = std::fs::remove_file(path);
    assert!(loaded.reset_fields.is_empty(), "{:?}", loaded.reset_fields);
    assert_eq!(loaded.preferences, p);
}

#[test]
fn an_imported_hotkey_collision_only_disables_the_conflicting_action() {
    let path = temp_path("collision");
    std::fs::write(&path, r#"{"schemaVersion":1,"island":{"reducedMotion":true},"hotkeys":{"captureRegion":"shift+alt+i"}}"#).unwrap();
    let result = PreferencesStore::at(&path).load().unwrap();
    let _ = std::fs::remove_file(path);
    assert!(result.preferences.island.reduced_motion);
    assert_eq!(
        result.preferences.hotkeys.toggle_island.as_deref(),
        Some("Alt+Shift+I")
    );
    assert_eq!(result.preferences.hotkeys.capture_region, None);
    assert_eq!(result.reset_fields, ["hotkeys.capture_region"]);
}

#[test]
fn modifier_order_case_and_aliases_cannot_hide_a_duplicate_hotkey() {
    let mut p = Preferences::default();
    p.hotkeys.capture_region = Some("ctrl+alt+q".into());
    p.hotkeys.toggle_island = Some("Alt + Control + Q".into());
    assert!(p.validate().is_err());
    p.hotkeys.toggle_island = Some("Meta+Win+F".into());
    assert!(p.validate().is_err());
}

#[test]
fn save_and_load_round_trip_preferences() {
    let path = temp_path("roundtrip");
    let mut p = Preferences::default();
    p.island.placement_mode = IslandPlacementMode::EveryDisplay;
    p.island.primary_metrics = vec![IslandMetric::Memory];
    p.language.offline_resource = OfflineResourceState::Ready;
    let store = PreferencesStore::at(&path);
    store.save(&p).unwrap();
    let loaded = store.load().unwrap().preferences;
    assert_eq!(
        loaded.island.placement_mode,
        IslandPlacementMode::EveryDisplay
    );
    assert_eq!(
        loaded.language.offline_resource,
        OfflineResourceState::Ready
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn corrupt_field_resets_only_that_field_and_keeps_compatible_values() {
    let path = temp_path("corrupt");
    std::fs::write(&path, r#"{"schemaVersion":1,"island":{"placementMode":"every-display","hoverDelayMs":-1},"language":{"target":"zh"}}"#).unwrap();
    let result = PreferencesStore::at(&path).load().unwrap();
    assert_eq!(
        result.preferences.island.placement_mode,
        IslandPlacementMode::EveryDisplay
    );
    assert_eq!(
        result.preferences.island.hover_delay_ms,
        IslandPreferences::default().hover_delay_ms
    );
    assert_eq!(
        result.preferences.language.target,
        LanguagePreference::default().target
    );
    assert!(
        result
            .reset_fields
            .iter()
            .any(|f| f == "island.hover_delay_ms")
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn newer_schema_is_preserved_without_overwriting() {
    let path = temp_path("newer");
    let original = r#"{"schemaVersion":99,"future":true}"#;
    std::fs::write(&path, original).unwrap();
    let error = PreferencesStore::at(&path).load().unwrap_err();
    assert!(matches!(error, SettingsError::UnsupportedSchema(99)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    let _ = std::fs::remove_file(path);
}

#[test]
fn diagnostics_are_bounded_and_export_contains_only_allowed_fields() {
    let mut log = DiagnosticLog::new("1.2.3");
    for id in 0..105 {
        log.record(DiagnosticRecord::new(
            "capture",
            17,
            id,
            DurationBucket::Short,
        ));
    }
    assert_eq!(log.len(), 100);
    let preview = log.preview();
    assert!(!preview.contains("C:\\"));
    assert!(!preview.contains("window"));
    assert!(preview.contains("capture,17,1.2.3,104,short"));
}

#[test]
fn invalid_hotkey_update_keeps_existing_configuration() {
    let path = temp_path("hotkey");
    let store = PreferencesStore::at(&path);
    let p = Preferences::default();
    store.save(&p).unwrap();
    let old = p.hotkeys.capture_region.clone();
    let result = store.update(|candidate| {
        candidate.hotkeys.capture_region = old.clone();
        candidate.hotkeys.capture_translation = old.clone();
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(
        store.load().unwrap().preferences.hotkeys.capture_region,
        old
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn malformed_primary_uses_compatible_backup() {
    let path = temp_path("backup");
    let backup = path.with_extension("bak");
    std::fs::write(&path, "not-json").unwrap();
    std::fs::write(
        &backup,
        r#"{"schemaVersion":1,"island":{"placementMode":"pointer-display"}}"#,
    )
    .unwrap();
    let result = PreferencesStore::at(&path).load().unwrap();
    assert_eq!(
        result.preferences.island.placement_mode,
        IslandPlacementMode::PointerDisplay
    );
    assert!(result.reset_fields.iter().any(|f| f == "preferences"));
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(backup);
}

#[test]
fn truncated_primary_with_schema_uses_compatible_backup() {
    let path = temp_path("truncated-backup");
    let backup = path.with_extension("bak");
    std::fs::write(
        &path,
        r#"{"schemaVersion":1,"island":{"placementMode":"every-display"}"#,
    )
    .unwrap();
    std::fs::write(
        &backup,
        r#"{"schemaVersion":1,"island":{"placementMode":"pointer-display"}}"#,
    )
    .unwrap();
    let result = PreferencesStore::at(&path).load().unwrap();
    assert_eq!(
        result.preferences.island.placement_mode,
        IslandPlacementMode::PointerDisplay
    );
    assert!(result.reset_fields.iter().any(|f| f == "preferences"));
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(backup);
}

#[test]
fn missing_primary_uses_compatible_backup() {
    let path = temp_path("missing-backup");
    let backup = path.with_extension("bak");
    std::fs::write(
        &backup,
        r#"{"schemaVersion":1,"island":{"placementMode":"every-display"}}"#,
    )
    .unwrap();
    let result = PreferencesStore::at(&path).load().unwrap();
    assert_eq!(
        result.preferences.island.placement_mode,
        IslandPlacementMode::EveryDisplay
    );
    assert!(result.reset_fields.iter().any(|f| f == "preferences"));
    let _ = std::fs::remove_file(backup);
}

#[test]
fn legacy_schema_is_migrated_on_explicit_migrate_load() {
    let path = temp_path("migrate");
    std::fs::write(
        &path,
        r#"{"schemaVersion":0,"island":{"placementMode":"pointer-display"}}"#,
    )
    .unwrap();
    let result = PreferencesStore::at(&path).load_and_migrate().unwrap();
    assert!(result.migrated);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"schemaVersion\":1"));
    assert_eq!(
        result.preferences.island.placement_mode,
        IslandPlacementMode::PointerDisplay
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("bak"));
}

#[test]
fn diagnostics_redact_paths_and_network_addresses() {
    let mut log = DiagnosticLog::new("10.0.0.7");
    log.record(
        DiagnosticRecord::new(r#"C:\Users\Alice\secret.txt"#, 17, 1, DurationBucket::Short)
            .with_version("192.168.1.10"),
    );
    let preview = log.preview();
    assert!(!preview.contains("Alice"));
    assert!(!preview.contains("secret"));
    assert!(!preview.contains("192.168.1.10"));
    assert!(!preview.contains("10.0.0.7"));
    assert!(preview.contains("redacted,17,redacted,1,short"));
}

#[test]
fn diagnostics_redact_default_version_from_constructor() {
    let mut log = DiagnosticLog::new(r#"C:\Users\Alice\secret.txt"#);
    log.record(DiagnosticRecord::new(
        "capture",
        17,
        1,
        DurationBucket::Short,
    ));
    let preview = log.preview();
    assert!(!preview.contains("Alice"));
    assert!(!preview.contains("secret"));
    assert_eq!(preview, "capture,17,redacted,1,short");
}

#[test]
fn non_adjacent_duplicate_metrics_are_rejected() {
    let mut p = Preferences::default();
    p.island.primary_metrics.push(IslandMetric::Cpu);
    assert!(p.validate().is_err());
}

#[test]
fn auto_check_updates_persists_defaults_true_on_legacy_json_and_resets_invalid_type() {
    let path = temp_path("auto-check-updates");
    let store = PreferencesStore::at(&path);

    // Round-trip false and true values on disk.
    let mut prefs = Preferences::default();
    assert!(prefs.general.auto_check_updates);
    prefs.general.auto_check_updates = false;
    store.save(&prefs).unwrap();
    let loaded = store.load().unwrap();
    assert!(!loaded.preferences.general.auto_check_updates);
    assert!(loaded.reset_fields.is_empty());

    // Legacy settings.json lacking `autoCheckUpdates` defaults to true.
    std::fs::write(
        &path,
        r#"{"schemaVersion":1,"general":{"launchAtLogin":false,"interfaceLanguage":"zh-CN"}}"#,
    )
    .unwrap();
    let legacy = store.load().unwrap();
    assert!(legacy.preferences.general.auto_check_updates);
    assert!(legacy.reset_fields.is_empty());

    // Non-boolean `autoCheckUpdates` resets to default true and records the reset field.
    std::fs::write(
        &path,
        r#"{"schemaVersion":1,"general":{"autoCheckUpdates":"yes"}}"#,
    )
    .unwrap();
    let invalid = store.load().unwrap();
    assert!(invalid.preferences.general.auto_check_updates);
    assert!(
        invalid
            .reset_fields
            .iter()
            .any(|f| f == "general.auto_check_updates")
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("bak"));
}

#[test]
fn island_style_defaults_to_docked_notch_on_legacy_json_and_resets_invalid_value() {
    let path = temp_path("island-style");
    let store = PreferencesStore::at(&path);

    // Legacy settings.json lacking `style` defaults to DockedNotch with no resets.
    std::fs::write(
        &path,
        r#"{"schemaVersion":1,"island":{"placementMode":"primary-display"}}"#,
    )
    .unwrap();
    let legacy = store.load().unwrap();
    assert_eq!(legacy.preferences.island.style, IslandStyle::DockedNotch);
    assert!(legacy.reset_fields.is_empty());

    // Invalid `style` resets only `island.style`.
    std::fs::write(
        &path,
        r#"{"schemaVersion":1,"island":{"style":"unknown","placementMode":"every-display"}}"#,
    )
    .unwrap();
    let invalid = store.load().unwrap();
    assert_eq!(invalid.preferences.island.style, IslandStyle::DockedNotch);
    assert_eq!(
        invalid.preferences.island.placement_mode,
        IslandPlacementMode::EveryDisplay
    );
    assert!(invalid.reset_fields.iter().any(|f| f == "island.style"));

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("bak"));
}

#[test]
fn interface_font_and_launch_at_login_round_trip_and_validate() {
    let path = temp_path("general-font");
    let store = PreferencesStore::at(&path);

    let mut prefs = Preferences::default();
    assert!(!prefs.general.launch_at_login);
    assert_eq!(prefs.general.interface_font, None);

    prefs.general.launch_at_login = true;
    prefs.general.interface_font = Some("Microsoft YaHei UI".into());
    store.save(&prefs).unwrap();
    let loaded = store.load().unwrap();
    assert!(loaded.reset_fields.is_empty());
    assert!(loaded.preferences.general.launch_at_login);
    assert_eq!(
        loaded.preferences.general.interface_font.as_deref(),
        Some("Microsoft YaHei UI")
    );

    // Clearing interface_font back to None persists as null and reloads cleanly.
    prefs.general.interface_font = None;
    store.save(&prefs).unwrap();
    let cleared = store.load().unwrap();
    assert!(cleared.reset_fields.is_empty());
    assert_eq!(cleared.preferences.general.interface_font, None);

    // Legacy settings.json without interfaceFont defaults to None with no resets.
    std::fs::write(
        &path,
        r#"{"schemaVersion":1,"general":{"launchAtLogin":true,"interfaceLanguage":"zh-CN"}}"#,
    )
    .unwrap();
    let legacy = store.load().unwrap();
    assert!(legacy.reset_fields.is_empty());
    assert!(legacy.preferences.general.launch_at_login);
    assert_eq!(legacy.preferences.general.interface_font, None);

    // Invalid interfaceFont resets only that field.
    std::fs::write(
        &path,
        r#"{"schemaVersion":1,"general":{"launchAtLogin":true,"interfaceFont":""}}"#,
    )
    .unwrap();
    let invalid = store.load().unwrap();
    assert!(invalid.preferences.general.launch_at_login);
    assert_eq!(invalid.preferences.general.interface_font, None);
    assert!(
        invalid
            .reset_fields
            .iter()
            .any(|f| f == "general.interface_font")
    );

    // Validation rejects blank, untrimmed, or control-character font names.
    let mut bad = Preferences::default();
    bad.general.interface_font = Some("   ".into());
    assert!(bad.validate().is_err());
    bad.general.interface_font = Some(" Segoe UI ".into());
    assert!(bad.validate().is_err());
    bad.general.interface_font = Some("Segoe\nUI".into());
    assert!(bad.validate().is_err());

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("bak"));
}

#[test]
fn island_edge_and_offset_default_validate_and_reset_corrupt_values() {
    let path = temp_path("island-edge");
    let store = PreferencesStore::at(&path);

    // Legacy settings.json lacking `edge` and `edgeOffsetPerMille` defaults cleanly.
    std::fs::write(
        &path,
        r#"{"schemaVersion":1,"island":{"placementMode":"primary-display"}}"#,
    )
    .unwrap();
    let legacy = store.load().unwrap();
    assert_eq!(legacy.preferences.island.edge, IslandEdge::Top);
    assert_eq!(legacy.preferences.island.edge_offset_per_mille, None);
    assert!(legacy.reset_fields.is_empty());

    // Invalid `edge` and out-of-range `edgeOffsetPerMille` reset only those fields.
    std::fs::write(
        &path,
        r#"{"schemaVersion":1,"island":{"edge":"bottom","edgeOffsetPerMille":1200,"style":"floating-pill"}}"#,
    )
    .unwrap();
    let invalid = store.load().unwrap();
    assert_eq!(invalid.preferences.island.edge, IslandEdge::Top);
    assert_eq!(invalid.preferences.island.edge_offset_per_mille, None);
    assert_eq!(invalid.preferences.island.style, IslandStyle::FloatingPill);
    assert!(invalid.reset_fields.iter().any(|f| f == "island.edge"));
    assert!(
        invalid
            .reset_fields
            .iter()
            .any(|f| f == "island.edge_offset_per_mille")
    );

    // Out-of-range offset fails validation.
    let mut bad = Preferences::default();
    bad.island.edge_offset_per_mille = Some(1001);
    assert!(bad.validate().is_err());

    // Valid Left / Right edge + offset round-trips cleanly.
    for edge in [IslandEdge::Top, IslandEdge::Left, IslandEdge::Right] {
        let mut p = Preferences::default();
        p.island.edge = edge;
        p.island.edge_offset_per_mille = Some(750);
        store.save(&p).unwrap();
        let loaded = store.load().unwrap();
        assert!(loaded.reset_fields.is_empty());
        assert_eq!(loaded.preferences.island.edge, edge);
        assert_eq!(loaded.preferences.island.edge_offset_per_mille, Some(750));
    }

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("bak"));
}
