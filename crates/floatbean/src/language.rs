//! Selection translation queue and language worker process bridge.

#[cfg(test)]
use std::collections::VecDeque;

use fb_core::{
    SelectionAction, SelectionAutomation, SelectionCompletion, SelectionLanguage,
    SelectionTranslationCoordinator, SelectionTranslationRequest, Ticket,
};
use fb_language::{
    Language as ProcessLanguage, LanguageTaskFailure,
    client::{Job, Outcome},
};
use fb_ui::ShortcutAction;
use fb_win::WindowsSelectionAutomation;

/// Runtime-owned queue handed to the language-process bridge by the desktop event loop.
#[derive(Debug, Default)]
pub struct RuntimeTranslationDispatcher {
    requests: Vec<SelectionTranslationRequest>,
}

impl RuntimeTranslationDispatcher {
    pub fn pending(&self) -> &[SelectionTranslationRequest] {
        &self.requests
    }

    pub fn take_pending(&mut self) -> Vec<SelectionTranslationRequest> {
        std::mem::take(&mut self.requests)
    }

    /// Encode queued selection requests for the existing language-process wire boundary.
    pub fn take_wire_requests(&mut self) -> Result<Vec<(Ticket, Vec<u8>)>, fb_wire::PayloadError> {
        let encoded = self
            .requests
            .iter()
            .map(|request| {
                let source = selection_language_code(request.source);
                let target = selection_language_code(request.target);
                fb_wire::encode_translate_payload(source, target, &request.text)
                    .map(|payload| (request.ticket, payload))
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.requests.clear();
        Ok(encoded)
    }
}

const fn selection_language_code(language: SelectionLanguage) -> u8 {
    match language {
        SelectionLanguage::Auto => 0,
        SelectionLanguage::Chinese => 1,
        SelectionLanguage::English => 2,
    }
}

impl fb_ui::SelectionTranslationDispatcher for RuntimeTranslationDispatcher {
    fn dispatch(&mut self, request: SelectionTranslationRequest) {
        self.requests.push(request);
    }
}

pub struct SelectionRuntime<A = WindowsSelectionAutomation> {
    pub(crate) controller: fb_ui::SelectionShortcutController<A, RuntimeTranslationDispatcher>,
}

impl<A: SelectionAutomation> SelectionRuntime<A> {
    pub fn new(automation: A) -> Self {
        Self {
            controller: fb_ui::SelectionShortcutController::new(
                SelectionTranslationCoordinator::new(automation, 500),
                RuntimeTranslationDispatcher::default(),
                SelectionLanguage::Chinese,
            ),
        }
    }

    /// Handle one shell event. Only the selection shortcut performs an automation query.
    pub fn handle_shortcut(
        &mut self,
        action: ShortcutAction,
        ticket: Ticket,
    ) -> Option<SelectionAction> {
        self.controller.on_shortcut(action, ticket)
    }

    pub fn complete(&mut self, ticket: Ticket, text: impl Into<String>) -> SelectionCompletion {
        self.controller.complete(ticket, text)
    }

    pub(crate) fn invalidate(&mut self, ticket: Ticket) {
        self.controller.coordinator_mut().invalidate(ticket);
    }

    pub(crate) fn invalidate_active(&mut self) {
        if let Some(ticket) = self.controller.coordinator().active_ticket() {
            self.controller.coordinator_mut().invalidate(ticket);
        }
    }

    pub fn pending_requests(&self) -> &[SelectionTranslationRequest] {
        self.controller.dispatcher().pending()
    }

    pub fn take_pending_requests(&mut self) -> Vec<SelectionTranslationRequest> {
        self.controller.dispatcher_mut().take_pending()
    }

    pub fn take_wire_requests(&mut self) -> Result<Vec<(Ticket, Vec<u8>)>, fb_wire::PayloadError> {
        self.controller.dispatcher_mut().take_wire_requests()
    }
}

pub struct RuntimeLanguageBridge {
    pub(crate) panel: Option<(Ticket, fb_ui::TranslationInput)>,
    pub(crate) client: Option<fb_language::client::Client>,
    pub(crate) resource_version: String,
    pub(crate) sequence: u64,
    #[cfg(test)]
    pub(crate) fixtures: VecDeque<(Ticket, Outcome)>,
}
pub(crate) fn route(ticket: Ticket) -> fb_language::OcrTicket {
    fb_language::OcrTicket::new(ticket.epoch, ticket.session, ticket.revision, ticket.job)
}
impl Default for RuntimeLanguageBridge {
    fn default() -> Self {
        Self {
            panel: None,
            client: fb_language::client::Client::installed().ok(),
            resource_version: fb_language::translation::HY_MT3_VERSION.to_owned(),
            sequence: 0,
            #[cfg(test)]
            fixtures: VecDeque::new(),
        }
    }
}
impl RuntimeLanguageBridge {
    pub(crate) fn cancel(&mut self, ticket: Ticket) {
        if let Some(client) = self.client.as_mut() {
            client.cancel(route(ticket));
        }
        #[cfg(test)]
        self.fixtures.retain(|(t, _)| *t != ticket);
    }
    pub(crate) fn submit_job(
        &mut self,
        job: Result<Job, fb_wire::PayloadError>,
    ) -> Result<(), LanguageTaskFailure> {
        self.client
            .as_mut()
            .ok_or(LanguageTaskFailure::ProcessUnavailable)?
            .submit(job.map_err(|_| LanguageTaskFailure::ProcessUnavailable)?)
            .map_err(|_| LanguageTaskFailure::ProcessUnavailable)
    }
    pub(crate) fn submit(
        &mut self,
        request: SelectionTranslationRequest,
    ) -> Result<(), LanguageTaskFailure> {
        let source = process_language(request.source);
        let target = process_language(request.target);
        #[cfg(test)]
        {
            use fb_language::{
                LanguageTaskProcess, LanguageTaskRequest, LanguageTicket,
                OfflineLanguageTaskProcess,
            };
            let t = request.ticket;
            let mut process =
                OfflineLanguageTaskProcess::with_resource_version(&self.resource_version);
            let ticket = LanguageTicket::new(
                t.epoch,
                t.session,
                t.revision,
                t.job,
                &self.resource_version,
            )
            .for_language(target, t.revision);
            process.submit(&LanguageTaskRequest::new(
                ticket,
                request.text,
                source,
                target,
            ))?;
            self.fixtures.push_back((
                t,
                Outcome::Translated(process.take_response().unwrap().text),
            ));
            Ok(())
        }
        #[cfg(not(test))]
        self.submit_job(Job::translate(
            route(request.ticket),
            source,
            target,
            &self.resource_version,
            &request.text,
        ))
    }
    pub fn set_resource_version(&mut self, version: impl Into<String>) {
        let version = version.into();
        if !version.trim().is_empty() && version != self.resource_version {
            *self = Self {
                resource_version: version,
                ..Self::default()
            };
        }
    }
    pub(crate) fn poll(&mut self) -> Option<(Ticket, Outcome)> {
        #[cfg(test)]
        if let Some(done) = self.fixtures.pop_front() {
            return Some(done);
        }
        let (t, outcome) = self.client.as_mut()?.poll()?;
        Some((Ticket::new(t.epoch, t.session, t.revision, t.job), outcome))
    }
}
pub(crate) fn process_language(language: SelectionLanguage) -> ProcessLanguage {
    match language {
        SelectionLanguage::Chinese => ProcessLanguage::Chinese,
        SelectionLanguage::English => ProcessLanguage::English,
        SelectionLanguage::Auto => ProcessLanguage::Auto,
    }
}
