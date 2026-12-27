//! Accessibility contracts for the Rune UI boundary.
//!
//! The production Rune adapter consumes these platform-independent semantics. Keeping focus,
//! scaling, contrast, motion, and announcements here makes the R1 seams deterministic and keeps
//! accessibility state independent from colors or animation frames.

use std::collections::VecDeque;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SemanticRole {
    Button,
    Toggle,
    Slider,
    Status,
    Text,
    Region,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticNode {
    id: String,
    role: SemanticRole,
    label: String,
    value: Option<String>,
    unit: Option<String>,
    status: Option<String>,
    enabled: bool,
    visible: bool,
}

impl SemanticNode {
    pub fn button(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(id, SemanticRole::Button, label)
    }

    pub fn status_node(
        id: impl Into<String>,
        label: impl Into<String>,
        value: impl Into<String>,
        unit: Option<&str>,
        status: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            role: SemanticRole::Status,
            label: label.into(),
            value: Some(value.into()),
            unit: unit.map(str::to_owned),
            status: Some(status.into()),
            enabled: true,
            visible: true,
        }
    }

    pub fn new(id: impl Into<String>, role: SemanticRole, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            role,
            label: label.into(),
            value: None,
            unit: None,
            status: None,
            enabled: true,
            visible: true,
        }
    }

    pub fn with_value(mut self, value: impl Into<String>, unit: Option<&str>) -> Self {
        self.value = Some(value.into());
        self.unit = unit.map(str::to_owned);
        self
    }

    pub fn with_status(mut self, status: impl Into<String>) -> Self {
        self.status = Some(status.into());
        self
    }

    pub fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }

    pub fn hidden(mut self) -> Self {
        self.visible = false;
        self
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub const fn role(&self) -> SemanticRole {
        self.role
    }

    pub fn accessible_name(&self) -> &str {
        &self.label
    }

    pub fn accessible_value(&self) -> String {
        match (&self.value, &self.unit) {
            (Some(value), Some(unit)) if !unit.is_empty() => format!("{value}{unit}"),
            (Some(value), _) => value.clone(),
            _ => String::new(),
        }
    }

    pub fn status_text(&self) -> Option<&str> {
        self.status.as_deref()
    }

    fn focusable(&self) -> bool {
        self.visible && self.enabled
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContrastMode {
    Standard,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContrastPalette {
    text_ratio: f32,
    control_ratio: f32,
}

impl ContrastPalette {
    pub fn text_contrast_ratio(self) -> f32 {
        self.text_ratio
    }

    pub fn control_contrast_ratio(self) -> f32 {
        self.control_ratio
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiScale {
    percent: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleError {
    OutOfRange(u16),
}

impl fmt::Display for ScaleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfRange(value) => write!(f, "UI scale {value}% is outside 100..=200"),
        }
    }
}

impl std::error::Error for ScaleError {}

impl UiScale {
    pub fn new(percent: u16) -> Result<Self, ScaleError> {
        if (100..=200).contains(&percent) {
            Ok(Self { percent })
        } else {
            Err(ScaleError::OutOfRange(percent))
        }
    }

    pub const fn percent(self) -> u16 {
        self.percent
    }

    /// Scale a logical length up so a fractional physical pixel is never clipped.
    pub fn scale_length(self, logical: u32) -> u32 {
        logical
            .saturating_mul(u32::from(self.percent))
            .saturating_add(99)
            / 100
    }

    /// Return the largest logical width that fits in the available physical width.
    pub fn fit_width(self, available_physical: u32, requested_logical: u32) -> u32 {
        let available_logical = available_physical.saturating_mul(100) / u32::from(self.percent);
        requested_logical.min(available_logical)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MotionPolicy {
    transition_ms: u16,
    rebound: bool,
}

impl Default for MotionPolicy {
    fn default() -> Self {
        Self {
            transition_ms: 300,
            rebound: true,
        }
    }
}

impl MotionPolicy {
    pub const fn reduced_motion() -> Self {
        Self {
            transition_ms: 80,
            rebound: false,
        }
    }

    pub const fn transition_ms(self) -> u16 {
        self.transition_ms
    }

    pub const fn allows_rebound(self) -> bool {
        self.rebound
    }
}

#[derive(Debug, Clone)]
pub struct AccessibilityTree {
    contrast: ContrastMode,
    scale: UiScale,
    motion: MotionPolicy,
    nodes: Vec<SemanticNode>,
    focus: Option<usize>,
    announcements: VecDeque<String>,
}

impl AccessibilityTree {
    pub fn new(contrast: ContrastMode, scale: UiScale, motion: MotionPolicy) -> Self {
        Self {
            contrast,
            scale,
            motion,
            nodes: Vec::new(),
            focus: None,
            announcements: VecDeque::new(),
        }
    }

    pub fn replace_nodes(&mut self, nodes: Vec<SemanticNode>) {
        self.nodes = nodes;
        self.focus = self.nodes.iter().position(SemanticNode::focusable);
    }

    pub fn focused_id(&self) -> Option<&str> {
        self.focus
            .and_then(|index| self.nodes.get(index))
            .filter(|node| node.focusable())
            .map(SemanticNode::id)
    }

    pub fn focus_next(&mut self) -> Option<&str> {
        self.move_focus(1)
    }

    pub fn focus_previous(&mut self) -> Option<&str> {
        self.move_focus(-1)
    }

    pub fn focus_first(&mut self) -> Option<&str> {
        self.focus = self.nodes.iter().position(SemanticNode::focusable);
        self.focused_id()
    }

    pub fn has_visible_focus(&self) -> bool {
        self.focused_id().is_some()
    }

    pub fn node(&self, id: &str) -> Option<&SemanticNode> {
        self.nodes.iter().find(|node| node.id() == id)
    }

    pub const fn is_high_contrast(&self) -> bool {
        matches!(self.contrast, ContrastMode::High)
    }

    pub const fn scale(&self) -> UiScale {
        self.scale
    }

    pub const fn motion(&self) -> MotionPolicy {
        self.motion
    }

    pub const fn palette(&self) -> ContrastPalette {
        match self.contrast {
            ContrastMode::Standard => ContrastPalette {
                text_ratio: 7.0,
                control_ratio: 4.5,
            },
            ContrastMode::High => ContrastPalette {
                text_ratio: 21.0,
                control_ratio: 7.0,
            },
        }
    }

    /// Status changes are announced, while high-frequency samples stay visual-only.
    pub fn announce_status(&mut self, _id: &str, message: impl Into<String>) {
        let message = message.into();
        if self.announcements.back() != Some(&message) {
            self.announcements.push_back(message);
        }
    }

    pub fn announce_sample(&mut self, _id: &str, _value: &str) {}

    pub fn drain_announcements(&mut self) -> Vec<String> {
        self.announcements.drain(..).collect()
    }

    fn move_focus(&mut self, direction: isize) -> Option<&str> {
        let focusable: Vec<usize> = self
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| node.focusable().then_some(index))
            .collect();
        if focusable.is_empty() {
            self.focus = None;
            return None;
        }
        let current = self
            .focus
            .and_then(|index| focusable.iter().position(|candidate| *candidate == index));
        let next = match current {
            Some(position) => {
                let length = focusable.len() as isize;
                ((position as isize + direction).rem_euclid(length)) as usize
            }
            None => 0,
        };
        self.focus = Some(focusable[next]);
        self.focused_id()
    }
}
