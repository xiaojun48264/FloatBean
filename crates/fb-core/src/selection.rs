//! Active selection translation contracts.
//!
//! The automation port is intentionally small. A platform adapter reports one focused control
//! snapshot and the coordinator applies the privacy, timeout, focus, and ticket rules without
//! touching the system clipboard.

use std::fmt;

use crate::Ticket;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FocusId(u64);

impl FocusId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub const fn value(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationSelection {
    pub focused: FocusId,
    pub focus_after_query: FocusId,
    pub readable: bool,
    pub password: bool,
    pub text: String,
    pub elapsed_ms: u64,
}

impl AutomationSelection {
    pub fn readable(focused: FocusId, text: impl Into<String>) -> Self {
        Self {
            focused,
            focus_after_query: focused,
            readable: true,
            password: false,
            text: text.into(),
            elapsed_ms: 0,
        }
    }

    pub const fn password(focused: FocusId) -> Self {
        Self {
            focused,
            focus_after_query: focused,
            readable: true,
            password: true,
            text: String::new(),
            elapsed_ms: 0,
        }
    }

    pub const fn with_elapsed(mut self, elapsed_ms: u64) -> Self {
        self.elapsed_ms = elapsed_ms;
        self
    }

    pub const fn with_focus_after(mut self, focus_after_query: FocusId) -> Self {
        self.focus_after_query = focus_after_query;
        self
    }

    pub const fn unreadable(mut self) -> Self {
        self.readable = false;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionQueryError {
    TimedOut,
    AccessDenied,
    Unavailable,
}

impl fmt::Display for SelectionQueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TimedOut => "selection query timed out",
            Self::AccessDenied => "selection query access denied",
            Self::Unavailable => "selection query unavailable",
        })
    }
}

impl std::error::Error for SelectionQueryError {}

pub trait SelectionAutomation {
    fn query(&mut self) -> Result<AutomationSelection, SelectionQueryError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionLanguage {
    Auto,
    Chinese,
    English,
}

impl SelectionLanguage {
    pub const fn opposite(self) -> Option<Self> {
        match self {
            Self::Chinese => Some(Self::English),
            Self::English => Some(Self::Chinese),
            Self::Auto => None,
        }
    }
}

pub fn detect_selection_language(text: &str) -> Option<SelectionLanguage> {
    let mut chinese = 0usize;
    let mut latin = 0usize;
    for character in text.chars() {
        if matches!(character, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
        {
            chinese += 1;
        } else if character.is_ascii_alphabetic() {
            latin += 1;
        }
    }
    if chinese == 0 && latin == 0 {
        None
    } else if chinese > latin {
        Some(SelectionLanguage::Chinese)
    } else {
        Some(SelectionLanguage::English)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionReadError {
    PasswordProtected,
    Unreadable,
    FocusChanged,
    Empty,
    TimedOut,
    AccessDenied,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionFallbackReason {
    PasswordProtected,
    Unreadable,
    FocusChanged,
    Empty,
    TimedOut,
    AccessDenied,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionFallback {
    ManualPasteOrRegion,
}

impl From<SelectionReadError> for SelectionFallbackReason {
    fn from(error: SelectionReadError) -> Self {
        match error {
            SelectionReadError::PasswordProtected => Self::PasswordProtected,
            SelectionReadError::Unreadable => Self::Unreadable,
            SelectionReadError::FocusChanged => Self::FocusChanged,
            SelectionReadError::Empty => Self::Empty,
            SelectionReadError::TimedOut => Self::TimedOut,
            SelectionReadError::AccessDenied => Self::AccessDenied,
            SelectionReadError::Unavailable => Self::Unavailable,
        }
    }
}

impl From<SelectionQueryError> for SelectionReadError {
    fn from(error: SelectionQueryError) -> Self {
        match error {
            SelectionQueryError::TimedOut => Self::TimedOut,
            SelectionQueryError::AccessDenied => Self::AccessDenied,
            SelectionQueryError::Unavailable => Self::Unavailable,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionTranslationRequest {
    pub ticket: Ticket,
    pub source: SelectionLanguage,
    pub target: SelectionLanguage,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionAction {
    Translate {
        ticket: Ticket,
        source: SelectionLanguage,
        target: SelectionLanguage,
        text: String,
        activity: &'static str,
    },
    Fallback {
        ticket: Ticket,
        reason: SelectionFallbackReason,
        fallback: SelectionFallback,
        activity: &'static str,
        preserve_clipboard: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionCompletion {
    Accepted {
        ticket: Ticket,
        text: String,
        activity: &'static str,
    },
    Stale {
        ticket: Ticket,
        activity: &'static str,
    },
}

#[derive(Debug)]
pub struct SelectionTranslationCoordinator<A> {
    automation: A,
    timeout_ms: u64,
    active: Option<Ticket>,
}

impl<A: SelectionAutomation> SelectionTranslationCoordinator<A> {
    pub const fn new(automation: A, timeout_ms: u64) -> Self {
        Self {
            automation,
            timeout_ms,
            active: None,
        }
    }

    pub fn trigger(&mut self, ticket: Ticket, target: SelectionLanguage) -> SelectionAction {
        // A new trigger owns the session immediately. A failed read still supersedes a
        // previous in-flight request so a late completion cannot publish after fallback.
        self.active = None;
        let result = self
            .automation
            .query()
            .map_err(SelectionReadError::from)
            .and_then(|selection| self.validate_selection(selection));
        match result {
            Ok(text) => {
                let source = detect_selection_language(&text).unwrap_or(SelectionLanguage::Auto);
                let target = if target == SelectionLanguage::Auto || target == source {
                    source.opposite().unwrap_or(SelectionLanguage::Auto)
                } else {
                    target
                };
                self.active = Some(ticket);
                SelectionAction::Translate {
                    ticket,
                    source,
                    target,
                    text,
                    activity: "正在翻译选区",
                }
            }
            Err(error) => SelectionAction::Fallback {
                ticket,
                reason: error.into(),
                fallback: SelectionFallback::ManualPasteOrRegion,
                activity: "无法获取此区域，请手动输入或框选",
                preserve_clipboard: true,
            },
        }
    }

    pub fn complete(&mut self, ticket: Ticket, text: impl Into<String>) -> SelectionCompletion {
        match self.active {
            Some(active) if active == ticket => {
                self.active = None;
                SelectionCompletion::Accepted {
                    ticket,
                    text: text.into(),
                    activity: "翻译完成",
                }
            }
            _ => SelectionCompletion::Stale {
                ticket,
                activity: "已忽略过期翻译结果",
            },
        }
    }

    pub fn invalidate(&mut self, ticket: Ticket) {
        if self.active == Some(ticket) {
            self.active = None;
        }
    }

    pub const fn active_ticket(&self) -> Option<Ticket> {
        self.active
    }

    fn validate_selection(
        &self,
        selection: AutomationSelection,
    ) -> Result<String, SelectionReadError> {
        if selection.elapsed_ms > self.timeout_ms {
            return Err(SelectionReadError::TimedOut);
        }
        if selection.focused != selection.focus_after_query {
            return Err(SelectionReadError::FocusChanged);
        }
        if selection.password {
            return Err(SelectionReadError::PasswordProtected);
        }
        if !selection.readable {
            return Err(SelectionReadError::Unreadable);
        }
        if selection.text.trim().is_empty() {
            return Err(SelectionReadError::Empty);
        }
        Ok(selection.text)
    }
}
