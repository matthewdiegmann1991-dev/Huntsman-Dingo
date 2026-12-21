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
for x in git cargo rustc clang pkg-config curl flock setsid nohup ps sha256sum mktemp install cmp getprop ln readlink; do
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
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
cargo test --workspace --locked
cargo build --workspace --locked --release
verify_source

exec 8>"$dest/.huntsman-install.lock"
flock -w 30 8 || fail 'Another installation is in progress'
files=(huntsman-dingo manifest-compare hse-node doctor dingo_ui huntsman-service)
# Prepare and check every artifact before touching an existing installation.
stage="$(mktemp -d "$dest/.huntsman-stage.XXXXXX")"
trap 'rm -rf -- "$stage"' EXIT
for name in "${files[@]}"; do
  src="target/release/$name"
  [[ "$name" != huntsman-service ]] || src=scripts/huntsman-service.sh
  install -m 700 "$src" "$stage/$name"
  cmp -s "$src" "$stage/$name" || fail "Installed bytes differ: $name"
done
"$stage/huntsman-dingo" status >/dev/null
verify_source
# Keep previous files on the same filesystem until health and receipt checks pass.
mkdir "$stage/old"
for name in "${files[@]}"; do
  if [[ -e "$dest/$name" || -L "$dest/$name" ]]; then
    [[ -f "$dest/$name" || -L "$dest/$name" ]] || fail "Unexpected destination: $name"
    cp -a -- "$dest/$name" "$stage/old/$name"
  fi
done
receipt=''
sha_file=''
linked=0
replaced=()
finish_install() {
  local rc=$? name failed=0
  trap - EXIT
  if ((rc != 0)); then
    if ((linked)); then rm -f -- "$entry" || failed=1; fi
    for name in "${replaced[@]}"; do
      if [[ -e "$stage/old/$name" || -L "$stage/old/$name" ]]; then
        mv -fT -- "$stage/old/$name" "$dest/$name" || failed=1
      else
        rm -f -- "$dest/$name" || failed=1
      fi
    done
  fi
  if [[ -n "$sha_file" ]]; then rm -f -- "$sha_file" || :; fi
  if [[ -n "$receipt" ]]; then rm -f -- "$receipt" || :; fi
  if ((failed)); then
    echo "Rollback incomplete. Previous files retained in $stage/old" >&2
  else
    rm -rf -- "$stage"
  fi
  exit "$rc"
}
trap finish_install EXIT
for name in "${files[@]}"; do
  replaced+=("$name")
  mv -fT -- "$stage/$name" "$dest/$name"
done
if [[ ! -L "$entry" ]]; then
  ln -sT huntsman-service "$entry"
  linked=1
fi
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
sha_file="$(mktemp "$state/.installed-github-sha.XXXXXX")"
printf '%s\n' "$head" > "$sha_file"
(
  printf '%s\n' "$head"
  cd "$dest"
  sha256sum "${files[@]}"
) > "$receipt"
for name in installed-receipt installed-github-sha; do
  [[ ! -d "$state/$name" ]] || fail "Invalid receipt path: $name"
done
if [[ -f "$state/installed-receipt" ]]; then
  cp -a "$state/installed-receipt" "$receipt.previous"
fi
mv -fT -- "$receipt" "$state/installed-receipt"
if ! mv -fT -- "$sha_file" "$state/installed-github-sha"; then
  if [[ -f "$receipt.previous" ]]; then
    mv -fT -- "$receipt.previous" "$state/installed-receipt"
  else
    rm -f -- "$state/installed-receipt"
  fi
  fail 'Could not update installation SHA'
fi
rm -f -- "$receipt.previous" || :
trap - EXIT
rm -rf -- "$stage"
printf 'INSTALLED_GITHUB_MAIN=%s\n' "$head"
