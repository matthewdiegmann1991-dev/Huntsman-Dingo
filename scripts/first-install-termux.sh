#!/data/data/com.termux/files/usr/bin/bash
# First-install dependency setup; delegates source integrity and installation to the maintained bootstrap.
set -Eeuo pipefail
umask 077
export GIT_TERMINAL_PROMPT=0
fail() { printf 'BLOCKED: %s\n' "$*" >&2; exit 77; }
[[ $# == 0 ]] || fail 'Usage: bash first-install-termux.sh'
[[ "$(uname -m)" == aarch64 && "${PREFIX:-}" == /data/data/com.termux/files/usr && "$EUID" != 0 ]] ||
  fail 'Unrooted Android AArch64 Termux required'
command -v pkg >/dev/null || fail 'Termux package manager missing'
command -v curl >/dev/null || fail 'curl required to retrieve the maintained bootstrap'
pkg install -y git rust clang pkg-config libsqlite curl coreutils procps util-linux make llvm
for tool in git bash cargo rustc clang pkg-config curl sha256sum mktemp flock getprop llvm-readelf; do
  command -v "$tool" >/dev/null || fail "Missing prerequisite: $tool"
done
pkg-config --exists sqlite3 || fail 'SQLite development files unavailable'
[[ "$(rustc -vV)" == *$'\nhost: aarch64-linux-android\n'* ]] ||
  fail 'Native Android Rust compiler required'
tmp="$(mktemp)"
trap 'rm -f -- "$tmp"' EXIT
curl --proto '=https' --tlsv1.2 -fsSL --retry 2 \
  'https://raw.githubusercontent.com/matthewdiegmann1991-dev/Huntsman-Dingo/main/scripts/bootstrap-termux.sh' -o "$tmp" ||
  fail 'Unable to fetch canonical bootstrap'
[[ -s "$tmp" ]] || fail 'Empty bootstrap response'
bash -n "$tmp" || fail 'Downloaded bootstrap has invalid shell syntax'
bash "$tmp"
