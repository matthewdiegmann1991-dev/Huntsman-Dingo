#!/usr/bin/env bash
# Verify an exact candidate in an isolated worktree; repair a stale lock only on request.
set -Eeuo pipefail
umask 077
export TZ=Australia/Brisbane GIT_TERMINAL_PROMPT=0
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_NAMESPACE
fail() { printf 'BLOCKED: %s\n' "$*" >&2; exit 2; }
usage() { printf 'Usage: bash scripts/repair-atomic-provenance-lockfile.sh [EXPECTED_SHA [BRANCH]] [--repair-lock]\n'; }
repair=0
args=()
for arg in "$@"; do
  case "$arg" in
    --repair-lock) (( repair == 0 )) || fail 'Duplicate --repair-lock'; repair=1 ;;
    -h|--help) usage; exit 0 ;;
    -*) fail "Unknown option: $arg" ;;
    *) args+=("$arg") ;;
  esac
done
(( ${#args[@]} <= 2 )) || { usage >&2; exit 2; }
expected="${args[0]:-}"
branch="${args[1]:-fix/android-publication-verified-lock-20261227}"
[[ -z "$expected" || "$expected" =~ ^[0-9a-f]{40}$ ]] || fail 'Expected SHA must be 40 lowercase hexadecimal characters'
git check-ref-format "refs/heads/$branch" >/dev/null || fail 'Invalid branch'
repo="${HOME}/Huntsman-Dingo"
root="${HOME}/.cache/huntsman-lock-repair"
cd "$repo" || fail 'Canonical local checkout not found'
[[ "$(pwd -P)" -ef "$(git rev-parse --show-toplevel)" ]] || fail 'Not at the repository root'
case "$(git remote get-url origin)" in
  https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo|https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git|git@github.com:matthewdiegmann1991-dev/Huntsman-Dingo.git) ;;
  *) fail 'Origin does not identify canonical Huntsman-Dingo' ;;
esac
# Resolve once, then fetch that exact object without changing FETCH_HEAD or branch refs.
remote="$(git ls-remote --exit-code origin "refs/heads/$branch")" || fail 'Remote branch unavailable'
[[ "$remote" != *$'\n'* ]] || fail 'Ambiguous remote branch response'
IFS=$'\t' read -r actual remote_ref <<< "$remote"
[[ "$actual" =~ ^[0-9a-f]{40}$ && "$remote_ref" == "refs/heads/$branch" ]] || fail 'Invalid remote branch response'
if [[ -n "$expected" && "$actual" != "$expected" ]]; then
  fail "Remote branch moved: expected=$expected actual=$actual"
fi
expected="$actual"
git fetch --no-tags --no-write-fetch-head origin "$expected"
[[ "$(git rev-parse --verify "$expected^{commit}")" == "$expected" ]] || fail 'Fetched commit identity mismatch'
mkdir -p -- "$root/worktrees" "$root/targets"
work="$(mktemp -d "$root/worktrees/$expected.XXXXXXXX")"
git worktree add --detach "$work" "$expected"
cd "$work"
verify_checkout() {
  [[ "$(git rev-parse --verify HEAD)" == "$expected" ]] || fail 'Worktree HEAD changed'
  [[ -z "$(git status --porcelain --untracked-files=all)" ]] || fail 'Worktree is not clean'
}
verify_checkout
printf 'CANDIDATE_SHA=%s\nWORKTREE=%s\n' "$expected" "$work"
printf 'STARTED=%s\n' "$(date -Is)"
export CARGO_TARGET_DIR="$root/targets/$expected"
if (( repair )); then
  # Preserve the existing resolution where possible, rather than rebuilding the entire lock.
  export CARGO_TARGET_DIR="$root/targets/$expected-repair"
  cargo metadata --format-version 1 >/dev/null
  git diff --check
  status="$(git status --porcelain --untracked-files=all)"
  [[ -z "$status" || "$status" == ' M Cargo.lock' ]] || fail 'Repair changed files other than Cargo.lock'
  cargo metadata --locked --format-version 1 >/dev/null
  cargo run --locked -p xtask -- gate full
  status="$(git status --porcelain --untracked-files=all)"
  [[ "$(git rev-parse --verify HEAD)" == "$expected" && ( -z "$status" || "$status" == ' M Cargo.lock' ) ]] ||
    fail 'Candidate changed beyond the requested repair'
  git diff -- Cargo.lock
  sha256sum Cargo.lock
  if [[ -n "$status" ]]; then
    printf 'REPAIRED_LOCK_UNCOMMITTED=%s\n' "$work/Cargo.lock"
  else
    printf 'LOCK_ALREADY_VALID=%s\n' "$expected"
  fi
  printf 'Repair-mode workspace checks passed; clean native candidate and installed runtime acceptance remain separate.\n'
else
  # A published candidate must be tested with its committed lock, never silently modified.
  before="$(sha256sum Cargo.lock)"
  cargo metadata --locked --format-version 1 >/dev/null
  verify_checkout
  [[ "$(sha256sum Cargo.lock)" == "$before" ]] || fail 'Locked metadata changed Cargo.lock'
  # Reproduce the app-private directory where Android rejected hard-link publication.
  export TMPDIR="$HOME/.cache/huntsman-provenance"
  mkdir -p -- "$TMPDIR"
  export CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1
  bash scripts/run-native-candidate.sh "$expected"
  verify_checkout
  bash scripts/check-provenance-publication-race.sh "$expected" \
    "$CARGO_TARGET_DIR/aarch64-linux-android/release/provenance-audit"
  verify_checkout
  [[ "$(sha256sum Cargo.lock)" == "$before" ]] || fail 'Native gate changed Cargo.lock'
  printf 'LOCKFILE_SHA256=%s\n' "$before"
  printf 'NATIVE_BUILD_GATE_PASS=%s (installed runtime and browser acceptance separate)\n' "$expected"
fi
