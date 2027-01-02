#!/data/data/com.termux/files/usr/bin/bash
# Canonical, operator-initiated native candidate validation.
# Never replaces the production installation or changes Git refs.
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
mode=build
if [[ ${1:-} == --full ]]; then
  [[ $# == 2 ]] || fail 'Usage: run-native-candidate.sh --full EXPECTED_COMMIT_SHA'
  mode=full
  shift
fi
[[ $# == 0 || ( $# == 1 && $1 == "$SHA" ) ]] || fail 'Argument must match current HEAD'
status=$(git -C "$ROOT" status --porcelain --untracked-files=all) || fail 'Could not inspect checkout status'
[[ -z $status ]] || fail 'Checkout is not clean'
[[ -f $ROOT/scripts/check-termux-candidate.sh ]] || fail 'Canonical checker missing'
# Full acceptance consumes Cargo JSON via jq; fail before allocating a run or building.
if [[ $mode == full ]]; then
  command -v jq >/dev/null || fail 'Missing jq'
fi
STATE=${HUNTSMAN_VALIDATION_STATE:-$HOME/.local/state/huntsman-dingo/native-validation}
mkdir -p "$STATE"
STATE=$(cd "$STATE" && pwd -P)
lock="$STATE/.lock"
[[ ! -L $lock && ( ! -e $lock || -f $lock ) ]] || fail 'Invalid validation lock path'
exec 9>>"$lock" || fail 'Cannot open validation lock'
flock -n 9 || fail 'Another validation is running'
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
RUN=$(mktemp -d "$STATE/$STAMP.XXXXXXXX")
printf 'sha=%s\nstarted=%s\n' "$SHA" "$(date -Is)" > "$RUN/provenance.txt"
sha256sum "$ROOT/scripts/check-termux-candidate.sh" > "$RUN/checker.sha256"
printf 'RUN=%s\n' "$RUN"
cd "$ROOT"
if [[ $mode == full ]]; then
  export CARGO_TARGET_DIR="$ROOT/target/verification"
  export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-1}"
  for tool in cmp curl setsid nohup ps awk stat install sed grep; do
    command -v "$tool" >/dev/null || fail "Missing $tool"
  done
  command -v llvm-readelf >/dev/null || command -v readelf >/dev/null || fail 'Missing readelf'
fi
set +e
bash scripts/check-termux-candidate.sh "$SHA" 2>&1 | tee "$RUN/candidate.log"
pipeline_status=("${PIPESTATUS[@]}")
rc=${pipeline_status[0]}
if (( pipeline_status[1] != 0 )); then
  printf 'FAIL: Candidate evidence logging failed (tee exit=%s)\\n' "${pipeline_status[1]}" >&2
  rc=1
fi
set -e
# Reject failed checkers and failed evidence logging.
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
stage=build
last_log=candidate
if ((rc == 0)) && [[ $mode == full ]]; then
  stage=runtime
  last_log=runtime
  set +e
  bash scripts/lib/accept-candidate.sh "$SHA" "$RUN" 2>&1 | tee "$RUN/runtime.log"
  pipeline_status=("${PIPESTATUS[@]}")
  rc=${pipeline_status[0]}
  if (( pipeline_status[1] != 0 )); then
    printf 'FAIL: Runtime evidence logging failed (tee exit=%s)\\n' "${pipeline_status[1]}" >&2
    rc=1
  fi
  set -e
  if ((rc == 0)); then
    if [[ $(tail -n 1 "$RUN/runtime.log") != "STAGED_RUNTIME_PASS=$SHA" ]]; then rc=1; fi
  fi
fi
result=FAIL
if ((rc == 0)); then result=PASS
elif ((rc == 77)); then result=BLOCKED
elif [[ $stage == build ]]; then
  # The canonical build checker exits 2 with a terminal BLOCKED diagnostic
  # for unmet prerequisites. Earlier Cargo output is not a blocker receipt.
  if ((rc == 2)) && [[ $(tail -n 1 -- "$RUN/candidate.log") == BLOCKED:* ]]; then
    result=BLOCKED
  fi
elif grep -q '^BLOCKED:' "$RUN/$last_log.log"; then
  # Preserve the separate runtime checker's existing classification contract.
  result=BLOCKED
fi
printf 'mode=%s\nstage=%s\nexit=%s\nfinished=%s\nresult=%s\n' \
  "$mode" "$stage" "$rc" "$(date -Is)" "$result" > "$RUN/result.txt"
(
  cd "$RUN"
  files=(./*.txt ./*.log ./*.sha256)
  for manifest in ./dingo-endurance-*/SHA256SUMS ./huntsman-installer-stage.*/staged-{receipt,sha256.txt}; do
    if [[ -f $manifest ]]; then files+=("$manifest"); fi
  done
  sha256sum "${files[@]}" > SHA256SUMS
  sha256sum -c SHA256SUMS >/dev/null
)
cat "$RUN/result.txt"
printf 'RUN=%s\n' "$RUN"
if ((rc == 0)) && [[ $mode == full ]]; then
  printf 'NATIVE_STAGED_ACCEPTANCE_PASS=%s\nPRODUCTION_INSTALL=NOT_RUN\nANDROID_CHROME=NOT_TESTED\n' "$SHA"
fi
exit "$rc"
