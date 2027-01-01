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

- Use the [product and acceptance spec](docs/FloatBean.md) and the [architecture spec](docs/architecture/FloatBean-Architecture.md) as the shared domain context. Consult `GLOSSARY.md` if present.

### Architecture decision records

Read the relevant decisions before changing these areas. Each record links to the implementation and regression tests.

| Area | Decisions |
| --- | --- |
| Rune and the island | [0001 · Rendering and motion](docs/adr/0001-rune-motion.md) · [0002 · Edge dragging and per-monitor DPI](docs/adr/0002-island-docking.md) |
| Screenshots | [0003 · Fullscreen editor and first stroke](docs/adr/0003-editor-surface.md) · [0004 · Windows capture, static desktops and HDR](docs/adr/0004-windows-capture.md) |
| Settings | [0005 · Per-user startup and preference rollback](docs/adr/0005-desktop-preferences.md) |
| Privacy | [0006 · Redaction, export and buffer ownership](docs/adr/0006-redaction.md) |
| Updates | [0007 · Release downloads and installer verification](docs/adr/0007-update-download.md) · [0008 · Inno Setup and UAC handoff](docs/adr/0008-installer-handshake.md) |
| Verification | [0009 · CI, review and release evidence](docs/adr/0009-verification.md) · [Windows retest checklist](docs/adr/windows-retests.md) |
