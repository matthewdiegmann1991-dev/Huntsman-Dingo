# HUNTSMAN-Dingo — consolidated Rust workspace

This repository is a source-preserving Rust workspace optimized for unrooted Android Termux AArch64. `huntsman-dingo` is the consolidated local entrypoint and web dashboard; specialized engines remain separate processes to keep memory use and failure domains isolated on Termux.

## Members

- `crates/huntsman-dingo` — consolidated CLI, local HTTP entrypoint, service discovery and mobile dashboard.
- `crates/manifest-compare` — bounded manifest comparison, HTML reporting and local HTTP interface on port `18866`.
- `crates/hse-node` — local HTTP telemetry/recon engine.
- `crates/staywatch-rust` — lodging quote engine.

The historical manifest-compare `xtask` sources are retained at `crates/manifest-compare/xtask` but not integrated as a workspace member yet.

## Android Termux (unrooted)

Install the build and runtime prerequisites using `pkg install git rust clang pkg-config libsqlite curl coreutils procps util-linux` if absent. No root access is required. The installer checks the compiler, SQLite development metadata, HTTP client, and service-manager utilities before building. After the GitHub `main` branch has been published and verified:

```sh
git clone https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git
cd Huntsman-Dingo
cargo test --workspace --locked --offline
CARGO_BUILD_JOBS=2 cargo build --workspace --release --locked
cargo run --locked -p huntsman-dingo -- status
```

The offline test requires dependencies already cached locally; omit `--offline` on the first dependency fetch. Native acceptance is performed on physical Android AArch64 Termux, not Windows.

The workspace has one root `Cargo.lock` and shared dependency declarations. Release builds use a moderate optimization level and four codegen units to balance Termux build time, memory use, and runtime performance. The web services bind to loopback by default on separate ports: HUNTSMAN-Dingo on `18865`, Manifest Compare on `18866`, Staywatch on `8765`, and HSE Node on `18867`. Start the main mobile dashboard with:

```sh
$HOME/.local/bin/huntsman-service start
```

Open `http://127.0.0.1:18865/` in the Android browser. Stop it with `$HOME/.local/bin/huntsman-service stop`. For an optional full local stack, start all four services with `$HOME/.local/bin/huntsman-service stack start`, inspect them with `stack status`, and stop them with `stack stop`. Starting only the main dashboard is the lower-memory default; stack commands preserve separate processes and loopback-only bindings.

## Provenance and limitations

`PROVENANCE.json` records the source locations and original source checksums; its `derived_workspace` section records hashes of the refactored files and the removed duplicate lockfiles. Historical originals remain unchanged. A previous native acceptance run passed 31 workspace tests at commit `f4185c5071f1e935f3306093fb6517d17487e104`; that result does not cover the current `main`. Current changes are tested on Linux, and the dashboard and manifest tool cross-check for `aarch64-linux-android`; the complete current workspace still requires acceptance on a physical Termux AArch64 device.
