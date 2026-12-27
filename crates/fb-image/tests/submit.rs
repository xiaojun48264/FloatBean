use std::path::Path;

use fb_core::{RectPx, Revision};
use fb_image::{
    ClipboardError, ClipboardSink, EditorSession, MAX_STICKERS, MaskColor, StickerCloseError,
    StickerCloser, StickerSink, SubmissionProtocol, SubmitError,
};

fn crop() -> fb_image::MaskedCrop {
    let mut editor = EditorSession::new(
        fb_image::PixelExtent::new(2, 2),
        vec![10; 16],
        RectPx::new(0, 0, 2, 2),
        Revision::new(7),
    )
    .unwrap();
    editor
        .add_occlusion(RectPx::new(0, 0, 1, 1), MaskColor::new(255, 0, 0))
        .unwrap();
    editor.masked_crop().unwrap()
}

#[test]
fn png_has_only_image_chunks_and_expected_extent() {
    let protocol = SubmissionProtocol::new(Revision::new(8));
    let bytes = protocol
        .encode(&crop(), protocol.begin(&crop()).unwrap())
        .unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert!(bytes.windows(4).all(|chunk| chunk != b"tEXt"));
    assert!(bytes.windows(4).all(|chunk| chunk != b"iTXt"));
    assert!(bytes.windows(4).all(|chunk| chunk != b"eXIf"));
    assert!(bytes.windows(4).any(|chunk| chunk == b"IHDR"));
}

#[test]
fn stale_revision_cancels_before_file_commit() {
    let crop = crop();
    let mut protocol = SubmissionProtocol::new(Revision::new(8));
    let directory = tempfile_dir();
    let path = directory.join("shot.png");
    let _ = std::fs::remove_file(&path);
    protocol.set_current_revision(Revision::new(9));
    assert!(matches!(
        protocol.export_file(&crop, &path),
        Err(SubmitError::StaleRevision { .. })
    ));
    assert!(!path.exists());
}

#[test]
fn duplicate_file_gets_unique_name_and_atomic_output() {
    let crop = crop();
    let directory = tempfile_dir();
    let path = directory.join("shot.png");
    std::fs::write(&path, b"old").unwrap();
    let mut protocol = SubmissionProtocol::new(Revision::new(8));
    let output = protocol.export_file(&crop, &path).unwrap();
    assert_eq!(output.file_name().unwrap(), "shot (1).png");
    assert!(output.exists());
    assert_eq!(&std::fs::read(&path).unwrap(), b"old");
}

#[derive(Default)]
struct Clipboard {
    busy: u8,
    writes: usize,
}
impl ClipboardSink for Clipboard {
    fn set_png(&mut self, _png: &[u8]) -> Result<(), ClipboardError> {
        self.writes += 1;
        if self.busy > 0 {
            self.busy -= 1;
            Err(ClipboardError::Busy)
        } else {
            Ok(())
        }
    }
}

#[test]
fn clipboard_retries_busy_a_bounded_number_of_times() {
    let mut clipboard = Clipboard { busy: 2, writes: 0 };
    let mut protocol = SubmissionProtocol::new(Revision::new(8));
    protocol.copy_to_clipboard(&crop(), &mut clipboard).unwrap();
    assert_eq!(clipboard.writes, 3);
    assert_eq!(protocol.clipboard_retries(), 2);
}

#[derive(Default)]
struct Stickers(usize);
impl StickerSink for Stickers {
    type Id = usize;
    fn create_sticker(&mut self, _png: &[u8]) -> Result<Self::Id, SubmitError> {
        let id = self.0;
        self.0 += 1;
        Ok(id)
    }
}

impl StickerCloser for Stickers {
    type Id = usize;
    fn close_sticker(&mut self, _id: Self::Id) -> Result<(), StickerCloseError> {
        Ok(())
    }
}

#[test]
fn sticker_creation_stops_at_five_without_overwriting() {
    let mut protocol = SubmissionProtocol::new(Revision::new(8));
    let mut stickers = Stickers::default();
    for _ in 0..MAX_STICKERS {
        protocol.create_sticker(&crop(), &mut stickers).unwrap();
    }
    assert!(matches!(
        protocol.create_sticker(&crop(), &mut stickers),
        Err(SubmitError::StickerLimit)
    ));
    assert_eq!(stickers.0, MAX_STICKERS);
}

#[test]
fn closing_a_sticker_releases_one_slot() {
    let mut protocol = SubmissionProtocol::new(Revision::new(8));
    let mut stickers = Stickers::default();
    let id = protocol.create_sticker(&crop(), &mut stickers).unwrap();
    assert_eq!(protocol.sticker_count(), 1);
    protocol.close_sticker(&mut stickers, id).unwrap();
    assert_eq!(protocol.sticker_count(), 0);
}

#[test]
fn cancel_prevents_all_external_commits() {
    let mut protocol = SubmissionProtocol::new(Revision::new(8));
    protocol.cancel();
    let mut clipboard = Clipboard::default();
    assert_eq!(
        protocol.copy_to_clipboard(&crop(), &mut clipboard),
        Err(SubmitError::Cancelled)
    );
    assert_eq!(clipboard.writes, 0);
}

fn tempfile_dir() -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("floatbean-submit-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[allow(dead_code)]
fn _path_is_safe(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()) == Some("png")
}
