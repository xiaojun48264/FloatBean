use std::collections::{HashMap, VecDeque};
use std::fmt;

use crate::{DeterministicTranslator, Language, TranslationRequest, TranslationService};

/// The ownership tuple carried by every language task. Resource versions are included so an
/// answer from an older packaged model cannot be committed after a restart or upgrade.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LanguageTicket {
    pub epoch: u32,
    pub session: u64,
    pub revision: u64,
    pub job: u64,
    pub target: Language,
    pub input_version: u64,
    pub resource_version: String,
}

impl LanguageTicket {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        epoch: u32,
        session: u64,
        revision: u64,
        job: u64,
        resource_version: impl Into<String>,
    ) -> Self {
        Self {
            epoch,
            session,
            revision,
            job,
            target: Language::Chinese,
            input_version: revision,
            resource_version: resource_version.into(),
        }
    }

    pub fn for_language(mut self, target: Language, input_version: u64) -> Self {
        self.target = target;
        self.input_version = input_version;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageTaskRequest {
    pub ticket: LanguageTicket,
    pub text: String,
    pub source: Language,
    pub target: Language,
}

impl LanguageTaskRequest {
    pub fn new(
        ticket: LanguageTicket,
        text: impl Into<String>,
        source: Language,
        target: Language,
    ) -> Self {
        Self {
            ticket,
            text: text.into(),
            source,
            target,
        }
    }

    pub fn with_ticket(mut self, ticket: LanguageTicket) -> Self {
        self.ticket = ticket;
        self
    }

    pub fn ticket(&self) -> LanguageTicket {
        self.ticket.clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageTaskResponse {
    pub ticket: LanguageTicket,
    pub text: String,
    pub resource_version: String,
}

impl LanguageTaskResponse {
    pub fn success(ticket: LanguageTicket, text: impl Into<String>) -> Self {
        let resource_version = ticket.resource_version.clone();
        Self {
            ticket,
            text: text.into(),
            resource_version,
        }
    }

    pub fn with_resource_version(mut self, resource_version: impl Into<String>) -> Self {
        self.resource_version = resource_version.into();
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelDisposition {
    /// The process confirmed cancellation and the execution slot can be reused.
    Acknowledged,
    /// The request is invalidated immediately, while its process slot awaits confirmation.
    AwaitingAck,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageTaskFailure {
    QueueFull,
    EpochMismatch,
    Duplicate,
    TicketMismatch,
    UnknownTicket,
    CancelTimeout,
    ProcessUnavailable,
    ResourceVersionMismatch,
}

impl fmt::Display for LanguageTaskFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::QueueFull => "queue_full",
            Self::EpochMismatch => "epoch_mismatch",
            Self::Duplicate => "duplicate",
            Self::TicketMismatch => "ticket_mismatch",
            Self::UnknownTicket => "unknown_ticket",
            Self::CancelTimeout => "cancel_timeout",
            Self::ProcessUnavailable => "process_unavailable",
            Self::ResourceVersionMismatch => "resource_version_mismatch",
        })
    }
}

/// Process boundary used by the coordinator. The UI and process adapters can implement this seam
/// without sharing a lock or a platform-specific handle with the task state.
pub trait LanguageTaskProcess {
    fn submit(&mut self, request: &LanguageTaskRequest) -> Result<(), LanguageTaskFailure>;
    fn cancel(&mut self, ticket: LanguageTicket) -> Result<CancelDisposition, LanguageTaskFailure>;
}

/// In-process offline bridge used by the desktop runtime and integration tests. The production
/// child-process transport can implement the same trait while preserving ticket ownership.
pub struct OfflineLanguageTaskProcess {
    service: TranslationService<DeterministicTranslator>,
    responses: VecDeque<LanguageTaskResponse>,
}

impl Default for OfflineLanguageTaskProcess {
    fn default() -> Self {
        Self::with_resource_version("1.0.0")
    }
}

impl OfflineLanguageTaskProcess {
    pub fn with_resource_version(version: impl Into<String>) -> Self {
        Self {
            service: TranslationService::offline_with_version(version),
            responses: VecDeque::new(),
        }
    }

    pub fn set_resource_version(&mut self, version: impl Into<String>) {
        let version = version.into();
        if version.trim().is_empty() {
            return;
        }
        self.service = TranslationService::offline_with_version(version);
        self.responses.clear();
    }

    pub fn take_response(&mut self) -> Option<LanguageTaskResponse> {
        self.responses.pop_front()
    }
}

impl LanguageTaskProcess for OfflineLanguageTaskProcess {
    fn submit(&mut self, request: &LanguageTaskRequest) -> Result<(), LanguageTaskFailure> {
        let translation = TranslationRequest::new(
            request.ticket.epoch,
            request.ticket.session,
            request.ticket.revision,
            request.ticket.job,
            request.source,
            request.target,
            request.ticket.input_version,
            request.text.clone(),
        )
        .with_resource_version(request.ticket.resource_version.clone());
        let response = self
            .service
            .translate(translation)
            .map_err(|error| match error {
                crate::TranslationFailure::ResourceVersionMismatch => {
                    LanguageTaskFailure::ResourceVersionMismatch
                }
                _ => LanguageTaskFailure::ProcessUnavailable,
            })?;
        self.responses.push_back(
            LanguageTaskResponse::success(request.ticket.clone(), response.text)
                .with_resource_version(response.resource_version),
        );
        Ok(())
    }

    fn cancel(&mut self, ticket: LanguageTicket) -> Result<CancelDisposition, LanguageTaskFailure> {
        self.responses.retain(|response| response.ticket != ticket);
        Ok(CancelDisposition::Acknowledged)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStage {
    Running,
    Queued,
    CancelPending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessRestart {
    pub old_epoch: u32,
    pub new_epoch: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusPolicy {
    Preserve,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultTrayEntry {
    pub ticket: LanguageTicket,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskEvent {
    ActivityPrompt { ticket: LanguageTicket },
    QueueFull { ticket: LanguageTicket },
    Cancelled { ticket: LanguageTicket },
    StaleDiscarded { ticket: LanguageTicket },
    ProcessRestarted { old_epoch: u32, new_epoch: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageTaskResult {
    pub discarded: bool,
    pub text: Option<String>,
    focus_policy: FocusPolicy,
}

impl LanguageTaskResult {
    pub const fn discarded() -> Self {
        Self {
            discarded: true,
            text: None,
            focus_policy: FocusPolicy::Preserve,
        }
    }

    pub fn accepted(text: String) -> Self {
        Self {
            discarded: false,
            text: Some(text),
            focus_policy: FocusPolicy::Preserve,
        }
    }

    pub const fn focus_policy(&self) -> FocusPolicy {
        self.focus_policy
    }
}

#[derive(Debug, Clone)]
struct TaskEntry {
    request: LanguageTaskRequest,
    cancel_requested: bool,
}

/// Coordinates language work with one process slot and two waiting slots. Invalidating a result
/// and releasing the process slot are deliberately separate operations, so a late response cannot
/// block the next request.
pub struct LanguageTaskCoordinator<P> {
    process: P,
    epoch: u32,
    resource_version: String,
    running: Option<TaskEntry>,
    waiting: VecDeque<TaskEntry>,
    retryable: HashMap<LanguageTicket, LanguageTaskRequest>,
    next_job: u64,
    events: Vec<TaskEvent>,
    tray_entries: Vec<ResultTrayEntry>,
}

impl<P: LanguageTaskProcess> LanguageTaskCoordinator<P> {
    pub fn new(process: P, epoch: u32) -> Self {
        Self {
            process,
            epoch,
            resource_version: String::new(),
            running: None,
            waiting: VecDeque::new(),
            retryable: HashMap::new(),
            next_job: 0,
            events: Vec::new(),
            tray_entries: Vec::new(),
        }
    }

    pub fn with_resource_version(mut self, resource_version: impl Into<String>) -> Self {
        self.resource_version = resource_version.into();
        self
    }

    pub const fn epoch(&self) -> u32 {
        self.epoch
    }

    pub fn submit(
        &mut self,
        request: LanguageTaskRequest,
    ) -> Result<TaskStage, LanguageTaskFailure> {
        if request.ticket.epoch != self.epoch {
            self.retryable.insert(request.ticket.clone(), request);
            return Err(LanguageTaskFailure::EpochMismatch);
        }
        if request.ticket.target != request.target {
            self.retryable.insert(request.ticket.clone(), request);
            return Err(LanguageTaskFailure::TicketMismatch);
        }
        if !self.resource_version.is_empty()
            && request.ticket.resource_version != self.resource_version
        {
            self.retryable.insert(request.ticket.clone(), request);
            return Err(LanguageTaskFailure::ResourceVersionMismatch);
        }
        self.next_job = self.next_job.max(request.ticket.job);
        if self.contains_ticket(&request.ticket) {
            return Err(LanguageTaskFailure::Duplicate);
        }

        // A newer revision from the same session replaces the old intent. The running process
        // keeps its slot until cancel acknowledgement or timeout, while queued work is removed
        // immediately.
        if let Err(error) =
            self.cancel_older_source(request.ticket.session, request.ticket.revision)
        {
            // Preserve the newer intent when the process cannot accept the cancellation. The
            // running ticket remains owned by the process boundary and may be retired by a later
            // acknowledgement or timeout, while an explicit retry can still recover this request.
            self.retryable.insert(request.ticket.clone(), request);
            return Err(error);
        }

        if self.running.is_none() {
            match self.process.submit(&request) {
                Ok(()) => {
                    self.running = Some(TaskEntry {
                        request,
                        cancel_requested: false,
                    });
                    Ok(TaskStage::Running)
                }
                Err(error) => {
                    self.retryable.insert(request.ticket.clone(), request);
                    Err(error)
                }
            }
        } else if self.waiting.len() < 2 {
            self.waiting.push_back(TaskEntry {
                request,
                cancel_requested: false,
            });
            Ok(TaskStage::Queued)
        } else {
            let ticket = request.ticket.clone();
            self.retryable.insert(ticket.clone(), request);
            self.events.push(TaskEvent::QueueFull { ticket });
            Err(LanguageTaskFailure::QueueFull)
        }
    }

    pub fn cancel(
        &mut self,
        ticket: LanguageTicket,
    ) -> Result<CancelDisposition, LanguageTaskFailure> {
        if let Some(running) = self.running.as_mut() {
            if running.request.ticket == ticket {
                if running.cancel_requested {
                    return Ok(CancelDisposition::AwaitingAck);
                }
                running.cancel_requested = true;
                let disposition = self.process.cancel(ticket.clone())?;
                if disposition == CancelDisposition::Acknowledged {
                    self.release_running(ticket.clone());
                }
                self.events.push(TaskEvent::Cancelled { ticket });
                return Ok(disposition);
            }
        }
        if let Some(index) = self
            .waiting
            .iter()
            .position(|entry| entry.request.ticket == ticket)
        {
            self.waiting.remove(index);
            self.events.push(TaskEvent::Cancelled { ticket });
            return Ok(CancelDisposition::Acknowledged);
        }
        Err(LanguageTaskFailure::UnknownTicket)
    }

    pub fn cancel_ack(&mut self, ticket: LanguageTicket) -> Result<(), LanguageTaskFailure> {
        if self
            .running
            .as_ref()
            .is_some_and(|entry| entry.request.ticket == ticket && entry.cancel_requested)
        {
            self.release_running(ticket);
            Ok(())
        } else {
            Err(LanguageTaskFailure::UnknownTicket)
        }
    }

    pub fn cancel_timeout(&mut self, ticket: LanguageTicket) -> Result<(), LanguageTaskFailure> {
        if self
            .running
            .as_ref()
            .is_some_and(|entry| entry.request.ticket == ticket && entry.cancel_requested)
        {
            self.release_running(ticket);
            Ok(())
        } else {
            Err(LanguageTaskFailure::CancelTimeout)
        }
    }

    pub fn accept(&mut self, response: LanguageTaskResponse) -> LanguageTaskResult {
        let Some(running) = self.running.as_ref() else {
            self.events.push(TaskEvent::StaleDiscarded {
                ticket: response.ticket,
            });
            return LanguageTaskResult::discarded();
        };
        let owns_slot = running.request.ticket == response.ticket;
        let cancel_requested = running.cancel_requested;
        if owns_slot {
            // A terminal response, including a cancelled or stale one, releases the process
            // slot. Business acceptance remains a separate check below.
            self.running = None;
        }
        if !owns_slot
            || response.ticket.epoch != self.epoch
            || cancel_requested
            || (!self.resource_version.is_empty()
                && response.resource_version != self.resource_version)
            || response.resource_version != response.ticket.resource_version
        {
            if owns_slot {
                self.dispatch_next();
            }
            self.events.push(TaskEvent::StaleDiscarded {
                ticket: response.ticket,
            });
            return LanguageTaskResult::discarded();
        }
        let ticket = response.ticket.clone();
        let text = response.text;
        self.running = None;
        self.tray_entries.push(ResultTrayEntry {
            ticket: ticket.clone(),
            text: text.clone(),
        });
        self.events.push(TaskEvent::ActivityPrompt { ticket });
        self.dispatch_next();
        LanguageTaskResult::accepted(text)
    }

    pub fn restart(&mut self) -> ProcessRestart {
        self.restart_with_resource_version(self.resource_version.clone())
    }

    /// Replace the active resource set while retaining the caller's epoch. This is used when the
    /// desktop runtime swaps packaged language resources but its UI ticket source has not
    /// restarted. In-flight work is retained for an explicit retry with the new version.
    pub fn reconfigure_resource_version(&mut self, resource_version: impl Into<String>) {
        let resource_version = resource_version.into();
        if resource_version.trim().is_empty() {
            return;
        }
        self.resource_version = resource_version;
        if let Some(entry) = self.running.take() {
            self.retryable
                .insert(entry.request.ticket.clone(), entry.request);
        }
        for entry in self.waiting.drain(..) {
            self.retryable
                .insert(entry.request.ticket.clone(), entry.request);
        }
    }

    pub fn restart_with_resource_version(
        &mut self,
        resource_version: impl Into<String>,
    ) -> ProcessRestart {
        let old_epoch = self.epoch;
        let new_epoch = old_epoch.saturating_add(1);
        self.epoch = new_epoch;
        self.resource_version = resource_version.into();
        if let Some(entry) = self.running.take() {
            self.retryable
                .insert(entry.request.ticket.clone(), entry.request);
        }
        for entry in self.waiting.drain(..) {
            self.retryable
                .insert(entry.request.ticket.clone(), entry.request);
        }
        self.events.push(TaskEvent::ProcessRestarted {
            old_epoch,
            new_epoch,
        });
        ProcessRestart {
            old_epoch,
            new_epoch,
        }
    }

    pub fn retry(
        &mut self,
        previous: LanguageTicket,
    ) -> Result<LanguageTaskRequest, LanguageTaskFailure> {
        let request = self
            .retryable
            .remove(&previous)
            .ok_or(LanguageTaskFailure::UnknownTicket)?;
        self.next_job = self.next_job.saturating_add(1).max(previous.job);
        let ticket = LanguageTicket {
            epoch: self.epoch,
            session: previous.session,
            revision: previous.revision,
            job: self.next_job,
            target: previous.target,
            input_version: previous.input_version,
            resource_version: self.resource_version.clone(),
        };
        Ok(request.with_ticket(ticket))
    }

    pub fn current_ticket(&self) -> Option<LanguageTicket> {
        self.running
            .as_ref()
            .map(|entry| entry.request.ticket.clone())
    }

    pub fn waiting_len(&self) -> usize {
        self.waiting.len()
    }

    pub fn is_cancel_requested(&self, ticket: LanguageTicket) -> bool {
        self.running
            .as_ref()
            .is_some_and(|entry| entry.request.ticket == ticket && entry.cancel_requested)
    }

    pub fn retryable(&self, ticket: LanguageTicket) -> Option<&LanguageTaskRequest> {
        self.retryable.get(&ticket)
    }

    pub fn process_mut(&mut self) -> &mut P {
        &mut self.process
    }

    pub fn events(&self) -> &[TaskEvent] {
        &self.events
    }

    pub fn tray_entries(&self) -> &[ResultTrayEntry] {
        &self.tray_entries
    }

    fn contains_ticket(&self, ticket: &LanguageTicket) -> bool {
        self.running
            .as_ref()
            .is_some_and(|entry| entry.request.ticket == *ticket)
            || self
                .waiting
                .iter()
                .any(|entry| entry.request.ticket == *ticket)
    }

    fn cancel_older_source(
        &mut self,
        session: u64,
        revision: u64,
    ) -> Result<(), LanguageTaskFailure> {
        // Remove stale queued work before releasing a running slot. `release_running` dispatches
        // immediately, so purging afterwards could accidentally start an older revision.
        let mut removed = Vec::new();
        self.waiting.retain(|entry| {
            let same_source =
                entry.request.ticket.session == session && entry.request.ticket.revision < revision;
            if same_source {
                removed.push(entry.request.ticket.clone());
            }
            !same_source
        });
        for ticket in removed {
            self.events.push(TaskEvent::Cancelled { ticket });
        }

        let mut cancel_ticket = None;
        if let Some(running) = self.running.as_mut()
            && running.request.ticket.session == session
            && running.request.ticket.revision < revision
            && !running.cancel_requested
        {
            running.cancel_requested = true;
            cancel_ticket = Some(running.request.ticket.clone());
        }

        if let Some(ticket) = cancel_ticket {
            let disposition = match self.process.cancel(ticket.clone()) {
                Ok(disposition) => disposition,
                Err(error) => {
                    if let Some(running) = self.running.as_mut()
                        && running.request.ticket == ticket
                    {
                        running.cancel_requested = false;
                    }
                    return Err(error);
                }
            };
            self.events.push(TaskEvent::Cancelled {
                ticket: ticket.clone(),
            });
            if disposition == CancelDisposition::Acknowledged {
                self.release_running(ticket);
            }
        }
        Ok(())
    }

    fn release_running(&mut self, _ticket: LanguageTicket) {
        self.running = None;
        self.dispatch_next();
    }

    fn dispatch_next(&mut self) {
        if self.running.is_some() {
            return;
        }
        let Some(next) = self.waiting.pop_front() else {
            return;
        };
        match self.process.submit(&next.request) {
            Ok(()) => self.running = Some(next),
            Err(_) => {
                self.retryable
                    .insert(next.request.ticket.clone(), next.request);
            }
        }
    }
}
