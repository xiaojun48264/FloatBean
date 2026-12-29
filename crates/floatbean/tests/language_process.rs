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
        std::env::var_os("FLOATBEAN_TEST_WORKER")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                dir.parent()
                    .unwrap()
                    .parent()
                    .unwrap()
                    .join("fb-language.exe")
            }),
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

#[test]
#[ignore = "T21 requires a staged release worker, Windows OCR and Hy-MT3"]
fn language_baseline() {
    use fb_language::Language;
    use std::io::Write;
    let (input, pixels) = english_fixture();
    let mut log = std::fs::File::create_new(std::env::var_os("FB_BENCH_CSV").unwrap()).unwrap();
    writeln!(log, "stage,trial,epoch,elapsed_us,ok,content_check").unwrap();
    let worker = std::env::var_os("FLOATBEAN_TEST_WORKER").unwrap();
    let mut failures = 0;
    for stage in ["ocr", "translation"] {
        let mut client = Client::new(worker.clone().into());
        for i in 0..=50 {
            let ticket = OcrTicket::new(1, 7, 8, i + 1);
            let start = Instant::now();
            let job = if stage == "ocr" {
                Job::ocr(ticket, 1280, 720, &pixels)
            } else {
                Job::translate(
                    ticket,
                    Language::Auto,
                    Language::Chinese,
                    "hy-mt3-1.8b-ort-int4-v1",
                    &input,
                )
            }
            .unwrap();
            let mut anchors = false;
            let ok = client.submit(job).is_ok()
                && loop {
                    if let Some((route, result)) = client.poll() {
                        break route == ticket
                            && match result {
                                Outcome::Recognized(s) => {
                                    anchors = s.contains("garden") && s.contains("soon");
                                    stage == "ocr" && !s.is_empty()
                                }
                                Outcome::Translated(s) => {
                                    anchors =
                                        fb_language::detect_language(&s) == Some(Language::Chinese);
                                    stage == "translation" && !s.is_empty()
                                }
                                _ => false,
                            };
                    }
                    if start.elapsed() > Duration::from_secs(55) {
                        break false;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                };
            writeln!(
                log,
                "{stage},{i},{},{},{ok},{anchors}",
                client.epoch(),
                start.elapsed().as_micros()
            )
            .unwrap();
            failures += usize::from(!ok);
        }
        client.shutdown();
    }
    assert_eq!(failures, 0);
}
fn english_fixture() -> (String, Vec<u8>) {
    let lines = [
        "The garden opens early every morning during the summer months.",
        "Visitors can borrow a map from the small wooden desk.",
        "Please follow the path and leave all the flowers untouched.",
        "Children enjoy watching birds near the pond after their lunch.",
        "Our guides share stories about trees from many different countries.",
        "The library offers free books about plants and local wildlife.",
        "Bring some water and wear comfortable shoes for the walk.",
        "We hope you enjoy your visit and come back soon.",
    ];
    let input = lines.join(" ");
    assert_eq!(input.split_whitespace().count(), 80);
    let mut pixels = vec![255; 1280 * 720 * 4];
    for (row, line) in lines.iter().enumerate() {
        let (w, h, mask) = fb_win::glyphs::rasterize(line, 600).unwrap();
        for y in 0..h * 2 {
            for x in 0..w * 2 {
                let offset = ((row * 80 + 40 + y as usize) * 1280 + 40 + x as usize) * 4;
                pixels[offset..offset + 3].fill(255 - mask[(y / 2 * w + x / 2) as usize]);
            }
        }
    }
    (input, pixels)
}

#[test]
#[ignore = "Requires staged Windows OCR worker with English recognition"]
fn english_ocr_anchors() {
    let (_, pixels) = english_fixture();
    let worker = std::env::var_os("FLOATBEAN_TEST_WORKER").unwrap();
    let mut client = Client::new(worker.into());
    let ticket = OcrTicket::new(1, 7, 8, 1);
    client
        .submit(Job::ocr(ticket, 1280, 720, &pixels).unwrap())
        .unwrap();
    let start = Instant::now();
    loop {
        if let Some((route, result)) = client.poll() {
            client.shutdown();
            assert_eq!(route, ticket);
            let Outcome::Recognized(text) = result else {
                panic!("OCR failed")
            };
            assert!(
                text.contains("garden") && text.contains("soon"),
                "Synthetic fixture: {text}"
            );
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(55));
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
#[ignore = "Requires staged Hy-MT3 worker"]
fn technical_literals_through_worker() {
    use fb_language::Language;
    let worker = std::env::var_os("FLOATBEAN_TEST_WORKER").unwrap();
    let mut client = Client::new(worker.into());
    let mut failures = 0;
    for (i, (target, input, expected)) in [
        (
            Language::Chinese,
            r"Cannot read D:\Cache\job_42.log.",
            r"D:\Cache\job_42.log",
        ),
        (
            Language::Chinese,
            "Do not remove /var/lib/app/state.db.",
            "/var/lib/app/state.db",
        ),
        (
            Language::Chinese,
            "Call refreshToken() to continue.",
            "refreshToken()",
        ),
        (
            Language::English,
            r"无法读取 D:\Cache\job_42.log。",
            r"D:\Cache\job_42.log",
        ),
        (
            Language::English,
            "请勿删除 /var/lib/app/state.db。",
            "/var/lib/app/state.db",
        ),
        (
            Language::English,
            "调用 refreshToken() 继续。",
            "refreshToken()",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let ticket = OcrTicket::new(1, 7, 8, i as u64 + 1);
        client
            .submit(
                Job::translate(
                    ticket,
                    target.opposite().unwrap(),
                    target,
                    "hy-mt3-1.8b-ort-int4-v1",
                    input,
                )
                .unwrap(),
            )
            .unwrap();
        let start = Instant::now();
        loop {
            if let Some((route, outcome)) = client.poll() {
                assert_eq!(route, ticket);
                let Outcome::Translated(text) = outcome else {
                    panic!("translation failed")
                };
                println!("{input} -> {text}");
                failures +=
                    usize::from(text.matches(expected).count() != 1 || text.contains("拨打"));
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(55));
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    client.shutdown();
    assert_eq!(failures, 0);
}

#[test]
#[ignore = "Resource comparison with staged Windows OCR worker"]
fn ocr_resources() {
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::io::Write;
    let (w, h, mask) = fb_win::glyphs::rasterize("系统设置 12345   Request", 400).unwrap();
    let mut log = std::fs::File::create_new(std::env::var_os("FB_BENCH_CSV").unwrap()).unwrap();
    writeln!(log, "width,height,trial,elapsed_us,ok,output_hash").unwrap();
    let mut errors = 0;
    for (width, height) in [(1280, 720), (3840, 2160)] {
        let mut pixels = vec![255; (width * height * 4) as usize];
        for y in 0..h * 3 {
            for x in 0..w * 3 {
                let offset = (((y + 36) * width + x + 36) * 4) as usize;
                pixels[offset..offset + 3].fill(255 - mask[(y / 3 * w + x / 3) as usize]);
            }
        }
        let mut client = Client::new(std::env::var_os("FLOATBEAN_TEST_WORKER").unwrap().into());
        for i in 0..=20 {
            let ticket = OcrTicket::new(1, 7, 8, i + 1);
            let start = Instant::now();
            client
                .submit(Job::ocr(ticket, width, height, &pixels).unwrap())
                .unwrap();
            let mut hash = DefaultHasher::new();
            let ok = loop {
                if let Some((route, result)) = client.poll() {
                    let Outcome::Recognized(value) = result else {
                        break false;
                    };
                    value.hash(&mut hash);
                    let s = value.replace(' ', "");
                    break route == ticket
                        && s.contains("设置")
                        && s.contains("12345")
                        && s.contains("Request");
                }
                assert!(start.elapsed() < Duration::from_secs(16));
                std::thread::sleep(Duration::from_millis(1));
            };
            writeln!(
                log,
                "{width},{height},{i},{},{ok},{:016x}",
                start.elapsed().as_micros(),
                hash.finish()
            )
            .unwrap();
            errors += usize::from(!ok);
        }
        client.shutdown();
    }
    assert_eq!(errors, 0);
}

#[test]
#[ignore = "Real Hy-MT3 model and a full 60-second idle interval"]
fn translation_idle_release() {
    use fb_language::Language;
    let mut client = Client::new(std::env::var_os("FLOATBEAN_TEST_WORKER").unwrap().into());
    let ticket = |id| OcrTicket::new(1, 7, 8, id);
    let job = |id| {
        Job::translate(
            ticket(id),
            Language::English,
            Language::Chinese,
            "hy-mt3-1.8b-ort-int4-v1",
            "The garden opens early every morning.",
        )
        .unwrap()
    };
    let start = Instant::now();
    for id in 1..=3 {
        client.submit(job(id)).unwrap();
    }
    assert_eq!(
        client.submit(job(4)).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let epoch = client.epoch();
    let mut previous = start;
    for id in 1..=3 {
        loop {
            if let Some((route, result)) = client.poll() {
                assert_eq!(route, ticket(id));
                assert!(
                    matches!(result, Outcome::Translated(ref s) if fb_language::detect_language(s)==Some(Language::Chinese))
                );
                assert_eq!(client.epoch(), epoch);
                println!(
                    "job={id} epoch={epoch} interval_ms={}",
                    previous.elapsed().as_millis()
                );
                previous = Instant::now();
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(80));
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    while client.ready() {
        assert!(client.poll().is_none());
        assert!(previous.elapsed() < Duration::from_secs(65));
        std::thread::sleep(Duration::from_millis(10));
    }
    println!("idle_ms={}", previous.elapsed().as_millis());
    assert!(previous.elapsed() >= Duration::from_millis(59900));
}
