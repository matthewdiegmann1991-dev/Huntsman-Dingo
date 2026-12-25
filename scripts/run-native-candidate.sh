#!/data/data/com.termux/files/usr/bin/bash
# Canonical, operator-initiated native candidate validation.
# Does not fetch, install, publish, or change Git refs.
set -Eeuo pipefail
umask 077
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP
export TZ=Australia/Brisbane
fail() { printf 'BLOCKED: %s\n' "$*" >&2; exit 77; }
[[ $(uname -m) == aarch64 && ${PREFIX:-} == /data/data/com.termux/files/usr && $EUID != 0 ]] || fail 'Rootless Android AArch64 Termux required'
for tool in git bash getprop sha256sum mktemp flock tail; do command -v "$tool" >/dev/null || fail "Missing $tool"; done
[[ -n $(getprop ro.build.version.release) ]] || fail 'Android runtime not detected'
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
[[ $ROOT -ef $(git -C "$ROOT" rev-parse --show-toplevel) ]] || fail 'Not in a Git worktree root'
case "$(git -C "$ROOT" remote get-url origin)" in
  https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo|https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git|git@github.com:matthewdiegmann1991-dev/Huntsman-Dingo.git) ;;
  *) fail 'Unexpected origin';;
esac
SHA=$(git -C "$ROOT" rev-parse --verify HEAD)
[[ $SHA =~ ^[0-9a-f]{40}$ ]] || fail 'Invalid commit'
[[ $# == 0 || ( $# == 1 && $1 == "$SHA" ) ]] || fail 'Argument must match current HEAD'
status=$(git -C "$ROOT" status --porcelain --untracked-files=all) || fail 'Could not inspect checkout status'
[[ -z $status ]] || fail 'Checkout is not clean'
[[ -f $ROOT/scripts/check-termux-candidate.sh ]] || fail 'Canonical checker missing'
STATE=${HUNTSMAN_VALIDATION_STATE:-$HOME/.local/state/huntsman-dingo/native-validation}
mkdir -p "$STATE"
lock="$STATE/.lock"
[[ ! -L $lock && ( ! -e $lock || -f $lock ) ]] || fail 'Invalid validation lock path'
exec 9>>"$lock" || fail 'Cannot open validation lock'
flock -n 9 || fail 'Another validation is running'
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
RUN=$(mktemp -d "$STATE/$STAMP.XXXXXXXX")
printf 'sha=%s\nstarted=%s\n' "$SHA" "$(date -Is)" > "$RUN/provenance.txt"
sha256sum "$ROOT/scripts/check-termux-candidate.sh" > "$RUN/checker.sha256"
printf 'RUN=%s\n' "$RUN"
set +e
(cd "$ROOT" && bash scripts/check-termux-candidate.sh "$SHA") > "$RUN/candidate.log" 2>&1
rc=$?
set -e
# Require the exact final gate receipt, not a matching substring in earlier output.
if (( rc == 0 )); then
  expected="CANDIDATE_CARGO_PASS=$SHA (browser, installed runtime and memory not tested)"
  timestamp_re='^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}[+-][0-9]{4}$'
  if ! final_line=$(tail -n 1 -- "$RUN/candidate.log") ||
     [[ ! ${final_line%% *} =~ $timestamp_re || ${final_line#* } != "$expected" ]]; then
    printf 'FAIL: Missing exact final candidate receipt for %s\n' "$SHA" >&2
    rc=1
  elif ! final_sha=$(git -C "$ROOT" rev-parse --verify HEAD) ||
       [[ $final_sha != "$SHA" ]] ||
       ! final_status=$(git -C "$ROOT" status --porcelain --untracked-files=all) ||
       [[ -n $final_status ]] ||
       ! sha256sum -c -- "$RUN/checker.sha256" >> "$RUN/postcheck.log" 2>&1; then
    printf 'FAIL: Candidate source or checker changed, or verification failed\n' >&2
    rc=1
  fi
fi
printf 'exit=%s\nfinished=%s\n' "$rc" "$(date -Is)" > "$RUN/result.txt"
cat "$RUN/result.txt"
# Passing this gate does not establish API, Chrome, memory, archive or release acceptance.
exit "$rc"
