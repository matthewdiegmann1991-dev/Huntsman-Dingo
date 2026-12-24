#!/usr/bin/env bash
# Host-independent regression checks for bootstrap source-status enforcement.
set -Eeuo pipefail
# Verify the production bootstrap still uses the tested fail-closed status gates.
bootstrap="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/bootstrap-termux.sh"
[[ -f "$bootstrap" ]] || { echo 'FAIL: production bootstrap missing'; exit 1; }
[[ "$(grep -Fc 'status --porcelain --untracked-files=all' "$bootstrap")" -eq 2 ]] ||
  { echo 'FAIL: production bootstrap status gates changed'; exit 1; }
grep -Fq 'fail "Unable to inspect checkout status"' "$bootstrap" ||
  { echo 'FAIL: pre-update status error is not rejected'; exit 1; }
grep -Fq "fail 'Unable to inspect checkout after update'" "$bootstrap" ||
  { echo 'FAIL: post-update status error is not rejected'; exit 1; }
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
