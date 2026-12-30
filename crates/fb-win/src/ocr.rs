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
    Ok(recognize_result(engine, w, h, rgba)?.Text()?.to_string())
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
        let mut has_word = false;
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
            has_word = true;
        }
        if !has_word {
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
            text,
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
