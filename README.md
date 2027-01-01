# HUNTSMAN-Dingo — consolidated Rust workspace

This repository is a source-preserving Rust workspace optimized for unrooted Android Termux AArch64. `huntsman-dingo` is the consolidated local entrypoint and web dashboard; specialized engines remain separate processes to keep memory use and failure domains isolated on Termux.

## Canonical Termux bootstrap (current main)

The maintained bootstrap is already present on `main` at
[`scripts/bootstrap-termux.sh`](scripts/bootstrap-termux.sh). It checks the
Android AArch64 environment, verifies the canonical origin, refuses dirty or
divergent checkouts, fast-forwards clean `main`, and invokes the installer and
native verifier. It checks for build tools and SQLite before invoking the Termux package manager. A configured device skips that package step.

```bash
cd "$HOME/Huntsman-Dingo"
bash scripts/bootstrap-termux.sh
```

On a new device, clone the canonical repository first using the command in the
Android section below. The bootstrap is **not** a substitute for the full
uninterrupted 600-second native release acceptance gate. Do not assume that
GitHub CI success proves installation on the physical device.

**PR #15 integration note:** Its older bootstrap addition overlaps the current
main-branch bootstrap and cannot be merged without conflicts. Preserve that PR
for provenance; review any unique behavior before selectively incorporating it.

## First-install dependency preparation (candidate)

The optional `scripts/first-install-termux.sh` prepares missing Termux packages
and delegates repository integrity, fast-forward-only updates, build, installation,
and verification to an integrity-checked, pinned version of `scripts/bootstrap-termux.sh`. It does not
replace the canonical bootstrap or overwrite local changes.

After cloning the repository, run:

```bash
bash scripts/first-install-termux.sh
```

For an initial device with no checkout, the same script can be fetched directly
from the canonical `main` branch after this change is merged. Downloading and
running a remote script executes code from that branch; inspect the source first.
A successful GitHub workflow is not evidence of physical Android acceptance.

## Members

- `crates/huntsman-dingo` — consolidated CLI, local HTTP entrypoint, service discovery and mobile dashboard.
- `crates/manifest-compare` — bounded manifest comparison, HTML reporting and local HTTP interface on port `18866`.
- `crates/hse-node` — local HTTP telemetry/recon engine.

The workspace verification command is `cargo run --locked -p xtask -- gate full` from the repository root. It runs the locked workspace checks and release build, then compares the manifest-compare JSON and HTML CLI outputs against the retained fixtures. On Termux, use an available native compiler and cached dependencies if running offline. This does not itself establish physical Android runtime or Chrome acceptance.

## Android Termux (unrooted)

Install the build and runtime prerequisites using `pkg install git rust clang pkg-config libsqlite sqlite curl coreutils procps util-linux make llvm diffutils gawk grep sed` if absent. No root access is required. The installer checks the compiler, SQLite development metadata and the separate SQLite CLI required by checkpoint acceptance tests, HTTP client, and service-manager utilities before building. After the GitHub `main` branch has been published and verified:

```sh
git clone https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git
cd Huntsman-Dingo
cargo test --workspace --locked --offline
CARGO_BUILD_JOBS=2 cargo build --workspace --release --locked
cargo run --locked -p huntsman-dingo -- status
```

The offline test requires dependencies already cached locally; omit `--offline` on the first dependency fetch. Native acceptance is performed on physical Android AArch64 Termux, not Windows.

The workspace has one root `Cargo.lock` and shared dependency declarations. Release builds use a moderate optimization level and four codegen units to balance Termux build time, memory use, and runtime performance. The web services bind to loopback by default on separate ports: service-managed HUNTSMAN-Dingo on `8080` (bare `huntsman-dingo serve` defaults to `18865`), Manifest Compare on `18866`, and HSE Node on `18867`. Start the main mobile dashboard with:

```sh
$HOME/.local/bin/huntsman-service start
```

Open `http://127.0.0.1:8080/` in the Android browser. Stop it with `$HOME/.local/bin/huntsman-service stop`. For an optional full local stack, start the three managed services with `$HOME/.local/bin/huntsman-service stack start`, inspect them with `stack status`, and stop them with `stack stop`. Starting only the main dashboard is the lower-memory default; the stack runs separate processes. Staywatch is an optional external service detected on port `8765`. The separate `dingo_ui` diagnostic console defaults to `18868`.

Optional local metrics are disabled by default. Starting the CLI with
`HUNTSMAN_METRICS=1 huntsman-dingo serve` enables the aggregate Prometheus
endpoint on the same loopback listener (`/metrics`). Use only the literal
loopback host and configured port. Metrics contain fixed counters and latency
buckets, not query contents or investigation identifiers. No external metrics
service is required.

Local hosting does not guarantee offline operation. `ip-inspect` is offline. `resolve` uses the system resolver. HSE Node can contact Google DNS and the requested destination during network checks. Keep its default loopback binding.

## Provenance and limitations

`PROVENANCE.json` records the source locations and original source checksums; its `derived_workspace` section records hashes of the refactored files and the removed duplicate lockfiles. Historical originals remain unchanged. A previous native acceptance run passed 31 workspace tests at commit `f4185c5071f1e935f3306093fb6517d17487e104`; that result does not cover the current `main`. Current changes are tested on Linux, and the dashboard and manifest tool cross-check for `aarch64-linux-android`; the complete current workspace still requires acceptance on a physical Termux AArch64 device.

### Candidate and installation evidence

Run `bash scripts/check-termux-candidate.sh "$(git rev-parse HEAD)"` on a
clean, exact candidate checkout in physical Android Termux. This runs Cargo
gates without installing. For an approved published revision, run the installer
then `bash scripts/verify-termux.sh`. The verifier checks the installed SHA-256
receipt, requires port 8080 free by default, and probes only the instance it
launches. This is an HTTP smoke test, not same-phone Chrome or RSS acceptance.
Earlier installations need an updated receipt from the installer. Stop a
previously started `18865` dashboard explicitly with `huntsman-service stop 18865`.

For the installed smoke check, `llvm-readelf` (Termux `llvm`) or
`readelf` (Termux `binutils`) is required. The check records the installed
executables' 16 KiB LOAD alignment and the kernel-reported peak RSS of its
isolated dashboard smoke process against 128 MiB. Neither result substitutes
for running on a 16 KiB device, examining shared libraries where applicable,
or testing real Chrome interactions and sustained workloads. See the
[Android page size guidance](https://developer.android.com/guide/practices/page-sizes).

The workspace requests 16 KiB ELF LOAD alignment for
`aarch64-linux-android` in `.cargo/config.toml`. This is a linker setting,
not proof that the installed files are aligned. If custom `RUSTFLAGS` or
`CARGO_ENCODED_RUSTFLAGS` replace the target configuration, preserve the
alignment flag and rely on the native readelf check for the actual result.

### Local investigations and incident records

`huntsman-service start` defaults to `$HOME/.local/state/huntsman-dingo/investigations.sqlite3` unless the state directory or database path is overridden. Direct CLI use requires `HUNTSMAN_INVESTIGATIONS_DB` for persistence. Use an absolute path in a private directory outside the checkout.

The dashboard can create investigations and import incident observations. The graph considers the newest 256 observations in the selected case and indicates truncation when older rows or excess nodes or edges are omitted. Use **Export selected graph as JSON** to save the loaded case. The file includes the truncation flag. Changing cases clears the export until a fresh graph loads. The separate incident JSON download covers the latest 50 observations **across all cases**, regardless of the selected graph or category filter. Keep original files separately.

To check persistence in a disposable database:

```bash
umask 077
db_dir="$(mktemp -d "$HOME/huntsman-investigations.XXXXXX")"
export HUNTSMAN_INVESTIGATIONS_DB="$db_dir/cases.sqlite3"
./target/release/huntsman-dingo investigation-create 'Synthetic restart fixture'
./target/release/huntsman-dingo serve 8080
```

Open http://127.0.0.1:8080 in Chrome and confirm that Investigations shows the
fixture. Stop the server with Ctrl+C and rerun only the last command with the
same database path. Confirm the title reappears, and only once. The dashboard
reads at most the 100 most recent titles.
Leave the variable unset when running the binary directly to disable the store. Use the
literal loopback URL shown above; other hostnames are not accepted by the
investigation endpoint. Do not use this preview to store sensitive records.

## End-to-end candidate acceptance

From a clean checkout on physical Android AArch64 Termux, set `EXPECTED_SHA` to
the reviewed 40-character commit ID. Keep Termux foregrounded.

```bash
bash scripts/run-native-candidate.sh --full "${EXPECTED_SHA:?set the reviewed commit ID}"
```

The full run holds the validation lock, checks the exact source and native toolchain,
builds the workspace with an explicit target, hashes all seven Rust executables,
checks 16 KiB ELF alignment and runs the JSON and HTML fixtures on the built CLI.
The same deployment code used by the installer stages five Rust applications and
the service manager under the private audit directory. The production installation
and database are untouched. The isolated service uses loopback port 18765 by
default. Set `HUNTSMAN_SMOKE_PORT` to another free unprivileged port if necessary.

The service test verifies process and listener identity, creates a synthetic case,
imports evidence and rechecks the graph after restart. The subsequent endurance
test requires the same core binary digest, 600 consecutive one-second slots, 1,200
measured requests and peak memory at most 131,072 KiB. It uses a separate listener.
A failure stops acceptance. Inspect the printed `RUN` directory for the failing
stage. Keep the directory private. Run `sha256sum -c SHA256SUMS` there and inside
its endurance directory to verify both sets of evidence. The staged binaries
remain available for inspection. No background job or auto-install is created.

An offline installed-receipt check is available when the exact locally installed
revision is already known. It runs the same local binding, ELF and isolated
loopback smoke checks, without asserting GitHub main freshness:

```bash
HUNTSMAN_VERIFY_MODE=offline HUNTSMAN_EXPECTED_SHA='<exact 40-character installed commit>' \
  bash scripts/verify-termux.sh 18765
```

Use an unused local port. The offline result includes `github_current=UNKNOWN`;
do not treat it as published-main or full native release acceptance. Online
verification remains the default and rechecks canonical main after smoke.
For an already cached native build candidate, Cargo's standard
`CARGO_NET_OFFLINE=true` can be supplied explicitly; missing dependencies
then block the gate rather than triggering downloads.

Full and standalone endurance acceptance require `jq`; build-only verification does not.
The original build-only mode still accepts a commit ID without `--full`.
For standalone endurance use `bash scripts/verify-endurance.sh "$EXPECTED_SHA"`.
The Linux release gate runs `cargo run --locked -p xtask -- gate full`, then
`bash scripts/test-staged-release.sh` and `node scripts/test-dashboard-chrome.mjs`.
Chrome and Node are host test tools only. On Android Chrome, select two cases
quickly, verify the last selection and compare two consecutive exports with that
case. Production installation and device browser acceptance remain separate.

### Endurance evidence

The runner records the preflight executable's device and inode and checks
`/proc/<pid>/exe` at readiness, in each measurement slot and before shutdown.
Each slot records microseconds since the measurement start. The summary's
`max_slot_offset_us` measures the latest completion relative to its scheduled
slot start, including both requests and the memory check. It must be below
1,000,000. A successful shutdown requires reaping the same child after the
requested kill and receiving a connection refusal on the former listener.
Inaccessible process metadata or an inconclusive probe blocks acceptance.

The stricter log validator requires the binding, timing and shutdown records.
Earlier logs remain historical evidence but cannot satisfy this gate. Host CI
uses a separate two-slot release test, including a wrong-identity rejection.
It cannot produce a native acceptance receipt.

### Offline profile audit

Run `huntsman-dingo profile-audit < batch.json` or select **Profile audit**
on the loopback dashboard. The page includes an editable sample. The CLI
and same-origin JSON POST to `/api/profile-audit` call the same Rust parser.

```json
{"version":1,"records":[{"id":"example","status":200,"body":"Member page","profile_marker":"Member page","missing_marker":"No such member","blocked":false,"redirected":false}]}
```

Supply authorised saved excerpts and site-specific, case-sensitive literal
markers (1–256 bytes each, neither containing the other). Set status to null
for no response. Flag challenges and login gates as blocked and any followed
redirect as redirected. Use 1–256 unique opaque IDs (1–64 ASCII letters,
digits, dots, underscores or hyphens). The whole batch must fit in 256 KiB.

A profile marker alone on HTTP 200 gives a profile signal. A missing marker
alone on 200, 404 or 410 gives a missing signal. Ambiguity, gating, redirects
and incompatible statuses give unknown. Invalid batches fail atomically.
Results preserve order and omit bodies. These are caller-defined signals,
never proof of ownership. The audit does no site discovery or fetching.
