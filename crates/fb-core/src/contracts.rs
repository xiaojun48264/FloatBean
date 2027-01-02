//! Versioned domain values and replaceable adapter ports.
//!
//! This module is deliberately platform independent. Production adapters can implement the
//! ports, while tests use the in-memory adapters below. Every operation accepts a cancellation
//! token and reports a stable [`ErrorCode`] so orchestration can make a deterministic decision.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct MonoTime(u64);

impl MonoTime {
    pub const fn from_millis(value: u64) -> Self {
        Self(value)
    }
    pub const fn as_millis(self) -> u64 {
        self.0
    }
    pub const fn saturating_duration_since(self, earlier: Self) -> u64 {
        self.0.saturating_sub(earlier.0)
    }
}

pub trait MonotonicClock: Send + Sync {
    fn now(&self) -> MonoTime;
}

#[derive(Debug)]
pub struct SystemMonotonicClock {
    origin: Instant,
}

impl Default for SystemMonotonicClock {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl MonotonicClock for SystemMonotonicClock {
    fn now(&self) -> MonoTime {
        MonoTime::from_millis(self.origin.elapsed().as_millis().min(u64::MAX as u128) as u64)
    }
}

#[derive(Debug, Clone, Default)]
pub struct TestClock {
    now: Arc<AtomicU64>,
}

impl TestClock {
    pub fn new(millis: u64) -> Self {
        Self {
            now: Arc::new(AtomicU64::new(millis)),
        }
    }
    pub fn set(&self, millis: u64) {
        self.now.store(millis, Ordering::SeqCst);
    }
    pub fn advance(&self, millis: u64) {
        self.now.fetch_add(millis, Ordering::SeqCst);
    }
}

impl MonotonicClock for TestClock {
    fn now(&self) -> MonoTime {
        MonoTime::from_millis(self.now.load(Ordering::SeqCst))
    }
}

#[derive(Debug, Clone, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum ErrorCode {
    Cancelled = 1,
    TimedOut = 2,
    Rejected = 3,
    Unavailable = 4,
    Crashed = 5,
    InvalidRequest = 6,
    Io = 7,
    Protocol = 8,
}

impl ErrorCode {
    pub const fn as_u16(self) -> u16 {
        self as u16
    }
}

impl From<ErrorCode> for u16 {
    fn from(code: ErrorCode) -> Self {
        code.as_u16()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterError {
    pub code: ErrorCode,
    pub message: Option<String>,
}

impl AdapterError {
    pub const fn new(code: ErrorCode) -> Self {
        Self {
            code,
            message: None,
        }
    }
    pub fn with_message(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: Some(message.into()),
        }
    }
    pub const fn code(&self) -> ErrorCode {
        self.code
    }
}

impl std::fmt::Display for AdapterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.message {
            Some(m) => write!(f, "{:?}: {m}", self.code),
            None => write!(f, "{:?}", self.code),
        }
    }
}
impl std::error::Error for AdapterError {}
pub type AdapterResult<T> = Result<T, AdapterError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Revision(u64);
impl Revision {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn value(self) -> u64 {
        self.0
    }
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct DeviceGeneration(u64);
impl DeviceGeneration {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn value(self) -> u64 {
        self.0
    }
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct CaptureId(u64);
impl CaptureId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn value(self) -> u64 {
        self.0
    }
}
impl From<u64> for CaptureId {
    fn from(value: u64) -> Self {
        Self::new(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct SnapshotId(u64);
impl SnapshotId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn value(self) -> u64 {
        self.0
    }
}
impl From<u64> for SnapshotId {
    fn from(value: u64) -> Self {
        Self::new(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ticket {
    pub epoch: u32,
    pub session: u64,
    pub revision: u64,
    pub job: u64,
}
impl Ticket {
    pub const fn new(epoch: u32, session: u64, revision: u64, job: u64) -> Self {
        Self {
            epoch,
            session,
            revision,
            job,
        }
    }
    pub const fn matches(self, other: Self) -> bool {
        self.epoch == other.epoch
            && self.session == other.session
            && self.revision == other.revision
            && self.job == other.job
    }
}

#[derive(Debug, Clone, Default)]
pub struct TicketGate {
    current: Option<Ticket>,
    grant: Option<Ticket>,
}
impl TicketGate {
    pub const fn new() -> Self {
        Self {
            current: None,
            grant: None,
        }
    }
    pub fn begin(&mut self, ticket: Ticket) {
        self.current = Some(ticket);
        self.grant = None;
    }
    pub fn current(&self) -> Option<Ticket> {
        self.current
    }
    pub fn grant(&mut self, ticket: Ticket) -> bool {
        if self.current == Some(ticket) {
            self.grant = Some(ticket);
            true
        } else {
            false
        }
    }
    pub fn consume_grant(&mut self, ticket: Ticket) -> bool {
        if self.current == Some(ticket) && self.grant == Some(ticket) {
            self.grant = None;
            true
        } else {
            false
        }
    }
    pub fn is_current(&self, ticket: Ticket) -> bool {
        self.current == Some(ticket)
    }
    pub fn invalidate(&mut self) {
        self.current = None;
        self.grant = None;
    }
    pub fn complete(&mut self, ticket: Ticket) -> bool {
        if self.current != Some(ticket) {
            false
        } else {
            self.invalidate();
            true
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RevisionSet {
    input: Revision,
    translation: Option<Revision>,
    export: Option<Revision>,
    translation_input: Option<Revision>,
    export_input: Option<Revision>,
    translation_counter: Revision,
    export_counter: Revision,
}

impl RevisionSet {
    pub const fn new(input: Revision) -> Self {
        Self {
            input,
            translation: None,
            export: None,
            translation_input: None,
            export_input: None,
            translation_counter: Revision::new(0),
            export_counter: Revision::new(0),
        }
    }
    pub const fn input(&self) -> Revision {
        self.input
    }
    pub const fn translation(&self) -> Option<Revision> {
        self.translation
    }
    pub const fn export(&self) -> Option<Revision> {
        self.export
    }
    pub fn start_input(&self) -> Revision {
        self.input
    }
    pub fn bump_input(&mut self) -> Revision {
        self.input = self.input.next();
        self.translation = None;
        self.export = None;
        self.translation_input = None;
        self.export_input = None;
        self.input
    }
    pub fn bump_translation(&mut self) -> Option<Revision> {
        self.translation_counter = self.translation_counter.next();
        self.translation = Some(self.translation_counter);
        self.translation_input = Some(self.input);
        self.export = None;
        self.export_input = None;
        self.translation
    }
    pub fn bump_export(&mut self) -> Option<Revision> {
        if self.translation_input == Some(self.input) {
            self.export_counter = self.export_counter.next();
            self.export = Some(self.export_counter);
            self.export_input = Some(self.input);
            self.export
        } else {
            None
        }
    }
    pub fn mark_translation(&mut self, revision: Revision) -> bool {
        if revision == self.input {
            if revision > self.translation_counter {
                self.translation_counter = revision;
            }
            self.translation = Some(self.translation_counter);
            self.translation_input = Some(revision);
            self.export = None;
            self.export_input = None;
            true
        } else {
            false
        }
    }
    pub fn mark_export(&mut self, revision: Revision) -> bool {
        if self.translation == Some(revision) && self.translation_input == Some(self.input) {
            if self.export.is_none() {
                let next_counter = revision.next();
                if self.export_counter < next_counter {
                    self.export_counter = next_counter;
                }
                self.export = Some(revision);
                self.export_input = Some(self.input);
                return true;
            }
            if self.translation == Some(revision) && self.export_counter < revision {
                self.export_counter = revision;
            }
            self.export_counter = self.export_counter.next();
            self.export = Some(self.export_counter);
            self.export_input = Some(self.input);
            true
        } else {
            false
        }
    }
    pub fn translation_is_current(&self, revision: Revision) -> bool {
        self.translation == Some(revision) && self.translation_input == Some(self.input)
    }
    pub fn export_is_current(&self, revision: Revision) -> bool {
        self.export.is_some() && self.export_input == Some(revision) && revision == self.input
    }
    /// Reports whether an export token still belongs to the current input and translation.
    ///
    /// `export_is_current` remains input-oriented for compatibility with existing callers.
    pub fn export_token_is_current(&self, export_token: Revision) -> bool {
        self.export == Some(export_token)
            && self.export_input == Some(self.input)
            && self.translation.is_some()
            && self.translation_input == Some(self.input)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionInvalidationReason {
    SourceChanged,
    Closed,
    Locked,
    UserCancelled,
    ProcessRestarted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Active,
    Invalidated(SessionInvalidationReason),
    Closed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionTransitionError {
    AlreadyInvalidated,
    AlreadyClosed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    id: u64,
    state: SessionState,
}
impl Session {
    pub const fn new(id: u64) -> Self {
        Self {
            id,
            state: SessionState::Active,
        }
    }
    pub const fn id(&self) -> u64 {
        self.id
    }
    pub const fn state(&self) -> SessionState {
        self.state
    }
    pub const fn invalidation_reason(&self) -> Option<SessionInvalidationReason> {
        match self.state {
            SessionState::Invalidated(reason) => Some(reason),
            _ => None,
        }
    }
    pub fn invalidate(
        &mut self,
        reason: SessionInvalidationReason,
    ) -> Result<(), SessionTransitionError> {
        match self.state {
            SessionState::Active => {
                self.state = SessionState::Invalidated(reason);
                Ok(())
            }
            SessionState::Invalidated(_) => Err(SessionTransitionError::AlreadyInvalidated),
            SessionState::Closed => Err(SessionTransitionError::AlreadyClosed),
        }
    }
    pub fn close(&mut self) -> Result<(), SessionTransitionError> {
        match self.state {
            SessionState::Closed => Err(SessionTransitionError::AlreadyClosed),
            _ => {
                self.state = SessionState::Closed;
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RectPx {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// A visible accessibility node in a frozen window. Parents precede children;
/// `None` refers to the window itself. No text or native handles are shared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlBounds {
    pub rect: RectPx,
    pub parent: Option<usize>,
}
impl RectPx {
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crop {
    pub rect: RectPx,
}
impl Crop {
    pub const fn new(rect: RectPx) -> Self {
        Self { rect }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKind {
    Annotation,
    Occlusion,
    Text,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    pub kind: LayerKind,
    pub rect: RectPx,
}
impl Layer {
    pub const fn new(kind: LayerKind, rect: RectPx) -> Self {
        Self { kind, rect }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub at: MonoTime,
    pub value: Option<f64>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct MetricSeries {
    pub device: u64,
    pub metric: String,
    pub points: Vec<Sample>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coverage {
    pub start: Option<MonoTime>,
    pub end: MonoTime,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    end_time: MonoTime,
    local_label: String,
    pub series: Vec<MetricSeries>,
    pub coverage: Coverage,
}
impl Snapshot {
    pub fn at(end_time: MonoTime, local_label: String, series: Vec<MetricSeries>) -> Self {
        let start = series
            .iter()
            .flat_map(|s| s.points.iter().map(|p| p.at))
            .min();
        Self {
            end_time,
            local_label,
            series,
            coverage: Coverage {
                start,
                end: end_time,
            },
        }
    }
    pub const fn end_time(&self) -> MonoTime {
        self.end_time
    }
    pub fn local_label(&self) -> &str {
        &self.local_label
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct Capture {
    pub id: CaptureId,
    pub revision: Revision,
    pub screen: u64,
    pub rect_px: RectPx,
    pub crop: Crop,
    pub layers: Vec<Layer>,
    pub snapshot: Snapshot,
}
impl Capture {
    pub fn new(
        id: CaptureId,
        revision: Revision,
        screen: u64,
        rect_px: RectPx,
        snapshot: Snapshot,
    ) -> Self {
        Self {
            id,
            revision,
            screen,
            crop: Crop::new(rect_px),
            rect_px,
            layers: Vec::new(),
            snapshot,
        }
    }
}

mod adapters;
pub use adapters::*;
