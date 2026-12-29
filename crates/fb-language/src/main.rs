#[cfg(windows)]
mod evaluate;
#[cfg(windows)]
mod hy_mt3;
#[allow(dead_code)] // Native OCR shares this module with the archived Marian ABI.
mod native;
#[cfg(windows)]
mod technical;

use fb_language::TranslationService;

use std::io::{self, BufReader, BufWriter};

fn main() {
    let mut args = std::env::args_os().skip(1);
    if let Some(arg) = args.next() {
        #[cfg(not(windows))]
        let _ = arg;
        #[cfg(windows)]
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
    #[cfg(not(windows))]
    let service: Option<TranslationService<fb_language::DeterministicTranslator>> = None;
    #[cfg(windows)]
    let service = hy_mt3::LazyModel::installed().map(TranslationService::hy_mt3);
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
