# Engineering Quality Constraints (`bayesian-ssh`)

This document is the written quality contract for all crates in the `bayesian-ssh` workspace. Changes must meet every baseline below without lowering thresholds, adding suppressions, or bypassing checks.

## 1. Source File Length Ceiling

- **Hard ceiling**: Every `.rs` source file under `crates/` — both production and test modules — must be **`<= 500` lines**.
- **Baseline exceptions**: **0** grandfathered files. `scripts/file-length-baseline.txt` must remain empty of file entries.
- **Enforcement**: `./scripts/check-file-length.sh` (also run by `make file-length`, `.githooks/pre-push`, and `.github/workflows/ci.yml`).
- When a file approaches or exceeds 500 lines, decompose it cleanly into focused submodules or extract inline `#[cfg(test)]` suites into a sibling `*_tests.rs` or `*_tests/` module.

## 2. Formatting

- **Command**: `cargo fmt --all -- --check`
- **Bar**: **0 diffs**. All Rust code must match the workspace `rustfmt` configuration.

## 3. Lints & Unsafe Code Discipline

- **Command**: `cargo clippy --workspace --all-targets -- -D warnings`
- **Bar**: **0 warnings** across all workspace crates and targets (bins, libs, tests, benches, examples).
- **Workspace lints** (configured in `Cargo.toml`):
  - `rust.unsafe_op_in_unsafe_fn = "warn"`
  - `clippy.allow_attributes = "warn"`
  - `clippy.allow_attributes_without_reason = "warn"`
  - `clippy.undocumented_unsafe_blocks = "warn"`
- **Suppression policy**:
  - Never add `#[allow(...)]` without `reason = "..."`.
  - Prefer `#[expect(..., reason = "...")]` so stale suppressions are caught automatically.
  - Never silence a lint merely to make CI pass; fix the root cause or document a concrete technical justification.
  - Every `unsafe` block must include a `// SAFETY:` comment explaining why all invariants hold.

## 4. Testing

- **Command**: `cargo test --workspace`
- **Bar**: **100% passing** across all workspace crates.
- Do not add `#[ignore]` to mask failing tests, delete failing tests, or strip assertions to force a green build.
- Pure refactorings must preserve existing public/`pub(crate)` exports, signatures, and test coverage identically.

## 5. Supply-Chain & Architectural Perimeter

- **Perimeter check**: `./scripts/check-perimeter.sh` must pass (enforces dependency and architectural boundaries).
- **Dependency audit**: `cargo deny check advisories licenses bans sources` using `deny.toml` must pass with no unapproved advisories, disallowed licenses, banned crates, or untrusted sources.

## 6. Secrets & Git Hygiene

- **Secrets**: Never read, print, or commit `.env`, `.env.*`, `*.pem`, `*.key`, `*.crt`, credentials, private keys, API tokens, or raw webhook URLs. Reference secrets strictly by environment/config variable name.
- **Git commits**: Keep commits atomic and scoped per subsystem. Do not add `Co-authored-by:` trailers, AI attribution lines, or mentions of AI tools in commit messages or pull requests.
