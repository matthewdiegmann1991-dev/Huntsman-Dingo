# HUNTSMAN-Dingo — consolidated Rust workspace

This repository is a source-preserving Rust workspace optimized for unrooted Android Termux AArch64. `huntsman-dingo` is the consolidated local entrypoint and web dashboard; specialized engines remain separate processes to keep memory use and failure domains isolated on Termux.

## Members

- `crates/huntsman-dingo` — consolidated CLI, local HTTP entrypoint, service discovery and mobile dashboard.
- `crates/manifest-compare` — bounded manifest comparison, HTML reporting and local HTTP interface on port `18866`.
- `crates/hse-node` — local HTTP telemetry/recon engine.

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

The workspace has one root `Cargo.lock` and shared dependency declarations. Release builds use a moderate optimization level and four codegen units to balance Termux build time, memory use, and runtime performance. The web services bind to loopback by default on separate ports: HUNTSMAN-Dingo on `8080`, Manifest Compare on `18866`, and HSE Node on `18867`. Start the main mobile dashboard with:

```sh
$HOME/.local/bin/huntsman-service start
```

Open `http://127.0.0.1:8080/` in the Android browser. Stop it with `$HOME/.local/bin/huntsman-service stop`. For an optional full local stack, start all four services with `$HOME/.local/bin/huntsman-service stack start`, inspect them with `stack status`, and stop them with `stack stop`. Starting only the main dashboard is the lower-memory default; stack commands preserve separate processes and loopback-only bindings.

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

### Local investigation titles (opt-in)

Use a private directory outside the checkout. This keeps the dashboard read-only:
create a title through the CLI, then display persisted titles in the browser. No
people, accounts or remote services are searched. The existing /api/graph
endpoint now derives bounded organisation/service/report relationships from
persisted incident observations when the opt-in investigation database is
configured. It does not index owned-account or owned-domain identifiers.
Synthetic graph fixtures remain available only through explicit opt-in.
GitHub CI verifies the Rust implementation, not physical Android Chrome use.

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
reads at most the 100 most recent titles; it does not modify the database.
Leave the environment variable unset to run without this opt-in store. Use the
literal loopback URL shown above; other hostnames are not accepted by the
investigation endpoint. Do not use this preview to store sensitive records.

## Compare supplied public organisation records offline

Run from the workspace root. This synthetic example exercises a name change.

```bash
cargo run --locked -p huntsman-dingo -- organisation-audit <<'JSON'
{"organisation":"Demo","records":[
  {"url":"https://demo.example/archive","observed_unix":1704067200,"field":"trading_name","value":"Demo One"},
  {"url":"https://demo.example/?a=1&b=2","observed_unix":1735689600,"field":"trading_name","value":"Demo Two","parent":0}
]}
JSON
```

Supply one organisation per JSON document (256 KiB maximum, 1–256 records).
Use public organisation records only. Fields are registered_name, trading_name,
abn, website or business_status. Times are observation seconds since Unix epoch.
Each optional parent is the zero-based index of the record that led to this source.
Missing targets and cycles fail. The output preserves input values and lists
root indices, chronological indices, repeated exact URL/field/value triples
and fields with differing values. Different observations can reflect history.
Discovery links do not establish copying or independence. URLs are labels with
bounded ASCII dotted-host HTTPS checks only. Keep original URLs, including
their parameters. Submit public data only. Limit organisation names to 256
bytes and URL and value strings to 4096 bytes each. An ABN comparison removes
ASCII spaces and applies the [ABR checksum](https://abr.business.gov.au/Help/AbnFormat).
Invalid values remain visible. The checksum cannot establish registration.
Name and status comparisons collapse whitespace. Different values observed
in the same second are listed separately. A root is a discovery path, never
proof of independent confirmation.

### Save and revisit a case

Without a case ID the audit reads stdin and writes JSON only. With the private
HUNTSMAN_INVESTIGATIONS_DB configured, use an existing case ID. For example,
on a new database with case 1 and the above example saved as demo.json:

```bash
./target/release/huntsman-dingo organisation-audit 1 < demo.json
./target/release/huntsman-dingo organisation-history 1
./target/release/huntsman-dingo organisation-export 1 1
```

Each upload is a complete snapshot. Repeating the last exact input reuses its
revision. A changed input appends a revision. Use the returned revision in
the export command to retrieve the original bytes. History recalculates audit
summaries for the latest 20 revisions using current rules. Stored times are
Unix seconds, distinct from observation times. Open Investigations → Organisation
evidence to view the latest 20 across cases via GET /api/organisation-audits.
The local dashboard omits raw URLs and values. No external collection occurs.

Parent references may also be supplied as a parents array of zero-based
indices. The union with parent is limited to 16 distinct references per row.
all_roots_by_index lists every upstream root. root_by_index is null when
multiple roots apply. The single-root removal check groups exact root URLs
and drops every dependent row when a root is removed. It also requires two
different observation URLs. URL aliases and syndicated sources may still
overlap. Treat this as a sensitivity test, never as identity verification.
An optional published_unix later than observed_unix raises a date warning.
