//! Evaluation accepts only the built-in fixed corpus. No clipboard or desktop input.
use crate::hy_mt3::HyMt3;
use fb_language::{Language, Translator, fixed_quality_cases};
use std::{
    io::{self, Write},
    path::Path,
    time::Instant,
};

pub fn run(dir: &Path) -> io::Result<()> {
    let mut engine = HyMt3::open().map_err(|_| io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(dir)?;
    let mut summary = std::fs::File::create_new(dir.join("scores.tsv"))?;
    writeln!(
        summary,
        "direction\ttotal\texact\tcritical\tcritical_exact\terrors\tload_ms\tp95_ms"
    )?;
    let mut failed = false;
    for (id, target) in [("en-zh", Language::Chinese), ("zh-en", Language::English)] {
        let start = Instant::now();
        if !engine.load(target) {
            eprintln!("{id} model failed to load");
            failed = true;
            continue;
        }
        let load_ms = start.elapsed().as_millis();
        let mut rows = std::fs::File::create_new(dir.join(format!("{id}.tsv")))?;
        writeln!(
            rows,
            "id\tcategory\tcritical\tsource\treference\tprediction\texact\tms"
        )?;
        let mut elapsed = Vec::new();
        let (mut correct, mut critical, mut key_correct, mut errors) = (0, 0, 0, 0);
        for (i, c) in fixed_quality_cases(target).into_iter().enumerate() {
            let now = Instant::now();
            let result = engine.translate(target.opposite().unwrap(), target, &c.source);
            let ms = now.elapsed().as_millis();
            elapsed.push(ms);
            errors += usize::from(result.is_err());
            let prediction = result.unwrap_or_default();
            let hit = prediction == c.expected;
            correct += usize::from(hit);
            critical += usize::from(c.key);
            key_correct += usize::from(c.key && hit);
            writeln!(
                rows,
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                i + 1,
                c.category,
                c.key,
                c.source,
                c.expected,
                prediction.replace(['\t', '\n', '\r'], " "),
                hit,
                ms
            )?;
        }
        elapsed.sort_unstable();
        let count = elapsed.len();
        if count != 100 || critical != 20 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        writeln!(
            summary,
            "{id}\t{count}\t{correct}\t{critical}\t{key_correct}\t{errors}\t{load_ms}\t{}",
            elapsed[94]
        )?;
    }
    if failed {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}
