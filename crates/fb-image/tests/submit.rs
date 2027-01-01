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
fn plain_png_preserves_marks_above_an_opaque_source_independent_mask() {
    let mut editor = EditorSession::new(
        fb_image::PixelExtent::new(24, 24),
        vec![255; 24 * 24 * 4],
        RectPx::new(0, 0, 24, 24),
        Revision::new(1),
    )
    .unwrap();
    let before = fb_image::encode_png(&editor.masked_crop().unwrap()).unwrap();
    editor
        .add_annotation(fb_image::AnnotationKind::Arrow, RectPx::new(2, 2, 16, 16))
        .unwrap();
    let annotated = fb_image::encode_png(&editor.masked_crop().unwrap()).unwrap();
    assert!(before != annotated);
    editor
        .add_occlusion(RectPx::new(0, 0, 24, 24), MaskColor::new(0, 0, 0))
        .unwrap();
    let masked = editor.masked_crop().unwrap();
    let preview = fb_image::CompositeRequest::new(masked.clone(), editor.revision())
        .unwrap()
        .render()
        .unwrap();
    assert!(
        masked
            .rgba8()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [0, 0, 0, 255])
    );
    assert!(
        preview
            .rgba8()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[0] > 120)
    );
    assert!(
        preview
            .rgba8()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[3] == 255)
    );
    // Reversing the operation order and replacing every source pixel must
    // produce exactly the same file, including antialiased arrow edges.
    let mut other = EditorSession::new(
        fb_image::PixelExtent::new(24, 24),
        [8, 110, 235, 120u8].repeat(24 * 24),
        RectPx::new(0, 0, 24, 24),
        Revision::new(1),
    )
    .unwrap();
    other
        .add_occlusion(RectPx::new(0, 0, 24, 24), MaskColor::new(0, 0, 0))
        .unwrap();
    other
        .add_annotation(fb_image::AnnotationKind::Arrow, RectPx::new(2, 2, 16, 16))
        .unwrap();
    assert_eq!(
        fb_image::encode_png(&masked).unwrap(),
        fb_image::encode_png(&other.masked_crop().unwrap()).unwrap()
    );
    assert!(
        fb_image::encode_png(&masked).unwrap()
            == fb_image::encode_png(&preview.as_masked_crop()).unwrap()
    );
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
fn collision_never_removes_another_exports_temporary_file() {
    let dir = tempfile_dir();
    let temp = dir.join("shot.png.floatbean-tmp");
    std::fs::write(&temp, b"another owner").unwrap();
    let mut protocol = SubmissionProtocol::new(Revision::new(8));
    assert!(protocol.export_file(&crop(), dir.join("shot.png")).is_err());
    assert_eq!(std::fs::read(&temp).unwrap(), b"another owner");
    std::fs::remove_file(temp).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn failed_publish_does_not_remove_a_replacement_temporary_file() {
    let directory = tempfile_dir();
    let path = directory.join("shot.png");
    let replacement = b"replacement owned by another export".to_vec();
    let replacement_for_publish = replacement.clone();
    let mut protocol = SubmissionProtocol::new(Revision::new(8));
    let error = protocol
        .save_with(&crop(), &path, |temp, _| {
            std::fs::remove_file(temp)?;
            std::fs::write(temp, &replacement_for_publish)?;
            Err(std::io::Error::other("publish failed"))
        })
        .unwrap_err();
    assert!(matches!(error, SubmitError::Io(_)));
    assert_eq!(
        std::fs::read(path.with_extension("png.floatbean-tmp")).unwrap(),
        replacement
    );
}

#[test]
fn publisher_must_leave_a_committed_destination_before_success() {
    let directory = tempfile_dir();
    let path = directory.join("shot.png");
    let mut protocol = SubmissionProtocol::new(Revision::new(8));
    assert!(matches!(
        protocol.save_with(&crop(), &path, |_, _| Ok(())),
        Err(SubmitError::Io(_))
    ));
    assert!(!path.exists());
}

#[test]
fn exact_save_does_not_silently_rename_or_overwrite() {
    let directory = tempfile_dir();
    let path = directory.join("shot.png");
    std::fs::write(&path, b"original").unwrap();
    let mut protocol = SubmissionProtocol::new(Revision::new(8));
    assert!(protocol.save_exact(&crop(), &path, false).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"original");
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
    assert_eq!(protocol.save_exact(&crop(), &path, true).unwrap(), path);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        fb_image::encode_png(&crop()).unwrap()
    );
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(directory).unwrap();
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
fn revocation_while_clipboard_is_busy_stops_before_retry() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    struct Busy(Arc<AtomicBool>, usize);
    impl ClipboardSink for Busy {
        fn set_png(&mut self, _: &[u8]) -> Result<(), ClipboardError> {
            self.1 += 1;
            self.0.store(false, Ordering::Release);
            Err(ClipboardError::Busy)
        }
    }
    let mut sink = Busy(Arc::new(AtomicBool::new(true)), 0);
    let mut protocol = SubmissionProtocol::new(Revision::new(8));
    protocol.authorize_preview(sink.0.clone());
    assert_eq!(
        protocol.copy_to_clipboard(&crop(), &mut sink),
        Err(SubmitError::Cancelled)
    );
    assert_eq!(sink.1, 1);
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

struct RevokingStickers {
    created: usize,
    discarded: Vec<usize>,
    revoke: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl StickerSink for RevokingStickers {
    type Id = usize;
    fn create_sticker(&mut self, _png: &[u8]) -> Result<Self::Id, SubmitError> {
        let id = self.created;
        self.created += 1;
        self.revoke
            .store(false, std::sync::atomic::Ordering::Release);
        Ok(id)
    }
    fn discard_sticker(&mut self, id: Self::Id) -> Result<(), SubmitError> {
        self.discarded.push(id);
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
fn stale_sticker_receipt_rolls_back_the_external_copy() {
    let valid = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut protocol = SubmissionProtocol::new(Revision::new(8));
    protocol.authorize_preview(valid.clone());
    let mut stickers = RevokingStickers {
        created: 0,
        discarded: Vec::new(),
        revoke: valid,
    };
    assert_eq!(
        protocol.create_sticker(&crop(), &mut stickers),
        Err(SubmitError::Cancelled)
    );
    assert_eq!(stickers.created, 1);
    assert_eq!(stickers.discarded, vec![0]);
    assert_eq!(protocol.sticker_count(), 0);
}

#[test]
fn cancel_revokes_the_shared_preview_authorization() {
    let valid = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut protocol = SubmissionProtocol::new(Revision::new(8));
    protocol.authorize_preview(valid.clone());
    protocol.cancel();
    assert!(!valid.load(std::sync::atomic::Ordering::Acquire));
}

#[test]
fn reauthorizing_the_same_live_preview_does_not_cancel_it() {
    let valid = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut protocol = SubmissionProtocol::new(Revision::new(8));
    protocol.authorize_preview(valid.clone());
    protocol.authorize_preview(valid.clone());
    let mut clipboard = Clipboard::default();
    assert_eq!(protocol.copy_to_clipboard(&crop(), &mut clipboard), Ok(()));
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
