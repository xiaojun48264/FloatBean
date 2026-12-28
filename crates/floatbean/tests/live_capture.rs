#![cfg(windows)]
use fb_core::{RectPx, Revision};
use floatbean::CaptureRuntime;
#[test]
#[ignore = "requires interactive Windows desktop; never writes desktop pixels"]
fn live_capture_select_encode_and_reopen() {
    let mut runtime = CaptureRuntime::with_windows_capture().unwrap();
    for i in 1..=3 {
        let start = std::time::Instant::now();
        let r = runtime.capture(Revision::new(i)).unwrap();
        println!("capture {} {:?} {:?}", i, r.extent, start.elapsed());
        runtime
            .select(r.revision, RectPx::new(10, 10, 100, 80))
            .unwrap();
        let bytes = runtime.submit_png(r.revision.next()).unwrap();
        assert_eq!(&bytes[0..8], b"\x89PNG\r\n\x1a\n");
        runtime.cancel_editor();
        assert!(!runtime.capture_active());
    }
}
