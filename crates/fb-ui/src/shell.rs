//! Platform-independent desktop shell contracts and in-memory adapters.
//!
//! The shell owns the only mutable input state. OS and Rune implementations can replace the
//! adapters at these seams without changing shortcut policy, focus policy, or shutdown order.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex};

/// Actions exposed by the four product shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Ord, PartialOrd)]
pub enum ShortcutAction {
    ToggleIsland,
    CaptureRegion,
    CaptureTranslation,
    TranslateSelection,
}
pub type ShellAction = ShortcutAction;
impl ShortcutAction {
    pub const ALL: [Self; 4] = [
        Self::ToggleIsland,
        Self::CaptureRegion,
        Self::CaptureTranslation,
        Self::TranslateSelection,
    ];
}

/// Modifier flags used by a global shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Ord, PartialOrd, Default)]
pub struct ShortcutModifiers(u8);
impl ShortcutModifiers {
    pub const NONE: Self = Self(0);
    pub const ALT: Self = Self(1 << 0);
    pub const CTRL: Self = Self(1 << 1);
    pub const SHIFT: Self = Self(1 << 2);
    pub const META: Self = Self(1 << 3);
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// A normalized global shortcut chord such as `Alt+Shift+I`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Ord, PartialOrd)]
pub struct Shortcut {
    modifiers: ShortcutModifiers,
    key: char,
}
impl Shortcut {
    pub const fn new(modifiers: ShortcutModifiers, key: char) -> Self {
        Self { modifiers, key }
    }
    pub const fn modifiers(self) -> ShortcutModifiers {
        self.modifiers
    }
    pub const fn key(self) -> char {
        self.key
    }
    pub fn parse(value: &str) -> Result<Self, ShortcutParseError> {
        value.parse()
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutParseError {
    Empty,
    MissingKey,
    UnknownModifier(String),
    InvalidKey(String),
    DuplicateModifier(String),
}
impl fmt::Display for ShortcutParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "shortcut is empty"),
            Self::MissingKey => write!(f, "shortcut has no key"),
            Self::UnknownModifier(m) => write!(f, "unknown shortcut modifier {m}"),
            Self::InvalidKey(k) => write!(f, "invalid shortcut key {k}"),
            Self::DuplicateModifier(m) => write!(f, "duplicate shortcut modifier {m}"),
        }
    }
}
impl std::error::Error for ShortcutParseError {}
impl std::str::FromStr for Shortcut {
    type Err = ShortcutParseError;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.trim().is_empty() {
            return Err(ShortcutParseError::Empty);
        }
        let parts: Vec<_> = value.split('+').map(str::trim).collect();
        if parts.len() < 2 {
            return Err(ShortcutParseError::MissingKey);
        }
        let mut modifiers = ShortcutModifiers::NONE;
        for part in &parts[..parts.len() - 1] {
            let (flag, name) = match part.to_ascii_lowercase().as_str() {
                "alt" => (ShortcutModifiers::ALT, "Alt"),
                "ctrl" | "control" => (ShortcutModifiers::CTRL, "Ctrl"),
                "shift" => (ShortcutModifiers::SHIFT, "Shift"),
                "meta" | "win" | "windows" | "super" => (ShortcutModifiers::META, "Meta"),
                _ => return Err(ShortcutParseError::UnknownModifier((*part).to_string())),
            };
            if modifiers.contains(flag) {
                return Err(ShortcutParseError::DuplicateModifier(name.to_string()));
            }
            modifiers = modifiers.union(flag);
        }
        let key = parts.last().expect("parts has a key");
        let mut chars = key.chars();
        let first = chars.next().ok_or(ShortcutParseError::MissingKey)?;
        if chars.next().is_some() || !first.is_ascii_alphanumeric() {
            return Err(ShortcutParseError::InvalidKey((*key).to_string()));
        }
        Ok(Self::new(modifiers, first.to_ascii_uppercase()))
    }
}
impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for (flag, name) in [
            (ShortcutModifiers::ALT, "Alt"),
            (ShortcutModifiers::CTRL, "Ctrl"),
            (ShortcutModifiers::SHIFT, "Shift"),
            (ShortcutModifiers::META, "Meta"),
        ] {
            if self.modifiers.contains(flag) {
                if !first {
                    f.write_str("+")?;
                }
                f.write_str(name)?;
                first = false;
            }
        }
        if !first {
            f.write_str("+")?;
        }
        write!(f, "{}", self.key)
    }
}

/// The product's default bindings. A missing binding leaves that action available from the tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortcutBindings {
    values: [Option<Shortcut>; 4],
}
impl Default for ShortcutBindings {
    fn default() -> Self {
        let m = ShortcutModifiers::ALT.union(ShortcutModifiers::SHIFT);
        Self {
            values: [
                Some(Shortcut::new(m, 'I')),
                Some(Shortcut::new(m, 'A')),
                Some(Shortcut::new(m, 'T')),
                Some(Shortcut::new(m, 'D')),
            ],
        }
    }
}
impl ShortcutBindings {
    pub const fn empty() -> Self {
        Self {
            values: [None, None, None, None],
        }
    }
    pub fn get(&self, action: ShortcutAction) -> Option<Shortcut> {
        self.values[action as usize]
    }
    pub fn len(&self) -> usize {
        self.values.iter().filter(|value| value.is_some()).count()
    }
    pub const fn is_empty(&self) -> bool {
        self.values[0].is_none()
            && self.values[1].is_none()
            && self.values[2].is_none()
            && self.values[3].is_none()
    }
    fn set(&mut self, action: ShortcutAction, shortcut: Option<Shortcut>) {
        self.values[action as usize] = shortcut;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyError {
    Conflict(Shortcut),
    Unavailable(Shortcut),
    Invalid(Shortcut),
    RegistrationFailed(Shortcut),
    CleanupFailed,
    CleanupErrors(Vec<HotkeyError>),
}
impl fmt::Display for HotkeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflict(s) => write!(f, "shortcut {s} is already occupied"),
            Self::Unavailable(s) => write!(f, "shortcut {s} is unavailable"),
            Self::Invalid(s) => write!(f, "shortcut {s} is invalid"),
            Self::RegistrationFailed(s) => write!(f, "shortcut {s} failed to register"),
            Self::CleanupFailed => write!(f, "shell cleanup failed"),
            Self::CleanupErrors(errors) => {
                write!(f, "{} shell cleanup errors", errors.len())
            }
        }
    }
}
impl std::error::Error for HotkeyError {}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RegistrationToken(u64);
impl RegistrationToken {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
}
pub trait ShortcutRegistrar {
    fn register(
        &mut self,
        shortcut: Shortcut,
        action: ShortcutAction,
    ) -> Result<RegistrationToken, HotkeyError>;
    fn unregister(&mut self, token: RegistrationToken) -> Result<(), HotkeyError>;
}
#[derive(Debug, Clone)]
struct RegisteredShortcut {
    shortcut: Shortcut,
    token: RegistrationToken,
}

/// Shortcut policy. A default registration may fail without disabling other actions.
#[derive(Debug)]
pub struct HotkeyManager<R> {
    registry: R,
    bindings: ShortcutBindings,
    registrations: [Option<RegisteredShortcut>; 4],
    retired_registrations: Vec<RegisteredShortcut>,
    registration_errors: [Option<HotkeyError>; 4],
}
impl<R: ShortcutRegistrar> HotkeyManager<R> {
    pub fn new(registry: R) -> Self {
        let mut manager = Self {
            registry,
            bindings: ShortcutBindings::empty(),
            registrations: [None, None, None, None],
            retired_registrations: Vec::new(),
            registration_errors: [None, None, None, None],
        };
        manager.register_defaults();
        manager
    }
    pub fn with_bindings(registry: R, bindings: ShortcutBindings) -> Self {
        let mut manager = Self {
            registry,
            bindings: ShortcutBindings::empty(),
            registrations: [None, None, None, None],
            retired_registrations: Vec::new(),
            registration_errors: [None, None, None, None],
        };
        for action in ShortcutAction::ALL {
            if let Some(shortcut) = bindings.get(action) {
                manager.try_register(action, shortcut);
            }
        }
        manager
    }
    pub fn register_defaults(&mut self) {
        let defaults = ShortcutBindings::default();
        for action in ShortcutAction::ALL {
            if self.shortcut(action).is_none() {
                if let Some(shortcut) = defaults.get(action) {
                    self.try_register(action, shortcut);
                }
            }
        }
    }
    fn try_register(&mut self, action: ShortcutAction, shortcut: Shortcut) -> bool {
        match self.registry.register(shortcut, action) {
            Ok(token) => {
                self.bindings.set(action, Some(shortcut));
                self.registrations[action as usize] = Some(RegisteredShortcut { shortcut, token });
                self.registration_errors[action as usize] = None;
                true
            }
            Err(error) => {
                self.registration_errors[action as usize] = Some(error);
                false
            }
        }
    }
    /// Register replacement before releasing old token. Errors leave old binding intact.
    pub fn rebind(
        &mut self,
        action: ShortcutAction,
        replacement: Shortcut,
    ) -> Result<(), HotkeyError> {
        if self
            .registrations
            .iter()
            .enumerate()
            .any(|(index, registration)| {
                index != action as usize
                    && registration
                        .as_ref()
                        .is_some_and(|registered| registered.shortcut == replacement)
            })
        {
            let error = HotkeyError::Conflict(replacement);
            self.registration_errors[action as usize] = Some(error.clone());
            return Err(error);
        }
        let token = match self.registry.register(replacement, action) {
            Ok(token) => token,
            Err(error) => {
                self.registration_errors[action as usize] = Some(error.clone());
                return Err(error);
            }
        };
        let old = self.registrations[action as usize].take();
        self.bindings.set(action, Some(replacement));
        self.registrations[action as usize] = Some(RegisteredShortcut {
            shortcut: replacement,
            token,
        });
        self.registration_errors[action as usize] = None;
        if let Some(old) = old {
            if let Err(error) = self.registry.unregister(old.token) {
                self.retired_registrations.push(old);
                self.registration_errors[action as usize] = Some(error.clone());
                return Err(error);
            }
        }
        Ok(())
    }
    pub fn shortcut(&self, action: ShortcutAction) -> Option<Shortcut> {
        self.bindings.get(action)
    }
    pub fn registration_error(&self, action: ShortcutAction) -> Option<&HotkeyError> {
        self.registration_errors[action as usize].as_ref()
    }
    pub fn trigger(&self, shortcut: Shortcut) -> Option<ShellAction> {
        self.registrations
            .iter()
            .enumerate()
            .find_map(|(index, registration)| {
                registration
                    .as_ref()
                    .filter(|r| r.shortcut == shortcut)
                    .map(|_| ShortcutAction::ALL[index])
            })
    }
    pub fn registry(&self) -> &R {
        &self.registry
    }
    pub fn registry_mut(&mut self) -> &mut R {
        &mut self.registry
    }
    pub fn bindings(&self) -> ShortcutBindings {
        self.bindings
    }

    pub fn is_registered(&self, action: ShortcutAction) -> bool {
        self.registrations[action as usize].is_some()
    }

    pub fn rebind_shortcut(
        &mut self,
        action: ShortcutAction,
        replacement: Shortcut,
    ) -> Result<(), HotkeyError> {
        self.rebind(action, replacement)
    }
}

#[derive(Debug, Default)]
pub struct MemoryShortcutRegistry {
    next_token: u64,
    active: HashMap<RegistrationToken, (Shortcut, ShortcutAction)>,
    occupied: HashSet<Shortcut>,
    events: Vec<String>,
}
impl MemoryShortcutRegistry {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn occupy(&mut self, shortcut: Shortcut) {
        self.occupied.insert(shortcut);
    }
    pub fn release_occupied(&mut self, shortcut: Shortcut) {
        self.occupied.remove(&shortcut);
    }
    pub fn events(&self) -> &[String] {
        &self.events
    }
    pub fn active(&self) -> Vec<(Shortcut, ShortcutAction)> {
        self.active.values().copied().collect()
    }
}
impl ShortcutRegistrar for MemoryShortcutRegistry {
    fn register(
        &mut self,
        shortcut: Shortcut,
        action: ShortcutAction,
    ) -> Result<RegistrationToken, HotkeyError> {
        if self.occupied.contains(&shortcut)
            || self
                .active
                .values()
                .any(|(current, _)| *current == shortcut)
        {
            return Err(HotkeyError::Conflict(shortcut));
        }
        self.next_token = self.next_token.saturating_add(1);
        let token = RegistrationToken(self.next_token);
        self.active.insert(token, (shortcut, action));
        self.events.push(format!("register:{shortcut}"));
        Ok(token)
    }
    fn unregister(&mut self, token: RegistrationToken) -> Result<(), HotkeyError> {
        if let Some((shortcut, _)) = self.active.remove(&token) {
            self.events.push(format!("unregister:{shortcut}"));
            Ok(())
        } else {
            Err(HotkeyError::CleanupFailed)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusLayer {
    TextInput,
    Subpanel,
    Selection,
    Editor,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscapeOutcome {
    PassThrough,
    Handled(FocusLayer),
}

/// UI-thread-owned focus and Esc policy.
#[derive(Debug, Clone, Default)]
pub struct ShellState {
    focused: bool,
    hovering: bool,
    layers: Vec<FocusLayer>,
}
impl ShellState {
    pub fn hover(&mut self) {
        self.hovering = true;
    }
    pub fn leave(&mut self) {
        self.hovering = false;
    }
    pub fn open_editor(&mut self) {
        self.focused = true;
        self.layers.clear();
        self.layers.push(FocusLayer::Editor);
    }
    pub fn open_subpanel(&mut self) {
        if self.focused {
            self.layers.push(FocusLayer::Subpanel);
        }
    }
    pub fn begin_selection(&mut self) {
        if self.focused {
            self.layers.push(FocusLayer::Selection);
        }
    }
    pub fn begin_text_input(&mut self) {
        if self.focused {
            self.layers.push(FocusLayer::TextInput);
        }
    }
    pub fn has_focus(&self) -> bool {
        self.focused
    }
    /// Drop keyboard focus and all active editor layers when a surface is hidden.
    pub fn blur(&mut self) {
        self.focused = false;
        self.layers.clear();
    }
    pub fn is_hovering(&self) -> bool {
        self.hovering
    }
    pub fn on_escape(&mut self) -> EscapeOutcome {
        if !self.focused {
            return EscapeOutcome::PassThrough;
        }
        let Some(layer) = self.layers.pop() else {
            self.focused = false;
            return EscapeOutcome::PassThrough;
        };
        if layer == FocusLayer::Editor {
            self.focused = false;
        }
        EscapeOutcome::Handled(layer)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrayAction {
    ToggleIsland,
    CaptureRegion,
    CaptureTranslation,
    TranslateSelection,
    OpenSettings,
    Exit,
}
pub trait TrayAdapter {
    fn emit(&mut self, action: TrayAction);
    fn drain(&mut self) -> Vec<TrayAction>;
    fn cleanup(&mut self) -> Result<(), HotkeyError>;
}
#[derive(Debug)]
pub struct MemoryTray {
    queue: VecDeque<TrayAction>,
    installed: bool,
}
impl MemoryTray {
    pub fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            installed: true,
        }
    }
    pub fn is_installed(&self) -> bool {
        self.installed
    }
    pub fn emit(&mut self, action: TrayAction) {
        <Self as TrayAdapter>::emit(self, action);
    }
    pub fn drain(&mut self) -> Vec<TrayAction> {
        <Self as TrayAdapter>::drain(self)
    }
}

impl Default for MemoryTray {
    fn default() -> Self {
        Self::new()
    }
}
impl TrayAdapter for MemoryTray {
    fn emit(&mut self, action: TrayAction) {
        if self.installed {
            self.queue.push_back(action);
        }
    }
    fn drain(&mut self) -> Vec<TrayAction> {
        self.queue.drain(..).collect()
    }
    fn cleanup(&mut self) -> Result<(), HotkeyError> {
        self.queue.clear();
        self.installed = false;
        Ok(())
    }
}

#[derive(Debug)]
pub enum InstanceStart {
    Primary(InstanceLease),
    Secondary { awakened: bool },
}
impl PartialEq for InstanceStart {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Secondary { awakened: left }, Self::Secondary { awakened: right }) => {
                left == right
            }
            (Self::Primary(_), Self::Primary(_)) => true,
            _ => false,
        }
    }
}
impl Eq for InstanceStart {}
#[derive(Debug)]
pub struct InstanceLease {
    id: String,
    broker: Arc<Mutex<InstanceState>>,
}
impl Drop for InstanceLease {
    fn drop(&mut self) {
        if let Ok(mut state) = self.broker.lock() {
            state.owners.remove(&self.id);
        }
    }
}
#[derive(Debug, Default)]
struct InstanceState {
    owners: HashSet<String>,
    wakes: HashMap<String, u32>,
}
#[derive(Debug, Clone, Default)]
pub struct MemoryInstanceBroker {
    state: Arc<Mutex<InstanceState>>,
}

pub type MemorySingleInstance = MemoryInstanceBroker;
pub type SingleInstanceBroker = MemoryInstanceBroker;
pub type EscapeResult = EscapeOutcome;
pub type EscapePolicy = ShellState;
impl MemoryInstanceBroker {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn start(&self, app_id: impl Into<String>) -> InstanceStart {
        let id = app_id.into();
        let mut state = self.state.lock().expect("instance broker lock poisoned");
        if state.owners.insert(id.clone()) {
            InstanceStart::Primary(InstanceLease {
                id,
                broker: Arc::clone(&self.state),
            })
        } else {
            *state.wakes.entry(id).or_default() += 1;
            InstanceStart::Secondary { awakened: true }
        }
    }
    pub fn wake_count(&self, app_id: &str) -> u32 {
        self.state
            .lock()
            .expect("instance broker lock poisoned")
            .wakes
            .get(app_id)
            .copied()
            .unwrap_or(0)
    }

    /// Send an activation request to the already-owned instance.  This is the testable seam used
    /// by native single-instance adapters when their platform API supports message forwarding.
    pub fn send_activate(&self, app_id: &str) -> bool {
        let mut state = self.state.lock().expect("instance broker lock poisoned");
        if state.owners.contains(app_id) {
            *state.wakes.entry(app_id.to_owned()).or_default() += 1;
            true
        } else {
            false
        }
    }

    pub fn take_activation(&self, app_id: &str) -> bool {
        let mut state = self.state.lock().expect("instance broker lock poisoned");
        let Some(count) = state.wakes.get_mut(app_id) else {
            return false;
        };
        if *count == 0 {
            return false;
        }
        *count -= 1;
        true
    }
}

pub trait CleanupAdapter {
    fn cleanup(&mut self) -> Result<(), HotkeyError>;
}
#[derive(Debug)]
pub struct ShellLifecycle<T, H, W, B> {
    pub tray: T,
    pub hotkeys: H,
    pub windows: W,
    pub background: B,
    stopped: bool,
}
impl<T, H, W, B> ShellLifecycle<T, H, W, B>
where
    T: CleanupAdapter,
    H: CleanupAdapter,
    W: CleanupAdapter,
    B: CleanupAdapter,
{
    pub fn new(tray: T, hotkeys: H, windows: W, background: B) -> Self {
        Self {
            tray,
            hotkeys,
            windows,
            background,
            stopped: false,
        }
    }
    pub fn shutdown(&mut self) -> Result<(), HotkeyError> {
        if self.stopped {
            return Ok(());
        }
        self.stopped = true;
        let mut errors = Vec::new();
        for result in [
            self.tray.cleanup(),
            self.hotkeys.cleanup(),
            self.windows.cleanup(),
            self.background.cleanup(),
        ] {
            if let Err(error) = result {
                append_cleanup_errors(&mut errors, error);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(HotkeyError::CleanupErrors(errors))
        }
    }
    pub fn is_stopped(&self) -> bool {
        self.stopped
    }
}
#[derive(Debug)]
pub struct MemoryCleanupAdapter {
    pub name: &'static str,
    pub cleaned: bool,
    pub events: Vec<&'static str>,
}
impl Default for MemoryCleanupAdapter {
    fn default() -> Self {
        Self {
            name: "cleanup",
            cleaned: false,
            events: Vec::new(),
        }
    }
}
impl MemoryCleanupAdapter {
    pub fn named(name: &'static str) -> Self {
        Self {
            name,
            ..Self::default()
        }
    }
}
impl CleanupAdapter for MemoryCleanupAdapter {
    fn cleanup(&mut self) -> Result<(), HotkeyError> {
        self.cleaned = true;
        self.events.push(self.name);
        Ok(())
    }
}
impl CleanupAdapter for MemoryTray {
    fn cleanup(&mut self) -> Result<(), HotkeyError> {
        TrayAdapter::cleanup(self)
    }
}
impl<R: ShortcutRegistrar> CleanupAdapter for HotkeyManager<R> {
    fn cleanup(&mut self) -> Result<(), HotkeyError> {
        let mut errors = Vec::new();
        for registration in self.registrations.iter_mut().flatten() {
            if let Err(error) = self.registry.unregister(registration.token) {
                append_cleanup_errors(&mut errors, error);
            }
        }
        for registration in &self.retired_registrations {
            if let Err(error) = self.registry.unregister(registration.token) {
                append_cleanup_errors(&mut errors, error);
            }
        }
        self.registrations = [None, None, None, None];
        self.retired_registrations.clear();
        self.bindings = ShortcutBindings::empty();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(HotkeyError::CleanupErrors(errors))
        }
    }
}

fn append_cleanup_errors(errors: &mut Vec<HotkeyError>, error: HotkeyError) {
    match error {
        HotkeyError::CleanupErrors(nested) => errors.extend(nested),
        other => errors.push(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_round_trip_is_normalized() {
        let shortcut: Shortcut = "shift+alt+i".parse().unwrap();
        assert_eq!(shortcut.to_string(), "Alt+Shift+I");
    }
}
