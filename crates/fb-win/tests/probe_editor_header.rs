#![cfg(windows)]
use fb_core::{CaptureId, MonoTime, RectPx, Revision};
use fb_image::{EditorSession, FrameSource, PhysicalTarget, PixelExtent, encode_png};
use fb_win::WindowsCapture;
use windows::{
    Win32::{
        Foundation::*,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::w,
};
#[test]
#[ignore = "requires a visible FloatBean editor and an interactive Windows desktop"]
fn editor_header() {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let mut source = WindowsCapture::new().unwrap();
    let mut r = RECT::default();
    unsafe {
        let h = FindWindowW(None, w!("floatbean-editor")).unwrap();
        assert!(IsWindowVisible(h).as_bool());
        GetWindowRect(h, &mut r).unwrap();
    }
    println!("{r:?}");
    let d = source
        .topology(1)
        .outputs
        .into_iter()
        .find(|d| {
            let b = d.bounds_px;
            r.left >= b.x
                && r.top >= b.y
                && r.left + 790 <= b.x + b.width as i32
                && r.top + 106 <= b.y + b.height as i32
        })
        .expect("editor header must fit on one monitor");
    assert!(r.right - r.left >= 790 && r.bottom - r.top >= 106);
    let id = CaptureId::new(1);
    source.prepare(id).unwrap();
    let f = source
        .acquire(
            id,
            PhysicalTarget {
                output: d.id,
                rect_px: RectPx::new(r.left, r.top, 790, 106),
                rotation: d.rotation,
            },
            MonoTime::from_millis(0),
            1,
        )
        .unwrap();
    println!("status={:?}", f.status);
    let crop = EditorSession::new(
        PixelExtent::new(790, 106),
        f.rgba8.clone(),
        RectPx::new(0, 0, 790, 106),
        Revision::new(1),
    )
    .unwrap()
    .masked_crop()
    .unwrap();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../artifacts/dxgi-live");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("editor.png"), encode_png(&crop).unwrap()).unwrap();
}
