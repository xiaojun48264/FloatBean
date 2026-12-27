#![cfg(windows)]
use fb_language::{
    OcrTicket,
    client::{Client, Job, Outcome},
};
use std::time::{Duration, Instant};

#[test]
#[ignore = "build fb-win and fb-language and install the Windows Simplified Chinese OCR capability"]
fn windows_worker_reads_a_synthetic_image_through_the_real_pipe() {
    let (w, h, mask) = fb_win::glyphs::rasterize("系统设置 12345   Request", 400).unwrap();
    let (width, height) = ((w + 24) * 3, (h + 24) * 3);
    let mut pixels = vec![255; (width * height * 4) as usize];
    for y in 0..h * 3 {
        for x in 0..w * 3 {
            let offset = (((y + 36) * width + x + 36) * 4) as usize;
            pixels[offset..offset + 3].fill(255 - mask[(y / 3 * w + x / 3) as usize]);
        }
    }
    let dir = std::env::current_exe().unwrap();
    let mut client = Client::new(
        dir.parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("fb-language.exe"),
    );
    let old = OcrTicket::new(1, 12, 2, 8);
    client
        .submit(Job::ocr(old, width, height, &pixels).unwrap())
        .unwrap();
    let until = Instant::now() + Duration::from_secs(6);
    while !client.ready() {
        assert!(client.poll().is_none());
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        client.poll_at(Instant::now() + Duration::from_secs(11)),
        Some((old, Outcome::Timeout))
    );
    let ticket = OcrTicket::new(1, 12, 3, 9);
    client
        .submit(Job::ocr(ticket, width, height, &pixels).unwrap())
        .unwrap();
    let until = Instant::now() + Duration::from_secs(16);
    loop {
        if let Some((route, outcome)) = client.poll() {
            assert_eq!(route, ticket);
            let Outcome::Recognized(value) = outcome else {
                panic!("OCR failed: {outcome:?}")
            };
            let value = value.replace(' ', "");
            assert!(
                value.contains("设置") && value.contains("12345") && value.contains("Request"),
                "{value}"
            );
            break;
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(10));
    }

    let mut editor = fb_image::EditorSession::new(
        fb_image::PixelExtent::new(width, height),
        pixels,
        fb_core::RectPx::new(0, 0, width, height),
        fb_core::Revision::new(3),
    )
    .unwrap();
    editor
        .add_occlusion(
            fb_core::RectPx::new(0, 0, 360, height),
            fb_image::MaskColor::new(0, 0, 0),
        )
        .unwrap();
    let redacted = editor.masked_crop().unwrap();
    let ticket = OcrTicket::new(1, 12, 4, 10);
    client
        .submit(Job::ocr(ticket, width, height, redacted.rgba8()).unwrap())
        .unwrap();
    loop {
        if let Some((route, outcome)) = client.poll() {
            assert_eq!(route, ticket);
            let Outcome::Recognized(text) = outcome else {
                panic!("masked OCR failed")
            };
            assert!(
                !text
                    .chars()
                    .any(|c| c.is_ascii_digit() || "系统设置".contains(c))
                    && text.replace(' ', "").contains("Request"),
                "{text}"
            );
            break;
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(10));
    }
}
