use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use fb_core::Revision;

use crate::MaskedCrop;

pub const MAX_STICKERS: usize = 5;
pub const CLIPBOARD_MAX_RETRIES: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubmissionToken {
    revision: Revision,
}

impl SubmissionToken {
    pub const fn revision(self) -> Revision {
        self.revision
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmitError {
    InvalidPixels,
    TooLarge,
    StaleRevision {
        expected: Revision,
        actual: Revision,
    },
    Cancelled,
    Io(String),
    ClipboardBusy,
    ClipboardFailed,
    StickerLimit,
}

impl From<io::Error> for SubmitError {
    fn from(value: io::Error) -> Self {
        Self::Io(value.to_string())
    }
}

pub trait ClipboardSink {
    fn set_png(&mut self, png: &[u8]) -> Result<(), ClipboardError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardError {
    Busy,
    Failed,
}

pub trait StickerSink {
    type Id;
    fn create_sticker(&mut self, png: &[u8]) -> Result<Self::Id, SubmitError>;

    /// Roll back a sticker that was created for a submission which became
    /// stale before the caller received its commit receipt.  Platform sinks
    /// should close the window and release its slot.  The default keeps the
    /// trait source-compatible for sinks whose create operation is already
    /// transactional.
    fn discard_sticker(&mut self, _id: Self::Id) -> Result<(), SubmitError> {
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StickerCloseError {
    Failed,
}

pub trait StickerCloser {
    type Id;
    fn close_sticker(&mut self, id: Self::Id) -> Result<(), StickerCloseError>;
}

/// The common commit protocol for PNG files, clipboard, and stickers. Every
/// externally visible step checks the revision before it proceeds.
#[derive(Debug, Clone)]
pub struct SubmissionProtocol {
    current_revision: Revision,
    sticker_count: usize,
    clipboard_retries: u8,
    cancelled: bool,
    authorization: Option<Arc<AtomicBool>>,
}

impl SubmissionProtocol {
    pub const fn new(current_revision: Revision) -> Self {
        Self {
            current_revision,
            sticker_count: 0,
            clipboard_retries: 0,
            cancelled: false,
            authorization: None,
        }
    }

    pub const fn current_revision(&self) -> Revision {
        self.current_revision
    }

    pub const fn sticker_count(&self) -> usize {
        self.sticker_count
    }

    pub const fn clipboard_retries(&self) -> u8 {
        self.clipboard_retries
    }

    pub fn set_current_revision(&mut self, revision: Revision) {
        if self.current_revision != revision {
            self.revoke_authorization();
        }
        self.current_revision = revision;
    }

    /// The UI revokes this preview immediately, even if the encoder is still busy.
    pub fn authorize_preview(&mut self, valid: Arc<AtomicBool>) {
        if self
            .authorization
            .as_ref()
            .is_some_and(|current| !Arc::ptr_eq(current, &valid))
        {
            self.revoke_authorization();
        }
        self.authorization = Some(valid);
    }

    pub fn preview_authorization(&self, crop: &MaskedCrop) -> Result<Arc<AtomicBool>, SubmitError> {
        self.begin(crop)?;
        self.authorization.clone().ok_or(SubmitError::Cancelled)
    }

    pub fn cancel(&mut self) {
        self.cancelled = true;
        self.revoke_authorization();
    }

    pub fn begin(&self, crop: &MaskedCrop) -> Result<SubmissionToken, SubmitError> {
        self.ensure_active(crop.source_revision())?;
        Ok(SubmissionToken {
            revision: crop.source_revision(),
        })
    }

    pub fn encode(
        &self,
        crop: &MaskedCrop,
        token: SubmissionToken,
    ) -> Result<Vec<u8>, SubmitError> {
        self.encode_with(crop, token, encode_png)
    }

    fn encode_with(
        &self,
        crop: &MaskedCrop,
        token: SubmissionToken,
        encoder: impl FnOnce(&MaskedCrop) -> Result<Vec<u8>, SubmitError>,
    ) -> Result<Vec<u8>, SubmitError> {
        self.ensure_token(token)?;
        if crop.source_revision() != token.revision {
            return Err(SubmitError::StaleRevision {
                expected: token.revision,
                actual: crop.source_revision(),
            });
        }
        let bytes = encoder(crop)?;
        self.ensure_token(token)?;
        Ok(bytes)
    }

    pub fn export_file(
        &mut self,
        crop: &MaskedCrop,
        requested: impl AsRef<Path>,
    ) -> Result<PathBuf, SubmitError> {
        self.save_exact(crop, unique_path(requested.as_ref())?, false)
    }

    /// Save the exact path selected in the dialog. Only an explicit overwrite
    /// decision for this path may replace an existing file.
    pub fn save_exact(
        &mut self,
        crop: &MaskedCrop,
        destination: impl AsRef<Path>,
        replace: bool,
    ) -> Result<PathBuf, SubmitError> {
        self.save_with(crop, destination, |temp, destination| {
            if replace {
                fs::rename(temp, destination)
            } else {
                fs::hard_link(temp, destination)?;
                let _ = fs::remove_file(temp);
                Ok(())
            }
        })
    }

    /// The adapter consumes the temporary file on success and leaves it to us on failure.
    pub fn save_with(
        &mut self,
        crop: &MaskedCrop,
        destination: impl AsRef<Path>,
        publish: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> Result<PathBuf, SubmitError> {
        self.stage_and_publish(crop, destination.as_ref().to_owned(), |_| {}, publish)
    }

    fn stage_and_publish(
        &self,
        crop: &MaskedCrop,
        destination: PathBuf,
        staged: impl FnOnce(&Path),
        publish: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> Result<PathBuf, SubmitError> {
        let token = self.begin(crop)?;
        let png = self.encode(crop, token)?;
        self.ensure_token(token)?;
        let temp = destination.with_extension(format!(
            "{}floatbean-tmp",
            destination
                .extension()
                .and_then(|value| value.to_str())
                .map_or(String::new(), |value| format!("{value}."))
        ));
        // Only the creator owns cleanup. A collision belongs to another export.
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        let mut publish_started = false;
        let result = (|| {
            file.write_all(&png)?;
            file.sync_all()?;
            drop(file);
            staged(&temp);
            self.ensure_token(token)?;
            publish_started = true;
            publish(&temp, &destination)?;
            if !destination.is_file() {
                return Err(SubmitError::Io(
                    "publisher did not commit destination".to_owned(),
                ));
            }
            Ok(destination)
        })();
        if result.is_err() {
            if !publish_started {
                let _ = fs::remove_file(&temp);
            } else {
                // A publisher may have removed or renamed the file before
                // returning an error.  Only remove a remaining file when its
                // contents still match the bytes owned by this transaction.
                // This avoids deleting a replacement created by another
                // export after a failed publish.
                remove_owned_temp(&temp, &png);
            }
        } else {
            // Well-behaved publishers consume the temporary path.  Clean up
            // an adapter that leaves it behind while preserving a replacement
            // whose contents no longer match this transaction.
            remove_owned_temp(&temp, &png);
        }
        result
    }

    pub fn copy_to_clipboard<C: ClipboardSink>(
        &mut self,
        crop: &MaskedCrop,
        clipboard: &mut C,
    ) -> Result<(), SubmitError> {
        let token = self.begin(crop)?;
        let png = self.encode(crop, token)?;
        self.clipboard_retries = 0;
        loop {
            self.ensure_token(token)?;
            match clipboard.set_png(&png) {
                Ok(()) => return Ok(()),
                Err(ClipboardError::Busy) if self.clipboard_retries < CLIPBOARD_MAX_RETRIES => {
                    self.clipboard_retries = self.clipboard_retries.saturating_add(1);
                }
                Err(ClipboardError::Busy) => return Err(SubmitError::ClipboardBusy),
                Err(ClipboardError::Failed) => return Err(SubmitError::ClipboardFailed),
            }
        }
    }

    pub fn create_sticker<S: StickerSink>(
        &mut self,
        crop: &MaskedCrop,
        stickers: &mut S,
    ) -> Result<S::Id, SubmitError> {
        if self.sticker_count >= MAX_STICKERS {
            return Err(SubmitError::StickerLimit);
        }
        let token = self.begin(crop)?;
        let png = self.encode(crop, token)?;
        self.ensure_token(token)?;
        let id = stickers.create_sticker(&png)?;
        if let Err(error) = self.ensure_token(token) {
            let _ = stickers.discard_sticker(id);
            return Err(error);
        }
        self.sticker_count = self.sticker_count.saturating_add(1);
        Ok(id)
    }

    pub fn close_sticker<S: StickerCloser>(
        &mut self,
        stickers: &mut S,
        id: S::Id,
    ) -> Result<(), SubmitError> {
        stickers
            .close_sticker(id)
            .map_err(|_| SubmitError::Io("sticker close failed".to_string()))?;
        self.sticker_count = self.sticker_count.saturating_sub(1);
        Ok(())
    }

    fn ensure_active(&self, expected: Revision) -> Result<(), SubmitError> {
        if self.cancelled
            || self
                .authorization
                .as_ref()
                .is_some_and(|valid| !valid.load(Ordering::Acquire))
        {
            return Err(SubmitError::Cancelled);
        }
        if self.current_revision != expected {
            return Err(SubmitError::StaleRevision {
                expected,
                actual: self.current_revision,
            });
        }
        Ok(())
    }

    fn ensure_token(&self, token: SubmissionToken) -> Result<(), SubmitError> {
        self.ensure_active(token.revision)
    }

    fn revoke_authorization(&mut self) {
        if let Some(valid) = self.authorization.take() {
            valid.store(false, Ordering::Release);
        }
    }
}

fn remove_owned_temp(path: &Path, expected: &[u8]) {
    if fs::metadata(path).map_or(true, |metadata| metadata.len() != expected.len() as u64) {
        return;
    }
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    if bytes == expected {
        let _ = fs::remove_file(path);
    }
}

pub fn encode_png(crop: &MaskedCrop) -> Result<Vec<u8>, SubmitError> {
    if !crop.annotations().is_empty() {
        let composite = crate::CompositeRequest::new(crop.clone(), crop.source_revision())
            .and_then(crate::CompositeRequest::render)
            .map_err(|_| SubmitError::InvalidPixels)?;
        return encode_pixels(&composite.as_masked_crop());
    }
    encode_pixels(crop)
}

fn encode_pixels(crop: &MaskedCrop) -> Result<Vec<u8>, SubmitError> {
    let extent = crop.extent();
    if extent.width == 0 || extent.height == 0 {
        return Err(SubmitError::InvalidPixels);
    }
    let Some(area) = extent.checked_area() else {
        return Err(SubmitError::TooLarge);
    };
    let expected = area.checked_mul(4).ok_or(SubmitError::TooLarge)?;
    let rgba = crop.rgba8();
    if rgba.len() != expected {
        return Err(SubmitError::InvalidPixels);
    }
    let row_bytes = usize::try_from(extent.width)
        .ok()
        .and_then(|width| width.checked_mul(4))
        .ok_or(SubmitError::TooLarge)?;
    let mut raw = Vec::with_capacity((row_bytes + 1).saturating_mul(extent.height as usize));
    for row in rgba.chunks_exact(row_bytes) {
        raw.push(0);
        // Force every exported screenshot pixel to be fully opaque (alpha = 255) so hidden
        // RGB values under transparency cannot survive export or leak redacted content.
        for px in row.as_chunks::<4>().0 {
            raw.extend_from_slice(&[px[0], px[1], px[2], 255]);
        }
    }
    let mut zlib = Vec::with_capacity(raw.len().saturating_add(16));
    zlib.extend_from_slice(&[0x78, 0x01]);
    let mut offset = 0usize;
    while offset < raw.len() {
        let remaining = raw.len() - offset;
        let chunk = remaining.min(65_535);
        let final_block = offset + chunk == raw.len();
        zlib.push(u8::from(final_block));
        zlib.extend_from_slice(&(chunk as u16).to_le_bytes());
        zlib.extend_from_slice(&(!(chunk as u16)).to_le_bytes());
        zlib.extend_from_slice(&raw[offset..offset + chunk]);
        offset += chunk;
    }
    if raw.is_empty() {
        zlib.extend_from_slice(&[1, 0, 0, 255, 255]);
    }
    let adler = adler32(&raw);
    zlib.extend_from_slice(&adler.to_be_bytes());
    crate::zeroize_vec(&mut raw);

    let mut png = Vec::new();
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&extent.width.to_be_bytes());
    ihdr.extend_from_slice(&extent.height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    write_chunk(&mut png, b"IHDR", &ihdr);
    write_chunk(&mut png, b"IDAT", &zlib);
    write_chunk(&mut png, b"IEND", &[]);
    crate::zeroize_vec(&mut zlib);
    Ok(png)
}

fn write_chunk(output: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    output.extend_from_slice(&(data.len() as u32).to_be_bytes());
    output.extend_from_slice(kind);
    output.extend_from_slice(data);
    let mut crc_data = Vec::with_capacity(kind.len() + data.len());
    crc_data.extend_from_slice(kind);
    crc_data.extend_from_slice(data);
    output.extend_from_slice(&crc32(&crc_data).to_be_bytes());
    crate::zeroize_vec(&mut crc_data);
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = 0u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for byte in data {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn unique_path(requested: &Path) -> Result<PathBuf, SubmitError> {
    if !requested.exists() {
        return Ok(requested.to_path_buf());
    }
    let stem = requested
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("screenshot");
    let extension = requested
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("png");
    for index in 1..=9999 {
        let candidate = requested.with_file_name(format!("{stem} ({index}).{extension}"));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err(SubmitError::Io("no unique output path".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PixelExtent;

    #[test]
    fn zero_dimension_pixels_are_rejected_before_png_encoding() {
        let crop = MaskedCrop::from_parts(PixelExtent::new(0, 4), Vec::new(), Revision::new(1));
        assert_eq!(encode_png(&crop), Err(SubmitError::InvalidPixels));
    }

    #[test]
    fn revocation_during_encoding_discards_completed_bytes() {
        let rev = Revision::new(1);
        let crop = MaskedCrop::from_parts(PixelExtent::new(1, 1), vec![0; 4], rev);
        let mut protocol = SubmissionProtocol::new(rev);
        let valid = Arc::new(AtomicBool::new(true));
        protocol.authorize_preview(valid.clone());
        let result = protocol.encode_with(&crop, protocol.begin(&crop).unwrap(), |image| {
            let bytes = encode_png(image)?;
            valid.store(false, Ordering::Release);
            Ok(bytes)
        });
        assert_eq!(result, Err(SubmitError::Cancelled));
    }

    #[test]
    fn revocation_after_sync_preserves_destination_and_cleans_stage() {
        let dir = std::env::temp_dir().join(format!("fb-stage-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("previous.png");
        fs::write(&path, b"existing export").unwrap();
        let rev = Revision::new(1);
        let crop = MaskedCrop::from_parts(PixelExtent::new(1, 1), vec![0; 4], rev);
        let valid = Arc::new(AtomicBool::new(true));
        let mut protocol = SubmissionProtocol::new(rev);
        protocol.authorize_preview(valid.clone());
        let result = protocol.stage_and_publish(
            &crop,
            path.clone(),
            |temp| {
                assert_eq!(fs::read(temp).unwrap(), encode_png(&crop).unwrap());
                valid.store(false, Ordering::Release);
            },
            |_, _| panic!("revoked preview reached publisher"),
        );
        assert_eq!(result, Err(SubmitError::Cancelled));
        assert_eq!(fs::read(&path).unwrap(), b"existing export");
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
