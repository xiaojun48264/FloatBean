//! Native Hy-MT3 backend.  The package is deliberately discovered at runtime so a
//! development checkout never accidentally embeds model bytes.
use fb_language::translation::{Language, TranslationFailure, Translator};
use fb_language::translation::{hy_mt3_files, hy_mt3_resources_present};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptCreateHash(
        alg: usize,
        handle: *mut usize,
        object: *mut u8,
        size: u32,
        secret: *const u8,
        len: u32,
        flags: u32,
    ) -> i32;
    fn BCryptHashData(handle: usize, data: *const u8, len: u32, flags: u32) -> i32;
    fn BCryptFinishHash(handle: usize, out: *mut u8, len: u32, flags: u32) -> i32;
    fn BCryptDestroyHash(handle: usize) -> i32;
}

fn sha256(mut reader: impl Read) -> std::io::Result<String> {
    struct Hash(usize);
    impl Drop for Hash {
        fn drop(&mut self) {
            unsafe {
                BCryptDestroyHash(self.0);
            }
        }
    }
    fn check(status: i32) -> std::io::Result<()> {
        if status < 0 {
            Err(std::io::Error::other("CNG hash failed"))
        } else {
            Ok(())
        }
    }
    // Windows 10+ BCRYPT_SHA256_ALG_HANDLE pseudo-handle from bcrypt.h.
    const SHA256: usize = 0x41;
    let mut handle = 0;
    unsafe {
        check(BCryptCreateHash(
            SHA256,
            &mut handle,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
            0,
            0,
        ))?;
    }
    let hash = Hash(handle);
    let mut buf = vec![0; 1024 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        unsafe {
            check(BCryptHashData(hash.0, buf.as_ptr(), n as u32, 0))?;
        }
    }
    let mut digest = [0u8; 32];
    unsafe {
        check(BCryptFinishHash(hash.0, digest.as_mut_ptr(), 32, 0))?;
    }
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

#[derive(Debug)]
pub enum ResourceError {
    Missing,
    InvalidManifest,
    Digest,
    RuntimeMissing,
}
fn verify_package(root: &Path) -> Result<(), ResourceError> {
    if !hy_mt3_resources_present(root) {
        return Err(ResourceError::InvalidManifest);
    }
    for (name, _, expected) in hy_mt3_files().ok_or(ResourceError::InvalidManifest)? {
        let digest = fs::File::open(root.join(name))
            .and_then(sha256)
            .map_err(|_| ResourceError::Missing)?;
        if digest != expected {
            return Err(ResourceError::Digest);
        }
    }
    Ok(())
}

pub struct LazyModel {
    root: PathBuf,
    engine: Option<HyMt3>,
}
impl LazyModel {
    pub fn installed() -> Option<Self> {
        let root = std::env::current_exe()
            .ok()?
            .with_file_name("language")
            .join("hy-mt3");
        hy_mt3_resources_present(&root).then_some(Self { root, engine: None })
    }
}
impl Translator for LazyModel {
    fn translate(
        &mut self,
        source: Language,
        target: Language,
        text: &str,
    ) -> Result<String, TranslationFailure> {
        if self.engine.is_none() {
            self.engine =
                Some(HyMt3::open_at(&self.root).map_err(|_| TranslationFailure::ResourceCorrupt)?);
        }
        self.engine
            .as_mut()
            .unwrap()
            .translate(source, target, text)
    }
}

pub struct HyMt3 {
    #[cfg(windows)]
    api: GenAiApi,
    #[cfg(windows)]
    model: *mut OgaModel,
    #[cfg(windows)]
    tokenizer: *mut OgaTokenizer,
}

#[cfg(windows)]
#[repr(C)]
struct OgaConfig;
#[cfg(windows)]
#[repr(C)]
struct OgaModel;
#[cfg(windows)]
#[repr(C)]
struct OgaTokenizer;
#[cfg(windows)]
#[repr(C)]
struct OgaSequences;
#[cfg(windows)]
#[repr(C)]
struct OgaGeneratorParams;
#[cfg(windows)]
#[repr(C)]
struct OgaGenerator;
#[cfg(windows)]
#[repr(C)]
struct OgaResult;

#[cfg(windows)]
type CreateConfigFn = unsafe extern "system" fn(*const i8, *mut *mut OgaConfig) -> *mut OgaResult;
#[cfg(windows)]
type CreateModelFn = unsafe extern "system" fn(*const i8, *mut *mut OgaModel) -> *mut OgaResult;
#[cfg(windows)]
type CreateTokenizerFn =
    unsafe extern "system" fn(*const OgaModel, *mut *mut OgaTokenizer) -> *mut OgaResult;
#[cfg(windows)]
type CreateParamsFn =
    unsafe extern "system" fn(*const OgaModel, *mut *mut OgaGeneratorParams) -> *mut OgaResult;
#[cfg(windows)]
type SetSearchNumberFn =
    unsafe extern "system" fn(*mut OgaGeneratorParams, *const i8, f64) -> *mut OgaResult;
type SetSearchBoolFn =
    unsafe extern "system" fn(*mut OgaGeneratorParams, *const i8, bool) -> *mut OgaResult;
type CreateGeneratorFn = unsafe extern "system" fn(
    *const OgaModel,
    *const OgaGeneratorParams,
    *mut *mut OgaGenerator,
) -> *mut OgaResult;
#[cfg(windows)]
type CreateSequencesFn = unsafe extern "system" fn(*mut *mut OgaSequences) -> *mut OgaResult;
#[cfg(windows)]
type EncodeFn =
    unsafe extern "system" fn(*const OgaTokenizer, *const i8, *mut OgaSequences) -> *mut OgaResult;
#[cfg(windows)]
type SequenceCountFn = unsafe extern "system" fn(*const OgaSequences, usize) -> usize;
type SequenceDataFn = unsafe extern "system" fn(*const OgaSequences, usize) -> *const i32;
type AppendTokensFn =
    unsafe extern "system" fn(*mut OgaGenerator, *const i32, usize) -> *mut OgaResult;
#[cfg(windows)]
type GenerateFn = unsafe extern "system" fn(*mut OgaGenerator) -> *mut OgaResult;
#[cfg(windows)]
type IsDoneFn = unsafe extern "system" fn(*mut OgaGenerator) -> bool;
#[cfg(windows)]
type SeqCountFn = unsafe extern "system" fn(*const OgaGenerator, usize) -> usize;
#[cfg(windows)]
type SeqDataFn = unsafe extern "system" fn(*const OgaGenerator, usize) -> *const i32;
#[cfg(windows)]
type DecodeFn = unsafe extern "system" fn(
    *const OgaTokenizer,
    *const i32,
    usize,
    *mut *const i8,
) -> *mut OgaResult;
#[cfg(windows)]
type DestroyConfigFn = unsafe extern "system" fn(*mut OgaConfig);
#[cfg(windows)]
type DestroyModelFn = unsafe extern "system" fn(*mut OgaModel);
#[cfg(windows)]
type DestroyTokenizerFn = unsafe extern "system" fn(*mut OgaTokenizer);
#[cfg(windows)]
type DestroyParamsFn = unsafe extern "system" fn(*mut OgaGeneratorParams);
#[cfg(windows)]
type DestroyGeneratorFn = unsafe extern "system" fn(*mut OgaGenerator);
#[cfg(windows)]
type DestroySequencesFn = unsafe extern "system" fn(*mut OgaSequences);
#[cfg(windows)]
type DestroyResultFn = unsafe extern "system" fn(*mut OgaResult);
#[cfg(windows)]
type DestroyStringFn = unsafe extern "system" fn(*const i8);

/// Dynamically resolved ORT GenAI entry points. Keeping this table explicit avoids linking
/// the optional runtime into the language worker and permits an offline resource audit.
#[derive(Debug, Clone, Copy)]
pub struct GenAiApi {
    pub create_config: usize,
    pub create_model: usize,
    pub create_tokenizer: usize,
    pub create_params: usize,
    pub create_generator: usize,
    #[cfg(windows)]
    set_search_number: SetSearchNumberFn,
    #[cfg(windows)]
    set_search_bool: SetSearchBoolFn,
    #[cfg(windows)]
    create_sequences: CreateSequencesFn,
    #[cfg(windows)]
    encode: EncodeFn,
    seqs_count: SequenceCountFn,
    seqs_data: SequenceDataFn,
    #[cfg(windows)]
    append_tokens: AppendTokensFn,
    #[cfg(windows)]
    generate: GenerateFn,
    #[cfg(windows)]
    is_done: IsDoneFn,
    #[cfg(windows)]
    seq_count: SeqCountFn,
    #[cfg(windows)]
    seq_data: SeqDataFn,
    #[cfg(windows)]
    decode: DecodeFn,
    #[cfg(windows)]
    destroy_config: DestroyConfigFn,
    #[cfg(windows)]
    destroy_model: DestroyModelFn,
    #[cfg(windows)]
    destroy_tokenizer: DestroyTokenizerFn,
    #[cfg(windows)]
    destroy_params: DestroyParamsFn,
    #[cfg(windows)]
    destroy_generator: DestroyGeneratorFn,
    #[cfg(windows)]
    destroy_sequences: DestroySequencesFn,
    #[cfg(windows)]
    destroy_result: DestroyResultFn,
    #[cfg(windows)]
    destroy_string: DestroyStringFn,
    #[cfg(windows)]
    _library: *mut std::ffi::c_void,
}
impl GenAiApi {
    pub fn load(root: &Path) -> Result<Self, ResourceError> {
        let path = root.join("onnxruntime-genai.dll");
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            unsafe {
                let h = LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0x900);
                if h.is_null() {
                    return Err(ResourceError::RuntimeMissing);
                }
                let get = |n: &[u8]| {
                    std::ptr::NonNull::new(GetProcAddress(h, n.as_ptr()))
                        .map(|p| p.as_ptr() as usize)
                        .ok_or(ResourceError::RuntimeMissing)
                };
                macro_rules! f {
                    ($n:literal, $t:ty) => {
                        std::mem::transmute::<usize, $t>(get(concat!($n, "\0").as_bytes())?)
                    };
                }
                Ok(Self {
                    create_config: get(b"OgaCreateConfig\0")?,
                    create_model: get(b"OgaCreateModel\0")?,
                    create_tokenizer: get(b"OgaCreateTokenizer\0")?,
                    create_params: get(b"OgaCreateGeneratorParams\0")?,
                    create_generator: get(b"OgaCreateGenerator\0")?,
                    set_search_number: f!("OgaGeneratorParamsSetSearchNumber", SetSearchNumberFn),
                    set_search_bool: f!("OgaGeneratorParamsSetSearchBool", SetSearchBoolFn),
                    create_sequences: f!("OgaCreateSequences", CreateSequencesFn),
                    encode: f!("OgaTokenizerEncode", EncodeFn),
                    seqs_count: f!("OgaSequencesGetSequenceCount", SequenceCountFn),
                    seqs_data: f!("OgaSequencesGetSequenceData", SequenceDataFn),
                    append_tokens: f!("OgaGenerator_AppendTokens", AppendTokensFn),
                    generate: f!("OgaGenerator_GenerateNextToken", GenerateFn),
                    is_done: f!("OgaGenerator_IsDone", IsDoneFn),
                    seq_count: f!("OgaGenerator_GetSequenceCount", SeqCountFn),
                    seq_data: f!("OgaGenerator_GetSequenceData", SeqDataFn),
                    decode: f!("OgaTokenizerDecode", DecodeFn),
                    destroy_config: f!("OgaDestroyConfig", DestroyConfigFn),
                    destroy_model: f!("OgaDestroyModel", DestroyModelFn),
                    destroy_tokenizer: f!("OgaDestroyTokenizer", DestroyTokenizerFn),
                    destroy_params: f!("OgaDestroyGeneratorParams", DestroyParamsFn),
                    destroy_generator: f!("OgaDestroyGenerator", DestroyGeneratorFn),
                    destroy_sequences: f!("OgaDestroySequences", DestroySequencesFn),
                    destroy_result: f!("OgaDestroyResult", DestroyResultFn),
                    destroy_string: f!("OgaDestroyString", DestroyStringFn),
                    _library: h,
                })
            }
        }
        #[cfg(not(windows))]
        {
            let _ = path;
            Err(ResourceError::RuntimeMissing)
        }
    }
}
#[cfg(windows)]
unsafe extern "system" {
    fn LoadLibraryExW(
        name: *const u16,
        file: *mut std::ffi::c_void,
        flags: u32,
    ) -> *mut std::ffi::c_void;
    fn GetProcAddress(module: *mut std::ffi::c_void, name: *const u8) -> *mut std::ffi::c_void;
}

#[cfg(windows)]
fn check(api: &GenAiApi, result: *mut OgaResult) -> Result<(), ResourceError> {
    if result.is_null() {
        Ok(())
    } else {
        unsafe {
            (api.destroy_result)(result);
        }
        Err(ResourceError::RuntimeMissing)
    }
}

impl HyMt3 {
    pub fn open() -> Result<Self, ResourceError> {
        let exe = std::env::current_exe().map_err(|_| ResourceError::Missing)?;
        Self::open_at(
            exe.parent()
                .unwrap_or(Path::new("."))
                .join("language/hy-mt3"),
        )
    }
    pub fn open_at(root: impl Into<PathBuf>) -> Result<Self, ResourceError> {
        let root = root.into();
        verify_package(&root)?;
        let api = GenAiApi::load(&root)?;
        #[cfg(windows)]
        unsafe {
            let config_path = std::ffi::CString::new(root.to_string_lossy().as_bytes())
                .map_err(|_| ResourceError::RuntimeMissing)?;
            let mut config = std::ptr::null_mut();
            check(
                &api,
                (std::mem::transmute::<usize, CreateConfigFn>(api.create_config))(
                    config_path.as_ptr(),
                    &mut config,
                ),
            )?;
            let mut model = std::ptr::null_mut();
            let result = (std::mem::transmute::<usize, CreateModelFn>(api.create_model))(
                config_path.as_ptr(),
                &mut model,
            );
            (api.destroy_config)(config);
            check(&api, result)?;
            let mut tokenizer = std::ptr::null_mut();
            if let Err(error) = check(
                &api,
                (std::mem::transmute::<usize, CreateTokenizerFn>(api.create_tokenizer))(
                    model,
                    &mut tokenizer,
                ),
            ) {
                (api.destroy_model)(model);
                return Err(error);
            }
            Ok(Self {
                api,
                model,
                tokenizer,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = api;
            Err(ResourceError::RuntimeMissing)
        }
    }
}
#[cfg(windows)]
impl Drop for HyMt3 {
    fn drop(&mut self) {
        unsafe {
            (self.api.destroy_tokenizer)(self.tokenizer);
            (self.api.destroy_model)(self.model);
        }
    }
}
impl Translator for HyMt3 {
    fn translate(
        &mut self,
        source: Language,
        target: Language,
        text: &str,
    ) -> Result<String, TranslationFailure> {
        if text.trim().is_empty() {
            return Err(TranslationFailure::EmptyInput);
        }
        if source == target {
            return Ok(text.into());
        }
        if source == Language::Auto || source.opposite() != Some(target) {
            return Err(TranslationFailure::UnsupportedDirection);
        }
        if target == Language::Chinese {
            return crate::technical::translate(text, |s| self.infer(target, s));
        }
        self.infer(target, text)
    }
}

impl HyMt3 {
    fn infer(&mut self, target: Language, text: &str) -> Result<String, TranslationFailure> {
        #[cfg(windows)]
        unsafe {
            let lang = if target == Language::Chinese {
                "中文"
            } else {
                "英语"
            };
            let prompt = format!(
                "<｜hy_begin▁of▁sentence｜><｜hy_User｜>将以下文本翻译为{lang}，注意只需要输出翻译后的结果，不要额外解释：\n\n{text}<｜hy_Assistant｜>"
            );
            let prompt =
                std::ffi::CString::new(prompt).map_err(|_| TranslationFailure::Translator)?;
            let mut seq = std::ptr::null_mut();
            check(&self.api, (self.api.create_sequences)(&mut seq))
                .map_err(|_| TranslationFailure::Translator)?;
            if check(
                &self.api,
                (self.api.encode)(self.tokenizer, prompt.as_ptr(), seq),
            )
            .is_err()
            {
                (self.api.destroy_sequences)(seq);
                return Err(TranslationFailure::Translator);
            }
            let count = (self.api.seqs_count)(seq, 0);
            let data = (self.api.seqs_data)(seq, 0);
            let mut params = std::ptr::null_mut();
            if check(
                &self.api,
                (std::mem::transmute::<usize, CreateParamsFn>(self.api.create_params))(
                    self.model,
                    &mut params,
                ),
            )
            .is_err()
            {
                (self.api.destroy_sequences)(seq);
                return Err(TranslationFailure::Translator);
            }
            let max_name = std::ffi::CString::new("max_length").unwrap();
            let sample_name = std::ffi::CString::new("do_sample").unwrap();
            if check(
                &self.api,
                (self.api.set_search_number)(params, max_name.as_ptr(), (count + 256) as f64),
            )
            .is_err()
                || check(
                    &self.api,
                    (self.api.set_search_bool)(params, sample_name.as_ptr(), false),
                )
                .is_err()
            {
                (self.api.destroy_params)(params);
                (self.api.destroy_sequences)(seq);
                return Err(TranslationFailure::Translator);
            }
            let mut generator = std::ptr::null_mut();
            if check(
                &self.api,
                (std::mem::transmute::<usize, CreateGeneratorFn>(self.api.create_generator))(
                    self.model,
                    params,
                    &mut generator,
                ),
            )
            .is_err()
            {
                (self.api.destroy_params)(params);
                (self.api.destroy_sequences)(seq);
                return Err(TranslationFailure::Translator);
            }
            (self.api.destroy_params)(params);
            if check(&self.api, (self.api.append_tokens)(generator, data, count)).is_err() {
                (self.api.destroy_generator)(generator);
                (self.api.destroy_sequences)(seq);
                return Err(TranslationFailure::Translator);
            }
            let mut steps = 0;
            while !(self.api.is_done)(generator) && steps < 256 {
                if check(&self.api, (self.api.generate)(generator)).is_err() {
                    (self.api.destroy_generator)(generator);
                    (self.api.destroy_sequences)(seq);
                    return Err(TranslationFailure::Translator);
                }
                steps += 1;
            }
            let n = (self.api.seq_count)(generator, 0);
            let ptr = (self.api.seq_data)(generator, 0);
            let mut out_text = std::ptr::null();
            // GenAI returns the prompt followed by generated tokens.
            let ok = n > count
                && !ptr.is_null()
                && check(
                    &self.api,
                    (self.api.decode)(self.tokenizer, ptr.add(count), n - count, &mut out_text),
                )
                .is_ok();
            let result = if ok && !out_text.is_null() {
                let s = std::ffi::CStr::from_ptr(out_text)
                    .to_string_lossy()
                    .into_owned();
                (self.api.destroy_string)(out_text);
                let s = s
                    .trim()
                    .trim_end_matches("<｜hy_place▁holder▁no▁2｜>")
                    .trim();
                if s.is_empty() {
                    Err(TranslationFailure::Translator)
                } else {
                    Ok(s.to_owned())
                }
            } else {
                Err(TranslationFailure::Translator)
            };
            (self.api.destroy_generator)(generator);
            (self.api.destroy_sequences)(seq);
            result
        }
        #[cfg(not(windows))]
        {
            let _ = (source, target, text);
            Err(TranslationFailure::Translator)
        }
    }
}

#[test]
fn standard_digest() {
    assert_eq!(
        sha256(&b"abc"[..]).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}
