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
pkg install -y git rust clang pkg-config libsqlite sqlite curl coreutils procps util-linux make llvm diffutils gawk grep sed ||
  fail 'Termux package installation failed'
for tool in git bash cargo rustc clang pkg-config sqlite3 curl sha256sum mktemp flock getprop llvm-readelf make ps setsid nohup install cmp awk grep sed; do
  command -v "$tool" >/dev/null || fail "Missing prerequisite: $tool"
done
pkg-config --exists sqlite3 || fail 'SQLite development files unavailable'
[[ "$(rustc -vV)" == *$'\nhost: aarch64-linux-android\n'* ]] ||
  fail 'Native Android Rust compiler required'
bootstrap_commit='e67b88bc3d92d870594af79046871367a0d13feb'
bootstrap_blob='cd5d0966f99a45062f74d1bbce4b86dc6db0279c'
tmp="$(mktemp)"
trap 'rm -f -- "$tmp"' EXIT
curl --proto '=https' --tlsv1.2 -fsSL --retry 2 \
  "https://raw.githubusercontent.com/matthewdiegmann1991-dev/Huntsman-Dingo/$bootstrap_commit/scripts/bootstrap-termux.sh" -o "$tmp" ||
  fail 'Unable to fetch canonical bootstrap'
[[ -s "$tmp" ]] || fail 'Empty bootstrap response'
[[ "$(git hash-object -- "$tmp")" == "$bootstrap_blob" ]] ||
  fail 'Bootstrap integrity mismatch; refusing execution'
bash -n "$tmp" || fail 'Downloaded bootstrap has invalid shell syntax'
bash "$tmp"
