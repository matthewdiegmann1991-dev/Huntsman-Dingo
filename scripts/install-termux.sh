#!/data/data/com.termux/files/usr/bin/bash
set -euo pipefail
repo='https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git'
[[ "$(uname -m)" == aarch64 ]] || { echo 'Android AArch64 required' >&2; exit 2; }
[[ "${PREFIX:-}" == /data/data/com.termux/files/usr ]] || { echo 'Termux prefix required' >&2; exit 2; }
command -v getprop >/dev/null || { echo 'Android getprop unavailable' >&2; exit 2; }
[[ -n "$(getprop ro.build.version.release)" ]] || { echo 'Android runtime not detected' >&2; exit 2; }
for x in git cargo rustc clang pkg-config curl setsid nohup ps; do
  command -v "$x" >/dev/null || { echo "Missing prerequisite: $x (install the corresponding Termux package)" >&2; exit 3; }
done
pkg-config --exists sqlite3 || { echo 'SQLite development files missing; run: pkg install libsqlite' >&2; exit 3; }
root="$(git rev-parse --show-toplevel)"
[[ "$(git -C "$root" remote get-url origin)" == "$repo" ]] || { echo 'Installation must originate from canonical GitHub repository' >&2; exit 4; }
branch="$(git -C "$root" symbolic-ref --short HEAD)"
[[ "$branch" == main ]] || { echo 'Checkout canonical main before installing' >&2; exit 4; }
[[ -z "$(git -C "$root" status --porcelain)" ]] || { echo 'Repository has uncommitted changes' >&2; exit 4; }
remote="$(git ls-remote "$repo" refs/heads/main | cut -f1)"
[[ -n "$remote" && "$remote" == "$(git -C "$root" rev-parse HEAD)" ]] || { echo 'Local HEAD does not match published GitHub main' >&2; exit 4; }
cd "$root"
CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" cargo test --workspace --locked
CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" cargo build --workspace --locked --release
mkdir -p "$HOME/.local/bin"
for name in huntsman-dingo manifest-compare hse-node staywatch-engine; do
  install -m 700 "target/release/$name" "$HOME/.local/bin/$name"
  [[ -x "$HOME/.local/bin/$name" ]] || { echo "Missing installed binary: $name" >&2; exit 5; }
done
install -m 700 scripts/huntsman-service.sh "$HOME/.local/bin/huntsman-service"
"$HOME/.local/bin/huntsman-dingo" status >/dev/null
mkdir -p "$HOME/.local/state/huntsman-dingo"
printf '%s\n' "$remote" > "$HOME/.local/state/huntsman-dingo/installed-github-sha"
printf 'INSTALLED_GITHUB_MAIN=%s\n' "$remote"
