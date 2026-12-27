// Shared by the loader and DLL. Ignore Git line ending conversion on Windows.
pub fn inputs() -> String {
    [
        include_str!("lib.rs"),
        include_str!("identity.rs"),
        include_str!("../Cargo.toml"),
        include_str!("../Cargo.lock"),
        include_str!("../files.sha256"),
    ]
    .join("\0")
    .replace("\r\n", "\n")
}
