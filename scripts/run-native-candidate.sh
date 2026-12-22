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
for tool in git bash getprop sha256sum mktemp flock; do command -v "$tool" >/dev/null || fail "Missing $tool"; done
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
[[ -z $(git -C "$ROOT" status --porcelain) ]] || fail 'Checkout is not clean'
[[ -f $ROOT/scripts/check-termux-candidate.sh ]] || fail 'Canonical checker missing'
STATE=${HUNTSMAN_VALIDATION_STATE:-$HOME/.local/state/huntsman-dingo/native-validation}
mkdir -p "$STATE"
exec 9>"$STATE/.lock"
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
# Require the final gate receipt, not merely a zero subprocess exit.
if (( rc == 0 )) && ! grep -Fq "CANDIDATE_CARGO_PASS=$SHA " "$RUN/candidate.log"; then
  printf 'FAIL: Missing final candidate receipt for %s\n' "$SHA" >&2
  rc=1
fi
printf 'exit=%s\nfinished=%s\n' "$rc" "$(date -Is)" > "$RUN/result.txt"
cat "$RUN/result.txt"
# Passing this gate does not establish API, Chrome, memory, archive or release acceptance.
exit "$rc"
