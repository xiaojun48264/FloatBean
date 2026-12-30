//! Explicit little-endian framing for the desktop and language processes.

pub const PROTOCOL_VERSION: u16 = 1;
pub const HEADER_LEN: usize = 40;
pub const MAGIC: [u8; 4] = *b"FBL1";
pub const MAX_HANDSHAKE_PAYLOAD: usize = 4 * 1024;
pub const MAX_OCR_DIMENSION: u32 = 8192;
pub const MAX_OCR_RGBA_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_TEXT_PAYLOAD: usize = 256 * 1024;
pub const MAX_OCR_LAYOUT_LINES: usize = 4096;
const TRANSLATE_REQUEST_TAG: u8 = 0xf1;
const TRANSLATE_RESULT_TAG: u8 = 0xf2;
const OCR_LAYOUT_RESULT_TAG: u8 = 0xf3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MessageType {
    Handshake = 1,
    Ocr = 2,
    Translate = 3,
    Cancel = 4,
    Result = 5,
    Error = 6,
    CancelAck = 7,
    OcrLayout = 8,
}

impl MessageType {
    const fn from_u8(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::Handshake),
            2 => Some(Self::Ocr),
            3 => Some(Self::Translate),
            4 => Some(Self::Cancel),
            5 => Some(Self::Result),
            6 => Some(Self::Error),
            7 => Some(Self::CancelAck),
            8 => Some(Self::OcrLayout),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    pub version: u16,
    pub message_type: MessageType,
    pub flags: u8,
    pub payload_len: u32,
    pub epoch: u32,
    pub session: u64,
    pub revision: u64,
    pub job: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    TooShort,
    BadMagic,
    WrongVersion,
    UnknownType,
    ReservedFlags,
    LengthMismatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PayloadError {
    TooShort,
    TooLarge,
    InvalidDimensions,
    LengthMismatch,
    InvalidUtf8,
    InvalidLanguage,
    Empty,
}

/// Validate a payload length before allocating its body.
///
/// OCR dimensions are validated by [`validate_payload_prefix`] after reading
/// the fixed eight-byte prefix into a stack buffer.
pub const fn validate_payload_length(
    message_type: MessageType,
    payload_len: usize,
) -> Result<(), PayloadError> {
    let max = match message_type {
        MessageType::Handshake => HandshakePayload::LEN,
        MessageType::Ocr | MessageType::OcrLayout => 8 + MAX_OCR_RGBA_BYTES,
        MessageType::Translate | MessageType::Result => MAX_TEXT_PAYLOAD,
        MessageType::Cancel | MessageType::CancelAck => 0,
        MessageType::Error => 2,
    };
    if matches!(message_type, MessageType::Handshake) && payload_len != max {
        return Err(PayloadError::LengthMismatch);
    }
    if payload_len > max {
        if matches!(
            message_type,
            MessageType::Cancel | MessageType::CancelAck | MessageType::Error
        ) {
            return Err(PayloadError::LengthMismatch);
        }
        return Err(PayloadError::TooLarge);
    }
    Ok(())
}

/// Validate the fixed prefix and total length before allocating an OCR body.
pub fn validate_payload_prefix(
    message_type: MessageType,
    prefix: &[u8],
    payload_len: usize,
) -> Result<(), PayloadError> {
    validate_payload_length(message_type, payload_len)?;
    if !matches!(message_type, MessageType::Ocr | MessageType::OcrLayout) {
        return Ok(());
    }
    if prefix.len() < 8 {
        return Err(PayloadError::TooShort);
    }
    let width = u32::from_le_bytes(prefix[0..4].try_into().expect("prefix length checked"));
    let height = u32::from_le_bytes(prefix[4..8].try_into().expect("prefix length checked"));
    if !(1..=MAX_OCR_DIMENSION).contains(&width) || !(1..=MAX_OCR_DIMENSION).contains(&height) {
        return Err(PayloadError::InvalidDimensions);
    }
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(PayloadError::InvalidDimensions)?;
    let rgba_bytes = pixels
        .checked_mul(4)
        .ok_or(PayloadError::InvalidDimensions)?;
    if rgba_bytes > MAX_OCR_RGBA_BYTES {
        return Err(PayloadError::TooLarge);
    }
    let expected = 8usize
        .checked_add(rgba_bytes)
        .ok_or(PayloadError::InvalidDimensions)?;
    if payload_len != expected {
        return Err(PayloadError::LengthMismatch);
    }
    Ok(())
}

/// Borrowed view of a validated OCR payload. The first eight bytes contain little-endian
/// width and height, followed by tightly packed RGBA8 pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OcrPayload<'a> {
    pub width: u32,
    pub height: u32,
    pub rgba8: &'a [u8],
}

pub fn encode_ocr_payload(width: u32, height: u32, rgba8: &[u8]) -> Result<Vec<u8>, PayloadError> {
    if !(1..=MAX_OCR_DIMENSION).contains(&width) || !(1..=MAX_OCR_DIMENSION).contains(&height) {
        return Err(PayloadError::InvalidDimensions);
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(PayloadError::InvalidDimensions)?;
    if expected > MAX_OCR_RGBA_BYTES {
        return Err(PayloadError::TooLarge);
    }
    if rgba8.len() != expected {
        return Err(PayloadError::LengthMismatch);
    }
    let mut payload = Vec::with_capacity(8 + rgba8.len());
    payload.extend_from_slice(&width.to_le_bytes());
    payload.extend_from_slice(&height.to_le_bytes());
    payload.extend_from_slice(rgba8);
    validate_payload(MessageType::Ocr, &payload)?;
    Ok(payload)
}

pub fn decode_ocr_payload(payload: &[u8]) -> Result<OcrPayload<'_>, PayloadError> {
    validate_payload(MessageType::Ocr, payload)?;
    let width = u32::from_le_bytes(payload[0..4].try_into().expect("validated prefix"));
    let height = u32::from_le_bytes(payload[4..8].try_into().expect("validated prefix"));
    Ok(OcrPayload {
        width,
        height,
        rgba8: &payload[8..],
    })
}

/// Compact handshake body used by both process ends. Bit 0 advertises OCR support and bit 1
/// advertises translation support. Unknown bits are rejected by the decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HandshakePayload {
    pub protocol_version: u16,
    pub epoch: u32,
    pub supports_ocr: bool,
    pub supports_translation: bool,
    translation_directions: u8,
}

impl HandshakePayload {
    pub const LEN: usize = 7;

    pub const fn new(
        protocol_version: u16,
        epoch: u32,
        supports_ocr: bool,
        supports_translation: bool,
    ) -> Self {
        Self {
            protocol_version,
            epoch,
            supports_ocr,
            supports_translation,
            translation_directions: if supports_translation { 0b11 } else { 0 },
        }
    }

    pub const fn with_translation_directions(
        protocol_version: u16,
        epoch: u32,
        supports_ocr: bool,
        chinese: bool,
        english: bool,
    ) -> Self {
        let directions = (if chinese { 1 } else { 0 }) | (if english { 2 } else { 0 });
        Self {
            protocol_version,
            epoch,
            supports_ocr,
            supports_translation: directions != 0,
            translation_directions: directions,
        }
    }

    pub const fn supports_translation_direction(self, language: u8) -> bool {
        match language {
            1 => self.translation_directions & 1 != 0,
            2 => self.translation_directions & 2 != 0,
            _ => false,
        }
    }

    pub fn encode(self) -> [u8; Self::LEN] {
        let mut bytes = [0u8; Self::LEN];
        bytes[0..2].copy_from_slice(&self.protocol_version.to_le_bytes());
        bytes[2..6].copy_from_slice(&self.epoch.to_le_bytes());
        bytes[6] = u8::from(self.supports_ocr)
            | (u8::from(self.supports_translation) << 1)
            | (self.translation_directions << 2);
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, PayloadError> {
        if bytes.len() < Self::LEN {
            return Err(PayloadError::TooShort);
        }
        if bytes.len() != Self::LEN {
            return Err(PayloadError::LengthMismatch);
        }
        let flags = bytes[6];
        if flags & !0b1111 != 0 {
            return Err(PayloadError::InvalidLanguage);
        }
        let directions = (flags >> 2) & 0b11;
        let directions = if directions == 0 && flags & 2 != 0 {
            0b11
        } else {
            directions
        };
        Ok(Self {
            protocol_version: u16::from_le_bytes([bytes[0], bytes[1]]),
            epoch: u32::from_le_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]),
            supports_ocr: flags & 1 != 0,
            supports_translation: flags & 2 != 0 || directions != 0,
            translation_directions: directions,
        })
    }
}
/// Validate a complete message-specific body without allocating any data.
pub fn validate_payload(message_type: MessageType, payload: &[u8]) -> Result<(), PayloadError> {
    validate_payload_prefix(message_type, payload, payload.len())?;
    match message_type {
        MessageType::Handshake => Ok(()),
        MessageType::Ocr | MessageType::OcrLayout => Ok(()),
        MessageType::Translate => {
            if payload.len() < 3 {
                return Err(PayloadError::TooShort);
            }
            if payload[0] > 2 || !(1..=2).contains(&payload[1]) {
                return Err(PayloadError::InvalidLanguage);
            }
            if payload[2] == TRANSLATE_REQUEST_TAG {
                return validate_translate_request_payload(payload);
            }
            let text = &payload[2..];
            if text.is_empty() {
                return Err(PayloadError::Empty);
            }
            std::str::from_utf8(text).map_err(|_| PayloadError::InvalidUtf8)?;
            Ok(())
        }
        MessageType::Result => match payload.first().copied() {
            Some(TRANSLATE_RESULT_TAG) => validate_translate_result_payload(payload),
            Some(OCR_LAYOUT_RESULT_TAG) => validate_ocr_layout_result_payload(payload),
            _ => {
                std::str::from_utf8(payload).map_err(|_| PayloadError::InvalidUtf8)?;
                Ok(())
            }
        },
        MessageType::Cancel | MessageType::CancelAck => {
            if payload.is_empty() {
                Ok(())
            } else {
                Err(PayloadError::LengthMismatch)
            }
        }
        MessageType::Error => {
            if payload.len() == 2 {
                Ok(())
            } else {
                Err(PayloadError::LengthMismatch)
            }
        }
    }
}

/// Borrowed view of a validated translation payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TranslatePayload<'a> {
    pub source: u8,
    pub target: u8,
    pub input_version: u64,
    pub resource_version: Option<&'a str>,
    pub text: &'a str,
}

pub fn encode_translate_payload(
    source: u8,
    target: u8,
    text: &str,
) -> Result<Vec<u8>, PayloadError> {
    if source > 2 || !(1..=2).contains(&target) {
        return Err(PayloadError::InvalidLanguage);
    }
    if text.is_empty() {
        return Err(PayloadError::Empty);
    }
    if text.len() > MAX_TEXT_PAYLOAD.saturating_sub(2) {
        return Err(PayloadError::TooLarge);
    }
    let mut payload = Vec::with_capacity(2 + text.len());
    payload.push(source);
    payload.push(target);
    payload.extend_from_slice(text.as_bytes());
    validate_payload(MessageType::Translate, &payload)?;
    Ok(payload)
}

pub fn encode_translate_request_payload(
    source: u8,
    target: u8,
    input_version: u64,
    resource_version: Option<&str>,
    text: &str,
) -> Result<Vec<u8>, PayloadError> {
    if source > 2 || !(1..=2).contains(&target) {
        return Err(PayloadError::InvalidLanguage);
    }
    if text.is_empty() {
        return Err(PayloadError::Empty);
    }
    let version = resource_version.unwrap_or("");
    let version_len = u16::try_from(version.len()).map_err(|_| PayloadError::TooLarge)?;
    let mut payload = Vec::with_capacity(13 + version.len() + text.len());
    payload.extend_from_slice(&[source, target, TRANSLATE_REQUEST_TAG]);
    payload.extend_from_slice(&input_version.to_le_bytes());
    payload.extend_from_slice(&version_len.to_le_bytes());
    payload.extend_from_slice(version.as_bytes());
    payload.extend_from_slice(text.as_bytes());
    validate_payload(MessageType::Translate, &payload)?;
    Ok(payload)
}

pub fn decode_translate_payload(payload: &[u8]) -> Result<TranslatePayload<'_>, PayloadError> {
    validate_payload(MessageType::Translate, payload)?;
    if payload[2] == TRANSLATE_REQUEST_TAG {
        let version_len = u16::from_le_bytes([payload[11], payload[12]]) as usize;
        let version_start = 13;
        let text_start = version_start + version_len;
        return Ok(TranslatePayload {
            source: payload[0],
            target: payload[1],
            input_version: u64::from_le_bytes(
                payload[3..11].try_into().expect("validated request"),
            ),
            resource_version: if version_len == 0 {
                None
            } else {
                Some(
                    std::str::from_utf8(&payload[version_start..text_start])
                        .map_err(|_| PayloadError::InvalidUtf8)?,
                )
            },
            text: std::str::from_utf8(&payload[text_start..])
                .map_err(|_| PayloadError::InvalidUtf8)?,
        });
    }
    Ok(TranslatePayload {
        source: payload[0],
        target: payload[1],
        input_version: 0,
        resource_version: None,
        text: std::str::from_utf8(&payload[2..]).map_err(|_| PayloadError::InvalidUtf8)?,
    })
}

fn validate_translate_request_payload(payload: &[u8]) -> Result<(), PayloadError> {
    if payload.len() < 13 {
        return Err(PayloadError::TooShort);
    }
    let version_len = u16::from_le_bytes([payload[11], payload[12]]) as usize;
    let text_start = 13usize
        .checked_add(version_len)
        .ok_or(PayloadError::TooLarge)?;
    if text_start >= payload.len() {
        return Err(PayloadError::Empty);
    }
    std::str::from_utf8(&payload[13..text_start]).map_err(|_| PayloadError::InvalidUtf8)?;
    std::str::from_utf8(&payload[text_start..]).map_err(|_| PayloadError::InvalidUtf8)?;
    Ok(())
}

fn validate_translate_result_payload(payload: &[u8]) -> Result<(), PayloadError> {
    if payload.len() < 13 || payload[0] != TRANSLATE_RESULT_TAG {
        return Err(PayloadError::TooShort);
    }
    if !(1..=2).contains(&payload[1]) {
        return Err(PayloadError::InvalidLanguage);
    }
    let version_len = u16::from_le_bytes([payload[10], payload[11]]) as usize;
    let text_start = 12usize
        .checked_add(version_len)
        .ok_or(PayloadError::TooLarge)?;
    if text_start >= payload.len() {
        return Err(PayloadError::Empty);
    }
    std::str::from_utf8(&payload[12..text_start]).map_err(|_| PayloadError::InvalidUtf8)?;
    std::str::from_utf8(&payload[text_start..]).map_err(|_| PayloadError::InvalidUtf8)?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TranslateResultPayload<'a> {
    pub target: u8,
    pub input_version: u64,
    pub resource_version: &'a str,
    pub text: &'a str,
}

pub fn encode_translate_result_payload(
    target: u8,
    input_version: u64,
    resource_version: &str,
    text: &str,
) -> Result<Vec<u8>, PayloadError> {
    if !(1..=2).contains(&target) {
        return Err(PayloadError::InvalidLanguage);
    }
    if resource_version.is_empty() || text.is_empty() {
        return Err(PayloadError::Empty);
    }
    let version_len = u16::try_from(resource_version.len()).map_err(|_| PayloadError::TooLarge)?;
    let mut payload = Vec::with_capacity(12 + resource_version.len() + text.len());
    payload.extend_from_slice(&[TRANSLATE_RESULT_TAG, target]);
    payload.extend_from_slice(&input_version.to_le_bytes());
    payload.extend_from_slice(&version_len.to_le_bytes());
    payload.extend_from_slice(resource_version.as_bytes());
    payload.extend_from_slice(text.as_bytes());
    validate_payload(MessageType::Result, &payload)?;
    Ok(payload)
}

pub fn decode_translate_result_payload(
    payload: &[u8],
) -> Result<TranslateResultPayload<'_>, PayloadError> {
    validate_payload(MessageType::Result, payload)?;
    if payload.len() < 13 || payload[0] != TRANSLATE_RESULT_TAG {
        return Err(PayloadError::TooShort);
    }
    if !(1..=2).contains(&payload[1]) {
        return Err(PayloadError::InvalidLanguage);
    }
    let version_len = u16::from_le_bytes([payload[10], payload[11]]) as usize;
    let version_start = 12;
    let text_start = version_start + version_len;
    if text_start >= payload.len() {
        return Err(PayloadError::Empty);
    }
    Ok(TranslateResultPayload {
        target: payload[1],
        input_version: u64::from_le_bytes(payload[2..10].try_into().expect("validated result")),
        resource_version: std::str::from_utf8(&payload[version_start..text_start])
            .map_err(|_| PayloadError::InvalidUtf8)?,
        text: std::str::from_utf8(&payload[text_start..]).map_err(|_| PayloadError::InvalidUtf8)?,
    })
}

/// Borrowed view of one OCR line with its crop-relative physical bounding box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OcrLinePayload<'a> {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub text: &'a str,
}

fn validate_ocr_layout_result_payload(payload: &[u8]) -> Result<(), PayloadError> {
    if payload.len() < 5 || payload[0] != OCR_LAYOUT_RESULT_TAG {
        return Err(PayloadError::TooShort);
    }
    let count = u32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]) as usize;
    if count > MAX_OCR_LAYOUT_LINES {
        return Err(PayloadError::TooLarge);
    }
    let mut offset = 5usize;
    for _ in 0..count {
        let header_end = offset.checked_add(20).ok_or(PayloadError::TooLarge)?;
        if header_end > payload.len() {
            return Err(PayloadError::TooShort);
        }
        let text_len = u32::from_le_bytes(
            payload[offset + 16..header_end]
                .try_into()
                .expect("validated line header"),
        ) as usize;
        let text_end = header_end
            .checked_add(text_len)
            .ok_or(PayloadError::TooLarge)?;
        if text_end > payload.len() {
            return Err(PayloadError::TooShort);
        }
        std::str::from_utf8(&payload[header_end..text_end])
            .map_err(|_| PayloadError::InvalidUtf8)?;
        offset = text_end;
    }
    if offset != payload.len() {
        return Err(PayloadError::LengthMismatch);
    }
    Ok(())
}

pub fn encode_ocr_layout_result_payload(
    lines: &[OcrLinePayload<'_>],
) -> Result<Vec<u8>, PayloadError> {
    if lines.len() > MAX_OCR_LAYOUT_LINES {
        return Err(PayloadError::TooLarge);
    }
    let mut total = 5usize;
    for line in lines {
        total = total
            .checked_add(20)
            .and_then(|n| n.checked_add(line.text.len()))
            .ok_or(PayloadError::TooLarge)?;
    }
    if total > MAX_TEXT_PAYLOAD {
        return Err(PayloadError::TooLarge);
    }
    let mut payload = Vec::with_capacity(total);
    payload.push(OCR_LAYOUT_RESULT_TAG);
    payload.extend_from_slice(&(lines.len() as u32).to_le_bytes());
    for line in lines {
        payload.extend_from_slice(&line.x.to_le_bytes());
        payload.extend_from_slice(&line.y.to_le_bytes());
        payload.extend_from_slice(&line.width.to_le_bytes());
        payload.extend_from_slice(&line.height.to_le_bytes());
        payload.extend_from_slice(&(line.text.len() as u32).to_le_bytes());
        payload.extend_from_slice(line.text.as_bytes());
    }
    validate_payload(MessageType::Result, &payload)?;
    Ok(payload)
}

pub fn decode_ocr_layout_result_payload(
    payload: &[u8],
) -> Result<Vec<OcrLinePayload<'_>>, PayloadError> {
    validate_payload(MessageType::Result, payload)?;
    if payload.len() < 5 || payload[0] != OCR_LAYOUT_RESULT_TAG {
        return Err(PayloadError::TooShort);
    }
    let count = u32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]) as usize;
    let mut lines = Vec::with_capacity(count);
    let mut offset = 5usize;
    for _ in 0..count {
        let x = i32::from_le_bytes(payload[offset..offset + 4].try_into().expect("x"));
        let y = i32::from_le_bytes(payload[offset + 4..offset + 8].try_into().expect("y"));
        let width = u32::from_le_bytes(payload[offset + 8..offset + 12].try_into().expect("w"));
        let height = u32::from_le_bytes(payload[offset + 12..offset + 16].try_into().expect("h"));
        let text_len =
            u32::from_le_bytes(payload[offset + 16..offset + 20].try_into().expect("len")) as usize;
        let text_start = offset + 20;
        let text_end = text_start + text_len;
        let text = std::str::from_utf8(&payload[text_start..text_end])
            .map_err(|_| PayloadError::InvalidUtf8)?;
        lines.push(OcrLinePayload {
            x,
            y,
            width,
            height,
            text,
        });
        offset = text_end;
    }
    Ok(lines)
}
impl FrameHeader {
    /// Construct a valid handshake frame with zero routing identifiers.
    pub const fn new(payload_len: u32) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            message_type: MessageType::Handshake,
            flags: 0,
            payload_len,
            epoch: 0,
            session: 0,
            revision: 0,
            job: 0,
        }
    }

    /// Construct a frame carrying explicit route and correlation fields.
    pub const fn routed(
        message_type: MessageType,
        flags: u8,
        payload_len: u32,
        epoch: u32,
        session: u64,
        revision: u64,
        job: u64,
    ) -> Result<Self, FrameError> {
        if flags != 0 {
            return Err(FrameError::ReservedFlags);
        }
        Ok(Self {
            version: PROTOCOL_VERSION,
            message_type,
            flags,
            payload_len,
            epoch,
            session,
            revision,
            job,
        })
    }

    /// Compatibility spelling for the routed constructor.
    pub const fn new_routed(
        message_type: MessageType,
        flags: u8,
        payload_len: u32,
        epoch: u32,
        session: u64,
        revision: u64,
        job: u64,
    ) -> Result<Self, FrameError> {
        Self::routed(
            message_type,
            flags,
            payload_len,
            epoch,
            session,
            revision,
            job,
        )
    }

    pub fn encode(self) -> [u8; HEADER_LEN] {
        let mut bytes = [0; HEADER_LEN];
        bytes[0..4].copy_from_slice(&MAGIC);
        bytes[4..6].copy_from_slice(&self.version.to_le_bytes());
        bytes[6] = self.message_type as u8;
        bytes[7] = self.flags;
        bytes[8..12].copy_from_slice(&self.payload_len.to_le_bytes());
        bytes[12..16].copy_from_slice(&self.epoch.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.session.to_le_bytes());
        bytes[24..32].copy_from_slice(&self.revision.to_le_bytes());
        bytes[32..40].copy_from_slice(&self.job.to_le_bytes());
        bytes
    }

    pub fn decode(bytes: &[u8], actual_payload_len: usize) -> Result<Self, FrameError> {
        if bytes.len() < HEADER_LEN {
            return Err(FrameError::TooShort);
        }
        if bytes[0..4] != MAGIC {
            return Err(FrameError::BadMagic);
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != PROTOCOL_VERSION {
            return Err(FrameError::WrongVersion);
        }
        let message_type = MessageType::from_u8(bytes[6]).ok_or(FrameError::UnknownType)?;
        if bytes[7] != 0 {
            return Err(FrameError::ReservedFlags);
        }
        let payload_len =
            u32::from_le_bytes(bytes[8..12].try_into().expect("header length checked"));
        if payload_len as usize != actual_payload_len {
            return Err(FrameError::LengthMismatch);
        }
        Ok(Self {
            version,
            message_type,
            flags: bytes[7],
            payload_len,
            epoch: u32::from_le_bytes(bytes[12..16].try_into().expect("header length checked")),
            session: u64::from_le_bytes(bytes[16..24].try_into().expect("header length checked")),
            revision: u64::from_le_bytes(bytes[24..32].try_into().expect("header length checked")),
            job: u64::from_le_bytes(bytes[32..40].try_into().expect("header length checked")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_round_trip_checks_declared_length() {
        let header = FrameHeader::new(3);
        assert_eq!(header.encode().len(), HEADER_LEN);
        assert_eq!(FrameHeader::decode(&header.encode(), 3), Ok(header));
        assert_eq!(
            FrameHeader::decode(&header.encode(), 2),
            Err(FrameError::LengthMismatch)
        );
    }

    #[test]
    fn routed_header_round_trips_every_field() {
        let header = FrameHeader::routed(MessageType::Translate, 0, 17, 4, 9, 11, 13).unwrap();
        assert_eq!(FrameHeader::decode(&header.encode(), 17), Ok(header));
    }

    #[test]
    fn routed_header_rejects_reserved_flags() {
        assert_eq!(
            FrameHeader::routed(MessageType::Translate, 1, 0, 0, 0, 0, 0),
            Err(FrameError::ReservedFlags)
        );
        assert_eq!(
            FrameHeader::new_routed(MessageType::Ocr, u8::MAX, 0, 0, 0, 0, 0),
            Err(FrameError::ReservedFlags)
        );
    }

    #[test]
    fn payload_limits_and_message_shapes_are_enforced() {
        assert!(validate_payload(MessageType::Handshake, &[0; HandshakePayload::LEN]).is_ok());
        assert_eq!(
            validate_payload(MessageType::Handshake, &[0; 4097]),
            Err(PayloadError::LengthMismatch)
        );
        assert_eq!(
            validate_payload(MessageType::Cancel, &[0]),
            Err(PayloadError::LengthMismatch)
        );
        assert!(validate_payload(MessageType::CancelAck, &[]).is_ok());
        assert!(validate_payload(MessageType::Error, &[0, 7]).is_ok());
        assert_eq!(
            validate_payload(MessageType::Error, &[7]),
            Err(PayloadError::LengthMismatch)
        );
    }

    #[test]
    fn text_payloads_require_language_and_nonempty_utf8() {
        assert!(validate_payload(MessageType::Translate, &[0, 2, b'h', b'i']).is_ok());
        assert_eq!(
            validate_payload(MessageType::Translate, &[3, 2, b'h']),
            Err(PayloadError::InvalidLanguage)
        );
        assert_eq!(
            validate_payload(MessageType::Translate, &[0, 2]),
            Err(PayloadError::TooShort)
        );
        assert_eq!(
            validate_payload(MessageType::Translate, &[0, 2, 0xff]),
            Err(PayloadError::InvalidUtf8)
        );
        assert!(validate_payload(MessageType::Result, &[]).is_ok());
        assert_eq!(
            validate_payload(MessageType::Result, &[0xff]),
            Err(PayloadError::InvalidUtf8)
        );
    }

    #[test]
    fn ocr_payload_checks_dimensions_without_overflow() {
        let width = 2_u32;
        let height = 3_u32;
        let mut payload = Vec::from(width.to_le_bytes());
        payload.extend_from_slice(&height.to_le_bytes());
        payload.extend_from_slice(&[0; 24]);
        assert!(validate_payload(MessageType::Ocr, &payload).is_ok());
        payload.pop();
        assert_eq!(
            validate_payload(MessageType::Ocr, &payload),
            Err(PayloadError::LengthMismatch)
        );

        let mut huge = Vec::from(MAX_OCR_DIMENSION.to_le_bytes());
        huge.extend_from_slice(&MAX_OCR_DIMENSION.to_le_bytes());
        assert_eq!(
            validate_payload_prefix(MessageType::Ocr, &huge, 8 + MAX_OCR_RGBA_BYTES),
            Err(PayloadError::TooLarge)
        );
        assert_eq!(
            validate_payload_prefix(MessageType::Ocr, &[1, 2], 8),
            Err(PayloadError::TooShort)
        );

        // The dimensions are rejected from the fixed prefix before a caller allocates the
        // declared body.  This is the hostile 8192 x 8192 case (256 MiB of RGBA).
        let huge_prefix = [
            0x00, 0x20, 0x00, 0x00, // 8192
            0x00, 0x20, 0x00, 0x00, // 8192
        ];
        assert_eq!(
            validate_payload_prefix(MessageType::Ocr, &huge_prefix, 8 + MAX_OCR_RGBA_BYTES),
            Err(PayloadError::TooLarge)
        );
    }

    #[test]
    fn encoding_is_the_documented_little_endian_layout() {
        let header = FrameHeader::routed(
            MessageType::Ocr,
            0,
            0x1122_3344,
            0x5566_7788,
            0x0102_0304_0506_0708,
            0x1112_1314_1516_1718,
            0x2122_2324_2526_2728,
        )
        .unwrap();
        let encoded = header.encode();
        assert_eq!(&encoded[0..4], b"FBL1");
        assert_eq!(&encoded[4..6], &1_u16.to_le_bytes());
        assert_eq!(encoded[6], MessageType::Ocr as u8);
        assert_eq!(&encoded[8..12], &0x1122_3344_u32.to_le_bytes());
        assert_eq!(&encoded[12..16], &0x5566_7788_u32.to_le_bytes());
        assert_eq!(&encoded[16..24], &0x0102_0304_0506_0708_u64.to_le_bytes());
        assert_eq!(&encoded[24..32], &0x1112_1314_1516_1718_u64.to_le_bytes());
        assert_eq!(&encoded[32..40], &0x2122_2324_2526_2728_u64.to_le_bytes());
    }

    #[test]
    fn malformed_header_is_rejected() {
        let header = FrameHeader::new(0);
        let mut encoded = header.encode();
        assert_eq!(
            FrameHeader::decode(&encoded[..HEADER_LEN - 1], 0),
            Err(FrameError::TooShort)
        );
        encoded[0] = b'X';
        assert_eq!(FrameHeader::decode(&encoded, 0), Err(FrameError::BadMagic));
        encoded = header.encode();
        encoded[4] = 2;
        assert_eq!(
            FrameHeader::decode(&encoded, 0),
            Err(FrameError::WrongVersion)
        );
        encoded = header.encode();
        encoded[6] = 99;
        assert_eq!(
            FrameHeader::decode(&encoded, 0),
            Err(FrameError::UnknownType)
        );
        encoded = header.encode();
        encoded[7] = 1;
        assert_eq!(
            FrameHeader::decode(&encoded, 0),
            Err(FrameError::ReservedFlags)
        );
    }
}

#[cfg(test)]
mod ocr_codec_tests {
    use super::*;

    #[test]
    fn ocr_codec_rejects_short_and_bad_length_frames() {
        assert_eq!(decode_ocr_payload(&[1, 0]), Err(PayloadError::TooShort));
        assert_eq!(
            encode_ocr_payload(MAX_OCR_DIMENSION, MAX_OCR_DIMENSION, &[]),
            Err(PayloadError::TooLarge)
        );
        let mut payload = encode_ocr_payload(1, 1, &[0; 4]).unwrap();
        payload.pop();
        assert_eq!(
            decode_ocr_payload(&payload),
            Err(PayloadError::LengthMismatch)
        );
    }

    #[test]
    fn handshake_codec_round_trips_capabilities() {
        let expected = HandshakePayload::new(PROTOCOL_VERSION, 9, true, false);
        assert_eq!(HandshakePayload::decode(&expected.encode()), Ok(expected));
        assert_eq!(
            HandshakePayload::decode(&[0; 6]),
            Err(PayloadError::TooShort)
        );
    }

    #[test]
    fn handshake_codec_preserves_directional_translation_capabilities() {
        let expected =
            HandshakePayload::with_translation_directions(PROTOCOL_VERSION, 9, true, true, false);
        let decoded = HandshakePayload::decode(&expected.encode()).unwrap();
        assert!(decoded.supports_translation);
        assert!(decoded.supports_translation_direction(1));
        assert!(!decoded.supports_translation_direction(2));
    }
}

#[test]
fn translate_payload_round_trips_language_and_text() {
    let payload = encode_translate_payload(0, 2, "Hello").unwrap();
    let decoded = decode_translate_payload(&payload).unwrap();
    assert_eq!(decoded.source, 0);
    assert_eq!(decoded.target, 2);
    assert_eq!(decoded.text, "Hello");
}

#[test]
fn translate_payload_rejects_empty_text_and_invalid_language() {
    assert_eq!(encode_translate_payload(0, 2, ""), Err(PayloadError::Empty));
    assert_eq!(
        encode_translate_payload(3, 2, "x"),
        Err(PayloadError::InvalidLanguage)
    );
    assert_eq!(
        encode_translate_payload(0, 0, "x"),
        Err(PayloadError::InvalidLanguage)
    );
}

#[test]
fn versioned_translation_request_and_result_round_trip() {
    let request = encode_translate_request_payload(2, 1, 17, Some("1.0.0"), "Hello").unwrap();
    let decoded = decode_translate_payload(&request).unwrap();
    assert_eq!(decoded.source, 2);
    assert_eq!(decoded.target, 1);
    assert_eq!(decoded.input_version, 17);
    assert_eq!(decoded.resource_version, Some("1.0.0"));
    assert_eq!(decoded.text, "Hello");

    let result = encode_translate_result_payload(1, 17, "1.0.0", "你好").unwrap();
    let decoded = decode_translate_result_payload(&result).unwrap();
    assert_eq!(decoded.target, 1);
    assert_eq!(decoded.input_version, 17);
    assert_eq!(decoded.resource_version, "1.0.0");
    assert_eq!(decoded.text, "你好");
}

#[test]
fn ocr_layout_result_round_trips_and_rejects_trailing_bytes() {
    let lines = [
        OcrLinePayload {
            x: 12,
            y: 24,
            width: 180,
            height: 22,
            text: "Request timed out.",
        },
        OcrLinePayload {
            x: 12,
            y: 50,
            width: 140,
            height: 22,
            text: "Please retry.",
        },
    ];
    let encoded = encode_ocr_layout_result_payload(&lines).unwrap();
    assert_eq!(decode_ocr_layout_result_payload(&encoded).unwrap(), lines);
    let mut bad = encoded.clone();
    bad.push(0);
    assert_eq!(
        decode_ocr_layout_result_payload(&bad),
        Err(PayloadError::LengthMismatch)
    );
    let empty = encode_ocr_layout_result_payload(&[]).unwrap();
    assert!(decode_ocr_layout_result_payload(&empty).unwrap().is_empty());
}
