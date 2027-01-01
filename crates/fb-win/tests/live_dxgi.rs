#![cfg(windows)]
use fb_core::{CaptureId, MonoTime, RectPx, Revision};
use fb_image::{EditorSession, FrameSource, PhysicalTarget, PixelExtent, encode_png};
use fb_win::WindowsCapture;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::w,
};

#[test]
#[ignore = "requires an unlocked Windows desktop; displays a temporary colour chart"]
fn desktop_duplication_live() {
    let original =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    assert!(!original.0.is_null());
    assert!(fb_win::interactive_session());
    let mut source = WindowsCapture::new().unwrap();
    let displays = source.topology(1).outputs;
    println!(
        "outputs={} pointer={:?}",
        displays.len(),
        source.pointer_output()
    );
    for (index, d) in displays.iter().enumerate() {
        println!(
            "display {index}: {:?} dpi={} rotation={:?}",
            d.bounds_px, d.dpi_percent, d.rotation
        );
        let rect = RectPx::new(d.bounds_px.x + 100, d.bounds_px.y + 130, 560, 220);
        assert!(d.bounds_px.width >= 660 && d.bounds_px.height >= 350);
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                w!("STATIC"),
                None,
                WS_POPUP | WS_VISIBLE,
                rect.x,
                rect.y,
                560,
                220,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let mut result = Vec::new();
        for n in 1..=3 {
            let id = CaptureId::new(n);
            source.prepare(id).unwrap();
            unsafe {
                let _ = UpdateWindow(window);
                let dc = GetDC(Some(window));
                for (i, color) in [0x302018, 0x996010, 0x8ed53e, 0x3575fc, 0x9955bb]
                    .iter()
                    .enumerate()
                {
                    let brush = CreateSolidBrush(COLORREF(*color));
                    let x = (i as i32 - 1) * 130 + 20;
                    let r = if i == 0 {
                        RECT {
                            left: 0,
                            top: 0,
                            right: 560,
                            bottom: 220,
                        }
                    } else {
                        RECT {
                            left: x,
                            top: 85,
                            right: x + 124,
                            bottom: 196,
                        }
                    };
                    assert_ne!(FillRect(dc, &r, brush), 0);
                    let _ = DeleteObject(brush.into());
                }
                SetTextColor(dc, COLORREF(0xffffff));
                SetBkMode(dc, TRANSPARENT);
                let _ = TextOutW(
                    dc,
                    20,
                    20,
                    &"FloatBean   /   Windows desktop capture"
                        .encode_utf16()
                        .collect::<Vec<_>>(),
                );
                let _ = TextOutW(
                    dc,
                    20,
                    49,
                    &format!(
                        "Monitor {}    |    Frame {}    |    Scale {}%",
                        index + 1,
                        n,
                        d.dpi_percent
                    )
                    .encode_utf16()
                    .collect::<Vec<_>>(),
                );
                let _ = GdiFlush();
                ReleaseDC(Some(window), dc);
            }
            let start = std::time::Instant::now();
            let frame = source.acquire(
                id,
                PhysicalTarget {
                    output: d.id,
                    rect_px: rect,
                    rotation: d.rotation,
                },
                MonoTime::from_millis(0),
                1,
            );
            println!(
                "frame {n}: {:?} {:?}",
                frame.as_ref().map(|f| (f.status, f.captured_at)),
                start.elapsed()
            );
            result.push(frame);
        }
        unsafe { DestroyWindow(window).unwrap() };
        for (i, f) in result.into_iter().enumerate() {
            let f = f.unwrap();
            // Compare channel ordering, since HDR and colour management can shift intensities.
            for (x, high, low) in [(60, 2, 0), (190, 1, 0), (320, 0, 2), (450, 2, 1)] {
                let pos = (560 * 120 + x) * 4;
                assert!(f.rgba8[pos + high].saturating_sub(f.rgba8[pos + low]) > 50);
            }
            if let Some(dir) = std::env::var_os("FB_CAPTURE_EVIDENCE") {
                let crop = EditorSession::new(
                    PixelExtent::new(560, 220),
                    f.rgba8.clone(),
                    RectPx::new(0, 0, 560, 220),
                    Revision::new(1),
                )
                .unwrap()
                .masked_crop()
                .unwrap();
                std::fs::write(
                    std::path::Path::new(&dir).join(format!(
                        "display-{}-frame-{}.png",
                        index + 1,
                        i + 1
                    )),
                    encode_png(&crop).unwrap(),
                )
                .unwrap();
            }
        }
    }
    unsafe {
        let _ = SetThreadDpiAwarenessContext(original);
    }
}
