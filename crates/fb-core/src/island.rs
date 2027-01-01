//! Pure, platform-independent contracts for the FloatBean island.
//!
//! The production window and Rune adapters consume these values.  Timing is driven by an
//! injected monotonic clock so the same interaction path can be verified without a desktop.

use crate::{MonoTime, MonotonicClock, RectPx};
use std::fmt;
use std::sync::Arc;

pub const HOVER_DELAY_MS: u64 = 100;
pub const LONG_PRESS_DELAY_MS: u64 = 400;
pub const DISMISS_DELAY_MS: u64 = 150;
pub const COMPLETION_DELAY_MS: u64 = 2_000;
pub const DEFAULT_ISLAND_WIDTH: u32 = 460;
pub const DEFAULT_ISLAND_HEIGHT: u32 = 92;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum IslandState {
    #[default]
    Compact,
    Expanded,
    Active,
    Completed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum IslandStyle {
    /// Flush against the active screen edge with a flat outer edge and rounded inner corners.
    #[default]
    DockedNotch,
    /// Suspended inward from the active screen edge with fully rounded pill corners.
    FloatingPill,
}

impl IslandStyle {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DockedNotch => "docked-notch",
            Self::FloatingPill => "floating-pill",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "docked-notch" | "docked" | "notch" => Some(Self::DockedNotch),
            "floating-pill" | "floating" | "pill" => Some(Self::FloatingPill),
            _ => None,
        }
    }
}

impl fmt::Display for IslandStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Which screen edge the island sits on and slides along.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum IslandEdge {
    /// Top screen edge with horizontal compact capsule layout.
    #[default]
    Top,
    /// Left screen edge with vertical compact capsule layout.
    Left,
    /// Right screen edge with vertical compact capsule layout.
    Right,
}

impl IslandEdge {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "top" => Some(Self::Top),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }

    pub const fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

impl fmt::Display for IslandEdge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum IslandMode {
    /// The user can hover over the compact island to expand it.
    Hover,
    /// The user must hold the primary pointer button to expand it.
    LongPress,
    /// Both hover and long-press interactions are enabled.
    #[default]
    HoverAndLongPress,
}
impl IslandMode {
    fn accepts_hover(self) -> bool {
        matches!(self, Self::Hover | Self::HoverAndLongPress)
    }
    fn accepts_long_press(self) -> bool {
        matches!(self, Self::LongPress | Self::HoverAndLongPress)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IslandAnimation {
    Spring,
    Fade,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IslandTiming {
    pub hover_ms: u64,
    pub long_press_ms: u64,
    pub dismiss_ms: u64,
    pub completion_ms: u64,
}

impl Default for IslandTiming {
    fn default() -> Self {
        Self {
            hover_ms: HOVER_DELAY_MS,
            long_press_ms: LONG_PRESS_DELAY_MS,
            dismiss_ms: DISMISS_DELAY_MS,
            completion_ms: COMPLETION_DELAY_MS,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IslandEvent {
    PointerEnter,
    PointerLeave,
    PressStarted,
    PressReleased,
    ActivityStarted,
    ActivityCompleted,
    Dismiss,
    Escape,
    Tick,
}

/// The interaction state machine for one island surface.
///
/// Deadlines are associated with the current interaction generation.  Leaving and re-entering
/// creates a new deadline, so a queued callback from a previous pointer visit cannot collapse or
/// expand the current surface.
pub struct IslandStateMachine {
    clock: Arc<dyn MonotonicClock>,
    state: IslandState,
    mode: IslandMode,
    timing: IslandTiming,
    reduced_motion: bool,
    pointer_inside: bool,
    pressing: bool,
    hover_deadline: Option<MonoTime>,
    long_press_deadline: Option<MonoTime>,
    dismiss_deadline: Option<MonoTime>,
    completion_deadline: Option<MonoTime>,
    escape_suppressed: bool,
    interaction_generation: u64,
}

impl fmt::Debug for IslandStateMachine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IslandStateMachine")
            .field("state", &self.state)
            .field("mode", &self.mode)
            .field("timing", &self.timing)
            .field("reduced_motion", &self.reduced_motion)
            .field("pointer_inside", &self.pointer_inside)
            .field("pressing", &self.pressing)
            .field("interaction_generation", &self.interaction_generation)
            .finish()
    }
}

impl<C> From<C> for IslandStateMachine
where
    C: MonotonicClock + 'static,
{
    fn from(clock: C) -> Self {
        Self::from_clock(clock)
    }
}

impl IslandStateMachine {
    pub fn new<C>(clock: Arc<C>) -> Self
    where
        C: MonotonicClock + 'static,
    {
        Self::with_options(clock, IslandMode::HoverAndLongPress)
    }

    pub fn with_options<C>(clock: Arc<C>, mode: IslandMode) -> Self
    where
        C: MonotonicClock + 'static,
    {
        let clock: Arc<dyn MonotonicClock> = clock;
        Self::with_clock(clock, mode)
    }

    pub fn from_clock<C>(clock: C) -> Self
    where
        C: MonotonicClock + 'static,
    {
        Self::with_clock(Arc::new(clock), IslandMode::HoverAndLongPress)
    }

    pub fn with_clock(clock: Arc<dyn MonotonicClock>, mode: IslandMode) -> Self {
        Self {
            clock,
            state: IslandState::Compact,
            mode,
            timing: IslandTiming::default(),
            reduced_motion: false,
            pointer_inside: false,
            pressing: false,
            hover_deadline: None,
            long_press_deadline: None,
            dismiss_deadline: None,
            completion_deadline: None,
            escape_suppressed: false,
            interaction_generation: 0,
        }
    }

    pub fn with_timing<C>(clock: Arc<C>, mode: IslandMode, timing: IslandTiming) -> Self
    where
        C: MonotonicClock + 'static,
    {
        let clock: Arc<dyn MonotonicClock> = clock;
        let mut machine = Self::with_clock(clock, mode);
        machine.timing = timing;
        machine
    }

    pub fn state(&self) -> IslandState {
        self.state
    }
    pub fn mode(&self) -> IslandMode {
        self.mode
    }
    pub fn timing(&self) -> IslandTiming {
        self.timing
    }
    pub fn set_timing(&mut self, timing: IslandTiming) {
        self.timing = timing;
    }
    pub fn set_mode(&mut self, mode: IslandMode) {
        self.mode = mode;
        self.hover_deadline = None;
        self.long_press_deadline = None;
    }
    pub fn animation(&self) -> IslandAnimation {
        if self.reduced_motion {
            IslandAnimation::Fade
        } else {
            IslandAnimation::Spring
        }
    }
    pub fn reduced_motion(&self) -> bool {
        self.reduced_motion
    }
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.reduced_motion = reduced;
    }
    pub fn pointer_inside(&self) -> bool {
        self.pointer_inside
    }
    pub fn interaction_generation(&self) -> u64 {
        self.interaction_generation
    }
    /// A deliberate keyboard or pointer activation bypasses the hover delay.
    pub fn open(&mut self) {
        self.clear_interaction_deadlines();
        self.state = IslandState::Expanded;
    }
    pub fn next_deadline(&self) -> Option<MonoTime> {
        [
            self.hover_deadline,
            self.long_press_deadline,
            self.dismiss_deadline,
            self.completion_deadline,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    pub fn pointer_enter(&mut self) {
        self.handle(IslandEvent::PointerEnter, self.clock.now());
    }
    pub fn pointer_leave(&mut self) {
        self.handle(IslandEvent::PointerLeave, self.clock.now());
    }
    pub fn press_started(&mut self) {
        self.handle(IslandEvent::PressStarted, self.clock.now());
    }
    pub fn press_released(&mut self) {
        self.handle(IslandEvent::PressReleased, self.clock.now());
    }
    pub fn activity_started(&mut self) {
        self.handle(IslandEvent::ActivityStarted, self.clock.now());
    }
    pub fn activity_completed(&mut self) {
        self.handle(IslandEvent::ActivityCompleted, self.clock.now());
    }
    pub fn dismiss(&mut self) {
        self.handle(IslandEvent::Dismiss, self.clock.now());
    }
    pub fn escape(&mut self) {
        self.handle(IslandEvent::Escape, self.clock.now());
    }
    pub fn tick(&mut self) {
        self.handle(IslandEvent::Tick, self.clock.now());
    }

    /// Apply one event at an explicit monotonic time.
    pub fn handle(&mut self, event: IslandEvent, at: MonoTime) {
        match event {
            IslandEvent::PointerEnter => {
                self.pointer_inside = true;
                self.dismiss_deadline = None;
                self.interaction_generation = self.interaction_generation.saturating_add(1);
                if self.state == IslandState::Compact
                    && !self.escape_suppressed
                    && self.mode.accepts_hover()
                {
                    self.hover_deadline = Some(after(at, self.timing.hover_ms));
                }
            }
            IslandEvent::PointerLeave => {
                self.pointer_inside = false;
                self.pressing = false;
                self.hover_deadline = None;
                self.long_press_deadline = None;
                self.escape_suppressed = false;
                if self.state == IslandState::Expanded {
                    self.dismiss_deadline = Some(after(at, self.timing.dismiss_ms));
                }
            }
            IslandEvent::PressStarted => {
                self.pressing = true;
                if self.state == IslandState::Compact && self.mode.accepts_long_press() {
                    self.long_press_deadline = Some(after(at, self.timing.long_press_ms));
                }
            }
            IslandEvent::PressReleased => {
                self.pressing = false;
                self.long_press_deadline = None;
            }
            IslandEvent::ActivityStarted => {
                self.state = IslandState::Active;
                self.clear_interaction_deadlines();
            }
            IslandEvent::ActivityCompleted => {
                self.state = IslandState::Completed;
                self.clear_interaction_deadlines();
                self.completion_deadline = Some(after(at, self.timing.completion_ms));
            }
            IslandEvent::Dismiss => {
                self.state = IslandState::Compact;
                self.clear_interaction_deadlines();
            }
            IslandEvent::Escape => {
                if self.state == IslandState::Expanded {
                    self.state = IslandState::Compact;
                    self.clear_interaction_deadlines();
                    self.escape_suppressed = self.pointer_inside;
                }
            }
            IslandEvent::Tick => self.tick_at(at),
        }
    }

    pub fn tick_at(&mut self, at: MonoTime) {
        if self.state == IslandState::Compact
            && (self.hover_deadline.is_some_and(|deadline| at >= deadline)
                || self
                    .long_press_deadline
                    .is_some_and(|deadline| at >= deadline))
        {
            self.state = IslandState::Expanded;
            self.clear_interaction_deadlines();
        }
        if self.state == IslandState::Expanded
            && self.dismiss_deadline.is_some_and(|deadline| at >= deadline)
        {
            self.state = IslandState::Compact;
            self.clear_interaction_deadlines();
        }
        if self.state == IslandState::Completed
            && self
                .completion_deadline
                .is_some_and(|deadline| at >= deadline)
        {
            self.state = IslandState::Compact;
            self.clear_interaction_deadlines();
        }
    }

    fn clear_interaction_deadlines(&mut self) {
        self.hover_deadline = None;
        self.long_press_deadline = None;
        self.dismiss_deadline = None;
        self.completion_deadline = None;
        self.pressing = false;
    }
}

fn after(at: MonoTime, duration_ms: u64) -> MonoTime {
    MonoTime::from_millis(at.as_millis().saturating_add(duration_ms))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum IslandPlacementMode {
    #[default]
    PrimaryDisplay,
    PointerDisplay,
    EveryDisplay,
}
impl IslandPlacementMode {
    pub fn parse(value: &str) -> Result<Self, PlacementModeParseError> {
        match value.trim().to_ascii_lowercase().as_str() {
            "primary" | "primary-display" | "main" | "main-display" => Ok(Self::PrimaryDisplay),
            "pointer" | "pointer-display" | "mouse" | "mouse-display" => Ok(Self::PointerDisplay),
            "every" | "every-display" | "all" | "each" => Ok(Self::EveryDisplay),
            _ => Err(PlacementModeParseError(value.to_owned())),
        }
    }
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PrimaryDisplay => "primary-display",
            Self::PointerDisplay => "pointer-display",
            Self::EveryDisplay => "every-display",
        }
    }
}
impl fmt::Display for IslandPlacementMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacementModeParseError(String);
impl fmt::Display for PlacementModeParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown island placement mode {}", self.0)
    }
}
impl std::error::Error for PlacementModeParseError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayInfo {
    pub id: u64,
    pub bounds: RectPx,
    pub scale_percent: u32,
    pub primary: bool,
}
pub type Display = DisplayInfo;
impl DisplayInfo {
    pub const fn new(id: u64, bounds: RectPx, scale_percent: u32, primary: bool) -> Self {
        Self {
            id,
            bounds,
            scale_percent,
            primary,
        }
    }
    fn scale(&self, logical: u32) -> u32 {
        let scale = self.scale_percent.max(1) as u64;
        ((logical as u64).saturating_mul(scale) / 100).min(u32::MAX as u64) as u32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IslandPlacement {
    display_id: u64,
    rect: RectPx,
}
impl IslandPlacement {
    pub const fn new(display_id: u64, rect: RectPx) -> Self {
        Self { display_id, rect }
    }
    pub const fn display_id(self) -> u64 {
        self.display_id
    }
    pub const fn rect(self) -> RectPx {
        self.rect
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.rect.x
            && y >= self.rect.y
            && x < self.rect.x.saturating_add(self.rect.width as i32)
            && y < self.rect.y.saturating_add(self.rect.height as i32)
    }
}
pub type Placement = IslandPlacement;

/// Chooses screens and computes a top-centred island rectangle in physical pixels.
#[derive(Debug, Clone)]
pub struct PlacementResolver {
    mode: IslandPlacementMode,
    displays: Vec<DisplayInfo>,
    pointer_display: Option<u64>,
    placements: Vec<IslandPlacement>,
    topology_generation: u64,
}
impl PlacementResolver {
    pub fn new(mode: IslandPlacementMode) -> Self {
        Self {
            mode,
            displays: Vec::new(),
            pointer_display: None,
            placements: Vec::new(),
            topology_generation: 0,
        }
    }
    pub fn mode(&self) -> IslandPlacementMode {
        self.mode
    }
    pub fn set_mode(&mut self, mode: IslandPlacementMode) {
        self.mode = mode;
        self.recompute();
    }
    pub fn update_topology(&mut self, displays: Vec<DisplayInfo>, pointer_display: Option<u64>) {
        self.displays = displays;
        self.pointer_display = pointer_display;
        self.topology_generation = self.topology_generation.saturating_add(1);
        self.recompute();
    }
    pub fn topology_generation(&self) -> u64 {
        self.topology_generation
    }
    pub fn placements(&self) -> &[IslandPlacement] {
        &self.placements
    }
    pub fn resolve(
        mode: IslandPlacementMode,
        displays: &[DisplayInfo],
        pointer_display: Option<u64>,
    ) -> Vec<IslandPlacement> {
        let Some(primary) = displays
            .iter()
            .find(|display| display.primary)
            .or_else(|| displays.first())
        else {
            return Vec::new();
        };
        let selected: Vec<&DisplayInfo> = match mode {
            IslandPlacementMode::PrimaryDisplay => vec![primary],
            IslandPlacementMode::PointerDisplay => vec![
                pointer_display
                    .and_then(|id| displays.iter().find(|display| display.id == id))
                    .unwrap_or(primary),
            ],
            IslandPlacementMode::EveryDisplay => displays.iter().collect(),
        };
        selected.into_iter().map(compute_placement).collect()
    }
    fn recompute(&mut self) {
        self.placements = Self::resolve(self.mode, &self.displays, self.pointer_display);
    }
}
fn compute_placement(display: &DisplayInfo) -> IslandPlacement {
    let width = display
        .scale(DEFAULT_ISLAND_WIDTH)
        .min(display.bounds.width.max(1));
    let height = display
        .scale(DEFAULT_ISLAND_HEIGHT)
        .min(display.bounds.height.max(1));
    let x = display
        .bounds
        .x
        .saturating_add(((display.bounds.width as i64 - width as i64) / 2) as i32);
    let y = display.bounds.y;
    IslandPlacement::new(display.id, RectPx::new(x, y, width, height))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlacementStoreError {
    InvalidMode(PlacementModeParseError),
}
impl fmt::Display for PlacementStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMode(error) => error.fmt(f),
        }
    }
}
impl std::error::Error for PlacementStoreError {}

/// Memory adapter used by R0/R1 tests and by the settings layer before a file adapter is wired.
#[derive(Debug, Clone)]
pub struct MemoryPlacementStore {
    serialized: String,
}
impl Default for MemoryPlacementStore {
    fn default() -> Self {
        Self {
            serialized: IslandPlacementMode::default().to_string(),
        }
    }
}
impl MemoryPlacementStore {
    pub fn load(&self) -> IslandPlacementMode {
        IslandPlacementMode::parse(&self.serialized).unwrap_or_default()
    }
    pub fn save(&mut self, mode: IslandPlacementMode) -> Result<(), PlacementStoreError> {
        self.serialized = mode.to_string();
        Ok(())
    }
    pub fn serialized(&self) -> &str {
        &self.serialized
    }
    pub fn load_serialized(
        &mut self,
        value: &str,
    ) -> Result<IslandPlacementMode, PlacementStoreError> {
        let mode = IslandPlacementMode::parse(value).map_err(PlacementStoreError::InvalidMode)?;
        self.serialized = mode.to_string();
        Ok(mode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TestClock;

    #[test]
    fn explicit_event_deadlines_are_monotonic() {
        let clock = TestClock::new(0);
        let mut island = IslandStateMachine::from_clock(clock);
        island.handle(IslandEvent::PointerEnter, MonoTime::from_millis(1));
        island.handle(IslandEvent::Tick, MonoTime::from_millis(HOVER_DELAY_MS));
        assert_eq!(island.state(), IslandState::Compact);
        island.handle(IslandEvent::Tick, MonoTime::from_millis(HOVER_DELAY_MS + 1));
        assert_eq!(island.state(), IslandState::Expanded);
    }
}
