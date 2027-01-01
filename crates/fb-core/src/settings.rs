//! Persistent user preferences and privacy-safe diagnostics.
//!
//! This module keeps configuration platform independent. File adapters use a small JSON subset so
//! settings can be inspected and migrated without bringing serialization dependencies into the
//! core crate.

use crate::{IslandEdge, IslandMode, IslandPlacementMode, IslandStyle, Language};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

pub const CURRENT_SETTINGS_SCHEMA: u32 = 1;
pub type Settings = Preferences;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IslandMetric {
    Cpu,
    Gpu,
    Memory,
    Disk,
    Network,
}
impl IslandMetric {
    fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Gpu => "gpu",
            Self::Memory => "memory",
            Self::Disk => "disk",
            Self::Network => "network",
        }
    }
    fn parse(v: &str) -> Option<Self> {
        match v.to_ascii_lowercase().as_str() {
            "cpu" => Some(Self::Cpu),
            "gpu" => Some(Self::Gpu),
            "memory" => Some(Self::Memory),
            "disk" => Some(Self::Disk),
            "network" => Some(Self::Network),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IslandPreferences {
    pub primary_metrics: Vec<IslandMetric>,
    pub style: IslandStyle,
    pub interaction_mode: IslandMode,
    pub hover_delay_ms: u64,
    pub show_activity: bool,
    pub hide_in_fullscreen: bool,
    pub hide_during_capture: bool,
    pub reduced_motion: bool,
    pub placement_mode: IslandPlacementMode,
    pub edge: IslandEdge,
    pub edge_offset_per_mille: Option<u16>,
}
impl Default for IslandPreferences {
    fn default() -> Self {
        Self {
            primary_metrics: vec![IslandMetric::Cpu, IslandMetric::Gpu],
            style: IslandStyle::DockedNotch,
            interaction_mode: IslandMode::HoverAndLongPress,
            hover_delay_ms: crate::HOVER_DELAY_MS,
            show_activity: true,
            hide_in_fullscreen: true,
            hide_during_capture: false,
            reduced_motion: false,
            placement_mode: IslandPlacementMode::PrimaryDisplay,
            edge: IslandEdge::Top,
            edge_offset_per_mille: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorPreferences {
    pub cpu: bool,
    pub gpu: bool,
    pub memory: bool,
    pub disk: bool,
    pub network: bool,
    pub sample_interval_ms: u64,
}
impl Default for MonitorPreferences {
    fn default() -> Self {
        Self {
            cpu: true,
            gpu: true,
            memory: true,
            disk: true,
            network: true,
            sample_interval_ms: 1000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturePreferences {
    pub remember_directory: bool,
    pub hide_windows_during_capture: bool,
    pub output_format: OutputFormat,
}
impl Default for CapturePreferences {
    fn default() -> Self {
        Self {
            remember_directory: false,
            hide_windows_during_capture: true,
            output_format: OutputFormat::Png,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Png,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OfflineResourceState {
    #[default]
    Unknown,
    Ready,
    Missing,
    Corrupt,
    Downloading,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanguagePreference {
    pub source: Language,
    pub target: Language,
    pub offline_resource: OfflineResourceState,
}
impl Default for LanguagePreference {
    fn default() -> Self {
        Self {
            source: Language::Auto,
            target: Language::Chinese,
            offline_resource: OfflineResourceState::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyPreferences {
    pub toggle_island: Option<String>,
    pub capture_region: Option<String>,
    pub capture_translation: Option<String>,
    pub translate_selection: Option<String>,
}
impl Default for HotkeyPreferences {
    fn default() -> Self {
        Self {
            toggle_island: Some("Alt+Shift+I".into()),
            capture_region: Some("Alt+Shift+A".into()),
            capture_translation: Some("Alt+Shift+T".into()),
            translate_selection: Some("Alt+Shift+D".into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyPreferences {
    pub clear_session_on_exit: bool,
    pub diagnostics_enabled: bool,
}
impl Default for PrivacyPreferences {
    fn default() -> Self {
        Self {
            clear_session_on_exit: true,
            diagnostics_enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneralPreferences {
    pub launch_at_login: bool,
    pub interface_language: String,
    pub interface_font: Option<String>,
    pub auto_check_updates: bool,
}
impl Default for GeneralPreferences {
    fn default() -> Self {
        Self {
            launch_at_login: false,
            interface_language: "zh-CN".into(),
            interface_font: None,
            auto_check_updates: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preferences {
    pub schema_version: u32,
    pub general: GeneralPreferences,
    pub island: IslandPreferences,
    pub monitor: MonitorPreferences,
    pub capture: CapturePreferences,
    pub language: LanguagePreference,
    pub hotkeys: HotkeyPreferences,
    pub privacy: PrivacyPreferences,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SETTINGS_SCHEMA,
            general: Default::default(),
            island: Default::default(),
            monitor: Default::default(),
            capture: Default::default(),
            language: Default::default(),
            hotkeys: Default::default(),
            privacy: Default::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsError {
    Io(String),
    Invalid(String),
    UnsupportedSchema(u32),
}
impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "settings I/O error: {e}"),
            Self::Invalid(e) => write!(f, "invalid settings: {e}"),
            Self::UnsupportedSchema(v) => write!(f, "unsupported settings schema {v}"),
        }
    }
}
impl std::error::Error for SettingsError {}
impl From<std::io::Error> for SettingsError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

impl Preferences {
    pub fn sources(&self) -> &MonitorPreferences {
        &self.monitor
    }

    pub fn schema_version(&self) -> u32 {
        self.schema_version
    }

    pub fn validate(&self) -> Result<(), SettingsError> {
        if self.schema_version != CURRENT_SETTINGS_SCHEMA {
            return Err(SettingsError::UnsupportedSchema(self.schema_version));
        }
        if !(100..=2_000).contains(&self.island.hover_delay_ms) {
            return Err(SettingsError::Invalid(
                "island.hover_delay_ms must be 100..=2000".into(),
            ));
        }
        if !valid_metrics(&self.island.primary_metrics) {
            return Err(SettingsError::Invalid(
                "island.primary_metrics must contain one to five unique metrics".into(),
            ));
        }
        if let Some(offset) = self.island.edge_offset_per_mille
            && offset > 1000
        {
            return Err(SettingsError::Invalid(
                "island.edge_offset_per_mille must be 0..=1000".into(),
            ));
        }
        if !(250..=60_000).contains(&self.monitor.sample_interval_ms) {
            return Err(SettingsError::Invalid(
                "monitor.sample_interval_ms must be 250..=60000".into(),
            ));
        }
        let mut seen = Vec::new();
        for shortcut in [
            &self.hotkeys.toggle_island,
            &self.hotkeys.capture_region,
            &self.hotkeys.capture_translation,
            &self.hotkeys.translate_selection,
        ]
        .into_iter()
        .flatten()
        {
            let chord = shortcut_identity(shortcut).ok_or_else(|| {
                SettingsError::Invalid("hotkeys contain an invalid shortcut".into())
            })?;
            if seen.contains(&chord) {
                return Err(SettingsError::Invalid(
                    "hotkeys contain duplicate shortcuts".into(),
                ));
            }
            seen.push(chord);
        }
        if self.general.interface_language.trim().is_empty() {
            return Err(SettingsError::Invalid(
                "general.interface_language is empty".into(),
            ));
        }
        if let Some(font) = &self.general.interface_font
            && !is_valid_interface_font(font)
        {
            return Err(SettingsError::Invalid(
                "general.interface_font is invalid".into(),
            ));
        }
        Ok(())
    }
}

fn is_valid_interface_font(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed == name
        && trimmed.chars().count() <= 128
        && !trimmed.chars().any(char::is_control)
}

fn shortcut_identity(v: &str) -> Option<(u8, u8)> {
    let mut parts = v.split('+').map(str::trim);
    let [key] = parts.next_back()?.as_bytes() else {
        return None;
    };
    let mut modifiers = 0;
    for part in parts {
        let bit = match part.to_ascii_lowercase().as_str() {
            "alt" => 1,
            "ctrl" | "control" => 2,
            "shift" => 4,
            "meta" | "win" | "windows" | "super" => 8,
            _ => return None,
        };
        if modifiers & bit != 0 {
            return None;
        }
        modifiers |= bit;
    }
    (modifiers != 0 && key.is_ascii_alphanumeric()).then_some((modifiers, key.to_ascii_uppercase()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadResult {
    pub preferences: Preferences,
    pub reset_fields: Vec<String>,
    pub migrated: bool,
}

#[derive(Debug, Clone)]
pub struct PreferencesStore {
    path: PathBuf,
}
impl PreferencesStore {
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn load_and_migrate(&self) -> Result<LoadResult, SettingsError> {
        let result = self.load()?;
        if result.migrated {
            self.save(&result.preferences)?;
        }
        Ok(result)
    }
    pub fn load(&self) -> Result<LoadResult, SettingsError> {
        if !self.path.exists() {
            return self.load_backup_or_default();
        }
        let text = fs::read_to_string(&self.path)?;
        match parse_settings_document(&text)? {
            Some((mut preferences, mut reset_fields, migrated)) => {
                if preferences.validate().is_err() {
                    // field-level parser already defaults malformed values; this protects cross-field corruption.
                    preferences = Preferences::default();
                    reset_fields.push("preferences".into());
                }
                Ok(LoadResult {
                    preferences,
                    reset_fields,
                    migrated,
                })
            }
            None => self.load_backup_or_default(),
        }
    }

    fn load_backup_or_default(&self) -> Result<LoadResult, SettingsError> {
        let backup = self.path.with_extension("bak");
        if backup.exists() {
            let backup_text = fs::read_to_string(&backup)?;
            if let Some((mut preferences, mut reset_fields, migrated)) =
                parse_settings_document(&backup_text)?
            {
                if preferences.validate().is_err() {
                    preferences = Preferences::default();
                }
                reset_fields.push("preferences".into());
                return Ok(LoadResult {
                    preferences,
                    reset_fields,
                    migrated,
                });
            }
        }
        Ok(LoadResult {
            preferences: Preferences::default(),
            reset_fields: vec!["preferences".into()],
            migrated: false,
        })
    }
    pub fn save(&self, preferences: &Preferences) -> Result<(), SettingsError> {
        preferences.validate()?;
        let text = serialize_preferences(preferences);
        let parent = self.path.parent().filter(|p| !p.as_os_str().is_empty());
        if let Some(parent) = parent {
            fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("tmp");
        fs::write(&tmp, text)?;
        let backup = self.path.with_extension("bak");
        if self.path.exists() {
            if backup.exists() {
                let _ = fs::remove_file(&backup);
            }
            fs::rename(&self.path, &backup)?;
        }
        if let Err(error) = fs::rename(&tmp, &self.path) {
            if backup.exists() && !self.path.exists() {
                let _ = fs::rename(&backup, &self.path);
            }
            let _ = fs::remove_file(&tmp);
            return Err(error.into());
        }
        Ok(())
    }
    pub fn update<F>(&self, update: F) -> Result<Preferences, SettingsError>
    where
        F: FnOnce(&mut Preferences) -> Result<(), SettingsError>,
    {
        let mut candidate = self.load()?.preferences;
        update(&mut candidate)?;
        self.save(&candidate)?;
        Ok(candidate)
    }
}

fn serialize_preferences(p: &Preferences) -> String {
    let metrics = p
        .island
        .primary_metrics
        .iter()
        .map(|m| format!("\"{}\"", m.as_str()))
        .collect::<Vec<_>>()
        .join(",");
    let opt = |v: &Option<String>| {
        v.as_ref()
            .map(|s| format!("\"{}\"", escape(s)))
            .unwrap_or_else(|| "null".into())
    };
    let edge_offset = match p.island.edge_offset_per_mille {
        Some(v) => v.to_string(),
        None => "null".into(),
    };
    format!(
        "{{\"schemaVersion\":{},\"general\":{{\"launchAtLogin\":{},\"interfaceLanguage\":\"{}\",\"interfaceFont\":{},\"autoCheckUpdates\":{}}},\"island\":{{\"primaryMetrics\":[{}],\"style\":\"{}\",\"interactionMode\":\"{}\",\"hoverDelayMs\":{},\"showActivity\":{},\"hideInFullscreen\":{},\"hideDuringCapture\":{},\"reducedMotion\":{},\"placementMode\":\"{}\",\"edge\":\"{}\",\"edgeOffsetPerMille\":{}}},\"monitor\":{{\"cpu\":{},\"gpu\":{},\"memory\":{},\"disk\":{},\"network\":{},\"sampleIntervalMs\":{}}},\"capture\":{{\"rememberDirectory\":{},\"hideWindowsDuringCapture\":{},\"outputFormat\":\"png\"}},\"language\":{{\"source\":\"{}\",\"target\":\"{}\",\"offlineResource\":\"{}\"}},\"hotkeys\":{{\"toggleIsland\":{},\"captureRegion\":{},\"captureTranslation\":{},\"translateSelection\":{}}},\"privacy\":{{\"clearSessionOnExit\":{},\"diagnosticsEnabled\":{}}}}}",
        p.schema_version,
        p.general.launch_at_login,
        escape(&p.general.interface_language),
        opt(&p.general.interface_font),
        p.general.auto_check_updates,
        metrics,
        p.island.style,
        mode_string(p.island.interaction_mode),
        p.island.hover_delay_ms,
        p.island.show_activity,
        p.island.hide_in_fullscreen,
        p.island.hide_during_capture,
        p.island.reduced_motion,
        p.island.placement_mode,
        p.island.edge,
        edge_offset,
        p.monitor.cpu,
        p.monitor.gpu,
        p.monitor.memory,
        p.monitor.disk,
        p.monitor.network,
        p.monitor.sample_interval_ms,
        p.capture.remember_directory,
        p.capture.hide_windows_during_capture,
        language_string(p.language.source),
        language_string(p.language.target),
        resource_string(p.language.offline_resource),
        opt(&p.hotkeys.toggle_island),
        opt(&p.hotkeys.capture_region),
        opt(&p.hotkeys.capture_translation),
        opt(&p.hotkeys.translate_selection),
        p.privacy.clear_session_on_exit,
        p.privacy.diagnostics_enabled
    )
}
fn escape(v: &str) -> String {
    v.replace('\\', "\\\\").replace('"', "\\\"")
}
fn mode_string(v: IslandMode) -> &'static str {
    match v {
        IslandMode::Hover => "hover",
        IslandMode::LongPress => "long-press",
        IslandMode::HoverAndLongPress => "hover-and-long-press",
    }
}
fn language_string(v: Language) -> &'static str {
    match v {
        Language::Auto => "auto",
        Language::Chinese => "zh",
        Language::English => "en",
    }
}
fn resource_string(v: OfflineResourceState) -> &'static str {
    match v {
        OfflineResourceState::Unknown => "unknown",
        OfflineResourceState::Ready => "ready",
        OfflineResourceState::Missing => "missing",
        OfflineResourceState::Corrupt => "corrupt",
        OfflineResourceState::Downloading => "downloading",
        OfflineResourceState::Unavailable => "unavailable",
    }
}

fn parse_settings_document(
    text: &str,
) -> Result<Option<(Preferences, Vec<String>, bool)>, SettingsError> {
    let Ok(doc) = crate::json::parse_json(text) else {
        return Ok(None);
    };
    let Some(root) = doc.as_object() else {
        return Ok(None);
    };
    let Some(schema) = schema_version(root) else {
        return Ok(None);
    };
    if schema > CURRENT_SETTINGS_SCHEMA {
        return Err(SettingsError::UnsupportedSchema(schema));
    }
    let (mut preferences, reset_fields) = parse_preferences(root);
    preferences.schema_version = CURRENT_SETTINGS_SCHEMA;
    Ok(Some((
        preferences,
        reset_fields,
        schema < CURRENT_SETTINGS_SCHEMA,
    )))
}

fn schema_version(root: crate::json::JsonObject<'_>) -> Option<u32> {
    root.get_u64("schemaVersion")
        .or_else(|| root.get_u64("schema_version"))
        .and_then(|v| u32::try_from(v).ok())
}

fn field<'a>(
    root: crate::json::JsonObject<'a>,
    section: &str,
    key: &str,
) -> Option<&'a crate::json::JsonValue> {
    root.get_object(section)
        .and_then(|obj| obj.get(key))
        .or_else(|| root.get(key))
}

fn bool_field(
    root: crate::json::JsonObject<'_>,
    section: &str,
    key: &str,
    default: bool,
    field_name: &str,
    reset: &mut Vec<String>,
) -> bool {
    match field(root, section, key) {
        Some(val) => match val.as_bool() {
            Some(b) => b,
            None => {
                reset.push(field_name.to_owned());
                default
            }
        },
        None => default,
    }
}

fn parse_preferences(root: crate::json::JsonObject<'_>) -> (Preferences, Vec<String>) {
    let mut p = Preferences::default();
    let mut reset = Vec::new();
    p.general.launch_at_login = bool_field(
        root,
        "general",
        "launchAtLogin",
        p.general.launch_at_login,
        "general.launch_at_login",
        &mut reset,
    );
    p.general.auto_check_updates = bool_field(
        root,
        "general",
        "autoCheckUpdates",
        p.general.auto_check_updates,
        "general.auto_check_updates",
        &mut reset,
    );
    if let Some(val) = field(root, "general", "interfaceLanguage") {
        match val.as_str() {
            Some(v) if !v.trim().is_empty() => p.general.interface_language = v.to_owned(),
            _ => reset.push("general.interface_language".into()),
        }
    }
    if let Some(val) = field(root, "general", "interfaceFont") {
        if val.is_null() {
            p.general.interface_font = None;
        } else if let Some(v) = val.as_str()
            && is_valid_interface_font(v.trim())
        {
            p.general.interface_font = Some(v.trim().to_owned());
        } else {
            reset.push("general.interface_font".into());
        }
    }
    if let Some(val) = field(root, "island", "primaryMetrics") {
        let metrics = val
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().and_then(IslandMetric::parse))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if val.as_array().is_some_and(|a| a.len() == metrics.len()) && valid_metrics(&metrics) {
            p.island.primary_metrics = metrics;
        } else {
            reset.push("island.primary_metrics".into());
        }
    }
    if let Some(val) = field(root, "island", "placementMode") {
        match val.as_str().map(IslandPlacementMode::parse) {
            Some(Ok(m)) => p.island.placement_mode = m,
            _ => reset.push("island.placement_mode".into()),
        }
    }
    if let Some(val) = field(root, "island", "edge") {
        match val.as_str().and_then(IslandEdge::parse) {
            Some(edge) => p.island.edge = edge,
            None => reset.push("island.edge".into()),
        }
    }
    if let Some(val) = field(root, "island", "edgeOffsetPerMille") {
        if val.is_null() {
            p.island.edge_offset_per_mille = None;
        } else if let Some(offset) = val.as_u64().and_then(|v| u16::try_from(v).ok())
            && offset <= 1000
        {
            p.island.edge_offset_per_mille = Some(offset);
        } else {
            reset.push("island.edge_offset_per_mille".into());
        }
    }
    if let Some(val) = field(root, "island", "style") {
        match val.as_str().and_then(IslandStyle::parse) {
            Some(style) => p.island.style = style,
            None => reset.push("island.style".into()),
        }
    }
    if let Some(val) = field(root, "island", "interactionMode") {
        match val.as_str() {
            Some("hover") => p.island.interaction_mode = IslandMode::Hover,
            Some("long-press") => p.island.interaction_mode = IslandMode::LongPress,
            Some("hover-and-long-press") => {
                p.island.interaction_mode = IslandMode::HoverAndLongPress
            }
            _ => reset.push("island.interaction_mode".into()),
        }
    }
    if let Some(val) = field(root, "island", "hoverDelayMs") {
        match val.as_u64() {
            Some(n) if (100..=2000).contains(&n) => p.island.hover_delay_ms = n,
            _ => reset.push("island.hover_delay_ms".into()),
        }
    }
    p.island.show_activity = bool_field(
        root,
        "island",
        "showActivity",
        p.island.show_activity,
        "island.show_activity",
        &mut reset,
    );
    p.island.hide_in_fullscreen = bool_field(
        root,
        "island",
        "hideInFullscreen",
        p.island.hide_in_fullscreen,
        "island.hide_in_fullscreen",
        &mut reset,
    );
    p.island.hide_during_capture = bool_field(
        root,
        "island",
        "hideDuringCapture",
        p.island.hide_during_capture,
        "island.hide_during_capture",
        &mut reset,
    );
    p.island.reduced_motion = bool_field(
        root,
        "island",
        "reducedMotion",
        p.island.reduced_motion,
        "island.reduced_motion",
        &mut reset,
    );
    if let Some(val) = field(root, "monitor", "sampleIntervalMs") {
        match val.as_u64() {
            Some(n) if (250..=60000).contains(&n) => p.monitor.sample_interval_ms = n,
            _ => reset.push("monitor.sample_interval_ms".into()),
        }
    }
    p.monitor.cpu = bool_field(
        root,
        "monitor",
        "cpu",
        p.monitor.cpu,
        "monitor.cpu",
        &mut reset,
    );
    p.monitor.gpu = bool_field(
        root,
        "monitor",
        "gpu",
        p.monitor.gpu,
        "monitor.gpu",
        &mut reset,
    );
    p.monitor.memory = bool_field(
        root,
        "monitor",
        "memory",
        p.monitor.memory,
        "monitor.memory",
        &mut reset,
    );
    p.monitor.disk = bool_field(
        root,
        "monitor",
        "disk",
        p.monitor.disk,
        "monitor.disk",
        &mut reset,
    );
    p.monitor.network = bool_field(
        root,
        "monitor",
        "network",
        p.monitor.network,
        "monitor.network",
        &mut reset,
    );
    p.capture.remember_directory = bool_field(
        root,
        "capture",
        "rememberDirectory",
        p.capture.remember_directory,
        "capture.remember_directory",
        &mut reset,
    );
    p.capture.hide_windows_during_capture = bool_field(
        root,
        "capture",
        "hideWindowsDuringCapture",
        p.capture.hide_windows_during_capture,
        "capture.hide_windows_during_capture",
        &mut reset,
    );
    if let Some(val) = field(root, "language", "source") {
        p.language.source = val.as_str().and_then(parse_language).unwrap_or_else(|| {
            reset.push("language.source".into());
            p.language.source
        });
    }
    if let Some(val) = field(root, "language", "target") {
        p.language.target = val.as_str().and_then(parse_language).unwrap_or_else(|| {
            reset.push("language.target".into());
            p.language.target
        });
    }
    if let Some(val) = field(root, "language", "offlineResource") {
        p.language.offline_resource = val.as_str().and_then(parse_resource).unwrap_or_else(|| {
            reset.push("language.offline_resource".into());
            p.language.offline_resource
        });
    }
    let mut assigned = Vec::new();
    for (key, slot, field_name) in [
        (
            "toggleIsland",
            &mut p.hotkeys.toggle_island,
            "hotkeys.toggle_island",
        ),
        (
            "captureRegion",
            &mut p.hotkeys.capture_region,
            "hotkeys.capture_region",
        ),
        (
            "captureTranslation",
            &mut p.hotkeys.capture_translation,
            "hotkeys.capture_translation",
        ),
        (
            "translateSelection",
            &mut p.hotkeys.translate_selection,
            "hotkeys.translate_selection",
        ),
    ] {
        if let Some(val) = field(root, "hotkeys", key) {
            if val.is_null() {
                *slot = None;
            } else if let Some(s) = val.as_str() {
                *slot = Some(s.to_owned());
            } else {
                *slot = None;
                reset.push(field_name.into());
                continue;
            }
        }
        if let Some(value) = slot.as_deref() {
            match shortcut_identity(value) {
                Some(chord) if !assigned.contains(&chord) => assigned.push(chord),
                _ => {
                    *slot = None;
                    reset.push(field_name.into());
                }
            }
        }
    }
    p.privacy.clear_session_on_exit = bool_field(
        root,
        "privacy",
        "clearSessionOnExit",
        p.privacy.clear_session_on_exit,
        "privacy.clear_session_on_exit",
        &mut reset,
    );
    p.privacy.diagnostics_enabled = bool_field(
        root,
        "privacy",
        "diagnosticsEnabled",
        p.privacy.diagnostics_enabled,
        "privacy.diagnostics_enabled",
        &mut reset,
    );
    (p, reset)
}
fn parse_language(v: &str) -> Option<Language> {
    match v {
        "auto" => Some(Language::Auto),
        "zh" | "zh-CN" => Some(Language::Chinese),
        "en" | "en-US" => Some(Language::English),
        _ => None,
    }
}
fn parse_resource(v: &str) -> Option<OfflineResourceState> {
    match v {
        "unknown" => Some(OfflineResourceState::Unknown),
        "ready" => Some(OfflineResourceState::Ready),
        "missing" => Some(OfflineResourceState::Missing),
        "corrupt" => Some(OfflineResourceState::Corrupt),
        "downloading" => Some(OfflineResourceState::Downloading),
        "unavailable" => Some(OfflineResourceState::Unavailable),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DurationBucket {
    Short,
    Medium,
    Long,
}
impl DurationBucket {
    fn as_str(self) -> &'static str {
        match self {
            Self::Short => "short",
            Self::Medium => "medium",
            Self::Long => "long",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticRecord {
    pub module: String,
    pub error_code: u16,
    pub version: String,
    pub correlation_id: u64,
    pub duration: DurationBucket,
}
impl DiagnosticRecord {
    pub fn new(
        module: impl Into<String>,
        error_code: u16,
        correlation_id: u64,
        duration: DurationBucket,
    ) -> Self {
        Self {
            module: module.into(),
            error_code,
            version: String::new(),
            correlation_id,
            duration,
        }
    }
    pub fn with_version(mut self, version: impl Into<String>) -> Self {
        self.version = version.into();
        self
    }
}
#[derive(Debug, Clone)]
pub struct DiagnosticLog {
    version: String,
    records: Vec<DiagnosticRecord>,
}
pub type Diagnostics = DiagnosticLog;
impl DiagnosticLog {
    pub fn new(version: impl Into<String>) -> Self {
        let version = version.into();
        Self {
            version: safe_token(&version),
            records: Vec::new(),
        }
    }
    pub fn record(&mut self, mut record: DiagnosticRecord) {
        record.module = safe_token(&record.module);
        record.version = if record.version.is_empty() {
            self.version.clone()
        } else {
            safe_token(&record.version)
        };
        if self.records.len() >= 100 {
            self.records.remove(0);
        }
        self.records.push(record);
    }
    pub fn len(&self) -> usize {
        self.records.len()
    }
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
    pub fn records(&self) -> &[DiagnosticRecord] {
        &self.records
    }
    pub fn preview(&self) -> String {
        self.records
            .iter()
            .map(|r| {
                format!(
                    "{},{},{},{},{}",
                    r.module,
                    r.error_code,
                    r.version,
                    r.correlation_id,
                    r.duration.as_str()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    pub fn export_to(&self, path: impl AsRef<Path>) -> Result<(), SettingsError> {
        fs::write(path, self.preview()).map_err(SettingsError::from)
    }
}
fn safe_token(v: &str) -> String {
    let value = v.trim();
    if value.is_empty()
        || value.len() > 64
        || value
            .chars()
            .any(|c| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '.'))
        || (value.contains('.')
            && !value
                .split('.')
                .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit())))
        || looks_like_ipv4(value)
    {
        return "redacted".into();
    }
    value.to_owned()
}

fn looks_like_ipv4(value: &str) -> bool {
    let parts = value.split('.').collect::<Vec<_>>();
    parts.len() == 4
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.len() <= 3
                && part.chars().all(|c| c.is_ascii_digit())
                && part.parse::<u16>().is_ok_and(|number| number <= 255)
        })
}

fn valid_metrics(metrics: &[IslandMetric]) -> bool {
    (1..=5).contains(&metrics.len())
        && metrics
            .iter()
            .enumerate()
            .all(|(i, m)| !metrics[..i].contains(m))
}
