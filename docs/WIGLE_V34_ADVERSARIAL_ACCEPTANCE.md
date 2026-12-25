# WiGLE v3.4 adversarial acceptance test

## Scope

This test adds a native Android AArch64, offline adversarial check for the WiGLE importer. It uses six synthetic CSV exports and does not scan radios, read WiGLE private app data, or use real observations.

## Execute on the handset

From the repository root in Termux:

```bash
bash scripts/wigle-v34-adversarial-test.sh
```

The script builds the release `wigle-import` binary, imports synthetic BLE/Wi-Fi exports into a temporary derived database, and checks:

- same BLE address with different observations inside the 120-second window is a candidate, never confirmed;
- a rotating BLE address does not create an address-only identity match;
- malformed BLE addresses remain preserved but cannot correlate;
- timezone-naive timestamps remain raw and are not treated as UTC;
- identical address text across BLE and Wi-Fi does not cross-correlate;
- all source records remain present;
- source files and content-addressed vault copies retain their original SHA-256;
- SQLite integrity remains valid.

## Acceptance boundaries

A PASS establishes only the synthetic cases encoded by this test on the device where it is run. It does not establish physical transmitter identity, prove that a locally administered address is randomised, measure real-world false-positive rates, validate every vendor export schema, or prove collection time/location. Candidate matches remain review-only.

The test intentionally does not upgrade candidate matches to confirmed matches. Existing exact-fingerprint confirmations remain exact data equivalence only, not proof of a single physical transmitter.

## Required accompanying gates

Run the repository's existing native checks as well:

```bash
cargo fmt --all -- --check
cargo metadata --locked --format-version 1 --no-deps >/dev/null
cargo check --locked -p huntsman-dingo
cargo clippy --locked -p huntsman-dingo --all-targets -- -D warnings
cargo test --locked -p huntsman-dingo
cargo build --locked --release -p huntsman-dingo
bash scripts/wigle-termux-smoke-test.sh
bash scripts/wigle-v34-adversarial-test.sh
```

Record the exact HEAD, tree, command exit codes, AEST timestamps, and clean/dirty worktree state. The 600-second physical-device endurance test is separate and must not be reported as passed unless actually run.
