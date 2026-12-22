# Canonical native validation entrypoint

This branch adds `scripts/run-native-candidate.sh` to the canonical repository. It addresses the missing repository-hosted entrypoint for operator-initiated Termux candidate validation without replacing existing application functionality.

## Execute on the physical phone

From a clean, trusted checkout of this branch in unrooted Android AArch64 Termux:

```bash
bash scripts/run-native-candidate.sh
```

The script requires the canonical GitHub origin, checks the native Android/Termux environment, locks concurrent execution, captures the exact HEAD and checker SHA-256, and runs the existing `scripts/check-termux-candidate.sh`. It retains output under `$HOME/.local/state/huntsman-dingo/native-validation` (override with `HUNTSMAN_VALIDATION_STATE`).

**This is candidate Cargo validation only.** It does not install binaries, change Git refs, fetch updates, publish a release, generate a source ZIP, or verify live API/Chrome/RSS behaviour. A successful candidate check must never be interpreted as full native acceptance. Existing historical evidence remains untouched.

## Outstanding integration

The separate v10 validation/archive subsystem was previously generated outside GitHub. It has not been committed in this PR. Its ZIP verifier, archive packaging, adversarial tests, runtime HTTP/Chrome checks, benchmarks, and independent physical-device evidence remain separate work. Do not merge unreviewed scripts or claim full acceptance without running on the target phone.

Base commit: `8a2fd133f18031494c6e6083c0db4152a0a987cf`.
