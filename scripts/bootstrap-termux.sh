#!/data/data/com.termux/files/usr/bin/bash
# One-command bootstrap from the canonical GitHub main branch.
set -Eeuo pipefail
umask 077
export TZ=Australia/Brisbane
export GIT_TERMINAL_PROMPT=0
export CARGO_INCREMENTAL=0
repo='https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git'
fail() { printf 'BLOCKED: %s\n' "$*" >&2; exit 2; }
[[ "$(uname -m)" == aarch64 && "${PREFIX:-}" == /data/data/com.termux/files/usr && "$EUID" != 0 ]] || fail 'Unrooted Android AArch64 Termux required'
command -v pkg >/dev/null || fail 'Termux package manager unavailable'
pkg install -y git rust clang pkg-config libsqlite curl coreutils procps util-linux make llvm
for tool in git cargo rustc curl sha256sum; do command -v "$tool" >/dev/null || fail "Missing $tool"; done
target="$HOME/Huntsman-Dingo"
if [[ -e "$target" && ! -d "$target/.git" ]]; then fail "Existing non-Git path: $target"; fi
if [[ ! -d "$target/.git" ]]; then git clone --branch main --single-branch "$repo" "$target"; fi
[[ "$(git -C "$target" remote get-url origin)" == "$repo" ]] || fail 'Unexpected Git origin'
[[ -z "$(git -C "$target" status --porcelain)" ]] || fail 'Existing checkout has local changes; preserved without overwrite'
[[ "$(git -C "$target" symbolic-ref --quiet --short HEAD)" == main ]] || fail 'Existing checkout is not on main'
git -C "$target" fetch --no-tags origin main
local_sha="$(git -C "$target" rev-parse HEAD)"
remote_sha="$(git -C "$target" rev-parse refs/remotes/origin/main)"
if [[ "$local_sha" != "$remote_sha" ]]; then
  git -C "$target" merge --ff-only refs/remotes/origin/main || fail 'Local history diverged; preserved'
fi
cd "$target"
head="$(git rev-parse HEAD)"
[[ "$(git ls-remote --exit-code "$repo" refs/heads/main | cut -f1)" == "$head" ]] || fail 'Published main changed during bootstrap; retry'
bash scripts/install-termux.sh
bash scripts/verify-termux.sh
printf 'GITHUB_MAIN=%s\nINSTALLED=PASS\nVERIFIED_AT=%s\n' "$head" "$(date -Is)"
