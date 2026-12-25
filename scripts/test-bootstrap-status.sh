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
# Execute only the production lock block against private, synthetic paths.
lock_block="$(sed -n '/^state="\$HOME\/\.local\/state\/huntsman-dingo"$/,/^flock -n 9 /p' "$bootstrap")"
[[ -n "$lock_block" && "$lock_block" == *'flock -n 9 '* ]] ||
  { echo 'FAIL: bootstrap lock block not found'; exit 1; }
fixture_home="$tmp/lock-home"
fixture_state="$fixture_home/.local/state/huntsman-dingo"
mkdir -p "$fixture_state"
run_lock() {
  HOME="$fixture_home" bash -Eeuo pipefail -c 'fail() { exit 77; }; eval "$1"' fixture "$lock_block"
}
printf 'preserve sentinel\n' > "$tmp/sentinel"
ln -s "$tmp/sentinel" "$fixture_state/.bootstrap.lock"
rc=0
run_lock || rc=$?
[[ "$(cat "$tmp/sentinel")" == 'preserve sentinel' ]] ||
  { echo 'BOOTSTRAP_LOCK_TARGET_CHANGED'; exit 1; }
[[ "$rc" == 77 && -L "$fixture_state/.bootstrap.lock" ]] ||
  { echo 'FAIL: symlink lock accepted'; exit 1; }
rm -- "$fixture_state/.bootstrap.lock"
mkdir "$fixture_state/.bootstrap.lock"
rc=0
run_lock || rc=$?
[[ "$rc" == 77 && -d "$fixture_state/.bootstrap.lock" ]] ||
  { echo 'FAIL: directory lock accepted'; exit 1; }
rmdir "$fixture_state/.bootstrap.lock"
printf 'preserve lock\n' > "$fixture_state/.bootstrap.lock"
run_lock
[[ "$(cat "$fixture_state/.bootstrap.lock")" == 'preserve lock' ]] ||
  { echo 'FAIL: regular lock content changed'; exit 1; }
rm -- "$fixture_state/.bootstrap.lock"
run_lock
[[ -f "$fixture_state/.bootstrap.lock" && ! -s "$fixture_state/.bootstrap.lock" ]] ||
  { echo 'FAIL: absent lock not created safely'; exit 1; }
echo 'BOOTSTRAP_LOCK_FIXTURE_PASS'
