# Guarded native Termux candidate worker

This is a selective, security-reduced port of PR #11. It does **not** accept
remote polling instructions, install software, upload receipts, or execute
arbitrary commands from a GitHub request file.

The physical device operator must explicitly approve a full 40-character commit
SHA and supply an **existing, dedicated, clean** clone of the canonical repository.
The script checks the origin, fetches exactly that commit, checks out a detached
HEAD and invokes the repository's existing native candidate gate.

```bash
bash scripts/guarded-termux-candidate.sh \
  FULL_40_CHARACTER_APPROVED_COMMIT_SHA \
  "$HOME/Huntsman-Dingo-worker"
```

The worker writes a private local receipt under
`~/.local/state/huntsman-guarded-worker/` with an exit code and SHA-256 hashes
of the approved SHA file and validation log. The receipt does **not** prove that
the requested commit is trustworthy or that the device is sandboxed.

**Security boundary:** an approved candidate can change its own validation
script and execute code with the operator's Termux privileges. Approve only
trusted, reviewed commits. The device must not hold unnecessary secrets. Never
treat an unauthenticated GitHub file or an unreviewed PR as approval.

**Acceptance:** Linux shell syntax checks, hosted CI, and physical native
AArch64 Termux validation are separate gates. This change requires all
applicable checks and a physical-device trial before merging to `main`.
No live native result or secure bidirectional ChatGPT control is claimed.
