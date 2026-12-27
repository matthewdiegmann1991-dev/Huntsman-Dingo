#!/usr/bin/env bash
# Linux regression only. All Android probes, Cargo, smoke and metrics are
# synthetic. Never emit device acceptance receipts outside the temporary tree.
set -euo pipefail
umask 077
cd "$(dirname "${BASH_SOURCE[0]}")/.."
unset HUNTSMAN_VALIDATION_STATE HUNTSMAN_SMOKE_PORT GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
unset CARGO_BUILD_TARGET CARGO_TARGET_AARCH64_LINUX_ANDROID_RUNNER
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
for name in uname getprop rustc llvm-readelf clang; do
cat > "$base/bin/$name" <<'SH'
#!/bin/bash
case ${0##*/} in
uname) echo aarch64;;
getprop) echo 15;;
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
if [[ $1 == build ]]; then
 mkdir -p "$dir"
 for n in huntsman-dingo manifest-compare provenance-audit hse-node doctor dingo_ui xtask; do
   printf '#!/bin/bash\necho synthetic\n' > "$dir/$n"
   chmod 700 "$dir/$n"
 done
 if [[ $FAULT == missing ]]; then rm "$dir/provenance-audit"; fi
elif [[ $* == *--no-run* ]]; then
 if [[ $FAULT == changed ]]; then echo bad >> "$dir/huntsman-dingo"; fi
elif [[ $* == *--ignored* ]]; then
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
fi
SH
chmod +x "$base/bin"/*
for spec in valid:0 missing:2 elf:1 smoke:8 mutate:1 dirty:1 changed:1 short:1 mismatch:1 orphan:1 fail:101; do
 FAULT=${spec%:*}
 expected=${spec#*:}
 export FAULT
 rc=0
 bash scripts/run-native-candidate.sh --full "$sha" >"$base/output" 2>&1 || rc=$?
 echo "SYNTHETIC case=$FAULT exit=$rc expected=$expected"
 [[ $rc == "$expected" ]] || { tail -20 "$base/output"; exit 1; }
 if [[ $FAULT == valid ]]; then
   grep -Fxq "NATIVE_STAGED_ACCEPTANCE_PASS=$sha" "$base/output"
 else
   [[ $rc != 0 ]] && ! grep -q NATIVE_STAGED_ACCEPTANCE_PASS "$base/output" || exit 1
 fi
 run=$(sed -n 's/^RUN=//p' "$base/output"|tail -1)
 [[ "$run" == "$HOME"/.local/state/huntsman-dingo/native-validation/* ]]
 (cd "$run"; sha256sum -c SHA256SUMS >/dev/null)
 if [[ $FAULT == valid ]]; then
   echo tamper >> "$run/runtime.log"
   if (cd "$run"; sha256sum -c SHA256SUMS >/dev/null 2>&1); then exit 1; fi
 fi
 [[ ! -e "$HOME/.local/bin" ]]
 rm -f dirty
done
echo 'SYNTHETIC_PIPELINE_FIXTURE_PASS (no device execution)'
