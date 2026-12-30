#!/data/data/com.termux/files/usr/bin/bash
# Opt-in, one-shot native validation of a locally approved immutable commit.
set -Eeuo pipefail
umask 077
export TZ=Australia/Brisbane
export GIT_TERMINAL_PROMPT=0
fail() { printf 'BLOCKED: %s\n' "$*" >&2; exit 2; }
[[ $# -eq 2 ]] || fail 'Usage: guarded-termux-candidate.sh APPROVED_SHA WORKER_CHECKOUT'
approved="$1"
checkout="$2"
[[ "$approved" =~ ^[0-9a-f]{40}$ ]] || fail 'Approval must be a full 40-character commit SHA.'
[[ "$(uname -m)" == aarch64 && "${PREFIX:-}" == /data/data/com.termux/files/usr && "$EUID" -ne 0 ]] || fail 'Native rootless AArch64 Termux required.'
for tool in git sha256sum flock date; do command -v "$tool" >/dev/null || fail "Missing $tool"; done
[[ -d "$checkout/.git" && ! -L "$checkout" ]] || fail 'Dedicated existing non-symlink Git checkout required.'
checkout="$(CDPATH= cd -- "$checkout" && pwd -P)" || fail 'Cannot resolve checkout.'
origin="$(git -C "$checkout" remote get-url origin)" || fail 'Missing origin.'
case "$origin" in
  https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo|https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git|git@github.com:matthewdiegmann1991-dev/Huntsman-Dingo.git) ;;
  *) fail 'Unexpected origin';;
esac
[[ -z "$(git -C "$checkout" status --porcelain --untracked-files=all)" ]] || fail 'Checkout is dirty.'
state="$HOME/.local/state/huntsman-guarded-worker"
mkdir -p "$state"
exec 9>"$state/lock"
flock -n 9 || fail 'Worker already running.'
run="$state/$(date +%Y%m%dT%H%M%S%z)-${approved:0:12}-$$"
mkdir -m 700 "$run"
printf '%s\n' "$approved" > "$run/approved.sha"
# Fetch only the locally approved object. Never poll unauthenticated remote requests.
git -C "$checkout" fetch --no-tags origin "$approved" || fail 'Approved commit not fetchable.'
git -C "$checkout" checkout --detach "$approved" || fail 'Checkout failed.'
[[ "$(git -C "$checkout" rev-parse HEAD)" == "$approved" ]] || fail 'Commit identity mismatch.'
[[ -f "$checkout/scripts/check-termux-candidate.sh" && ! -L "$checkout/scripts/check-termux-candidate.sh" ]] || fail 'Missing regular candidate gate.'
# A candidate can change its own gate. This is a validation worker, not a sandbox:
# run only commits explicitly approved by the device operator.
if (cd "$checkout" && bash scripts/check-termux-candidate.sh "$approved") >"$run/gate.log" 2>&1; then
  rc=0
else
  rc=$?
fi
{
  printf 'TIME=%s\nAPPROVED_SHA=%s\nEXIT=%s\n' "$(date -Is)" "$approved" "$rc"
  sha256sum "$run/approved.sha" "$run/gate.log"
} >"$run/receipt.txt"
printf 'RECEIPT=%s\nEXIT=%s\n' "$run/receipt.txt" "$rc"
exit "$rc"
