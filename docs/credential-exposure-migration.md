# Credential exposure normalization (initial migration)

## Scope

This is a **partial, offline defensive migration** of Cr3dOv3r concepts, not a port of its credential-testing engine.

Upstream reference: D4Vinci/Cr3dOv3r at commit
`49bbdbef44d6e339615cb38d45fe3b0b0e747503`.
Historical Cr3dOv3r heuristics (missing login form, missing failure words) cannot
reliably establish authenticated sessions. The legacy HIBP v2 and GhostProject
integration is not copied.

## Rust contract

`huntsman_dingo::credential_exposure::{ExposureRecord, ExposureKind, EvidenceStatus, normalize, evidence_key}`

- Accept caller-provided metadata only; make no HTTP requests.
- Require nonempty subject, source, source reference, observation time, description.
- Require a 64-digit hexadecimal evidence digest supplied by the vault.
- Reject explicitly labelled credential strings in the subject or description.
- Reject positive authentication claims; downgrade other authentication observations to UNKNOWN.
- Preserve PASS/FAIL for breach metadata only as **source-evidence statuses**, not proof of live account compromise.

## Security boundaries and limitations

The string check is a basic guard, **not a comprehensive secret detector**.
Do not pass raw passwords, authentication tokens, cookies or breach dumps into this API.
The SHA-256 value is format-checked but **not independently recalculated** here.
The source reference and timestamp are caller claims until verified by the evidence vault.
The `evidence_key` tuple is a correlation key, not a cryptographic signature.
No API keys, credentials or account login operations are required.

## Verification

Run from the repository root:

```sh
cargo fmt --all -- --check
cargo check --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --workspace --release --locked
```

These commands have **not yet been executed** for this branch. GitHub commit success
does not establish compilation or physical Android AArch64 acceptance.

## Next stages

1. Run Rust CI and repair compilation/lint/test failures.
2. Introduce structured source receipts with hash verification and privacy-preserving subject identifiers.
3. Add consent-gated, documented breach metadata adapters with explicit HTTP error and rate-limit classification.
4. Add disk-backed deduplication, evidence-vault integration and deterministic offline fixtures.
5. Run native Termux acceptance on an AArch64 Android device, then review integration without automatic merge.
