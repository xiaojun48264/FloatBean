mod evaluate;
mod native;
use std::io::{self, BufReader, BufWriter};

fn main() {
    let mut args = std::env::args_os().skip(1);
    if let Some(arg) = args.next() {
        if arg == "--evaluate"
            && let Some(out) = args.next()
            && args.next().is_none()
        {
            if let Err(e) = evaluate::run(std::path::Path::new(&out)) {
                eprintln!("evaluation: {:?}", e.kind());
                std::process::exit(1);
            }
            return;
        }
        std::process::exit(2);
    }
    // stdout is reserved for binary protocol frames. Diagnostics belong on stderr.
    use fb_language::{Language, TranslationService, translation::qualified};
    let approved = [Language::Chinese, Language::English].map(qualified);
    let service = if approved.contains(&true) {
        native::Marian::open().map(|model| {
            let loaded = [
                approved[0] && model.load(Language::Chinese),
                approved[1] && model.load(Language::English),
            ];
            TranslationService::marian(model, loaded)
        })
    } else {
        None
    };
    let result = fb_language::run_language_process_with_service(
        BufReader::new(io::stdin().lock()),
        BufWriter::new(io::stdout().lock()),
        native::NativeOcr::load(),
        service,
    );
    if let Err(error) = result {
        eprintln!("language_process:{error}");
        std::process::exit(1);
    }
}
