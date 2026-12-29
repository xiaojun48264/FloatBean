//! Native OCR entry for the language worker. No window, capture or clipboard handles cross this ABI.
use windows::{
    Globalization::Language,
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::HSTRING,
};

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
fn recognize(engine: &OcrEngine, w: u32, h: u32, rgba: &[u8]) -> windows::core::Result<String> {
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
    let result = engine.RecognizeAsync(&bitmap)?.join()?;
    Ok(result.Text()?.to_string())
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
