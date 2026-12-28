#!/data/data/com.termux/files/usr/bin/bash
# Validate a prospective revision without installing it or moving any Git ref.
set -euo pipefail
umask 077

fail() { printf 'BLOCKED: %s\n' "$*" >&2; exit 2; }
stamp() { TZ=Australia/Brisbane date +%Y-%m-%dT%H:%M:%S%z; }
step() {
  local rc
  { printf '%s RUN' "$(stamp)"; printf ' %q' "$@"; printf '\n'; } >&2
  if "$@"; then rc=0; else rc=$?; fi
  printf '%s EXIT %s\n' "$(stamp)" "$rc" >&2
  return "$rc"
}

verify_checkout() {
  local expected="$1" actual status
  actual="$(git rev-parse --verify HEAD)" || fail 'Unable to resolve checkout HEAD.'
  [[ "$actual" == "$expected" ]] || fail 'Checkout HEAD does not match the requested SHA.'
  status="$(git status --porcelain --untracked-files=all)" || fail 'Unable to inspect checkout status.'
  [[ -z "$status" ]] || fail 'Checkout must be clean, including untracked files.'
}

[[ $# == 1 && $1 =~ ^[0-9a-f]{40}$ ]] || fail 'Pass the exact 40-character candidate commit SHA.'
[[ "$(uname -m)" == aarch64 && "${PREFIX:-}" == /data/data/com.termux/files/usr && "$EUID" != 0 ]] ||
  fail 'Run in the rootless Android AArch64 Termux app.'
for tool in git cargo rustc clang getprop date sha256sum sqlite3; do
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
verify_checkout "$1"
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
printf '%s CARGO_BUILD_JOBS=%q RUST_TEST_THREADS=%q\n' \
  "$(stamp)" "$CARGO_BUILD_JOBS" "$RUST_TEST_THREADS" >&2
# Explicitly bind Cargo and the receipt to the same native target and output
# directory. Keep a caller-provided cache directory, resolving relative paths
# from the checkout root. Never hash an unrelated default target/release file.
native_target=aarch64-linux-android
target_dir="${CARGO_TARGET_DIR:-$root/target}"
mkdir -p -- "$target_dir" || fail 'Unable to create Cargo target directory.'
target_dir="$(CDPATH= cd -- "$target_dir" && pwd -P)" ||
  fail 'Unable to resolve Cargo target directory.'
export CARGO_TARGET_DIR="$target_dir"
printf '%s BUILD_TARGET=%s CARGO_TARGET_DIR=%q\n' "$(stamp)" "$native_target" "$target_dir" >&2
cargo_target=(--target "$native_target" --target-dir "$target_dir")

step rustc --version
step cargo --version
step cargo fmt --all -- --check
step cargo metadata --locked --format-version 1 >/dev/null
step cargo check --locked --workspace --all-targets "${cargo_target[@]}"
step cargo clippy --locked --workspace --all-targets "${cargo_target[@]}" -- -D warnings
step cargo test --locked --workspace "${cargo_target[@]}"
step cargo build --locked --workspace --release "${cargo_target[@]}"
# Bind the receipt to the explicit target and every installed Rust executable,
# plus the workspace verification tool. These hashes do not establish runtime acceptance.
for binary in huntsman-dingo manifest-compare provenance-audit hse-node doctor dingo_ui xtask; do
  file="$target_dir/$native_target/release/$binary"
  [[ -f "$file" && -x "$file" && ! -L "$file" ]] || fail "Missing regular release executable: $file"
  step sha256sum "$file"
done
verify_checkout "$1"
printf '%s CANDIDATE_CARGO_PASS=%s (browser, installed runtime and memory not tested)\n' "$(stamp)" "$1"
