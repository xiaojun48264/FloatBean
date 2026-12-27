//! Only the language executable loads an engine. Resolve the versioned ABI from
//! the installation directory, never from PATH or the document's directory.
use fb_language::{MaskedCrop, OcrFailure, Recognizer};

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
    type Translate = unsafe extern "C" fn(u8, *const u8, usize, *mut u8, usize) -> isize;
    pub fn translator() -> Option<Translate> {
        let path = std::env::current_exe()
            .ok()?
            .with_file_name("fb_marian.dll");
        let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let handle = unsafe { LoadLibraryExW(path.as_ptr(), ptr::null_mut(), 0x800) };
        if handle.is_null() {
            return None;
        }
        let addr = unsafe { GetProcAddress(handle, c"floatbean_translate_v1".as_ptr().cast()) };
        let identity =
            unsafe { GetProcAddress(handle, c"floatbean_marian_identity_v1".as_ptr().cast()) };
        if addr.is_null() || identity.is_null() {
            unsafe { FreeLibrary(handle) };
            return None;
        }
        let identify =
            unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut u8)>(identity) };
        let mut digest = [0; 32];
        unsafe { identify(digest.as_mut_ptr()) };
        if digest != fb_language::translation::engine_digest() {
            unsafe { FreeLibrary(handle) };
            return None;
        }
        // Process lifetime: unloading ORT on a loader thread can deadlock.
        Some(unsafe { std::mem::transmute::<*mut c_void, Translate>(addr) })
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
            let close =
                unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn()>(release) };
            Some(Self {
                _module: module,
                entry,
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
    }
}

use fb_language::{Language, TranslationFailure, Translator};
pub struct Marian {
    #[cfg(windows)]
    entry: unsafe extern "C" fn(u8, *const u8, usize, *mut u8, usize) -> isize,
}
impl Marian {
    pub fn open() -> Option<Self> {
        #[cfg(windows)]
        return Some(Self {
            entry: loader::translator()?,
        });
        #[cfg(not(windows))]
        None
    }
    pub fn load(&self, target: Language) -> bool {
        #[cfg(windows)]
        return unsafe {
            (self.entry)(
                target.wire_code(),
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                0,
            )
        } == 0;
        #[cfg(not(windows))]
        false
    }
}
impl Translator for Marian {
    fn translate(
        &mut self,
        source: Language,
        target: Language,
        text: &str,
    ) -> Result<String, TranslationFailure> {
        if text.trim().is_empty() {
            return Err(TranslationFailure::EmptyInput);
        }
        if source.opposite() != Some(target) {
            return Err(TranslationFailure::UnsupportedDirection);
        }
        #[cfg(windows)]
        {
            let mut buf = vec![0; fb_wire::MAX_TEXT_PAYLOAD];
            let count = unsafe {
                (self.entry)(
                    target.wire_code(),
                    text.as_ptr(),
                    text.len(),
                    buf.as_mut_ptr(),
                    buf.len(),
                )
            };
            if count <= 0 || count as usize > buf.len() {
                return Err(TranslationFailure::Translator);
            }
            buf.truncate(count as usize);
            String::from_utf8(buf).map_err(|_| TranslationFailure::Translator)
        }
        #[cfg(not(windows))]
        Err(TranslationFailure::ResourceMissing)
    }
}
