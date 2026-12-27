use std::io::{self, BufReader, BufWriter};

fn main() {
    // stdout is reserved for binary protocol frames. Diagnostics belong on stderr.
    let result = fb_language::run_language_process(
        BufReader::new(io::stdin().lock()),
        BufWriter::new(io::stdout().lock()),
        fb_language::DeterministicRecognizer,
    );
    if let Err(error) = result {
        eprintln!("language_process:{error}");
        std::process::exit(1);
    }
}
