#!/data/data/com.termux/files/usr/bin/bash
# Opt-in canonical bootstrap; never discards local modifications or history.
set -Eeuo pipefail
umask 077
export TZ=Australia/Brisbane
export GIT_TERMINAL_PROMPT=0
export CARGO_INCREMENTAL=0

fail() { printf 'BLOCKED: %s\n' "$*" >&2; exit 77; }
[[ $# == 0 ]] || fail 'Usage: bash scripts/bootstrap-termux.sh'
[[ "$(uname -m)" == aarch64 && "${PREFIX:-}" == /data/data/com.termux/files/usr && "$EUID" != 0 ]] ||
  fail 'Unrooted Android AArch64 Termux required'
# Skip package operations on configured devices, including offline retries.
prerequisites_ready() {
  local tool
  for tool in git cargo rustc clang pkg-config sqlite3 curl sha256sum mktemp flock llvm-readelf make ps setsid nohup install cmp awk grep sed; do
    command -v "$tool" >/dev/null || return 1
  done
  pkg-config --exists sqlite3
}
if ! prerequisites_ready; then
  command -v pkg >/dev/null || fail 'Termux package manager unavailable'
  pkg install -y git rust clang pkg-config libsqlite sqlite curl coreutils procps util-linux make llvm diffutils gawk grep sed ||
    fail 'Unable to install Termux build prerequisites'
fi
for tool in git bash cargo rustc clang pkg-config sqlite3 curl sha256sum mktemp flock getprop llvm-readelf make ps setsid nohup install cmp awk grep sed; do
  command -v "$tool" >/dev/null || fail "Missing prerequisite: $tool"
done
pkg-config --exists sqlite3 || fail 'SQLite development files unavailable; install libsqlite'
[[ -n "$(getprop ro.build.version.release)" ]] || fail 'Android runtime not detected'
[[ "$(rustc -vV)" == *$'\nhost: aarch64-linux-android\n'* ]] ||
  fail 'Native Android Rust compiler required'
repo=https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git
target="$HOME/Huntsman-Dingo"
state="$HOME/.local/state/huntsman-dingo"
mkdir -p "$state"
lock="$state/.bootstrap.lock"
[[ ! -L "$lock" ]] || fail 'Bootstrap lock must not be a symlink'
[[ ! -e "$lock" || -f "$lock" ]] || fail 'Bootstrap lock must be a regular file'
exec 9>>"$lock" || fail 'Unable to open bootstrap lock'
flock -n 9 || fail 'Another bootstrap is running'
if [[ -e "$target" ]]; then
  [[ -d "$target/.git" ]] || fail 'Target exists and is not a Git checkout'
  case "$(git -C "$target" remote get-url origin)" in
    "$repo"|https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo|git@github.com:matthewdiegmann1991-dev/Huntsman-Dingo.git) ;;
    *) fail 'Unexpected repository origin' ;;
  esac
  [[ "$(git -C "$target" symbolic-ref --quiet --short HEAD)" == main ]] ||
    fail 'Checkout is not on main'
  if ! status="$(git -C "$target" status --porcelain --untracked-files=all)"; then
    fail "Unable to inspect checkout status"
  fi
  if [[ -n "$status" ]]; then
    printf 'BLOCKED: checkout contains local changes; no files were changed by bootstrap.\n' >&2
    git -C "$target" status --short --untracked-files=all >&2
    printf 'Inspect the paths above. Preserve them outside the checkout before retrying.\n' >&2
    exit 77
  fi
else
  [[ ! -e "$target" ]] || fail 'Target path unavailable'
fi
remote_sha="$(git ls-remote --exit-code "$repo" refs/heads/main | cut -f1)"
[[ "$remote_sha" =~ ^[0-9a-f]{40}$ ]] || fail 'Unable to resolve canonical main'
if [[ ! -e "$target" ]]; then
  git clone --branch main --single-branch "$repo" "$target" || fail 'Clone failed; inspect incomplete target'
fi
git -C "$target" fetch --no-tags origin main
git -C "$target" merge --ff-only "$remote_sha" ||
  fail 'Divergent history preserved; manual reconciliation required'
[[ "$(git -C "$target" rev-parse HEAD)" == "$remote_sha" ]] ||
  fail 'Checkout did not reach expected commit'
status="$(git -C "$target" status --porcelain --untracked-files=all)" ||
  fail 'Unable to inspect checkout after update'
[[ -z "$status" ]] || fail 'Checkout changed unexpectedly'
[[ "$(git ls-remote --exit-code "$repo" refs/heads/main | cut -f1)" == "$remote_sha" ]] ||
  fail 'Published main moved; retry after reviewing new commit'
cd "$target"
bash scripts/install-termux.sh
bash scripts/verify-termux.sh
printf 'BOOTSTRAP_VERIFIED_MAIN=%s\n' "$remote_sha"
