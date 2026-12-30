//! Only the language executable loads an engine. Resolve the versioned ABI from
//! the installation directory, never from PATH or the document's directory.
use fb_language::{MaskedCrop, OcrFailure, OcrLine, Recognizer};

#[derive(Default)]
pub struct NativeOcr {
    #[cfg(windows)]
    engine: Option<loader::Engine>,
}
impl NativeOcr {
    pub fn load() -> Self {
        Self {
            #[cfg(windows)]
            engine: loader::Engine::open(),
        }
    }
}
impl Recognizer for NativeOcr {
    fn available(&self) -> bool {
        #[cfg(windows)]
        return self.engine.is_some();
        #[cfg(not(windows))]
        false
    }
    fn recognize(&mut self, crop: &MaskedCrop) -> Result<String, OcrFailure> {
        #[cfg(windows)]
        if let Some(engine) = &self.engine {
            return engine.run(crop);
        }
        let _ = crop;
        Err(OcrFailure::ResourceMissing)
    }
    fn recognize_lines(&mut self, crop: &MaskedCrop) -> Result<Vec<OcrLine>, OcrFailure> {
        #[cfg(windows)]
        if let Some(engine) = &self.engine {
            return engine.run_lines(crop);
        }
        let _ = crop;
        Err(OcrFailure::ResourceMissing)
    }
}

#[cfg(windows)]
mod loader {
    use super::*;
    use std::{ffi::c_void, os::windows::ffi::OsStrExt, ptr};

    type Entry = unsafe extern "C" fn(u32, u32, *const u8, *mut u8, usize) -> isize;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(path: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, symbol: *const u8) -> *mut c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
    }

    struct Module(*mut c_void);
    impl Drop for Module {
        fn drop(&mut self) {
            unsafe {
                FreeLibrary(self.0);
            }
        }
    }
    pub struct Engine {
        _module: Module,
        entry: Entry,
        layout_entry: Option<Entry>,
        close: unsafe extern "C" fn(),
    }
    impl Drop for Engine {
        fn drop(&mut self) {
            unsafe { (self.close)() }
        }
    }
    impl Engine {
        pub fn open() -> Option<Self> {
            let path = std::env::current_exe().ok()?.with_file_name("fb_win.dll");
            let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
            // LOAD_LIBRARY_SEARCH_SYSTEM32 restricts dependent DLL resolution.
            let handle = unsafe { LoadLibraryExW(path.as_ptr(), ptr::null_mut(), 0x800) };
            if handle.is_null() {
                return None;
            }
            let module = Module(handle);
            let addr = unsafe { GetProcAddress(handle, c"floatbean_ocr_v1".as_ptr().cast()) };
            let release =
                unsafe { GetProcAddress(handle, c"floatbean_ocr_close_v1".as_ptr().cast()) };
            if addr.is_null() || release.is_null() {
                return None;
            }
            // The module is kept alive for the lifetime of this function pointer.
            let entry = unsafe { std::mem::transmute::<*mut c_void, Entry>(addr) };
            if unsafe { entry(0, 0, ptr::null(), ptr::null_mut(), 0) } != 0 {
                return None;
            }
            let layout_addr =
                unsafe { GetProcAddress(handle, c"floatbean_ocr_layout_v1".as_ptr().cast()) };
            let layout_entry = (!layout_addr.is_null())
                .then(|| unsafe { std::mem::transmute::<*mut c_void, Entry>(layout_addr) });
            let close =
                unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn()>(release) };
            Some(Self {
                _module: module,
                entry,
                layout_entry,
                close,
            })
        }
        pub fn run(&self, crop: &MaskedCrop) -> Result<String, OcrFailure> {
            let mut text = vec![0; fb_wire::MAX_TEXT_PAYLOAD];
            let n = unsafe {
                (self.entry)(
                    crop.width(),
                    crop.height(),
                    crop.rgba8().as_ptr(),
                    text.as_mut_ptr(),
                    text.len(),
                )
            };
            if n < 0 || n as usize > text.len() {
                return Err(OcrFailure::ProcessUnavailable);
            }
            text.truncate(n as usize);
            String::from_utf8(text).map_err(|_| OcrFailure::Protocol)
        }
        pub fn run_lines(&self, crop: &MaskedCrop) -> Result<Vec<OcrLine>, OcrFailure> {
            let Some(layout_entry) = self.layout_entry else {
                let text = self.run(crop)?;
                return if text.is_empty() {
                    Ok(Vec::new())
                } else {
                    Ok(vec![OcrLine {
                        x: 0,
                        y: 0,
                        width: crop.width(),
                        height: crop.height(),
                        text,
                    }])
                };
            };
            let mut buf = vec![0; fb_wire::MAX_TEXT_PAYLOAD];
            let n = unsafe {
                layout_entry(
                    crop.width(),
                    crop.height(),
                    crop.rgba8().as_ptr(),
                    buf.as_mut_ptr(),
                    buf.len(),
                )
            };
            if n < 0 || n as usize > buf.len() {
                return Err(OcrFailure::ProcessUnavailable);
            }
            decode_native_layout(&buf[..n as usize])
        }
    }

    fn decode_native_layout(bytes: &[u8]) -> Result<Vec<OcrLine>, OcrFailure> {
        if bytes.len() < 4 {
            return Err(OcrFailure::Protocol);
        }
        let count = u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize;
        if count > fb_wire::MAX_OCR_LAYOUT_LINES {
            return Err(OcrFailure::Protocol);
        }
        let mut lines = Vec::with_capacity(count);
        let mut offset = 4usize;
        for _ in 0..count {
            let header_end = offset.checked_add(20).ok_or(OcrFailure::Protocol)?;
            if header_end > bytes.len() {
                return Err(OcrFailure::Protocol);
            }
            let x = i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
            let y = i32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap());
            let width = u32::from_le_bytes(bytes[offset + 8..offset + 12].try_into().unwrap());
            let height = u32::from_le_bytes(bytes[offset + 12..offset + 16].try_into().unwrap());
            let text_len =
                u32::from_le_bytes(bytes[offset + 16..header_end].try_into().unwrap()) as usize;
            let text_end = header_end
                .checked_add(text_len)
                .ok_or(OcrFailure::Protocol)?;
            if text_end > bytes.len() {
                return Err(OcrFailure::Protocol);
            }
            let text = std::str::from_utf8(&bytes[header_end..text_end])
                .map_err(|_| OcrFailure::Protocol)?
                .to_owned();
            lines.push(OcrLine {
                x,
                y,
                width,
                height,
                text,
            });
            offset = text_end;
        }
        if offset != bytes.len() {
            return Err(OcrFailure::Protocol);
        }
        Ok(lines)
    }
}
