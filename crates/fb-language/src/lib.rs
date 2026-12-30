//! Offline OCR coordination at the language-process boundary.
//!
//! The desktop process hands this crate an already redacted crop. The module owns a copy of
//! those pixels and never accepts a full desktop frame or an unmasked source image.

use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Read, Write};

use fb_wire::{
    FrameError, FrameHeader, HEADER_LEN, HandshakePayload, MAX_OCR_DIMENSION, MAX_OCR_RGBA_BYTES,
    MAX_TEXT_PAYLOAD, MessageType, OcrLinePayload, PROTOCOL_VERSION, PayloadError,
    decode_translate_payload, encode_ocr_layout_result_payload, encode_translate_result_payload,
    validate_payload, validate_payload_length, validate_payload_prefix,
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
        if expected > MAX_OCR_RGBA_BYTES {
            return Err(CropError::TooLarge);
        }
        if !(1..=MAX_OCR_DIMENSION).contains(&width) || !(1..=MAX_OCR_DIMENSION).contains(&height) {
            return Err(CropError::InvalidDimensions);
        }
        if rgba8.len() != expected {
            return Err(CropError::InvalidPixelBuffer);
        }
        let mut prefix = [0; 8];
        prefix[..4].copy_from_slice(&width.to_le_bytes());
        prefix[4..].copy_from_slice(&height.to_le_bytes());
        validate_payload_prefix(MessageType::Ocr, &prefix, 8 + rgba8.len())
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
    EpochMismatch,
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
            Self::EpochMismatch => "epoch_mismatch",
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
    process_epoch: u32,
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
            process_epoch: handshake.epoch,
            resource,
            current: None,
            queue: VecDeque::new(),
            diagnostics: Vec::new(),
            keep_screenshot: true,
        })
    }

    pub fn submit(&mut self, request: OcrRequest) -> Result<(), OcrFailure> {
        if request.ticket.epoch != self.process_epoch {
            self.keep_screenshot = true;
            self.record(request.ticket, OcrFailure::EpochMismatch);
            return Err(OcrFailure::EpochMismatch);
        }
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
        if let Some(active) = self.current.as_ref()
            && active.ticket.revision < revision
        {
            let ticket = active.ticket;
            let _ = self.process.cancel(ticket);
            self.current = None;
            self.record(ticket, OcrFailure::Cancelled);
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

/// Minimal recognizer seam used by the process boundary. Production builds can replace this
/// implementation with a packaged offline model without changing the binary protocol.
pub mod client;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrLine {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub text: String,
}

pub trait Recognizer {
    fn available(&self) -> bool {
        true
    }
    fn recognize(&mut self, crop: &MaskedCrop) -> Result<String, OcrFailure>;
    fn recognize_lines(&mut self, crop: &MaskedCrop) -> Result<Vec<OcrLine>, OcrFailure> {
        let text = self.recognize(crop)?;
        if text.is_empty() {
            Ok(Vec::new())
        } else {
            Ok(vec![OcrLine {
                x: 0,
                y: 0,
                width: crop.width(),
                height: crop.height(),
                text,
            }])
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DeterministicRecognizer;

impl Recognizer for DeterministicRecognizer {
    fn recognize(&mut self, crop: &MaskedCrop) -> Result<String, OcrFailure> {
        if crop.rgba8().iter().all(|byte| *byte == 0) {
            Ok(String::new())
        } else {
            Ok(format!("offline-ocr-{}x{}", crop.width(), crop.height()))
        }
    }
}

#[derive(Debug)]
pub enum ProcessError {
    Io(io::Error),
    Frame(FrameError),
    Payload(PayloadError),
    Protocol(&'static str),
}

impl fmt::Display for ProcessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "io:{error}"),
            Self::Frame(error) => write!(f, "frame:{error:?}"),
            Self::Payload(error) => write!(f, "payload:{error:?}"),
            Self::Protocol(error) => f.write_str(error),
        }
    }
}

impl std::error::Error for ProcessError {}

impl From<io::Error> for ProcessError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<FrameError> for ProcessError {
    fn from(error: FrameError) -> Self {
        Self::Frame(error)
    }
}

impl From<PayloadError> for ProcessError {
    fn from(error: PayloadError) -> Self {
        Self::Payload(error)
    }
}

struct WireFrame {
    header: FrameHeader,
    payload: Vec<u8>,
}

fn read_frame<R: Read>(
    reader: &mut R,
    expected: Option<u32>,
    reply: bool,
) -> Result<Option<WireFrame>, ProcessError> {
    let Some(header) = read_header(reader, expected, reply)? else {
        return Ok(None);
    };
    let payload = read_control_payload(reader, &header)?;
    Ok(Some(WireFrame { header, payload }))
}

fn read_header<R: Read>(
    reader: &mut R,
    expected: Option<u32>,
    reply: bool,
) -> Result<Option<FrameHeader>, ProcessError> {
    let mut encoded = [0u8; HEADER_LEN];
    let mut first = [0u8; 1];
    if reader.read(&mut first)? == 0 {
        return Ok(None);
    }
    encoded[0] = first[0];
    reader.read_exact(&mut encoded[1..])?;
    let declared = u32::from_le_bytes(encoded[8..12].try_into().expect("header length checked"));
    let payload_len =
        usize::try_from(declared).map_err(|_| ProcessError::Payload(PayloadError::TooLarge))?;
    let header = FrameHeader::decode(&encoded, payload_len)?;
    validate_payload_length(header.message_type, payload_len)?;

    if expected.is_some_and(|epoch| header.epoch != epoch) {
        return Err(ProcessError::Protocol("wrong_epoch"));
    }
    let allowed = if reply {
        matches!(
            header.message_type,
            MessageType::Handshake
                | MessageType::Result
                | MessageType::Error
                | MessageType::CancelAck
        )
    } else if expected.is_none() {
        header.message_type == MessageType::Handshake
    } else {
        matches!(
            header.message_type,
            MessageType::Ocr
                | MessageType::OcrLayout
                | MessageType::Translate
                | MessageType::Cancel
        )
    };
    if !allowed {
        return Err(ProcessError::Protocol("unexpected_message"));
    }
    Ok(Some(header))
}

// Handshake, replies and non-image commands have bounded control payloads.
fn read_control_payload(
    reader: &mut impl Read,
    header: &FrameHeader,
) -> Result<Vec<u8>, ProcessError> {
    if matches!(
        header.message_type,
        MessageType::Ocr | MessageType::OcrLayout
    ) {
        return Err(ProcessError::Protocol("unexpected_image"));
    }
    let mut payload = vec![0; header.payload_len as usize];
    reader.read_exact(&mut payload)?;
    validate_payload(header.message_type, &payload)?;
    Ok(payload)
}

fn read_crop(reader: &mut impl Read, payload_len: usize) -> Result<MaskedCrop, ProcessError> {
    let mut prefix = [0; 8];
    if payload_len < prefix.len() {
        return Err(ProcessError::Payload(PayloadError::TooShort));
    }
    reader.read_exact(&mut prefix)?;
    // Validate before allocating. Read directly into the crop's final storage.
    validate_payload_prefix(MessageType::Ocr, &prefix, payload_len)?;
    let width = u32::from_le_bytes(prefix[..4].try_into().unwrap());
    let height = u32::from_le_bytes(prefix[4..].try_into().unwrap());
    let mut rgba8 = vec![0; payload_len - prefix.len()];
    reader.read_exact(&mut rgba8)?;
    Ok(MaskedCrop {
        width,
        height,
        rgba8,
    })
}

fn write_frame<W: Write>(
    writer: &mut W,
    message_type: MessageType,
    epoch: u32,
    session: u64,
    revision: u64,
    job: u64,
    payload: &[u8],
) -> Result<(), ProcessError> {
    validate_payload(message_type, payload)?;
    let payload_len =
        u32::try_from(payload.len()).map_err(|_| ProcessError::Payload(PayloadError::TooLarge))?;
    let header = FrameHeader::routed(message_type, 0, payload_len, epoch, session, revision, job)?;
    writer.write_all(&header.encode())?;
    writer.write_all(payload)?;
    writer.flush()?;
    Ok(())
}

fn write_error<W: Write>(
    writer: &mut W,
    header: &FrameHeader,
    code: u16,
) -> Result<(), ProcessError> {
    write_frame(
        writer,
        MessageType::Error,
        header.epoch,
        header.session,
        header.revision,
        header.job,
        &code.to_le_bytes(),
    )
}

/// Run an OCR-only worker without an installed translation engine.
pub fn run_language_process<R: Read, W: Write, G: Recognizer>(
    reader: R,
    writer: W,
    recognizer: G,
) -> Result<(), ProcessError> {
    run_language_process_with_service(
        reader,
        writer,
        recognizer,
        None::<TranslationService<DeterministicTranslator>>,
    )
}

/// Run the process with an explicit offline translation service. Supplying `None` preserves OCR
/// and screenshot processing while accurately disabling translation in the handshake.
pub fn run_language_process_with_service<R: Read, W: Write, G: Recognizer, T: Translator>(
    mut reader: R,
    mut writer: W,
    mut recognizer: G,
    mut translation_service: Option<TranslationService<T>>,
) -> Result<(), ProcessError> {
    let Some(handshake_frame) = read_frame(&mut reader, None, false)? else {
        return Ok(());
    };
    if handshake_frame.header.message_type != MessageType::Handshake {
        return Err(ProcessError::Protocol("handshake_required"));
    }
    let handshake = HandshakePayload::decode(&handshake_frame.payload)?;
    if handshake.protocol_version != PROTOCOL_VERSION {
        return Err(ProcessError::Protocol("unsupported_protocol"));
    }
    if !handshake.supports_ocr {
        return Err(ProcessError::Protocol("ocr_not_supported"));
    }
    let epoch = handshake.epoch;
    let h = handshake_frame.header;
    if h.epoch != epoch || (h.session, h.revision, h.job) != (0, 0, 0) {
        return Err(ProcessError::Protocol("invalid_handshake_route"));
    }
    let (translation_supported_chinese, translation_supported_english) = translation_service
        .as_ref()
        .map(|service| {
            (
                service.direction_available(Language::Chinese),
                service.direction_available(Language::English),
            )
        })
        .unwrap_or((false, false));
    let response = HandshakePayload::with_translation_directions(
        PROTOCOL_VERSION,
        epoch,
        recognizer.available(),
        translation_supported_chinese,
        translation_supported_english,
    )
    .encode();
    write_frame(
        &mut writer,
        MessageType::Handshake,
        epoch,
        0,
        0,
        0,
        &response,
    )?;

    while let Some(header) = read_header(&mut reader, Some(epoch), false)? {
        match header.message_type {
            MessageType::Ocr => {
                let crop = read_crop(&mut reader, header.payload_len as usize)?;
                match recognizer.recognize(&crop) {
                    Ok(text) if text.len() <= MAX_TEXT_PAYLOAD => write_frame(
                        &mut writer,
                        MessageType::Result,
                        header.epoch,
                        header.session,
                        header.revision,
                        header.job,
                        text.as_bytes(),
                    )?,
                    Ok(_) => write_error(&mut writer, &header, 3)?,
                    Err(_) => write_error(&mut writer, &header, 1)?,
                }
            }
            MessageType::OcrLayout => {
                let crop = read_crop(&mut reader, header.payload_len as usize)?;
                match recognizer.recognize_lines(&crop) {
                    Ok(lines) => {
                        let wire_lines: Vec<OcrLinePayload<'_>> = lines
                            .iter()
                            .map(|line| OcrLinePayload {
                                x: line.x,
                                y: line.y,
                                width: line.width,
                                height: line.height,
                                text: &line.text,
                            })
                            .collect();
                        match encode_ocr_layout_result_payload(&wire_lines) {
                            Ok(payload) => write_frame(
                                &mut writer,
                                MessageType::Result,
                                header.epoch,
                                header.session,
                                header.revision,
                                header.job,
                                &payload,
                            )?,
                            Err(_) => write_error(&mut writer, &header, 3)?,
                        }
                    }
                    Err(_) => write_error(&mut writer, &header, 1)?,
                }
            }
            MessageType::Translate => {
                let bytes = read_control_payload(&mut reader, &header)?;
                let payload = decode_translate_payload(&bytes)?;
                let source = match payload.source {
                    0 => Language::Auto,
                    1 => Language::Chinese,
                    2 => Language::English,
                    _ => return Err(ProcessError::Protocol("invalid_source_language")),
                };
                let target = match payload.target {
                    1 => Language::Chinese,
                    2 => Language::English,
                    _ => return Err(ProcessError::Protocol("invalid_target_language")),
                };
                let Some(service) = translation_service.as_mut() else {
                    write_error(&mut writer, &header, 4)?;
                    continue;
                };
                let request = TranslationRequest::new(
                    header.epoch,
                    header.session,
                    header.revision,
                    header.job,
                    source,
                    target,
                    payload.input_version,
                    payload.text,
                );
                let request = match payload.resource_version {
                    Some(version) => request.with_resource_version(version),
                    None => request,
                };
                match service.translate(request.clone()) {
                    Ok(response) if service.validate_response(&request, &response).is_ok() => {
                        let result = encode_translate_result_payload(
                            response.target.wire_code(),
                            response.input_version,
                            &response.resource_version,
                            &response.text,
                        )?;
                        if result.len() <= MAX_TEXT_PAYLOAD {
                            write_frame(
                                &mut writer,
                                MessageType::Result,
                                header.epoch,
                                header.session,
                                header.revision,
                                header.job,
                                &result,
                            )?;
                        } else {
                            write_error(&mut writer, &header, 3)?;
                        }
                    }
                    Ok(_) => write_error(&mut writer, &header, 5)?,
                    Err(error) => {
                        let code = match error {
                            TranslationFailure::ResourceMissing
                            | TranslationFailure::ResourceCorrupt => 1,
                            TranslationFailure::InputVersionMismatch
                            | TranslationFailure::TargetLanguageMismatch
                            | TranslationFailure::ResourceVersionMismatch => 5,
                            _ => 4,
                        };
                        write_error(&mut writer, &header, code)?;
                    }
                }
            }
            MessageType::Cancel => {
                read_control_payload(&mut reader, &header)?;
                write_frame(
                    &mut writer,
                    MessageType::CancelAck,
                    epoch,
                    header.session,
                    header.revision,
                    header.job,
                    &[],
                )?
            }
            _ => return Err(ProcessError::Protocol("unsupported_message")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn crop_reads_exactly_one_body_and_rejects_bad_lengths_before_pixels() {
        let data = [1, 0, 0, 0, 1, 0, 0, 0, 11, 22, 33, 255, 99];
        let mut reader = Cursor::new(data);
        let crop = read_crop(&mut reader, 12).unwrap();
        assert_eq!(crop, MaskedCrop::new(1, 1, vec![11, 22, 33, 255]).unwrap());
        assert_eq!(reader.position(), 12);
        reader.set_position(0);
        assert!(matches!(
            read_crop(&mut reader, 13),
            Err(ProcessError::Payload(PayloadError::LengthMismatch))
        ));
        assert_eq!(reader.position(), 8);
        assert!(matches!(
            read_crop(&mut &data[..11], 12),
            Err(ProcessError::Io(_))
        ));
    }

    #[test]
    fn crop_uses_wire_dimensions_and_bytes() {
        assert!(MaskedCrop::new(1, 1, vec![0; 4]).is_ok());
        assert_eq!(
            MaskedCrop::new(1, 1, vec![0; 3]),
            Err(CropError::InvalidPixelBuffer)
        );
    }

    #[test]
    fn process_does_not_advertise_translation_without_resources() {
        let handshake = HandshakePayload::new(PROTOCOL_VERSION, 9, true, true).encode();
        let header = FrameHeader::routed(
            MessageType::Handshake,
            0,
            handshake.len() as u32,
            9,
            0,
            0,
            0,
        )
        .unwrap();
        let mut input = header.encode().to_vec();
        input.extend_from_slice(&handshake);
        let manifest = |direction| {
            ResourceManifest::new(
                direction,
                "model",
                "1",
                "vocab",
                "MIT",
                "sha",
                1,
                PROTOCOL_VERSION,
            )
        };
        let service = TranslationService::new(
            DeterministicTranslator,
            ResourceState::Missing,
            manifest(Language::Chinese),
            manifest(Language::English),
        )
        .unwrap();
        let mut output = Vec::new();
        run_language_process_with_service(
            Cursor::new(input),
            &mut output,
            DeterministicRecognizer,
            Some(service),
        )
        .unwrap();
        let response = HandshakePayload::decode(&output[HEADER_LEN..]).unwrap();
        assert!(!response.supports_translation);
    }
}

pub mod translation;

pub use translation::{
    DeterministicTranslator, Language, QualityCase, QualityReport, ResourceManifest,
    TranslationFailure, TranslationRequest, TranslationResponse, TranslationService,
    TranslationTicket, Translator, detect_language, evaluate_quality, evaluate_translator_quality,
    fixed_quality_cases,
};

mod task;

pub use task::{
    CancelDisposition, FocusPolicy, LanguageTaskCoordinator, LanguageTaskFailure,
    LanguageTaskProcess, LanguageTaskRequest, LanguageTaskResponse, LanguageTaskResult,
    LanguageTicket, OfflineLanguageTaskProcess, ProcessRestart, ResultTrayEntry, TaskEvent,
    TaskStage,
};
