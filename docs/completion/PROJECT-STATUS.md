# HUNTSMAN-DINGO — Canonical completion status

## Objective

Deliver an integrated Rust-first local platform for unrooted Android AArch64
Termux with CLI, loopback HTTP API and mobile Chrome Web UI. Preserve data,
provenance, existing functionality and recoverable history. Assess comparative
capabilities against explicit tests rather than claiming unmeasured parity.

## Latest inspected baseline

Observed 2026-12-25 15:36 AEST (before this tracking-only update).

- Canonical repository: `matthewdiegmann1991-dev/Huntsman-Dingo`, branch `main`.
- Inspected commit: `534a23d41b01bde29c32f164aca7f106f73dfba6`.
- Git tree: `6443047ab02d6a5009840025c82dbad6a85aa020`.
- Tracked files: 78, full recursive tree returned.
- Last source change: verified first-install bootstrap pin refresh
  ([PR #89](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/pull/89)), following installer and bootstrap lock preservation fixes (#87–88).
- This document records evidence for the inspected commit, not for the
  subsequent documentation commit containing this update.

## Verified source delivery

| Criterion | Status | Evidence for inspected commit |
|---|---|---|
| Canonical source published | PASS | [Exact commit](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/commit/534a23d41b01bde29c32f164aca7f106f73dfba6) |
| GitHub verification job | PASS | [verify](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/51730393725/job/159917819410) |
| Hosted Rust workspace | PASS (non-native) | [Ubuntu workspace](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/51730393815/job/159917819835): 153 passed, 0 failed, 1 ignored |
| Complete tracked-source archive | PASS (hosted) | [source-archive](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/51730393799/job/159917819035), 78 files |
| Physical Android archive extraction | NOT_TESTED | Hosted archive success is not device acceptance |
| Physical Android native build, runtime and installation | NOT_TESTED | No exact-revision native receipt established |
| End-to-end feature completeness and comparative parity | NOT_VERIFIED | Requires criterion-level inventory and acceptance evidence |

The ignored test is the physical-device 600-second endurance case. Hosted
checks are not native runtime acceptance and must not be counted as such.

Archive: `HUNTSMAN-DINGO-534a23d41b01bde29c32f164aca7f106f73dfba6.zip`

Inner ZIP SHA-256 (archive workflow):

```text
ca0e443f588b308b57500b9dfb6dc414619fa5b9743a65d382950db7cc961156
```

[Artifact run](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/51730393799), artifact ID
`17826363030`. The separate artifact-wrapper SHA-256 reported by GitHub is
`6ad5745543c2dc5a1149a41c4eee0d8132db497dfcdd89200a134a89adafaecc`.
The inner digest and wrapper digest must not be interchanged. Artifact
expiry reported as 24 January 2027, 15:15 AEST.

## Completion accounting

[FEATURE-INVENTORY.json](FEATURE-INVENTORY.json) is the detailed scope and
path ledger. Its recorded evidence snapshot is the exact inspected main above;
coverage for later commits must be reconciled against path, blob and mode.
Its 17 feature groups distinguish 11 hosted CI-pass scopes, one verified archive scope and five not-tested scopes.
Implementation status is separate: 13 partial, three unknown and one
implemented. These counts are not a percentage of project completion.

The reconciled ledger records 43 targeted-review and 35 inventoried-only
paths at its pinned tree. Targeted reviews are not full-file completion or test
acceptance. Unknown feature
coverage includes transform and comparative parity requirements; do not
claim SpiderFoot or Maltego parity without equivalent admissible tests.

## Candidate disposition

Eleven open pull requests were returned at inspection. Exact heads follow.
Open or draft does not mean integrated; no current native receipt or
merge eligibility is implied by this table.

| PR | Exact head | State |
|---|---|---|
| [#57](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/pull/57) | `3c7c38b95fe6489ee53293a28d57917246d6d801` | Draft |
| [#32](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/pull/32) | `2321edc7ab7e86015b3604aea67340e374d1a18f` | Draft |
| [#27](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/pull/27) | `122136304fa0e784c8cd3e59fe515bd507271bb3` | Draft |
| [#26](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/pull/26) | `95345cb84467eced081621255f410b6261267d23` | Draft |
| [#24](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/pull/24) | `41358d5356eb995a1fa52e9e2cbe35c452af84d1` | Draft |
| [#23](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/pull/23) | `23d377ab3667da0aec3f38b601dc77f39d044e3b` | Draft |
| [#22](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/pull/22) | `92c8b17d2e250ef14afaa1a229897bc9fa28d773` | Open |
| [#15](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/pull/15) | `7829b6aa816370b48b2ef721e33307caef1464e4` | Open |
| [#11](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/pull/11) | `91839f38ad63eee109c11d9d50055d43c67f58e6` | Draft |
| [#10](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/pull/10) | `250c096ee4130eb0ad552d96c28452b416e2e696` | Open |
| [#2](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/pull/2) | `83631d79e908de6237d263c110761cc38d6bff69` | Draft |

Reinspect each candidate against live main before any individually scoped
reconciliation. Preserve unrelated and superseded work in history; do not
infer uniqueness, compatibility, or completion from PR titles or bulk-merge
historical branches.

## Acceptance and next action

1. Revalidate live main and the exact tracked-source inventory before editing.
2. Complete a primary file objective with indispensable integration and
   non-regression checks. Respect repository policy and candidate-specific
   acceptance constraints.
3. Publish coherent source milestones and generate exact-commit archives.
   Native verification is a separate user-owned acceptance surface.
4. For device acceptance, use physical unrooted Android AArch64 Termux:
   locked Cargo checks, build and tests; binary/source identity; 16 KiB ELF
   alignment; owned loopback service, CLI/API/UI, persistence and restart;
   resource measurement; and same-phone Chrome confirmation. Record exact
   commands, exit codes, revision, binary digests and AEST timestamps.
5. Reconcile remaining completion records and parity matrix against
   criterion-specific evidence; reopen any criterion invalidated by later
   changes. Treat earlier baseline entries as historical, not live status.

The previous 35% figure was a provisional historical estimate, not a measured
percentage. No defensible overall completion percentage is established.
Historical snapshots remain available in Git history. Never conflate
implemented, committed, published, hosted-tested and independently verified
native functionality.
