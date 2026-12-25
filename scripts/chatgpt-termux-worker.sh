#!/data/data/com.termux/files/usr/bin/bash
# HUNTSMAN-DINGO native Android worker. Run inside a persistent tmux session.
# The only remote instruction is a commit SHA in the canonical repository.
set -Eeuo pipefail
umask 077
export TZ=Australia/Brisbane
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export CARGO_INCREMENTAL=0
export GIT_TERMINAL_PROMPT=0
REPO="https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git"
API="https://api.github.com/repos/matthewdiegmann1991-dev/Huntsman-Dingo/contents/worker/request.sha"
STATE="$HOME/.local/state/huntsman-worker"
WORK="$STATE/repository"
mkdir -p "$STATE"
exec 9>"$STATE/worker.lock"
flock -n 9 || { echo "worker already running"; exit 2; }
[[ "$(uname -m)" == aarch64 && "${PREFIX:-}" == "/data/data/com.termux/files/usr" && "$EUID" != 0 ]] || { echo "BLOCKED: native rootless AArch64 Termux required"; exit 2; }
for x in curl git jq cargo rustc clang sha256sum flock; do command -v "$x" >/dev/null || { echo "BLOCKED: missing $x"; exit 2; }; done
if [[ ! -d "$WORK/.git" ]]; then
  [[ ! -e "$WORK" ]] || { echo "BLOCKED: existing non-Git work directory"; exit 2; }
  git clone "$REPO" "$WORK"
fi
[[ "$(git -C "$WORK" remote get-url origin)" == "$REPO" ]] || { echo "BLOCKED: unexpected remote"; exit 2; }
[[ -z "$(git -C "$WORK" status --porcelain)" ]] || { echo "BLOCKED: worker checkout dirty"; exit 2; }
printf 'WORKER_READY=%s\n' "$(date -Is)"
while :; do
  if response="$(curl -fsSL --connect-timeout 8 --max-time 20 -H 'Accept: application/vnd.github+json' "$API" 2>/dev/null)"; then
    candidate="$(printf '%s' "$response" | jq -r '.content | gsub("\\s";"") | @base64d' | tr -d '\r\n')" || candidate=""
    if [[ "$candidate" =~ ^[0-9a-f]{40}$ && "$candidate" != "$(cat "$STATE/last.sha" 2>/dev/null || true)" ]]; then
      run="$STATE/$(date +%Y%m%dT%H%M%S%z)-${candidate:0:12}"
      mkdir -p "$run"
      printf '%s\n' "$candidate" > "$run/candidate.sha"
      (
        set -Eeuo pipefail
        cd "$WORK"
        git fetch --no-tags origin "$candidate"
        git checkout --detach "$candidate"
        test "$(git rev-parse HEAD)" = "$candidate"
        bash scripts/check-termux-candidate.sh "$candidate"
      ) > "$run/gate.log" 2>&1 && rc=0 || rc=$?
      printf 'TIME=%s\nSHA=%s\nEXIT=%s\nLOG=%s\n' "$(date -Is)" "$candidate" "$rc" "$run/gate.log" | tee "$run/receipt.txt"
      sha256sum "$run/gate.log" >> "$run/receipt.txt"
      printf '%s\n' "$candidate" > "$STATE/last.sha"
    fi
  fi
  sleep 60
done
