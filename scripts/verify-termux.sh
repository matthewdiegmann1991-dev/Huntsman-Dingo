#!/data/data/com.termux/files/usr/bin/bash
set -euo pipefail
repo='https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git'
command -v getprop >/dev/null
[[ "$(uname -m)" == aarch64 ]]
[[ "${PREFIX:-}" == /data/data/com.termux/files/usr ]]
[[ -n "$(getprop ro.build.version.release)" ]]
for x in curl grep mktemp ps setsid nohup; do
  command -v "$x" >/dev/null || { echo "Missing prerequisite: $x" >&2; exit 3; }
done
root="$(git rev-parse --show-toplevel)"
[[ "$(git -C "$root" remote get-url origin)" == "$repo" ]]
remote="$(git ls-remote "$repo" refs/heads/main | cut -f1)"
[[ "$remote" == "$(git -C "$root" rev-parse HEAD)" ]]
installed="$(cat "$HOME/.local/state/huntsman-dingo/installed-github-sha")"
[[ "$installed" == "$remote" ]]
binary="$HOME/.local/bin/huntsman-dingo"
for name in huntsman-dingo manifest-compare hse-node staywatch-engine; do
  [[ -x "$HOME/.local/bin/$name" ]] || { echo "Missing installed binary: $name" >&2; exit 5; }
done
[[ -x "$binary" ]]
"$binary" status | grep -q '"status":"ready"'
port="${1:-18865}"
[[ "$port" =~ ^[0-9]{4,5}$ ]]
"$HOME/.local/bin/huntsman-service" start "$port"
trap '"$HOME/.local/bin/huntsman-service" stop "$port" >/dev/null || :' EXIT
curl --fail --silent --max-time 3 "http://127.0.0.1:$port/api/status" | grep -q '"status":"ready"'
page="$(mktemp)"
trap 'rm -f "$page"; "$HOME/.local/bin/huntsman-service" stop "$port" >/dev/null || :' EXIT
curl --fail --silent --max-time 3 --output "$page" "http://127.0.0.1:$port/"
grep -q 'Investigation workspace' "$page"
printf 'PASS Android=%s arch=%s github=%s installed=%s port=%s\n' "$(getprop ro.build.version.release)" "$(uname -m)" "$remote" "$installed" "$port"
