//! Native OCR entry for the language worker. No window, capture or clipboard handles cross this ABI.
use windows::{
    Globalization::Language,
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::{OcrEngine, OcrResult},
    Storage::Streams::DataWriter,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::HSTRING,
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct RecognizedLine {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    text: String,
}

// The worker owns one apartment on its pipe thread from probe to release.
// Uninitialize before FreeLibrary, never in a DLL thread-local destructor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn floatbean_ocr_close_v1() {
    unsafe { RoUninitialize() }
}
fn engine() -> Option<OcrEngine> {
    for tag in ["zh-Hans-CN", "en-US", "en-GB"] {
        if let Ok(language) = Language::CreateLanguage(&HSTRING::from(tag))
            && let Ok(engine) = OcrEngine::TryCreateFromLanguage(&language)
        {
            return Some(engine);
        }
    }
    None
}
fn recognize_result(
    engine: &OcrEngine,
    w: u32,
    h: u32,
    rgba: &[u8],
) -> windows::core::Result<OcrResult> {
    let mut bgra = rgba.to_owned();
    for px in bgra.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
        px[3] = 255;
    }
    let writer = DataWriter::new()?;
    writer.WriteBytes(&bgra)?;
    drop(bgra); // The writer owns its copy before SoftwareBitmap allocates another.
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &writer.DetachBuffer()?,
        BitmapPixelFormat::Bgra8,
        w as i32,
        h as i32,
    )?;
    engine.RecognizeAsync(&bitmap)?.join()
}
fn recognize(engine: &OcrEngine, w: u32, h: u32, rgba: &[u8]) -> windows::core::Result<String> {
    Ok(recognize_lines(engine, w, h, rgba)?
        .into_iter()
        .map(|line| line.text)
        .collect::<Vec<_>>()
        .join("\n"))
}

struct Word {
    text: String,
    left: f32,
    right: f32,
    height: f32,
}

fn cjk(ch: char) -> bool {
    matches!(ch, '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'
        | '\u{ff01}'..='\u{ff60}' | '\u{20000}'..='\u{323af}')
}

// Windows may insert a space between every recognized word, even when its
// Chinese recognizer reports individual glyphs. Only remove separators that
// align with the word boxes; keep the original for ambiguous or RTL layouts.
fn joined_line(raw: &str, words: &[Word]) -> String {
    let mut rest = raw;
    let mut out = String::with_capacity(raw.len());
    for (i, word) in words.iter().enumerate() {
        let tail = rest.trim_start_matches(' ');
        let Some(next) = tail.strip_prefix(&word.text) else {
            return raw.to_owned();
        };
        let separator = &rest[..rest.len() - tail.len()];
        if i > 0
            && separator.is_empty()
            && word.left - words[i - 1].right > 0.65 * words[i - 1].height.max(word.height)
        {
            // A clear column gap may have no separator in Windows' text.
            out.push(' ');
        } else if i == 0 || separator != " " || !touching(&words[i - 1], word) {
            out.push_str(separator);
        }
        out.push_str(&word.text);
        rest = next;
    }
    out.push_str(rest);
    out
}

fn touching(left: &Word, right: &Word) -> bool {
    let (Some(a), Some(b)) = (left.text.chars().next_back(), right.text.chars().next()) else {
        return false;
    };
    let gap = right.left - left.right;
    let em = left.height.max(right.height);
    if right.left < left.left || gap < -0.25 * em || em <= 0. {
        return false;
    }
    let ratio = match (cjk(a), cjk(b)) {
        (true, true) => 0.3,
        (true, false) | (false, true) => 0.2,
        // Preserve normal Latin word boundaries, even in a condensed font.
        _ if left.text.len() == 1
            && right.text.len() == 1
            && a.is_ascii_alphanumeric()
            && b.is_ascii_alphanumeric() =>
        {
            0.16
        }
        _ => return false,
    };
    gap <= em * ratio
}

fn recognize_lines(
    engine: &OcrEngine,
    w: u32,
    h: u32,
    rgba: &[u8],
) -> windows::core::Result<Vec<RecognizedLine>> {
    let result = recognize_result(engine, w, h, rgba)?;
    let lines = result.Lines()?;
    let mut out = Vec::new();
    for line in lines {
        let text = line.Text()?.to_string();
        if text.trim().is_empty() {
            continue;
        }
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut words = Vec::new();
        for word in line.Words()? {
            let rect = word.BoundingRect()?;
            if !rect.X.is_finite()
                || !rect.Y.is_finite()
                || !rect.Width.is_finite()
                || !rect.Height.is_finite()
            {
                continue;
            }
            min_x = min_x.min(rect.X);
            min_y = min_y.min(rect.Y);
            max_x = max_x.max(rect.X + rect.Width);
            max_y = max_y.max(rect.Y + rect.Height);
            words.push(Word {
                text: word.Text()?.to_string(),
                left: rect.X,
                right: rect.X + rect.Width,
                height: rect.Height,
            });
        }
        if words.is_empty() {
            continue;
        }
        let x0 = (min_x.floor() as i64).clamp(0, w as i64) as i32;
        let y0 = (min_y.floor() as i64).clamp(0, h as i64) as i32;
        let x1 = (max_x.ceil() as i64).clamp(0, w as i64) as i32;
        let y1 = (max_y.ceil() as i64).clamp(0, h as i64) as i32;
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        out.push(RecognizedLine {
            x: x0,
            y: y0,
            width: (x1 - x0) as u32,
            height: (y1 - y0) as u32,
            text: joined_line(&text, &words),
        });
    }
    Ok(out)
}
fn encode_lines(lines: &[RecognizedLine]) -> Option<Vec<u8>> {
    let count = u32::try_from(lines.len()).ok()?;
    let mut total = 4usize;
    for line in lines {
        let _ = u32::try_from(line.text.len()).ok()?;
        total = total.checked_add(20)?.checked_add(line.text.len())?;
    }
    let _ = isize::try_from(total).ok()?;
    let mut encoded = Vec::with_capacity(total);
    encoded.extend_from_slice(&count.to_le_bytes());
    for line in lines {
        encoded.extend_from_slice(&line.x.to_le_bytes());
        encoded.extend_from_slice(&line.y.to_le_bytes());
        encoded.extend_from_slice(&line.width.to_le_bytes());
        encoded.extend_from_slice(&line.height.to_le_bytes());
        encoded.extend_from_slice(&(line.text.len() as u32).to_le_bytes());
        encoded.extend_from_slice(line.text.as_bytes());
    }
    Some(encoded)
}

/// A zero-sized call probes availability. Otherwise return the byte count or -1.
/// # Safety
/// Input must have w*h*4 readable bytes, output must have capacity writable bytes.
/// Both buffers belong to the caller and remain valid only during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn floatbean_ocr_v1(
    w: u32,
    h: u32,
    input: *const u8,
    output: *mut u8,
    capacity: usize,
) -> isize {
    std::panic::catch_unwind(|| {
        if w == 0 && h == 0 {
            unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.ok()?;
            if engine().is_some() {
                return Some(0);
            }
            unsafe { RoUninitialize() };
            return None;
        }
        let engine = engine()?;
        let max = OcrEngine::MaxImageDimension().ok()?.min(8192);
        if w == 0
            || h == 0
            || w > max
            || h > max
            || w * h > 16 * 1024 * 1024
            || input.is_null()
            || output.is_null()
        {
            return None;
        }
        let pixels = unsafe { std::slice::from_raw_parts(input, (w * h * 4) as usize) };
        let text = recognize(&engine, w, h, pixels).ok()?;
        if text.len() > capacity {
            return None;
        }
        unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), output, text.len()) };
        Some(text.len() as isize)
    })
    .ok()
    .flatten()
    .unwrap_or(-1)
}

/// A zero-sized call probes availability. Otherwise return encoded line-layout bytes or -1.
/// # Safety
/// Input must have w*h*4 readable bytes, output must have capacity writable bytes.
/// Both buffers belong to the caller and remain valid only during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn floatbean_ocr_layout_v1(
    w: u32,
    h: u32,
    input: *const u8,
    output: *mut u8,
    capacity: usize,
) -> isize {
    std::panic::catch_unwind(|| {
        if w == 0 && h == 0 {
            unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.ok()?;
            if engine().is_some() {
                return Some(0);
            }
            unsafe { RoUninitialize() };
            return None;
        }
        let engine = engine()?;
        let max = OcrEngine::MaxImageDimension().ok()?.min(8192);
        if w == 0
            || h == 0
            || w > max
            || h > max
            || w * h > 16 * 1024 * 1024
            || input.is_null()
            || output.is_null()
        {
            return None;
        }
        let pixels = unsafe { std::slice::from_raw_parts(input, (w * h * 4) as usize) };
        let lines = recognize_lines(&engine, w, h, pixels).ok()?;
        let encoded = encode_lines(&lines)?;
        if encoded.len() > capacity {
            return None;
        }
        unsafe { std::ptr::copy_nonoverlapping(encoded.as_ptr(), output, encoded.len()) };
        Some(encoded.len() as isize)
    })
    .ok()
    .flatten()
    .unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_tight_characters_without_flattening_word_or_column_gaps() {
        let line = |raw: &str, gaps: &[f32]| {
            let mut x = 0.;
            let words = raw
                .split_whitespace()
                .enumerate()
                .map(|(i, text)| {
                    let left = x;
                    let right = x + 18.;
                    x = right + gaps.get(i).copied().unwrap_or(2.);
                    Word {
                        text: text.into(),
                        left,
                        right,
                        height: 20.,
                    }
                })
                .collect::<Vec<_>>();
            joined_line(raw, &words)
        };
        assert_eq!(line("浮 豆 截 图 ， 测 试", &[]), "浮豆截图，测试");
        assert_eq!(
            line("C P U 使 用 率 50%", &[2., 2., 9., 2., 2., 9.]),
            "CPU 使用率 50%"
        );
        assert_eq!(
            line("H e l l o W o r l d", &[2., 2., 2., 2., 9.]),
            "Hello World"
        );
        assert_eq!(line("列 一 列 二", &[2., 30.]), "列一 列二");
        assert_eq!(
            line("Windows 11 Hello World", &[]),
            "Windows 11 Hello World"
        );
        assert_eq!(line("浮  豆", &[]), "浮  豆");
        let words = [
            Word {
                text: "日期".into(),
                left: 0.,
                right: 40.,
                height: 20.,
            },
            Word {
                text: "时间".into(),
                left: 80.,
                right: 120.,
                height: 20.,
            },
        ];
        assert_eq!(joined_line("日期时间", &words), "日期 时间");
    }

    struct WinRtGuard;
    impl Drop for WinRtGuard {
        fn drop(&mut self) {
            unsafe { RoUninitialize() };
        }
    }

    #[test]
    fn recognize_lines_returns_bounding_box_near_rendered_text() {
        let _guard = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
            .ok()
            .map(|()| WinRtGuard);
        let Some(engine) = engine() else {
            return;
        };
        let (gw, gh, cov) = crate::glyphs::rasterize_sized("Hello World", 400, 36).unwrap();
        let canvas_w = 500u32;
        let canvas_h = 160u32;
        let offset_x = 40u32;
        let offset_y = 50u32;
        let mut rgba = vec![255u8; (canvas_w * canvas_h * 4) as usize];
        for y in 0..gh {
            for x in 0..gw {
                let alpha = cov[(y * gw + x) as usize];
                let shade = 255u8.saturating_sub(alpha);
                let dst = (((offset_y + y) * canvas_w + (offset_x + x)) * 4) as usize;
                rgba[dst] = shade;
                rgba[dst + 1] = shade;
                rgba[dst + 2] = shade;
                rgba[dst + 3] = 255;
            }
        }
        let lines = recognize_lines(&engine, canvas_w, canvas_h, &rgba).unwrap();
        assert!(!lines.is_empty(), "expected at least one OCR line");
        let line = &lines[0];
        assert!(line.width > 0 && line.height > 0);
        assert!(
            line.x >= (offset_x as i32 - 20) && line.x <= (offset_x as i32 + 40),
            "unexpected line.x: {line:?}"
        );
        assert!(
            line.y >= (offset_y as i32 - 20) && line.y <= (offset_y as i32 + 40),
            "unexpected line.y: {line:?}"
        );
    }
}
