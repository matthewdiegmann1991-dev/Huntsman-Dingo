# Native Android release acceptance contract

This document distinguishes GitHub integration from physical Android release acceptance. It is not a release certificate.

## Canonical build and runtime

- Canonical repository: `matthewdiegmann1991-dev/Huntsman-Dingo`, branch `main`.
- Target: unrooted Android AArch64 Termux.
- Product: one Rust-native executable with local HTTP server and embedded mobile Web UI; no mandatory external runtime services or paid APIs.
- Preserve historical evidence, source provenance, existing functionality, and a recoverable installation.
- A GitHub CI success alone cannot certify physical-device acceptance.

## Mandatory release gates

1. Pin the exact candidate commit and installed executable SHA-256, record AEST timestamps and command exit codes.
2. Run `cargo fmt --all -- --check`, locked workspace check, clippy with `-D warnings`, locked tests, and a release build. Record each result independently.
3. On the physical device, verify executable identity, loopback binding, HTTP response framing, endpoint behavior, mobile Chrome rendering, background lifecycle and cleanup.
4. Run the sustained HTTP validator for **600 uninterrupted seconds**. Preserve request counts, failure counts, missed slots and resource samples.
5. Verify SQLite integrity and logical non-mutation where tests require read-only operation, plus resource ceilings and post-run cleanup.
6. Recheck repository and binary identity after the run; compare functional coverage against the prior accepted baseline.
7. Mark release acceptance PASS only when every mandatory gate is directly observed passing. Otherwise use FAIL, BLOCKED or NOT_TESTED with the underlying evidence.


## Operator-only candidate endurance test

The canonical Rust integration test `native_candidate_endurance_600s` exercises the Cargo-built release candidate on an isolated ephemeral loopback port. It runs one identity and one status request per monotonic second, checks HTTP framing and exact CLI/API JSON parity, reads only the owned child process's memory counters, and confirms process cleanup. It is ignored during normal CI; a two-second hosted fixture exercises the same mechanism without asserting native acceptance.

From a clean, exact canonical checkout on physical unrooted Android AArch64 Termux, after the candidate Cargo checks:

```bash
bash scripts/run-native-candidate.sh "$(git rev-parse HEAD)"
cargo test --locked -p huntsman-dingo --release --target aarch64-linux-android --test loopback_http_contract native_candidate_endurance_600s -- --ignored --nocapture
```

Preserve the complete output, exact commit, target directory, executable hash, exit code and AEST timestamps. Missing kernel memory counters or a missed sample fail the test. The test does not install, replace or certify the installed executable, and is not Chrome rendering, full SQLite integrity or full release acceptance. Reconcile source and candidate hashes separately before promotion.

## Evidence as of 2026-12-23 (Australia/Brisbane)

- Last user-observed canonical checkout: `aa952d44d51cd14ecc5477ce303ddd5a4b1c5c02`.
- V21.1 controller source SHA-256: `59879184c34becfc37d070808e1098b0ed95940a4cf496066adb50f8f3fe01bc`; four unit tests and HTTP smoke checks previously passed on Android.
- The earlier Stage 5 validator was interrupted after approximately 534 seconds; 535 recorded requests, zero recorded failures. This is **not** a completed 600-second acceptance run.
- V22 controller hardening remains a candidate; the observed patch attempt stopped before compilation. No V22 release claim is justified.

## Integration policy

Open pull requests are independent candidates. Review each against the current main tree, resolve conflicts without deleting unrelated functionality, and require applicable CI and device gates before merging. Do not use force pushes or automatically merge draft, conflicted or unverified feature branches. Document the source commit, changed files, test evidence and remaining limitations for every integration.

## Acceptance record

`FULL_ANDROID_RELEASE_ACCEPTANCE=NOT_VERIFIED`

Update this record only after obtaining complete native evidence; never infer a pass from a dashboard status string, partial test log or successful GitHub commit.
