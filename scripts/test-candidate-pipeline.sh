#!/usr/bin/env bash
# Linux regression only. All Android probes, Cargo, smoke and metrics are
# synthetic. Never emit device acceptance receipts outside the temporary tree.
set -euo pipefail
umask 077
cd "$(dirname "${BASH_SOURCE[0]}")/.."
unset HUNTSMAN_VALIDATION_STATE HUNTSMAN_SMOKE_PORT GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
unset CARGO_BUILD_TARGET CARGO_TARGET_AARCH64_LINUX_ANDROID_RUNNER
# Both stages must capture all pipeline statuses and reject logging failure.
[[ $(grep -Fc 'pipeline_status=("${PIPESTATUS[@]}")' scripts/run-native-candidate.sh) == 2 ]] &&
[[ $(grep -Fc 'rc=${pipeline_status[0]}' scripts/run-native-candidate.sh) == 2 ]] &&
[[ $(grep -Fc 'pipeline_status[1] != 0' scripts/run-native-candidate.sh) == 2 ]] || {
  echo 'NATIVE_PIPELINE_EXIT_STATUS_GUARD_FAIL' >&2
  exit 1
}
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_COUNT=0
base=$(mktemp -d)
trap 'rm -rf "$base"' EXIT
export HOME="$base/home" PREFIX=/data/data/com.termux/files/usr PATH="$base/bin:$PATH"
mkdir "$base/bin" "$HOME" "$base/repo"
cp -r scripts "$base/repo"
cd "$base/repo"
echo '/target/' > .gitignore
cat > scripts/lib/smoke-dashboard.sh <<'SH'
set -eu
[[ $HOME == */huntsman-installer-stage.* ]]
[[ $1 == 18765 ]]
case $FAULT in
 smoke) exit 8;;
 mutate) echo bad >> "$HOME/.local/bin/doctor";;
 dirty) touch dirty;;
esac
echo 'synthetic smoke'
SH
git init -q --template=
git remote add origin https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git
git add .
git -c user.name=fixture -c user.email=test@example.invalid commit -qm mock
sha=$(git rev-parse HEAD)
for name in uname getprop rustc llvm-readelf clang sqlite3; do
cat > "$base/bin/$name" <<'SH'
#!/bin/bash
case ${0##*/} in
uname) echo aarch64;;
getprop) echo 15;;
sqlite3) exit 99;; # prerequisite presence only; synthetic Cargo never invokes it
rustc) printf 'rustc\nhost: aarch64-linux-android\nrelease: fixture\n';;
llvm-readelf)
if [[ $1 == -h ]]; then printf 'Class: ELF64\nMachine: AArch64\n'
elif [[ $FAULT == elf ]]; then echo 'LOAD 0x0000 0x0000 0x0 0x100 0x100 R 0x1000'
else echo 'LOAD 0x0000 0x0000 0x0 0x100 0x100 R 0x4000'; fi;;
esac
SH
done
cat > "$base/bin/cargo" <<'SH'
#!/bin/bash
set -eu
dir="$CARGO_TARGET_DIR/aarch64-linux-android/release"
if [[ $FAULT == misleading_blocker && $1 == test ]]; then
 printf 'BLOCKED: earlier diagnostic, not the current failure\n'
 printf 'error: synthetic test failed\n' >&2
 exit 101
fi
if [[ $1 == build ]]; then
 mkdir -p "$dir"
 for n in huntsman-dingo manifest-compare provenance-audit hse-node doctor dingo_ui xtask; do
   printf '#!/bin/bash\necho synthetic\n' > "$dir/$n"
   chmod 700 "$dir/$n"
 done
 if [[ $FAULT == missing ]]; then rm "$dir/provenance-audit"; fi
elif [[ $* == *--no-run* ]]; then
 if [[ $FAULT == changed ]]; then echo bad >> "$dir/huntsman-dingo"; fi
 [[ " $* " == *" --message-format=json "* ]] || exit 64
 test_bin="$dir/build/fixture/out/loopback_http_contract"
 mkdir -p "$(dirname "$test_bin")"
 cat > "$test_bin" <<'TEST'
#!/bin/bash
set -eu
[[ "$*" == "--ignored --exact endurance::native_candidate_endurance_600s --nocapture --test-threads=1" ]] || exit 64
dir="$CARGO_TARGET_DIR/aarch64-linux-android/release"
 if [[ $FAULT == fail ]]; then exit 101; fi
 if [[ $FAULT == short ]]; then exit 0; fi
 identity=$(stat -Lc '%d:%i' "$dir/huntsman-dingo")
 if [[ $FAULT == mismatch ]]; then identity=0:1; fi
 echo "CHILD_BOUND pid=100 executable=$identity"
 for ((n=0;n<600;n++)); do
   echo "slot=$n requests=$((2*n+2)) rss_kib=3500 hwm_kib=5000 completed_us=$((1000000*n+42))"
 done
 if [[ $FAULT != orphan ]]; then echo 'CHILD_REAPED pid=100 signal=9 listener=refused'; fi
 echo 'CANDIDATE_LOOPBACK_PASS slots=600 requests=1200 failures=0 missed_slots=0 elapsed_ms=600000 peak_hwm_kib=5010'
 echo 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; finished in 600.01s'
TEST
 chmod 700 "$test_bin"
 src="$PWD/crates/huntsman-dingo/tests/loopback_http_contract.rs"
 artifact() {
   jq -nc --arg src "$src" --arg bin "$1" '{
     reason:"compiler-artifact", target:{name:"loopback_http_contract",src_path:$src,kind:["test"]},
     executable:$bin
   }'
 }
 case $FAULT in
   no_artifact) ;;
   ambiguous) artifact "$test_bin"; artifact "$dir/other";;
   wrong_source) src="$PWD/other.rs"; artifact "$test_bin";;
   outside) cp "$test_bin" "$HOME/outside"; artifact "$HOME/outside";;
   *) artifact "$test_bin";;
 esac
 echo '{"reason":"build-finished","success":true}'
elif [[ $* == *--ignored* ]]; then
 exit 64  # The verifier must run the pinned executable directly.
fi
SH
# Fault-inject evidence logging while allowing the checker to complete.
# A failed tee must invalidate acceptance even if the checker succeeds.
real_tee=$(command -v tee)
cat > "$base/bin/tee" <<SH
#!/bin/bash
real_tee=$(printf '%q' "$real_tee")
case "\\${FAULT:-}:\\${1:-}" in
  tee_candidate:*/candidate.log|tee_runtime:*/runtime.log)
    "\\${real_tee}" "\\$@"
    rc=\\$?
    (( rc == 0 )) || exit "\\$rc"
    exit 74
    ;;
esac
exec "\\${real_tee}" "\\$@"
SH
chmod +x "$base/bin"/*
# An absent full-runtime prerequisite must stop before any Cargo invocation.
# A restricted PATH is used rather than assuming the host has no jq.
mkdir "$base/no-jq"
for tool in bash git sha256sum mktemp flock tail date dirname mkdir cmp curl setsid nohup ps awk stat install sed grep tee head chmod rm cat mv realpath cp cut tr sort env wc basename readlink touch sleep; do
  ln -s "$(command -v "$tool")" "$base/no-jq/$tool"
done
export FAULT=valid
if PATH="$base/bin:$base/no-jq" bash -c 'command -v jq >/dev/null'; then
  echo 'Fixture PATH unexpectedly contains jq' >&2; exit 1
fi
rc=0
PATH="$base/bin:$base/no-jq" bash scripts/run-native-candidate.sh --full "$sha" >"$base/no-jq.log" 2>&1 || rc=$?
echo "SYNTHETIC case=missing_jq exit=$rc expected=77"
[[ $rc == 77 ]] && grep -Fxq 'BLOCKED: Missing jq' "$base/no-jq.log" &&
  ! grep -q ' RUN cargo ' "$base/no-jq.log" && [[ ! -e "$HOME/.local/state/huntsman-dingo/native-validation" ]] || { tail -20 "$base/no-jq.log"; exit 1; }
rc=0
PATH="$base/bin:$base/no-jq" bash scripts/run-native-candidate.sh "$sha" >"$base/no-jq-build.log" 2>&1 || rc=$?
echo "SYNTHETIC case=build_without_jq exit=$rc expected=0"
[[ $rc == 0 ]] && grep -Fxq 'result=PASS' "$base/no-jq-build.log" || { tail -20 "$base/no-jq-build.log"; exit 1; }
rc=0
PATH="$base/bin:$base/no-jq" bash scripts/verify-endurance.sh "$sha" >"$base/no-jq-endurance.log" 2>&1 || rc=$?
echo "SYNTHETIC case=standalone_without_jq exit=$rc expected=77"
[[ $rc == 77 ]] && grep -Fxq 'BLOCKED: Missing prerequisite: jq' "$base/no-jq-endurance.log" &&
  grep -Fxq 'RESULT=BLOCKED' "$base/no-jq-endurance.log" || { tail -20 "$base/no-jq-endurance.log"; exit 1; }
for spec in valid:0 tee_candidate:1 tee_runtime:1 no_artifact:77 ambiguous:77 wrong_source:77 outside:77 missing:2 misleading_blocker:101 elf:1 smoke:8 mutate:1 dirty:1 changed:1 short:1 mismatch:1 orphan:1 fail:101; do
 FAULT=${spec%:*}
 expected=${spec#*:}
 export FAULT
 rc=0
 bash scripts/run-native-candidate.sh --full "$sha" >"$base/output" 2>&1 || rc=$?
 echo "SYNTHETIC case=$FAULT exit=$rc expected=$expected"
 [[ $rc == "$expected" ]] || { tail -20 "$base/output"; exit 1; }
 case $FAULT in
   no_artifact|ambiguous|wrong_source) grep -Fxq 'BLOCKED: missing or ambiguous Cargo endurance compiler artifact' "$base/output";;
   outside) grep -Fxq 'BLOCKED: endurance executable outside pinned target directory' "$base/output";;
 esac
 if [[ $FAULT == valid ]]; then
   grep -Fxq "NATIVE_STAGED_ACCEPTANCE_PASS=$sha" "$base/output"
 else
   [[ $rc != 0 ]] && ! grep -q NATIVE_STAGED_ACCEPTANCE_PASS "$base/output" || exit 1
 fi
 run=$(sed -n 's/^RUN=//p' "$base/output"|tail -1)
 [[ "$run" == "$HOME"/.local/state/huntsman-dingo/native-validation/* ]]
 (cd "$run"; sha256sum -c SHA256SUMS >/dev/null)
 case $FAULT in
   misleading_blocker) grep -Fxq 'result=FAIL' "$run/result.txt" || { cat "$run/result.txt"; exit 1; };;
   missing) grep -Fxq 'result=BLOCKED' "$run/result.txt";;
 esac
 if [[ $FAULT == valid ]]; then
   echo tamper >> "$run/runtime.log"
   if (cd "$run"; sha256sum -c SHA256SUMS >/dev/null 2>&1); then exit 1; fi
 fi
 [[ ! -e "$HOME/.local/bin" ]]
 rm -f dirty
done
echo 'SYNTHETIC_PIPELINE_FIXTURE_PASS (no device execution)'
