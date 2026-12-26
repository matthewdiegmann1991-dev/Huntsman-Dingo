# HUNTSMAN-Dingo — consolidated Rust workspace

This repository is a source-preserving Rust workspace optimized for unrooted Android Termux AArch64. `huntsman-dingo` is the consolidated local entrypoint and web dashboard; specialized engines remain separate processes to keep memory use and failure domains isolated on Termux.

## Canonical Termux bootstrap (current main)

The maintained bootstrap is already present on `main` at
[`scripts/bootstrap-termux.sh`](scripts/bootstrap-termux.sh). It checks the
Android AArch64 environment, verifies the canonical origin, refuses dirty or
divergent checkouts, fast-forwards clean `main`, and invokes the installer and
native verifier. Install the prerequisites listed below before running it.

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
and verification to the maintained `scripts/bootstrap-termux.sh`. It does not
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

## Rust-native Google Digital Asset Links lookup

The workspace includes a bounded Rust client for Google's documented public
[Digital Asset Links API](https://developers.google.com/digital-asset-links/reference/rest/v1/statements/list).
It lists public website statements for the
`delegate_permission/common.handle_all_urls` relation. It is a limited,
public-asset integration—not a full GHunt port and not a Google-account
reconnaissance or authentication implementation.

Enable the Digital Asset Links API in a Google Cloud project and supply its
API key through the environment. The key is not accepted as a command-line
argument and is not printed in errors or output:

```sh
read -rsp 'Google API key: ' GOOGLE_API_KEY
printf '\n'
export GOOGLE_API_KEY
cargo run --locked -p huntsman-dingo -- google-dal-list example.com
unset GOOGLE_API_KEY
```

The client enforces DNS-hostname input, HTTPS to Google's API, disabled
redirects, connection/read timeouts and a 1 MiB response limit. It does not
follow redirects or access private Google account data. Do not commit API keys
or put them in shell history. The implementation uses the workspace's existing
Rust HTTP dependency family and does not invoke Python, pip, Poetry or a
Python subprocess.


## Google account integration (user-consented)

The Google integration now includes a read-only Google Drive metadata listing
path using Google's documented **TV and Limited-Input Device OAuth** flow.
Create an OAuth client of type **TVs and Limited Input devices**, enable the
Google Drive API, and add your account as a test user if the consent screen is
in testing mode. The supported scope is only
`https://www.googleapis.com/auth/drive.file`: the app can see files it created
or files explicitly opened/shared with it, not the user's entire Drive.

Set a long passphrase using a hidden terminal prompt before authorizing. The
refresh token is stored in an AES-256-GCM encrypted vault; the encryption key
is derived with PBKDF2-HMAC-SHA256 (600,000 iterations). The vault directory
and file are restricted to owner-only permissions on Unix-like systems.
Access tokens are refreshed in memory and are not persisted.

```sh
read -rsp 'Google vault passphrase (12+ characters): ' HUNTSMAN_GOOGLE_VAULT_PASSPHRASE
printf '\\n'
export HUNTSMAN_GOOGLE_VAULT_PASSPHRASE
read -rp 'Google OAuth client ID: ' GOOGLE_OAUTH_CLIENT_ID
export GOOGLE_OAUTH_CLIENT_ID
# Optional: only if your Google device OAuth client requires a client secret.
# Read it with a hidden prompt; never place it in shell history.
# read -rsp 'Google OAuth client secret: ' GOOGLE_OAUTH_CLIENT_SECRET
# printf '\\n'
# export GOOGLE_OAUTH_CLIENT_SECRET

cargo run --locked -p huntsman-dingo -- google-drive-authorize "$GOOGLE_OAUTH_CLIENT_ID"
cargo run --locked -p huntsman-dingo -- google-drive-list
cargo run --locked -p huntsman-dingo -- google-capabilities

unset HUNTSMAN_GOOGLE_VAULT_PASSPHRASE GOOGLE_OAUTH_CLIENT_ID GOOGLE_OAUTH_CLIENT_SECRET
```

The Drive listing is capped at 5 pages / 500 files, excludes trashed files,
returns metadata only, and includes the observation time, API source, granted
scope, page count, truncation indicator and SHA-256 digest of the response
bodies. It does not download file content.

**Gmail:** not implemented through this device flow. Google's documented
device flow does not permit Gmail API scopes; Gmail read scopes are restricted
and require a separate authorization, policy and verification assessment.
The Gmail API user-data policy also limits permitted application use cases, so
adding it requires a separate product-purpose and compliance review.

**Google Account ID / Gaia ID:** the documented Google People API
`people.get` endpoint supports a public-profile lookup by
`people/{account_id}`. The `google-gaia-lookup <google-account-id>` command
requests only `names,emailAddresses,metadata`, records the source URL,
observation time and response SHA-256, and does not request privileged OAuth
scopes. Google may omit email addresses or other fields when they are not
public. This is not a method for bypassing privacy settings or resolving
private account data. Set `GOOGLE_API_KEY` if your Google Cloud project/API
configuration requires an API key.

The integration uses no Python, pip, Poetry, GHunt cookies or undocumented
Google endpoints. Google OAuth and Drive API access remains subject to the
user's consent, Google Cloud configuration, API enablement and applicable
Google policies.
