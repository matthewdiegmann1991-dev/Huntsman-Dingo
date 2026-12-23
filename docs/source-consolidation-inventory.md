# HUNTSMAN-DINGO source consolidation inventory

This is a **candidate inventory**, not a merged release or evidence of physical Android acceptance.

## Canonical baseline

- Destination: `matthewdiegmann1991-dev/Huntsman-Dingo`, branch `main`
- Observed commit: `8a2fd133f18031494c6e6083c0db4152a0a987cf`
- Git recursive tree inspection: 49 tracked blobs; 334,847 total declared blob bytes; not truncated.
- Existing Rust workspace: `crates/huntsman-dingo`, `crates/manifest-compare`, `crates/hse-node`.
- Existing installation, service management, CI and provenance files must be preserved.

## Additional authorised source snapshots

| Source repository | Pinned source commit | Tracked blobs | Declared blob bytes | Disposition |
| --- | --- | ---: | ---: | --- |
| `matthewdiegmann1991-dev/Huntsman-` | `f79b73125ff1ea8c94b24e488781ce85f039782c` | 1581 | 15319417 | Candidate only |
| `EmmmmDeee123/Huntsman-` | `5da16bde0f57698b8d140cae88fa0f3d7ad6db24` | 2583 | 47158084 | Candidate only; private source, do not republish without separate review |

These figures are from the GitHub recursive tree API; they are not deduplicated or verified downloadable archive sizes. Other branches and historical commits may contain additional unique material.

## Potentially reusable components

- Public Huntsman source: `src/` (505 tracked files), `tests/` (199), `xtask/` (44), `docs/` (80), `scripts/` (46), `examples/` (8), `tools/` (7). `changelog.d/` contains 645 entries; preserve history but do not import as executable code.
- Private Huntsman archive: `rust/` (2537 tracked files), `python/` (24), `snapshots/` (20), plus archive verification metadata. Its README identifies the Python edition as an independent offline foundation with incomplete Rust parity.

## Non-destructive integration contract

1. Retrieve the exact pinned trees and blobs, preserving their repository, commit, path, blob SHA, and license/permission context.
2. Compute content hashes and distinguish byte-identical duplicates from same-path conflicts.
3. Record unique files in an immutable provenance manifest; do not blindly overlay source trees or copy private repository content to a public destination.
4. Assess each distinct module for API compatibility, Android AArch64 support, dependencies, permissions, resource bounds and security.
5. Import only compatible functionality in focused commits with tests; preserve alternative implementations as separately identified historical evidence where permitted.
6. Run relevant Rust workspace gates and native Termux tests; physical device acceptance remains blocked until observed.
7. Preserve source archives, application data, working services, and unrelated features.

## Current acceptance status

- Repository identities and pinned tree inventories: **VERIFIED through GitHub API**.
- Cross-repository bytewise deduplication: **NOT_TESTED**.
- Unique module functionality and suitability: **NOT_TESTED**.
- Source imports: **NOT_TESTED**.
- Cargo regression suite: **NOT_TESTED**.
- Physical Android Termux acceptance: **BLOCKED**.
- Full consolidated ZIP inside ChatGPT: **NOT_CREATED**.

This document must not be used as a release approval or as a substitute for actual source imports.
