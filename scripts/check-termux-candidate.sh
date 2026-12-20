#!/data/data/com.termux/files/usr/bin/bash
# Validate a prospective revision without installing it or moving any Git ref.
set -euo pipefail

fail() { printf 'BLOCKED: %s\n' "$*" >&2; exit 2; }
stamp() { date -u +%Y-%m-%dT%H:%M:%SZ; }
step() {
  local rc
  { printf '%s RUN' "$(stamp)"; printf ' %q' "$@"; printf '\n'; } >&2
  if "$@"; then rc=0; else rc=$?; fi
  printf '%s EXIT %s\n' "$(stamp)" "$rc" >&2
  return "$rc"
}

[[ $# == 1 && $1 =~ ^[0-9a-f]{40}$ ]] || fail 'Pass the exact 40-character candidate commit SHA.'
[[ "$(uname -m)" == aarch64 && "${PREFIX:-}" == /data/data/com.termux/files/usr && "$EUID" != 0 ]] ||
  fail 'Run in the rootless Android AArch64 Termux app.'
for tool in git cargo rustc clang getprop date; do
  command -v "$tool" >/dev/null || fail "Missing prerequisite: $tool"
done
android="$(getprop ro.build.version.release)"
[[ -n "$android" ]] || fail 'Android runtime not detected.'
cd "$(dirname "${BASH_SOURCE[0]}")/.."
root="$(git rev-parse --show-toplevel)"
[[ "$PWD" -ef "$root" ]] || fail 'Script is not in the root workspace scripts directory.'
origin="$(git remote get-url origin)"
case "$origin" in
  https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo|https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git|git@github.com:matthewdiegmann1991-dev/Huntsman-Dingo.git) ;;
  *) fail 'Origin does not identify the canonical Huntsman-Dingo repository.' ;;
esac
[[ "$(git rev-parse --verify HEAD)" == "$1" ]] || fail 'HEAD does not match the requested SHA.'
[[ -z "$(git status --porcelain)" ]] || fail 'Checkout must be clean, including untracked files.'
[[ "$(rustc -vV)" == *$'\nhost: aarch64-linux-android\n'* ]] ||
  fail 'Rust toolchain must run natively on AArch64 Android.'
printf '%s CANDIDATE %s Android=%s\n' "$(stamp)" "$1" "$android"
# Bound Cargo and libtest independently. If Android restricts /proc access,
# fall back to the smaller budget used on devices below 4 GiB.
default_jobs=1
if { read -r field kib unit < /proc/meminfo; } 2>/dev/null &&
    [[ $field == MemTotal: && $unit == kB && $kib =~ ^[0-9]{1,12}$ ]] &&
    (( 10#$kib >= 4194304 )); then
  default_jobs=2
fi
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-$default_jobs}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-$default_jobs}"
printf '%s CARGO_BUILD_JOBS=%q RUST_TEST_THREADS=%q\n' \
  "$(stamp)" "$CARGO_BUILD_JOBS" "$RUST_TEST_THREADS" >&2
step rustc --version
step cargo --version
step cargo fmt --all -- --check
step cargo metadata --locked --format-version 1 >/dev/null
step cargo check --locked --workspace --all-targets
step cargo clippy --locked --workspace --all-targets -- -D warnings
step cargo test --locked --workspace
step cargo build --locked --workspace --release
[[ "$(git rev-parse --verify HEAD)" == "$1" && -z "$(git status --porcelain)" ]] ||
  fail 'Checkout changed during the gate; do not accept these results.'
printf '%s CANDIDATE_CARGO_PASS=%s (browser, installed runtime and memory not tested)\n' "$(stamp)" "$1"
