#!/data/data/com.termux/files/usr/bin/bash
# Validate a prospective revision without installing it or moving any Git ref.
set -euo pipefail
umask 077
export CARGO_NET_OFFLINE=true

fail() { printf 'BLOCKED: %s\n' "$*" >&2; exit 2; }
stamp() { TZ=Australia/Brisbane date +%Y-%m-%dT%H:%M:%S%z; }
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
for tool in git cargo rustc clang getprop date sha256sum; do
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
printf 'TOOLCHAIN_BEGIN\n'
rustc -vV
printf 'TOOLCHAIN_END\n'
# Bound both Cargo and libtest to available memory. Preserve explicit overrides.
default_jobs=1
if [[ -r /proc/meminfo ]]; then
  read -r field kib unit < /proc/meminfo || true
  if [[ "${field:-}" == MemTotal: && "${unit:-}" == kB && "${kib:-}" =~ ^[0-9]{1,12}$ ]] &&
     (( 10#$kib >= 4194304 )); then
    default_jobs=2
  fi
fi
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-$default_jobs}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-$default_jobs}"
[[ "$CARGO_BUILD_JOBS" =~ ^[1-9][0-9]{0,2}$ && "$RUST_TEST_THREADS" =~ ^[1-9][0-9]{0,2}$ ]] ||
  fail 'Cargo jobs and test threads must be positive integers (1-999).'
printf '%s CARGO_BUILD_JOBS=%q RUST_TEST_THREADS=%q\n' \
  "$(stamp)" "$CARGO_BUILD_JOBS" "$RUST_TEST_THREADS" >&2
step rustc --version
step cargo --version
step cargo fmt --all -- --check
step cargo metadata --locked --offline --format-version 1 >/dev/null
step cargo check --locked --offline --workspace --all-targets
step cargo clippy --locked --offline --workspace --all-targets -- -D warnings
step cargo test --locked --offline --workspace
step cargo build --locked --offline --workspace --release
# Bind the candidate receipt to the exact native release executables.
for binary in huntsman-dingo manifest-compare hse-node doctor dingo_ui; do
  file="${CARGO_TARGET_DIR:-target}/release/$binary"
  [[ -f "$file" && -x "$file" ]] || fail "Missing release executable: $file"
  step sha256sum "$file"
done
[[ -f scripts/huntsman-service.sh ]] || fail "Missing service script"
step sha256sum scripts/huntsman-service.sh
[[ "$(git rev-parse --verify HEAD)" == "$1" && -z "$(git status --porcelain)" ]] ||
  fail 'Checkout changed during the gate; do not accept these results.'
printf '%s CANDIDATE_CARGO_PASS=%s (browser, installed runtime and memory not tested)\n' "$(stamp)" "$1"
