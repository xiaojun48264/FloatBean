//! Keep code and measurable quantities opaque during English-to-Chinese decoding.
fn technical(word: &str) -> bool {
    word.contains(['_', '\\'])
        || word.starts_with('/')
        || word.matches('/').count() >= 2
        || (word.contains('/') && word.contains('.'))
        || word.starts_with("--")
        || word.ends_with("()")
        || word
            .as_bytes()
            .windows(2)
            .any(|p| p[0].is_ascii_lowercase() && p[1].is_ascii_uppercase())
        || word.split_once('.').is_some_and(|(stem, ext)| {
            !stem.is_empty() && ext.starts_with(|c: char| c.is_ascii_alphabetic())
        })
}

fn quantity(number: &str, unit: &str) -> bool {
    number.parse::<f64>().is_ok_and(f64::is_finite)
        && matches!(
            unit,
            "ns" | "ms"
                | "µs"
                | "kg"
                | "km"
                | "cm"
                | "mm"
                | "MHz"
                | "GHz"
                | "Hz"
                | "MB/s"
                | "GB/s"
                | "KiB"
                | "MiB"
                | "GiB"
                | "KB"
                | "MB"
                | "GB"
                | "USD"
                | "EUR"
                | "CNY"
        )
}

fn command(tool: &str, arg: &str) -> bool {
    matches!(
        tool,
        "git" | "cargo" | "npm" | "pnpm" | "pip" | "rustup" | "kubectl" | "docker"
    ) && !arg.is_empty()
        && arg.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
}

fn mask(input: &str) -> (String, Vec<&str>) {
    let mut parts = Vec::new();
    let mut output = String::new();
    let mut rest = input;
    while let Some(raw) = rest.split_whitespace().next() {
        let offset = rest.len() - rest.trim_start().len();
        output.push_str(&rest[..offset]);
        rest = &rest[offset..];
        let word = raw
            .trim_start_matches(['"', '\'', '`', '['])
            .trim_end_matches(['.', ',', '!', '?', ':', ';', '"', '\'', '`', ']']);
        let start = raw.find(word).unwrap();
        let mut end = start + word.len();
        if word == raw
            && let Some(tail) = rest[end..].strip_prefix(' ')
            && let Some(next) = tail.split_whitespace().next()
        {
            let arg = next.trim_end_matches(['.', ',', ';', '!', '?']);
            if tail.starts_with(arg) && (quantity(word, arg) || command(word, arg)) {
                end += 1 + arg.len();
            }
        }
        if end <= raw.len() && !technical(word) {
            output.push_str(raw);
            rest = &rest[raw.len()..];
            continue;
        }
        // Leave call syntax visible so "call" keeps its programming sense.
        output.push_str(&rest[..start]);
        output.push_str(&format!("FBX{}Z", parts.len()));
        if word.ends_with("()") {
            output.push_str("()");
        }
        parts.push(&rest[start..end]);
        rest = &rest[end..];
    }
    output.push_str(rest);
    (output, parts)
}
fn spacing(text: &str) -> String {
    let han = |c: char| ('一'..='\u{9fff}').contains(&c);
    let mut result = String::new();
    let mut previous = ' ';
    for c in text.chars() {
        if (han(previous) && (c.is_ascii_alphanumeric() || c == '-'))
            || (han(c) && (previous.is_ascii_alphanumeric() || matches!(previous, '%' | ')')))
        {
            result.push(' ');
        }
        result.push(c);
        previous = c;
    }
    result
}

pub fn translate<E>(
    input: &str,
    mut infer: impl FnMut(&str) -> Result<String, E>,
) -> Result<String, E> {
    if !input.contains("FBX") {
        let (masked, parts) = mask(input);
        if !parts.is_empty() && parts.len() <= 32 {
            let mut translated = spacing(&infer(&masked)?);
            for (index, part) in parts.iter().enumerate() {
                let key = if part.ends_with("()") {
                    format!("FBX{index}Z()")
                } else {
                    format!("FBX{index}Z")
                };
                if translated.matches(&key).count() != 1 {
                    return infer(input).map(|s| spacing(&s));
                }
                translated = translated.replace(&key, part);
            }
            if !translated.contains("FBX") {
                return Ok(translated);
            }
        }
    }
    infer(input).map(|s| spacing(&s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_literals_without_eating_delimiters() {
        let input = r#"Use "D:\Build\a.bin", /opt/bin/read, readChunk(), -4.2 GHz and git fetch."#;
        let (masked, parts) = mask(input);
        assert_eq!(masked, r#"Use "FBX0Z", FBX1Z, FBX2Z(), FBX3Z and FBX4Z."#);
        assert_eq!(
            parts,
            [
                r"D:\Build\a.bin",
                "/opt/bin/read",
                "readChunk()",
                "-4.2 GHz",
                "git fetch"
            ]
        );
        assert_eq!(mask("yes/no 124 24 kg.").0, "yes/no 124 FBX0Z.");
    }

    #[test]
    fn preserves_reordered_and_repeated_values() {
        let result = translate("open_db() rowKey rowKey", |s| {
            assert_eq!(s, "FBX0Z() FBX1Z FBX2Z");
            Ok::<_, ()>("从FBX1Z和FBX2Z调用FBX0Z()。".into())
        })
        .unwrap();
        assert_eq!(result, "从 rowKey 和 rowKey 调用 open_db()。");
        assert_eq!(spacing("减少-3.2%后到12:05。"), "减少 -3.2% 后到 12:05。");
    }

    #[test]
    fn malformed_markers_retry_unmodified_input() {
        for bad in ["丢失", "FBX0Z() FBX0Z()", "FBX0Z() FBX8Z"] {
            let result = translate("read_db()", |s| {
                Ok::<_, ()>(if s == "read_db()" {
                    s.into()
                } else {
                    bad.into()
                })
            })
            .unwrap();
            assert_eq!(result, "read_db()");
        }
        let collision = "FBX0Z row_id";
        assert_eq!(
            translate(collision, |s| Ok::<_, ()>(s.to_owned())).unwrap(),
            collision
        );
    }
}
