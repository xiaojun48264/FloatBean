use fb_win::{CaptureCapability, CaptureInitError, WindowsCapture};

#[test]
fn capture_boundary_reports_capability_without_faking_a_frame_source() {
    let capture = WindowsCapture::new();

    #[cfg(not(windows))]
    {
        assert_eq!(capture.capability(), CaptureCapability::Unavailable);
        assert_eq!(
            capture.frame_source().unwrap_err(),
            CaptureInitError::UnsupportedPlatform
        );
    }

    #[cfg(windows)]
    {
        // Driver and permission state are machine-dependent. A successful construction must
        // expose the native source, while a failure remains classified and never falls back to
        // synthetic pixels.
        match capture {
            Ok(capture) => {
                assert_eq!(capture.capability(), CaptureCapability::Available);
                assert!(capture.frame_source().is_ok());
            }
            Err(error) => assert_ne!(error, CaptureInitError::UnsupportedPlatform),
        }
    }
}

#[test]
fn capture_capability_status_distinguishes_unavailable_and_access_denied() {
    assert_ne!(
        CaptureCapability::Unavailable,
        CaptureCapability::AccessDenied
    );
    assert_ne!(
        CaptureCapability::ProtectedContent,
        CaptureCapability::TopologyChanged
    );
}

#[cfg(windows)]
#[test]
fn read_only_png_keeps_original_and_allows_retry_with_same_revision() {
    use fb_core::{RectPx, Revision};
    use fb_image::{EditorSession, PixelExtent, SubmissionProtocol};
    use std::fs;
    let dir = std::env::temp_dir().join(format!("floatbean-readonly-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("original.png");
    fs::write(&file, b"original").unwrap();
    let original = fs::metadata(&file).unwrap().permissions();
    let mut locked = original.clone();
    locked.set_readonly(true);
    fs::set_permissions(&file, locked).unwrap();
    let revision = Revision::new(1);
    let crop = EditorSession::new(
        PixelExtent::new(1, 1),
        vec![1, 2, 3, 255],
        RectPx::new(0, 0, 1, 1),
        revision,
    )
    .unwrap()
    .masked_crop()
    .unwrap();
    let mut protocol = SubmissionProtocol::new(revision);
    let failed = protocol.save_with(&crop, &file, |temp, dst| {
        fb_win::publish_png(temp, dst, true)
    });
    fs::set_permissions(&file, original).unwrap();
    assert!(failed.is_err());
    assert_eq!(fs::read(&file).unwrap(), b"original");
    assert!(!file.with_extension("png.floatbean-tmp").exists());
    let retry = dir.join("retry.png");
    protocol
        .save_with(&crop, &retry, |temp, dst| {
            fb_win::publish_png(temp, dst, false)
        })
        .unwrap();
    assert_eq!(
        fs::read(&retry).unwrap(),
        fb_image::encode_png(&crop).unwrap()
    );
    fs::remove_file(retry).unwrap();
    fs::remove_file(file).unwrap();
    fs::remove_dir(dir).unwrap();
}
