//! Small length-delimited protocol used by the desktop and language processes.

pub const PROTOCOL_VERSION: u8 = 1;
pub const HEADER_LEN: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    pub version: u8,
    pub payload_len: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    TooShort,
    WrongVersion,
    LengthMismatch,
}

impl FrameHeader {
    pub const fn new(payload_len: u32) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            payload_len,
        }
    }

    pub fn encode(self) -> [u8; HEADER_LEN] {
        let mut bytes = [0; HEADER_LEN];
        bytes[0] = self.version;
        bytes[1..].copy_from_slice(&self.payload_len.to_be_bytes());
        bytes
    }

    pub fn decode(bytes: &[u8], actual_payload_len: usize) -> Result<Self, FrameError> {
        if bytes.len() < HEADER_LEN {
            return Err(FrameError::TooShort);
        }
        if bytes[0] != PROTOCOL_VERSION {
            return Err(FrameError::WrongVersion);
        }
        let payload_len = u32::from_be_bytes(
            bytes[1..HEADER_LEN]
                .try_into()
                .expect("header length checked"),
        );
        if payload_len as usize != actual_payload_len {
            return Err(FrameError::LengthMismatch);
        }
        Ok(Self {
            version: bytes[0],
            payload_len,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_round_trip_checks_declared_length() {
        let header = FrameHeader::new(3);
        assert_eq!(FrameHeader::decode(&header.encode(), 3), Ok(header));
        assert_eq!(
            FrameHeader::decode(&header.encode(), 2),
            Err(FrameError::LengthMismatch)
        );
    }
}
