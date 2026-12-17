# HUNTSMAN-Dingo — consolidated Rust workspace

This repository is a source-preserving, Android Termux AArch64-tested Rust workspace. The binaries are separate; this is not yet a single unified executable.

## Members

- `crates/huntsman-dingo` — CLI, local HTTP status endpoint and mobile landing page.
- `crates/manifest-compare` — bounded manifest comparison, HTML reporting and local HTTP interface.
- `crates/hse-node` — local HTTP telemetry/recon engine.
- `crates/staywatch-rust` — lodging quote engine.

The historical manifest-compare `xtask` sources are retained at `crates/manifest-compare/xtask` but not integrated as a workspace member yet.

## Android Termux (unrooted)

Install `git`, `rust`, `clang`, `pkg-config` and `openssl` using `pkg install` if absent. After the GitHub `main` branch has been published and verified:

```sh
git clone https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git
cd Huntsman-Dingo
cargo test --workspace --locked --offline
cargo build --workspace --release --locked
cargo run --locked -p huntsman-dingo -- status
```

The offline test requires dependencies already cached locally; omit `--offline` on the first dependency fetch. Native acceptance is performed on physical Android AArch64 Termux, not Windows.

## Provenance and limitations

`PROVENANCE.json` records the source locations and source checksums. Historical originals remain unchanged. Native workspace test acceptance: 31 tests passed on 2026-12-18 AEST at commit `f4185c5071f1e935f3306093fb6517d17487e104`. This is not a claim that every runtime interface or release build is verified.
