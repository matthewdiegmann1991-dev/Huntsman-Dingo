#!/data/data/com.termux/files/usr/bin/bash
set -euo pipefail
umask 077

repo='https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git'
fail() { printf 'BLOCKED: %s\n' "$*" >&2; exit 2; }
mode=production
expected_tree=''
if (( $# != 0 )); then
  [[ $# == 2 && $1 == --stage-tree && $2 =~ ^[0-9a-f]{40}$ ]] ||
    fail 'Usage: install-termux.sh [--stage-tree <exact 40-character Git tree>]'
  mode=staging
  expected_tree=$2
fi

[[ "$(uname -m)" == aarch64 && "$EUID" != 0 ]] || fail 'Rootless Android AArch64 required'
[[ "${PREFIX:-}" == /data/data/com.termux/files/usr ]] || fail 'Termux prefix required'
for x in git cargo rustc clang pkg-config curl setsid nohup ps sha256sum mktemp install cmp getprop ln readlink; do
  command -v "$x" >/dev/null || fail "Missing prerequisite: $x"
done
[[ -n "$(getprop ro.build.version.release)" ]] || fail 'Android runtime not detected'
[[ "$(rustc -vV)" == *$'\nhost: aarch64-linux-android\n'* ]] ||
  fail 'Rust toolchain must run natively on AArch64 Android'
pkg-config --exists sqlite3 || fail 'SQLite development files missing; run: pkg install libsqlite'
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
[[ "$root" -ef "$(git rev-parse --show-toplevel)" ]] || fail 'Installer is outside the workspace'
[[ "$(git remote get-url origin)" == "$repo" ]] || fail 'Origin must be canonical Huntsman-Dingo'
head="$(git rev-parse --verify HEAD)"

verify_source() {
  [[ "$(git rev-parse --verify HEAD)" == "$head" ]] || fail 'HEAD changed during installation'
  if [[ "$mode" == staging ]]; then
    [[ "$(git write-tree)" == "$expected_tree" ]] || fail 'Staged source tree differs from requested tree'
    git diff --quiet -- || fail 'Working tree differs from the staged source tree'
    [[ -z "$(git ls-files --others --exclude-standard)" ]] || fail 'Untracked files in the source checkout'
  else
    [[ "$(git symbolic-ref --quiet --short HEAD)" == main ]] || fail 'Checkout canonical main before installing'
    [[ -z "$(git status --porcelain)" ]] || fail 'Repository has uncommitted changes'
    local remote
    remote="$(git ls-remote --exit-code "$repo" refs/heads/main | cut -f1)"
    [[ "$remote" == "$head" ]] || fail 'Local HEAD does not match published GitHub main'
  fi
}

verify_source
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
cargo test --workspace --locked
cargo build --workspace --locked --release
verify_source

install_home=$HOME
if [[ "$mode" == staging ]]; then
  install_home="$(mktemp -d "$HOME/huntsman-installer-stage.XXXXXX")"
  printf 'STAGED_HOME=%s\n' "$install_home"
fi
dest="$install_home/.local/bin"
mkdir -p "$dest"
entry="$dest/huntsman"
if [[ -e "$entry" || -L "$entry" ]]; then
  [[ -L "$entry" && "$(readlink "$entry")" == huntsman-service ]] ||
    fail "Existing command preserved: $entry. Choose a separate location for that command before retrying."
fi
files=(huntsman-dingo manifest-compare hse-node doctor dingo_ui huntsman-service)
for name in "${files[@]}"; do
  src="target/release/$name"
  [[ "$name" != huntsman-service ]] || src=scripts/huntsman-service.sh
  install -m 700 "$src" "$dest/$name"
  cmp -s "$src" "$dest/$name" || fail "Installed bytes differ: $name"
done
[[ -L "$entry" ]] || ln -sT huntsman-service "$entry"
[[ "$entry" -ef "$dest/huntsman-service" && -x "$entry" ]] || fail 'Invalid huntsman entrypoint'
"$dest/huntsman-dingo" status >/dev/null

if [[ "$mode" == staging ]]; then
  (cd "$dest"; sha256sum "${files[@]}") > "$install_home/staged-sha256.txt"
  (cd "$dest"; sha256sum -c "$install_home/staged-sha256.txt") >&2
  printf 'STAGED_BASE=%s\nSTAGED_TREE=%s\n' "$head" "$expected_tree" > "$install_home/staged-receipt"
  printf 'STAGED_TREE=%s\nPRODUCTION_INSTALL=NOT_RUN\n' "$expected_tree"
  exit 0
fi

state="$HOME/.local/state/huntsman-dingo"
mkdir -p "$state"
receipt="$(mktemp "$state/.installed-receipt.XXXXXX")"
trap 'rm -f -- "$receipt"' EXIT
(
  printf '%s\n' "$head"
  cd "$dest"
  sha256sum "${files[@]}"
) > "$receipt"
mv -f -- "$receipt" "$state/installed-receipt"
printf '%s\n' "$head" > "$state/installed-github-sha"
printf 'INSTALLED_GITHUB_MAIN=%s\n' "$head"
