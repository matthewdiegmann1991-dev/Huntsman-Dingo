#!/data/data/com.termux/files/usr/bin/bash
# Exercise only Git source checks in a temporary local repository.
# No Android emulation, Cargo commands, networking, or installed app execution.
set -euo pipefail
umask 077
cd "$(dirname "${BASH_SOURCE[0]}")/.."
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
sed -n '/^verify_checkout() {/,/^}/p' scripts/check-termux-candidate.sh > "$tmp/check"
test -s "$tmp/check"
# Both direct checker stages and wrapper inspections must retain the guard.
[[ "$(grep -Fc 'verify_checkout "$1"' scripts/check-termux-candidate.sh)" == 2 ]]
[[ "$(grep -Fc 'status --porcelain --untracked-files=all)' scripts/run-native-candidate.sh)" == 2 ]]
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
