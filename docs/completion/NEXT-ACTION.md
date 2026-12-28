> **Current integration checkpoint (29 Dec 2026):** see [INTEGRATION-2026-12-29.md](INTEGRATION-2026-12-29.md) for the latest inspected main, landed work and outstanding queue. The pinned evidence and actions below are historical; refresh before executing.

# Next execution handoff

## Last verified source checkpoint

- Inspected 2026-12-24 21:05 AEST, before this tracking-only update.
- Canonical main: `27630e1e7d2346845881d1a61838c248cba462b2`.
- Git tree: `8384accbb4a7dda79d2ca9d8c93df08226ecb903`; 68 tracked files.
- [PR #35](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/pull/35)
  corrected local manifest HTTP parsing and request-read deadlines.
- [Policy verification](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/51563853272/job/159365423706),
  [Ubuntu workspace checks](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/51563853378/job/159365424122)
  and [source archive](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/51563853306)
  passed for that source revision. The hosted workspace recorded 113 passing
  tests and zero failures. The archive verified all 68 tracked files.
- Physical Android build, installation, runtime and Chrome acceptance for this
  revision: NOT_TESTED. Hosted checks are not physical acceptance.

## Source engineering lane

1. Re-read live main and open candidates; pin the exact revision and tree.
2. Reconcile one primary file objective at a time, including indispensable
   integration changes. Preserve working functionality and provenance.
3. Compare pending candidates individually: #31 workspace lint inheritance
   overlaps the now-landed manifest web adapter; #32 metrics and #33
   service lifecycle both touch the application entry point; #34 adds an
   independent loopback contract test. Respect each candidate's existing
   draft and acceptance status; do not bulk-merge or overwrite concurrent work.
4. Satisfy repository-enforced checks, publish coherent source milestones
   through the normal GitHub workflow, and verify the published tree and
   commit-specific archive. Keep hosted and physical verification distinct.
5. Update completion and parity records with exact criterion-level evidence.
   Do not assign a project-wide percentage without a measured denominator.

## Native acceptance lane (user-owned)

1. Use physical unrooted Android AArch64 Termux; verify a clean exact checkout
   and preserve existing installation and state.
2. Run locked, applicable native Cargo formatting, check, Clippy, tests and
   release build. Use offline mode only when the required dependencies are
   available; record missing dependencies rather than weakening a check.
3. Verify exact source and binary identity, 16 KiB ELF alignment where
   applicable, CLI, owned loopback HTTP service, SQLite persistence, restart,
   resource bounds and same-phone Chrome. Use local synthetic fixtures.
4. Record actual commands, exit codes, revision, binary digests and AEST
   timestamps. Do not claim native acceptance before observing the evidence.
   The source engineering lane may continue while this lane is outstanding.

No defensible overall completion percentage is established. Consult
`PROJECT-STATUS.md`, `COMPLETION-MATRIX.csv` and `BUILD-RESULTS.jsonl`
for criterion-level records, treating their pinned revisions as historical
unless revalidated against current main.
