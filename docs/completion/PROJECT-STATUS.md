# HUNTSMAN-DINGO — Canonical completion status

## Objective

Deliver an integrated Rust-first local platform for unrooted Android AArch64
Termux with CLI, loopback HTTP API and mobile Chrome Web UI. Preserve data,
provenance, existing functionality and recoverable history. Assess comparative
capabilities against explicit tests rather than claiming unmeasured parity.

## Latest inspected baseline

Observed 2026-12-24 19:12 AEST (before this tracking-only update).

- Canonical repository: `matthewdiegmann1991-dev/Huntsman-Dingo`, branch `main`.
- Inspected commit: `15f41b900b3365a0b6fa2ca96972acc7b074308b`.
- Git tree: `d6c583ee4fd233c69905fa006e5e1713c0be1601`.
- Tracked files: 68, full recursive tree returned.
- Last source change: portable archive checksum; the other 67 tracked paths
  retained their prior blob identities and modes.
- This document records evidence for the inspected commit, not for the
  subsequent documentation commit containing this update.

## Verified source delivery

| Criterion | Status | Evidence for inspected commit |
|---|---|---|
| Canonical source published | PASS | [Exact commit](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/commit/15f41b900b3365a0b6fa2ca96972acc7b074308b) |
| GitHub verification job | PASS | [verify](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/51552091999/job/159326370812) |
| Hosted Rust workspace | PASS (non-native) | [Ubuntu workspace](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/51552091950/job/159326370811) |
| Complete tracked-source archive | PASS (hosted) | [source-archive](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/51552091931/job/159326369965), 68 files |
| Portable checksum | PASS (hosted) | Archive workflow reported filename-relative SHA-256 verification successful |
| Physical Android archive extraction | NOT_TESTED | Hosted archive success is not device acceptance |
| Physical Android native build, runtime and installation | NOT_TESTED | No exact-revision native receipt established |
| End-to-end feature completeness and comparative parity | NOT_VERIFIED | Requires criterion-level inventory and acceptance evidence |

Archive: `HUNTSMAN-DINGO-15f41b900b3365a0b6fa2ca96972acc7b074308b.zip`

Inner ZIP SHA-256 (archive workflow):

```text
0b4beed22774be45283384917243451ab0580ae79847fad48f1c2b4d5576910d
```

[Artifact run](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/51552091931),
artifact ID `17752639571`. The artifact wrapper is a different ZIP; its
GitHub-reported SHA-256 is
`60fed79ebba2feaf15eafcda5339a5830cbefc2bf8daddcb95fe9f8398dc7032`.
The inner digest and wrapper digest must not be interchanged. Artifact expiry
was reported as 23 January 2027, 19:07 AEST.

## Candidate disposition

Eleven open pull requests were present at inspection. Open does not mean
integrated; draft does not mean released. Two recent candidates have hosted
checks passing at their exact heads:

| PR | Exact head | Hosted checks | Native acceptance | Disposition |
|---|---|---|---|---|
| [#31](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/pull/31) | `0738da641cd63823a895dbf5d45622830faf4d14` | 2/2 PASS | NOT_TESTED | Draft; not merged |
| [#32](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/pull/32) | `e979158a86d6ef8e9fdaf51433ff65a9eff77296` | 2/2 PASS | NOT_TESTED | Draft; not merged |

PR #32's initial hosted jobs stopped on a Rust formatting difference in a
test. The corrective commit is formatting-only. Its subsequent policy and
workspace jobs passed. Neither this repair nor the hosted checks establish
native runtime behaviour or approval to merge.

Other open candidates: #2, #10, #11, #15, #22, #23, #24, #26, #27. Reinspect
against live main before any individually scoped reconciliation. Do not infer
uniqueness, compatibility or completion from PR titles.

## Acceptance and next action

1. Revalidate live main and the exact tracked-source inventory before editing.
2. Complete a primary file objective with indispensable integration and
   non-regression checks. Respect repository policy and candidate-specific
   acceptance constraints; do not bulk-merge historical branches.
3. Publish coherent source milestones and generate exact-commit archives.
   Native verification is a separate user-owned acceptance surface.
4. For device acceptance, use physical unrooted Android AArch64 Termux:
   locked Cargo checks, build and tests; binary/source identity; 16 KiB ELF
   alignment; owned loopback service, CLI/API/UI, persistence and restart;
   resource measurement; and same-phone Chrome confirmation. Record exact
   commands, exit codes, revision, binary digests and AEST timestamps.
5. Update the remaining completion records and parity matrix against
   criterion-specific evidence; reopen any criterion invalidated by later
   changes. Treat earlier baseline entries as historical, not live status.

The previous 35% figure was a provisional historical estimate, not a measured
percentage. No defensible overall completion percentage is established.
Retain historical evidence in the changelog and build-results ledger. Never
conflate implemented, committed, published, hosted-tested and independently
verified native functionality.
