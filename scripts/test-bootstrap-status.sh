#!/usr/bin/env bash
# Host-independent regression checks for bootstrap source-status enforcement.
set -Eeuo pipefail
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
git -C "$tmp" init -q
git -C "$tmp" config status.showUntrackedFiles no
check_clean() {
  local status
  status="$(git -C "$1" status --porcelain --untracked-files=all)" || return 77
  [[ -z "$status" ]]
}
check_clean "$tmp" || { echo 'FAIL: clean checkout rejected'; exit 1; }
printf 'untracked\n' > "$tmp/untracked.txt"
if check_clean "$tmp"; then echo 'FAIL: hidden untracked file accepted'; exit 1; fi
git -C "$tmp" add untracked.txt
git -C "$tmp" -c user.name=Fixture -c user.email=fixture@example.invalid commit -qm fixture
check_clean "$tmp" || { echo 'FAIL: committed checkout rejected'; exit 1; }
printf 'dirty\n' >> "$tmp/untracked.txt"
if check_clean "$tmp"; then echo 'FAIL: modified tracked file accepted'; exit 1; fi
if check_clean "$tmp/absent"; then echo 'FAIL: Git status error accepted'; exit 1; fi
echo 'BOOTSTRAP_STATUS_REGRESSION_PASS'
