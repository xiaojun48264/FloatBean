//! Offline Marian engine loaded exclusively by the language worker.
mod identity;

/// # Safety
/// `out` must point to a writable 32-byte digest buffer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn floatbean_marian_identity_v1(out: *mut u8) {
    let digest = Sha256::digest(identity::inputs());
    unsafe { std::ptr::copy_nonoverlapping(digest.as_ptr(), out, 32) };
}
use ort::{session::Session, value::Tensor};
use sentencepiece_rs::SentencePieceProcessor;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path, sync::Mutex};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn technical_tokens(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '.' | '/' | '-' | '%'))
        .filter(|token| {
            let has_alpha = token.chars().any(|c| c.is_ascii_alphabetic());
            let has_digit = token.chars().any(|c| c.is_ascii_digit());
            (has_alpha
                && (token.chars().any(|c| c == '_' || c == '.')
                    || token.chars().any(|c| c.is_ascii_uppercase())))
                || (has_digit && token.chars().all(|c| c.is_ascii_digit() || c == '.'))
        })
        .collect()
}

fn restore_technical_tokens(source: &str, generated: &str) -> String {
    let mut result = generated.to_owned();
    for token in technical_tokens(source) {
        let Some(start) = result
            .split(|c: char| {
                !c.is_ascii_alphanumeric() && !matches!(c, '_' | '.' | '/' | '-' | '%')
            })
            .find(|candidate| candidate.eq_ignore_ascii_case(token))
            .and_then(|candidate| result.find(candidate))
        else {
            continue;
        };
        result.replace_range(start..start + token.len(), token);
    }
    result
}
const FILES: &str = include_str!("../files.sha256");
const RUNTIME: &str = "onnxruntime-win-x64-1.24.2/lib/onnxruntime.dll";
fn spec(name: &str) -> Result<(usize, &'static str)> {
    for line in FILES.lines() {
        let mut parts = line.split_ascii_whitespace();
        if parts.next() == Some(name) {
            return Ok((
                parts.next().ok_or("length")?.parse()?,
                parts.next().ok_or("digest")?,
            ));
        }
    }
    Err("unknown model component".into())
}
fn check_bytes(name: &str, bytes: &[u8]) -> Result<()> {
    let (size, sha) = spec(name)?;
    if size != bytes.len() || format!("{:x}", Sha256::digest(bytes)) != sha {
        return Err("invalid model component".into());
    }
    Ok(())
}
fn checked(root: &Path, name: &str) -> Result<Vec<u8>> {
    let (size, _) = spec(name)?;
    let path = root.join(name);
    if path.metadata()?.len() != size as u64 {
        return Err("invalid size".into());
    }
    let bytes = std::fs::read(path)?;
    check_bytes(name, &bytes)?;
    Ok(bytes)
}
fn init(root: &Path) -> Result<()> {
    checked(root, RUNTIME)?;
    if !ort::init_from(root.join(RUNTIME))?
        .with_telemetry(false)
        .commit()
    {
        return Err("unexpected runtime initialization".into());
    }
    Ok(())
}
struct Model {
    to_chinese: bool,
    encoder: Session,
    decoder: Session,
    tokenizer: SentencePieceProcessor,
    ids: HashMap<String, i64>,
    pieces: Vec<String>,
}
impl Model {
    fn load(root: &Path, direction: &str) -> Result<Self> {
        let read = |name: &str| checked(root, &format!("{direction}/{name}"));
        let cfg: serde_json::Value = serde_json::from_slice(&read("config.json")?)?;
        if cfg["decoder_start_token_id"] != 65000
            || cfg["eos_token_id"] != 0
            || cfg["d_model"] != 512
        {
            return Err("unsupported Marian config".into());
        }
        let tokenizer = SentencePieceProcessor::from_serialized_model(&read("source.spm")?)?;
        let ids: HashMap<String, i64> = serde_json::from_slice(&read("vocab.json")?)?;
        let mut pieces = vec![String::new(); 65001];
        for (piece, id) in &ids {
            pieces[*id as usize] = piece.clone();
        }
        let session = |file: &str| -> Result<Session> {
            Ok(Session::builder()?
                .with_intra_threads(3)?
                .with_intra_op_spinning(false)?
                .commit_from_memory(&read(file)?)?)
        };
        Ok(Self {
            to_chinese: direction == "en-zh",
            encoder: session("encoder_model_quantized.onnx")?,
            decoder: session("decoder_model_quantized.onnx")?,
            tokenizer,
            ids,
            pieces,
        })
    }
    fn translate(&mut self, text: &str) -> Result<String> {
        if text.trim().is_empty() || text.len() > 8192 {
            return Err("invalid input length".into());
        }
        let tokens = self.tokenizer.encode(text)?;
        if tokens.len() >= 512 {
            return Err("input exceeds context".into());
        }
        let mut input: Vec<i64> = tokens
            .iter()
            .map(|p| self.ids.get(p).copied().unwrap_or(1))
            .collect();
        input.push(0);
        let shape = [1, input.len()];
        let mask = Tensor::from_array((shape, vec![1i64; input.len()]))?;
        let encoded = self.encoder.run(
            ort::inputs!["input_ids"=>Tensor::from_array((shape,input))?,"attention_mask"=>&mask],
        )?;
        let (_, hidden) = encoded["last_hidden_state"].try_extract_tensor::<f32>()?;
        // Keep distinct hypotheses and compare completed translations per output token.
        const WIDTH: usize = 4;
        let mut beams = vec![(vec![65000i64], 0.0_f32)];
        let mut best: Option<(Vec<i64>, f32)> = None;
        let mut finished = 0;
        for step in 1..=(tokens.len() * 3 + 16).min(512) {
            let batch = beams.len();
            let decoder_ids = Tensor::from_array((
                [batch, step],
                beams
                    .iter()
                    .flat_map(|b| b.0.iter().copied())
                    .collect::<Vec<_>>(),
            ))?;
            let attention = Tensor::from_array(([batch, shape[1]], vec![1i64; batch * shape[1]]))?;
            let states = Tensor::from_array(([batch, shape[1], 512], hidden.repeat(batch)))?;
            let output=self.decoder.run(ort::inputs!["input_ids"=>decoder_ids,"encoder_attention_mask"=>attention,"encoder_hidden_states"=>states])?;
            let (size, logits) = output["logits"].try_extract_tensor::<f32>()?;
            if size.last() != Some(&65001) {
                return Err("wrong output size".into());
            }
            let mut candidates = Vec::new();
            for (index, (sequence, score)) in beams.iter().enumerate() {
                let end = (index + 1) * step * 65001;
                let row = &logits[end - 65001..end - 1];
                let peak = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                let log_sum = peak + row.iter().map(|x| (x - peak).exp()).sum::<f32>().ln();
                let mut top = [(0i64, f32::NEG_INFINITY); WIDTH + 1];
                for (id, &v) in row.iter().enumerate() {
                    if v <= top[WIDTH].1 || !v.is_finite() {
                        continue;
                    }
                    let id = id as i64;
                    if step > 3
                        && sequence
                            .windows(3)
                            .any(|t| t[..2] == sequence[step - 2..] && t[2] == id)
                    {
                        continue;
                    }
                    let place = top.partition_point(|&(_, value)| value > v);
                    top[place..].rotate_right(1);
                    top[place] = (id, v);
                }
                for (id, v) in top {
                    candidates.push((index, id, score + v - log_sum));
                }
            }
            candidates.sort_by(|a, b| b.2.total_cmp(&a.2));
            let mut next = Vec::new();
            for (rank, (index, id, score)) in candidates.into_iter().enumerate() {
                let mut hypothesis = beams[index].0.clone();
                if id == 0 {
                    if rank < WIDTH && step > 1 {
                        finished += 1;
                        let normalized = score / step as f32;
                        if best.as_ref().is_none_or(|(_, v)| normalized > *v) {
                            best = Some((hypothesis, normalized));
                        }
                    }
                } else {
                    hypothesis.push(id);
                    next.push((hypothesis, score));
                    if next.len() == WIDTH {
                        break;
                    }
                }
            }
            if next.is_empty()
                || finished >= WIDTH
                || best
                    .as_ref()
                    .is_some_and(|(_, v)| next[0].1 / step as f32 <= *v)
            {
                break;
            }
            beams = next;
        }
        let (sequence, _) = best.ok_or("incomplete translation")?;
        let raw = sequence[1..]
            .iter()
            .map(|&id| self.pieces[id as usize].as_str())
            .collect::<String>();
        let mut value = raw.replace('▁', " ").trim().to_owned();
        if value.is_empty() {
            return Err("empty translation".into());
        }
        if self.to_chinese {
            for p in ['。', '，', '！', '？', '：', '；', '、'] {
                value = value.replace(&format!(" {p}"), &p.to_string());
            }
            for (from, to) in [('?', '？'), ('!', '！'), ('.', '。')] {
                if text.ends_with(from) && value.ends_with(from) {
                    value.pop();
                    value = value.trim_end().to_owned();
                    value.push(to);
                }
            }
        }
        Ok(restore_technical_tokens(text, &value))
    }
}

// This module lives for the worker lifetime. The pipe is serial, and the worker
// is retired after 60 seconds idle or on cancellation timeout.
static MODELS: Mutex<[Option<Model>; 2]> = Mutex::new([None, None]);
static INIT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// # Safety
/// Input and output must remain valid non-overlapping byte buffers for the
/// duration of this call. A zero-length input loads and checks one direction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn floatbean_translate_v1(
    target: u8,
    input: *const u8,
    len: usize,
    out: *mut u8,
    capacity: usize,
) -> isize {
    std::panic::catch_unwind(|| {
        let (idx, direction) = match target {
            1 => (0, "en-zh"),
            2 => (1, "zh-en"),
            _ => return None,
        };
        let root = std::env::current_exe().ok()?.with_file_name("language");
        if !*INIT.get_or_init(|| init(&root).is_ok()) {
            return None;
        }
        let mut models = MODELS.lock().ok()?;
        if models[idx].is_none() {
            models[idx] = Some(Model::load(&root, direction).ok()?);
        }
        if len == 0 {
            return Some(0);
        }
        if input.is_null() || out.is_null() || len > 8192 {
            return None;
        }
        let text = std::str::from_utf8(unsafe { std::slice::from_raw_parts(input, len) }).ok()?;
        let value = models[idx].as_mut()?.translate(text).ok()?;
        if value.len() > capacity {
            return None;
        }
        unsafe { std::ptr::copy_nonoverlapping(value.as_ptr(), out, value.len()) }
        Some(value.len() as isize)
    })
    .ok()
    .flatten()
    .unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_text_restores_case_sensitive_product_identifiers() {
        assert_eq!(
            restore_technical_tokens("The value of userId is missing.", "缺少 userID 值。"),
            "缺少 userId 值。"
        );
        assert_eq!(
            restore_technical_tokens("Call close_session() before exit.", "退出前先打密会()。"),
            "退出前先打密会()。"
        );
    }
    #[test]
    fn corrupt_or_wrong_direction_weights_fail_before_inference() {
        assert!(checked(Path::new("."), "../model.onnx").is_err());
        assert!(check_bytes("en-zh/config.json", &[0; 1503]).is_err());
    }
    #[test]
    fn every_packaged_component_has_a_verified_manifest_entry() {
        let mut count = 0;
        for line in FILES.lines().filter(|line| !line.trim().is_empty()) {
            let mut fields = line.split_ascii_whitespace();
            let name = fields.next().expect("component path");
            let (size, digest) = spec(name).expect("manifest entry");
            assert!(size > 0, "{name} has an empty component");
            assert_eq!(digest.len(), 64, "{name} has an invalid digest");
            assert!(digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
            assert!(fields.next().is_some(), "{name} has missing size");
            assert!(fields.next().is_some(), "{name} has missing digest");
            assert!(
                fields.next().is_none(),
                "{name} has malformed manifest data"
            );
            count += 1;
        }
        assert_eq!(count, 11);
    }
    #[test]
    #[ignore = "requires verified model bundle"]
    fn both_directions_translate_unseen_text() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../artifacts/marian")
            .canonicalize()
            .unwrap();
        init(&dir).unwrap();
        for (direction, text) in [
            ("en-zh", "The weather is beautiful today."),
            ("zh-en", "明天我们一起去图书馆。"),
        ] {
            let mut engine = Model::load(&dir, direction).unwrap();
            let result = engine.translate(text).unwrap();
            println!("{direction} {result}");
            assert_ne!(text, result);
            assert!(if direction == "en-zh" {
                result
                    .chars()
                    .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
            } else {
                result.chars().any(|c| c.is_ascii_alphabetic())
            });
        }
    }
}
