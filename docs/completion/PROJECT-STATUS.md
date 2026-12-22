# HUNTSMAN-DINGO — Canonical completion status

## Objective
Deliver a native Rust OSINT and graph-analysis platform for unrooted Android AArch64 Termux with mobile Chrome Web UI, aiming for evidence-based functional parity with SpiderFoot and Maltego.

## Baseline
- Last independently inspected main: `e95eb81f300ecb88418922678fb8e8e05646de47` (before this tracking change).
- CI, Rust source checks and source archive workflows: PASS on that SHA.
- Physical Termux source archive: 57 Git-tracked files, verification PASS; SHA-256 `c03ef74d5a7a60d24709cb56efc43a20985b5da348d5beae77840eda621dc2f9`.
- Physical Termux native build and runtime acceptance at current HEAD: NOT_TESTED.
- Overall project completion: **35% provisional historical estimate, not an evidence-derived metric**. Do not change until criteria-based recomputation.
- SpiderFoot/Maltego parity: NOT_TESTED.

## Current milestone
V21: Native Android release and runtime acceptance, followed by V22: source/functionality inventory and consolidation.

## Open PR candidates (last inspected)
#2 graph API; #10 selective graph; #11 native validation worker; #15 installer; #22 SQLite provenance; #23 organisation auditing; #24 major integration; #26 evidence adapter (prior CI failure); #27 source inventory. Reinspect current state before integration.

## Required acceptance
Rust fmt/check/clippy/test/release, physical Android CLI/API/UI/SQLite/graph/import-export acceptance, 16 KiB ELF alignment, resource measurements, reproducible source archive, and capability-level SpiderFoot/Maltego comparison.

## Next action
On physical Termux: inspect worktree and branch; fast-forward clean local main; run locked offline workspace gates and runtime acceptance; capture SHA, commands, exit codes and AEST timestamps. Independently inventory open PR unique functionality, then integrate passing changes in dependency order.

## Tracking discipline
Update `COMPLETION-MATRIX.csv`, `PARITY-MATRIX.csv`, and `NEXT-ACTION.md` with actual evidence. Distinguish IMPLEMENTED, OBSERVED and VERIFIED. Do not infer native acceptance from GitHub CI.
