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
