# FloatBean Agent Guidelines

## Engineering Constraints

- **Pinned Toolchain**: Rust `1.99.1` (`x86_64-pc-windows-msvc`), Rust Edition `2024`, Cargo resolver `3`. Always use `--locked` for Cargo checks/tests/builds.
- **Crate Boundaries** (enforced in `.github/workflows/quality.yml`):
  - `fb-core`, `fb-metrics`, `fb-image`, `fb-wire`, `fb-language` MUST NOT depend on `rune`, `windows`, or inference libraries directly or transitively.
  - `windows` crate is isolated strictly to `fb-win` under `cfg(windows)`.
  - `rune` is isolated to `fb-ui`.
  - `fb-language` depends only on `fb-wire`; `fb-wire` has zero dependencies.
  - `floatbean` wires all workspace crates together.
- **No Native OS Windows / Dialogs**: FloatBean MUST NOT use system native windows or dialogs (e.g., Win32 `MessageBoxW` or native prompt windows). All user-facing prompts, confirmations, and UI surfaces must be self-drawn in Rune (`fb-ui`).
- **Verification**:
  - `cargo fmt --all -- --check`
  - `cargo check --workspace --all-targets --locked`
  - `cargo clippy --workspace --all-targets --locked -- -D warnings`
  - `cargo test --workspace --locked`

## Issue Tracker & Triage

- Issues and specifications are tracked in `xiaojun48264/FloatBean` GitHub Issues via `gh`. Verify the target repo with `gh repo view --json nameWithOwner` before writing.
- **PRs as a triage surface: no.** External PRs do not enter triage by default.
- Use the five standard triage labels: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`.
- Record parent/blocker relationships via `--parent` / `--blocked-by` (or `Part of #N` / `Blocked by: #N` when native links are unavailable).

## Domain Docs

- Single domain context: consult `docs/FloatBean.md` (product & acceptance spec) and `docs/architecture/FloatBean-Architecture.md` (architecture spec), plus `GLOSSARY.md` / `docs/adr/` if present.
