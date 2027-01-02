# Repository layout and source-of-truth policy

The GitHub `main` branch is the canonical source of HUNTSMAN-DINGO. A local directory name, detached checkout, installed executable or historical acceptance receipt does not establish a newer authoritative revision.

## Maintained layout

| Path | Responsibility |
| --- | --- |
| `Cargo.toml`, `Cargo.lock` | Single Rust workspace and locked dependency graph |
| `crates/huntsman-dingo/` | CLI, local dashboard, API and investigation functionality |
| `crates/manifest-compare/` | Bounded manifest comparison service |
| `crates/manifest-compare/xtask/` | Workspace verification tasks |
| `crates/hse-node/` | Separate local telemetry/recon service |
| `scripts/` | Termux bootstrap, installation, native acceptance and regression tests |
| `scripts/lib/` | Shared shell implementation for script entrypoints |
| `tests/` | Standalone integration and regression fixtures |
| `.github/workflows/` | Hosted CI; not a substitute for native Android acceptance |
| `PROVENANCE.json` | Recorded source and derived-workspace provenance |

Avoid relocating existing paths without updating Cargo workspace membership, shell references, workflow paths, provenance records, documentation and associated regression fixtures in the same change.

## Runtime and generated data

Keep generated build artifacts, evidence, investigation databases, logs and local secrets outside versioned source. Cargo outputs belong under ignored `target/` directories. Installed executables and persistent investigation state belong under private Termux locations as defined by the maintained installer and service manager. Do not commit investigation records or forensic audit bundles.

## Change and verification contract

1. Confirm the current GitHub `main` commit and record the exact base SHA.
2. Create a focused branch from that SHA; do not reset or discard dirty Android checkouts.
3. Keep Rust workspace and installer paths stable unless a migration is tested.
4. Run shell syntax checks, locked Rust format/check/clippy/tests and relevant regression fixtures.
5. Require successful hosted CI and independently verify the PR diff before merging.
6. Run physical Android AArch64 Termux acceptance for native release claims.
7. After merging, verify the published `main` SHA and check CI on that commit.

## Audit evidence

Treat local audit receipts as point-in-time observations. Hash manifests detect subsequent changes only when the manifest itself is independently trusted. Git connectivity checks do not establish remote freshness, runtime correctness or source authenticity. Never classify an unreadable checkout as clean.

## Acceptance labels

- **PASS:** A specified check executed and satisfied its criterion.
- **FAIL:** A specified check executed and violated its criterion.
- **UNKNOWN:** Available evidence cannot establish the result.
- **BLOCKED:** A required prerequisite prevents the check from executing.

Do not promote a branch to verified `main` status solely because its diff is small or its Git history is linear.
