//! Offline OCR coordination at the language-process boundary.
//!
//! The desktop process hands this crate an already redacted crop. The module owns a copy of
//! those pixels and never accepts a full desktop frame or an unmasked source image.

use std::collections::VecDeque;
use std::fmt;

use fb_wire::{
    MAX_OCR_DIMENSION, MessageType, PROTOCOL_VERSION, PayloadError, validate_payload_prefix,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CropError {
    InvalidDimensions,
    InvalidPixelBuffer,
    TooLarge,
}

/// Pixels that have already had every occlusion replaced by an opaque colour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskedCrop {
    width: u32,
    height: u32,
    rgba8: Vec<u8>,
}

impl MaskedCrop {
    pub fn new(width: u32, height: u32, rgba8: Vec<u8>) -> Result<Self, CropError> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(CropError::TooLarge)?;
        if !(1..=MAX_OCR_DIMENSION).contains(&width) || !(1..=MAX_OCR_DIMENSION).contains(&height) {
            return Err(CropError::InvalidDimensions);
        }
        if rgba8.len() != expected {
            return Err(CropError::InvalidPixelBuffer);
        }
        let mut payload = Vec::with_capacity(8 + rgba8.len());
        payload.extend_from_slice(&width.to_le_bytes());
        payload.extend_from_slice(&height.to_le_bytes());
        payload.extend_from_slice(&rgba8);
        validate_payload_prefix(MessageType::Ocr, &payload[..8], payload.len())
            .map_err(map_payload_error)?;
        Ok(Self {
            width,
            height,
            rgba8,
        })
    }

    pub const fn width(&self) -> u32 {
        self.width
    }
    pub const fn height(&self) -> u32 {
        self.height
    }
    pub fn rgba8(&self) -> &[u8] {
        &self.rgba8
    }
}

fn map_payload_error(error: PayloadError) -> CropError {
    match error {
        PayloadError::TooLarge => CropError::TooLarge,
        PayloadError::InvalidDimensions => CropError::InvalidDimensions,
        _ => CropError::InvalidPixelBuffer,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OcrTicket {
    pub epoch: u32,
    pub session: u64,
    pub revision: u64,
    pub job: u64,
}

impl OcrTicket {
    pub const fn new(epoch: u32, session: u64, revision: u64, job: u64) -> Self {
        Self {
            epoch,
            session,
            revision,
            job,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrRequest {
    pub crop: MaskedCrop,
    pub ticket: OcrTicket,
}

impl OcrRequest {
    pub const fn new(crop: MaskedCrop, ticket: OcrTicket) -> Self {
        Self { crop, ticket }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handshake {
    pub protocol_version: u16,
    pub epoch: u32,
    pub ocr_supported: bool,
}

impl Handshake {
    pub const fn new(protocol_version: u16, epoch: u32, ocr_supported: bool) -> Self {
        Self {
            protocol_version,
            epoch,
            ocr_supported,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceState {
    Ready,
    Missing,
    Corrupt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrFailure {
    ResourceMissing,
    ResourceCorrupt,
    ProcessUnavailable,
    UnsupportedProtocol,
    UnsupportedOcr,
    Busy,
    Timeout,
    Cancelled,
    Protocol,
}

impl fmt::Display for OcrFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ResourceMissing => "resource_missing",
            Self::ResourceCorrupt => "resource_corrupt",
            Self::ProcessUnavailable => "process_unavailable",
            Self::UnsupportedProtocol => "unsupported_protocol",
            Self::UnsupportedOcr => "unsupported_ocr",
            Self::Busy => "busy",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::Protocol => "protocol",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OcrOutcome {
    Text(String),
    Empty,
    Failed(OcrFailure),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrResponse {
    pub ticket: OcrTicket,
    pub outcome: OcrOutcome,
}

impl OcrResponse {
    pub fn text(ticket: OcrTicket, text: impl Into<String>) -> Self {
        Self {
            ticket,
            outcome: OcrOutcome::Text(text.into()),
        }
    }
    pub const fn failure(ticket: OcrTicket, error: OcrFailure) -> Self {
        Self {
            ticket,
            outcome: OcrOutcome::Failed(error),
        }
    }
}

/// A completion is intentionally separate from the process response. A stale response can
/// release its queue slot while remaining invisible to the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrCompletion {
    pub outcome: OcrOutcome,
    pub discarded: bool,
    keep_screenshot: bool,
}

impl OcrCompletion {
    pub const fn keep_screenshot(&self) -> bool {
        self.keep_screenshot
    }
}

pub trait OcrProcess {
    fn handshake(&mut self) -> Result<Handshake, OcrFailure>;
    fn submit(&mut self, request: &OcrRequest) -> Result<(), OcrFailure>;
    fn cancel(&mut self, ticket: OcrTicket) -> Result<(), OcrFailure>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: OcrFailure,
    pub ticket: OcrTicket,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ocr:{}:{}", self.code, self.ticket.job)
    }
}

pub struct OcrCoordinator<P> {
    process: P,
    resource: ResourceState,
    current: Option<OcrRequest>,
    queue: VecDeque<OcrRequest>,
    diagnostics: Vec<Diagnostic>,
    keep_screenshot: bool,
}

impl<P: OcrProcess> OcrCoordinator<P> {
    pub fn new(mut process: P, resource: ResourceState) -> Result<Self, OcrFailure> {
        let handshake = process.handshake()?;
        if handshake.protocol_version != PROTOCOL_VERSION {
            return Err(OcrFailure::UnsupportedProtocol);
        }
        if !handshake.ocr_supported {
            return Err(OcrFailure::UnsupportedOcr);
        }
        Ok(Self {
            process,
            resource,
            current: None,
            queue: VecDeque::new(),
            diagnostics: Vec::new(),
            keep_screenshot: true,
        })
    }

    pub fn submit(&mut self, request: OcrRequest) -> Result<(), OcrFailure> {
        match self.resource {
            ResourceState::Ready => {}
            ResourceState::Missing => {
                self.record(request.ticket, OcrFailure::ResourceMissing);
                self.keep_screenshot = true;
                return Err(OcrFailure::ResourceMissing);
            }
            ResourceState::Corrupt => {
                self.record(request.ticket, OcrFailure::ResourceCorrupt);
                self.keep_screenshot = true;
                return Err(OcrFailure::ResourceCorrupt);
            }
        }
        if self
            .current
            .as_ref()
            .is_some_and(|active| active.ticket == request.ticket)
            || self
                .queue
                .iter()
                .any(|queued| queued.ticket == request.ticket)
        {
            return Err(OcrFailure::Busy);
        }
        if self.in_flight() >= 2 {
            return Err(OcrFailure::Busy);
        }
        if self.current.is_none() {
            match self.process.submit(&request) {
                Ok(()) => self.current = Some(request),
                Err(error) => {
                    self.keep_screenshot = true;
                    self.record(request.ticket, error);
                    return Err(error);
                }
            }
        } else {
            self.queue.push_back(request);
        }
        Ok(())
    }

    pub fn complete(&mut self, response: OcrResponse) -> Result<OcrCompletion, OcrFailure> {
        let Some(active) = self.current.as_ref() else {
            self.record(response.ticket, OcrFailure::Cancelled);
            return Ok(OcrCompletion {
                outcome: OcrOutcome::Empty,
                discarded: true,
                keep_screenshot: true,
            });
        };
        if active.ticket != response.ticket {
            self.record(response.ticket, OcrFailure::Cancelled);
            return Ok(OcrCompletion {
                outcome: OcrOutcome::Empty,
                discarded: true,
                keep_screenshot: true,
            });
        }
        self.current = None;
        let outcome = match response.outcome {
            OcrOutcome::Text(text) if text.is_empty() => OcrOutcome::Empty,
            outcome => outcome,
        };
        if let OcrOutcome::Failed(error) = outcome {
            self.keep_screenshot = true;
            self.record(response.ticket, error);
        }
        self.dispatch_next();
        Ok(OcrCompletion {
            outcome,
            discarded: false,
            keep_screenshot: true,
        })
    }

    pub fn fail(&mut self, ticket: OcrTicket, failure: OcrFailure) -> Result<(), OcrFailure> {
        let Some(active) = self.current.as_ref() else {
            self.record(ticket, OcrFailure::Cancelled);
            return Ok(());
        };
        if active.ticket != ticket {
            self.record(ticket, OcrFailure::Cancelled);
            return Ok(());
        }
        let _ = self.process.cancel(ticket);
        self.current = None;
        self.record(ticket, failure);
        self.keep_screenshot = true;
        self.dispatch_next();
        Ok(())
    }

    pub fn cancel(&mut self, ticket: OcrTicket) -> Result<(), OcrFailure> {
        if self
            .current
            .as_ref()
            .is_some_and(|active| active.ticket == ticket)
        {
            self.process.cancel(ticket)?;
            self.current = None;
            self.record(ticket, OcrFailure::Cancelled);
            self.dispatch_next();
            return Ok(());
        }
        if let Some(index) = self.queue.iter().position(|queued| queued.ticket == ticket) {
            self.queue.remove(index);
            self.record(ticket, OcrFailure::Cancelled);
        }
        Ok(())
    }

    pub fn invalidate(&mut self, revision: u64) {
        if let Some(active) = self.current.as_ref() {
            if active.ticket.revision < revision {
                let ticket = active.ticket;
                let _ = self.process.cancel(ticket);
                self.current = None;
                self.record(ticket, OcrFailure::Cancelled);
            }
        }
        self.queue
            .retain(|request| request.ticket.revision >= revision);
        self.dispatch_next();
    }

    pub fn in_flight(&self) -> usize {
        usize::from(self.current.is_some()) + self.queue.len()
    }

    pub fn keep_screenshot(&self) -> bool {
        self.keep_screenshot
    }

    /// Translation stays unavailable when the packaged offline resource is absent or corrupt.
    pub const fn translation_available(&self) -> bool {
        matches!(self.resource, ResourceState::Ready)
    }
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    fn dispatch_next(&mut self) {
        if self.current.is_some() {
            return;
        }
        let Some(next) = self.queue.pop_front() else {
            return;
        };
        match self.process.submit(&next) {
            Ok(()) => self.current = Some(next),
            Err(error) => {
                self.keep_screenshot = true;
                self.record(next.ticket, error);
            }
        }
    }

    fn record(&mut self, ticket: OcrTicket, code: OcrFailure) {
        self.diagnostics.push(Diagnostic { code, ticket });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_uses_wire_dimensions_and_bytes() {
        assert!(MaskedCrop::new(1, 1, vec![0; 4]).is_ok());
        assert_eq!(
            MaskedCrop::new(1, 1, vec![0; 3]),
            Err(CropError::InvalidPixelBuffer)
        );
    }
}
