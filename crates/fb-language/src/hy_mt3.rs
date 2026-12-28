//! Native Hy-MT3 backend.  The package is deliberately discovered at runtime so a
//! development checkout never accidentally embeds model bytes.
use fb_language::translation::{Language, TranslationFailure, Translator};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub const VERSION: &str = "hy-mt3-1.8b-int4-genai-0.20.0";
const MANIFEST: &str = include_str!("../../../engines/hy-mt3/files.sha256");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourceError {
    Missing(String),
    InvalidManifest,
    Size(String),
    Digest(String),
    UnsafePath(String),
    RuntimeMissing,
}
#[derive(Debug, Clone)]
struct Entry {
    size: u64,
    digest: String,
}

fn sha256(mut data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let n = data.len();
    let mut v = data.to_vec();
    v.push(128);
    while v.len() % 64 != 56 {
        v.push(0)
    }
    v.extend_from_slice(&((n as u64) * 8).to_be_bytes());
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    for b in v.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1)
        }
        let (mut a, mut c, mut d, mut e, mut f, mut g, mut hh, mut i) =
            (h[0], h[2], h[3], h[4], h[5], h[6], h[7], h[1]);
        for j in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[j])
                .wrapping_add(w[j]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & c) ^ (a & d) ^ (c & d);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = a;
            a = t1.wrapping_add(t2)
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(i);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0; 32];
    for (i, x) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&x.to_be_bytes())
    }
    out
}
fn hex(x: &[u8]) -> String {
    x.iter().map(|b| format!("{b:02x}")).collect()
}
fn entries() -> Result<BTreeMap<String, Entry>, ResourceError> {
    let mut out = BTreeMap::new();
    for l in MANIFEST.lines() {
        let p: Vec<_> = l.split_ascii_whitespace().collect();
        if p.len() != 3 || p[0].starts_with('/') || p[0].contains("..") || p[2].len() != 64 {
            return Err(ResourceError::InvalidManifest);
        };
        if out
            .insert(
                p[0].into(),
                Entry {
                    size: p[1].parse().map_err(|_| ResourceError::InvalidManifest)?,
                    digest: p[2].into(),
                },
            )
            .is_some()
        {
            return Err(ResourceError::InvalidManifest);
        }
    }
    Ok(out)
}
pub fn verify_package(root: &Path) -> Result<(), ResourceError> {
    for (name, e) in entries()? {
        let p = root.join(&name);
        let m = fs::metadata(&p).map_err(|_| ResourceError::Missing(name.clone()))?;
        if m.len() != e.size {
            return Err(ResourceError::Size(name));
        }
        let b = fs::read(&p).map_err(|_| ResourceError::Missing(name.clone()))?;
        if hex(&sha256(&b)) != e.digest {
            return Err(ResourceError::Digest(name));
        }
    }
    Ok(())
}

pub struct HyMt3 {
    root: PathBuf,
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
type ResultFn = unsafe extern "system" fn(*const OgaResult) -> *const i8;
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
    result_error: ResultFn,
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
                let h = LoadLibraryW(wide.as_ptr());
                if h.is_null() {
                    return Err(ResourceError::RuntimeMissing);
                }
                let get = |n: &[u8]| {
                    GetProcAddress(h, n.as_ptr() as _)
                        .map(|p| p as usize)
                        .ok_or(ResourceError::RuntimeMissing)
                };
                macro_rules! f {
                    ($n:literal, $t:ty) => {
                        std::mem::transmute::<usize, $t>(get(concat!($n, "\\0").as_bytes())?)
                    };
                }
                return Ok(Self {
                    create_config: get(b"OgaCreateConfig\\0")?,
                    create_model: get(b"OgaCreateModel\\0")?,
                    create_tokenizer: get(b"OgaCreateTokenizer\\0")?,
                    create_params: get(b"OgaCreateGeneratorParams\\0")?,
                    create_generator: get(b"OgaCreateGenerator\\0")?,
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
                    result_error: f!("OgaResultGetError", ResultFn),
                    _library: h,
                });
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
    fn LoadLibraryW(name: *const u16) -> *mut std::ffi::c_void;
    fn GetProcAddress(
        module: *mut std::ffi::c_void,
        name: *const i8,
    ) -> Option<unsafe extern "system" fn()>;
}

#[cfg(windows)]
fn oga_error(api: &GenAiApi, result: *mut OgaResult) -> String {
    unsafe {
        if result.is_null() {
            return String::new();
        }
        let p = (api.result_error)(result);
        let s = if p.is_null() {
            "unknown GenAI error".into()
        } else {
            std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
        };
        (api.destroy_result)(result);
        s
    }
}
#[cfg(windows)]
fn check(api: &GenAiApi, result: *mut OgaResult) -> Result<(), ResourceError> {
    if result.is_null() {
        Ok(())
    } else {
        Err(ResourceError::Missing(oga_error(api, result)))
    }
}

impl HyMt3 {
    pub fn open() -> Result<Self, ResourceError> {
        let exe =
            std::env::current_exe().map_err(|_| ResourceError::Missing("current_exe".into()))?;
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
            check(
                &api,
                (std::mem::transmute::<usize, CreateTokenizerFn>(api.create_tokenizer))(
                    model,
                    &mut tokenizer,
                ),
            )?;
            return Ok(Self {
                root,
                api,
                model,
                tokenizer,
            });
        }
        #[cfg(not(windows))]
        {
            let _ = api;
            Err(ResourceError::RuntimeMissing)
        }
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn load(&mut self, _target: Language) -> bool {
        true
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
        #[cfg(windows)]
        unsafe {
            let prompt = if source == Language::English {
                format!("Translate the following English text to Chinese.\n{text}")
            } else {
                format!("将以下中文翻译成英文。\n{text}")
            };
            let prompt =
                std::ffi::CString::new(prompt).map_err(|_| TranslationFailure::Translator)?;
            let mut seq = std::ptr::null_mut();
            check(&self.api, (self.api.create_sequences)(&mut seq))
                .map_err(|_| TranslationFailure::Translator)?;
            let out = (self.api.encode)(self.tokenizer, prompt.as_ptr(), seq);
            if !out.is_null() {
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
            let _ = (self.api.set_search_number)(params, max_name.as_ptr(), 256.0);
            let _ = (self.api.set_search_bool)(params, sample_name.as_ptr(), false);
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
            let _ = (self.api.destroy_params)(params);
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
            let ok = check(
                &self.api,
                (self.api.decode)(self.tokenizer, ptr, n, &mut out_text),
            )
            .is_ok();
            let result = if ok && !out_text.is_null() {
                let s = std::ffi::CStr::from_ptr(out_text)
                    .to_string_lossy()
                    .into_owned();
                (self.api.destroy_string)(out_text);
                Ok(s)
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
