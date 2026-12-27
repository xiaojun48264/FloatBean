#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    let runtime = floatbean::startup();
    if floatbean::run(runtime).is_err() {
        std::process::exit(1);
    }
}
