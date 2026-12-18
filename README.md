# HUNTSMAN-Dingo — consolidated Rust workspace

This repository is a source-preserving, Android Termux AArch64-tested Rust workspace. The binaries are separate; this is not yet a single unified executable.

## Members

- `crates/huntsman-dingo` — CLI, local HTTP status endpoint and mobile landing page.
- `crates/manifest-compare` — bounded manifest comparison, HTML reporting and local HTTP interface.
- `crates/hse-node` — local HTTP telemetry/recon engine.
- `crates/staywatch-rust` — lodging quote engine.

The historical manifest-compare `xtask` sources are retained at `crates/manifest-compare/xtask` but not integrated as a workspace member yet.

## Android Termux (unrooted)

Install the build and runtime prerequisites using `pkg install git rust clang pkg-config libsqlite curl` if absent. No root access is required. After the GitHub `main` branch has been published and verified:

```sh
git clone https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git
cd Huntsman-Dingo
cargo test --workspace --locked --offline
CARGO_BUILD_JOBS=2 cargo build --workspace --release --locked
cargo run --locked -p huntsman-dingo -- status
```

The offline test requires dependencies already cached locally; omit `--offline` on the first dependency fetch. Native acceptance is performed on physical Android AArch64 Termux, not Windows.

The workspace has one root `Cargo.lock` and shared dependency declarations. Release builds use a moderate optimization level and four codegen units to balance Termux build time, memory use, and runtime performance. The web services bind to loopback by default on separate ports: HUNTSMAN-Dingo on `18865`, Staywatch on `8765`, and HSE Node on `18867`. Start the main mobile dashboard with:

```sh
$HOME/.local/bin/huntsman-service start
```

Open `http://127.0.0.1:18865/` in the Android browser. Stop it with `$HOME/.local/bin/huntsman-service stop`. Staywatch and HSE Node are independent processes and are not represented as connected until backend integration is implemented.

## Provenance and limitations

`PROVENANCE.json` records the source locations and original source checksums; its `derived_workspace` section records hashes of the refactored files and the removed duplicate lockfiles. Historical originals remain unchanged. Native workspace test acceptance: 31 tests passed on 2026-12-18 AEST at commit `f4185c5071f1e935f3306093fb6517d17487e104`. The changes in this commit were validated on Linux; rerun native Termux acceptance after updating.
