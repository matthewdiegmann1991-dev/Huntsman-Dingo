# Source-consolidation reconciliation

This record recovers the non-destructive inventory contract from PR #27 without overlaying its historical application sources. It is a source review, not release or physical-device acceptance.

## Pinned comparison (2026-12-29 AEST)

- Destination: `matthewdiegmann1991-dev/Huntsman-Dingo`, `main`
- Comparison baseline: `8f55f132756f9f41023c62563675180a91e48c77`
- Historical PR #27 head: `122136304fa0e784c8cd3e59fe515bd507271bb3`
- Merge base: `8a2fd133f18031494c6e6083c0db4152a0a987cf`
- GitHub compare: 44 candidate-only commits, 354 baseline-only commits, 12 changed paths.
- GitHub Contents API blob comparison: 9 changed paths present at different blob IDs; 3 historical additions absent from the baseline; 0 exact matches across those 12 paths.

Only this documentation is proposed for import. No historical executable bytes or private repository content are copied. The original branch remains intact; this is not proof of functional equivalence or grounds to close its outstanding code review.

## Non-destructive integration contract

1. Pin the destination and each authorised source commit. Preserve repository identity, commit, path, Git object ID, byte hash, file mode and the licence/permission context in the relevant private evidence record.
2. Compare blobs at the actual destination. Exact same-mode byte matches are duplicates; different hashes are review candidates, not evidence of either a regression or a missing feature.
3. Keep original and derived source inventories separate. Do not publish private snapshots, identifiers, credentials or private evidence in a public repository.
4. Assess individual requirements and interfaces, not entire stale branches. Preserve newer implementations, API contracts, rollback and resource bounds. Use focused Rust changes and synthetic, non-personal fixtures for each independently accepted increment.
5. Run the prescribed locked workspace gates on the exact merge preview; verify GitHub merge and read back destination objects. Record any unavailable, failed or skipped gate separately.
6. Distinguish Linux CI, Android cross-build, physical rootless Termux execution, and production installation. Do not use one as a substitute for another.
7. Preserve the source branches and recovery evidence until all distinct eligible requirements are reconciled. Do not force-push, delete history, or silently replace working services.

## Outstanding disposition

- Historical inventory contract: documented here.
- Historical runtime code: not imported; path-level divergence requires requirement-level comparison and review.
- Other repository source material: no new retrieval, deduplication, or redistribution undertaken in this change.
- Physical Termux execution and release acceptance: not established by documentation or this historical comparison.
