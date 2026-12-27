#!/data/data/com.termux/files/usr/bin/bash
# Exercise only Git source checks in a temporary local repository.
# No Android emulation, Cargo commands, networking, or installed app execution.
set -euo pipefail
umask 077
cd "$(dirname "${BASH_SOURCE[0]}")/.."
# Exercise candidate pinning and lock resolution through the existing CI gate.
bash scripts/test-repair-atomic-provenance-lockfile.sh
bash scripts/test-provenance-publication-race.sh
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
sed -n '/^verify_checkout() {/,/^}/p' scripts/check-termux-candidate.sh > "$tmp/check"
test -s "$tmp/check"
# Both direct checker stages and wrapper inspections must retain the guard.
[[ "$(grep -Fc 'verify_checkout "$1"' scripts/check-termux-candidate.sh)" == 2 ]]
[[ "$(grep -Fc 'status --porcelain --untracked-files=all)' scripts/run-native-candidate.sh)" == 2 ]]
# Extract only the production lock block; never run the native checker here.
sed -n '/^STATE=/,/^flock -n 9 /p' scripts/run-native-candidate.sh > "$tmp/lock-check"
test -s "$tmp/lock-check"
run_lock() (
  fail() { printf '%s\n' "$*" >&2; exit 77; }
  export HUNTSMAN_VALIDATION_STATE="$1"
  source "$tmp/lock-check"
)
mkdir "$tmp/lock-state"
printf 'preserve sentinel\n' > "$tmp/sentinel"
ln -s "$tmp/sentinel" "$tmp/lock-state/.lock"
lock_rc=0
run_lock "$tmp/lock-state" > "$tmp/lock.log" 2>&1 || lock_rc=$?
[[ "$(cat "$tmp/sentinel")" == 'preserve sentinel' ]] || {
  echo NATIVE_VALIDATION_LOCK_TARGET_CHANGED >&2
  exit 1
}
[[ "$lock_rc" == 77 ]]
rm "$tmp/lock-state/.lock"
mkdir "$tmp/lock-state/.lock"
lock_rc=0
run_lock "$tmp/lock-state" > "$tmp/lock.log" 2>&1 || lock_rc=$?
[[ "$lock_rc" == 77 ]]
rmdir "$tmp/lock-state/.lock"
printf 'preserve lock contents\n' > "$tmp/lock-state/.lock"
run_lock "$tmp/lock-state"
[[ "$(cat "$tmp/lock-state/.lock")" == 'preserve lock contents' ]]
rm "$tmp/lock-state/.lock"
run_lock "$tmp/lock-state"
[[ -f "$tmp/lock-state/.lock" && ! -s "$tmp/lock-state/.lock" ]]
printf 'NATIVE_VALIDATION_LOCK_FIXTURE_PASS=4\n'
mkdir "$tmp/repo"
cd "$tmp/repo"
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_COUNT=0
git init -q --template=''
printf 'fixture\n' > tracked
git add tracked
git -c user.name=Fixture -c user.email=fixture@example.invalid -c core.hooksPath=/dev/null commit -qm fixture
sha="$(git rev-parse HEAD)"
run_check() (
  local_fault="$1"
  expected="$2"
  fail() { printf '%s\n' "$*" >&2; exit 2; }
  git() {
    case "$local_fault:$1" in
      status-error:status|head-error:rev-parse) return 77 ;;
    esac
    command git "$@"
  }
  source "$tmp/check"
  verify_checkout "$expected"
)
assert_rc() {
  local expected_rc="$1" rc
  shift
  set +e
  run_check "$@" > "$tmp/check.log" 2>&1
  rc=$?
  set -e
  [[ "$rc" == "$expected_rc" ]] || {
    printf 'SOURCE_CHECK_FAIL expected=%s actual=%s case=%s\n' "$expected_rc" "$rc" "$1" >&2
    cat "$tmp/check.log" >&2
    exit 1
  }
}
assert_rc 0 clean "$sha"
assert_rc 2 status-error "$sha"
assert_rc 2 head-error "$sha"
assert_rc 2 wrong-head 0000000000000000000000000000000000000000
git config status.showUntrackedFiles no
printf 'untracked\n' > hidden
[[ -z "$(git status --porcelain)" ]]
assert_rc 2 hidden-untracked "$sha"
rm hidden
printf 'changed\n' >> tracked
assert_rc 2 tracked-change "$sha"
git restore -- tracked
assert_rc 0 clean-again "$sha"
printf 'NATIVE_SOURCE_CHECK_FIXTURE_PASS=7\n'
