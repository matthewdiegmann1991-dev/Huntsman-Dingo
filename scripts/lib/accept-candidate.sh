#!/usr/bin/env bash
# Internal continuation after run-native-candidate.sh verifies the build receipt.
set -Eeuo pipefail
umask 077
sha=$1
run=$2
[[ $sha =~ ^[0-9a-f]{40}$ && $run == /* && -d $run ]]
release="$PWD/target/verification/aarch64-linux-android/release"
readelf=$(command -v llvm-readelf || command -v readelf)
source scripts/lib/check-elf.sh
files=(huntsman-dingo manifest-compare provenance-audit hse-node doctor dingo_ui xtask)
for name in "${files[@]}"; do
  file="$release/$name"
  [[ -f $file && -x $file && ! -L $file ]]
  hash=$(sha256sum "$file")
  grep -Fxq -- "$hash" "$run/candidate.log"
  printf '%s\n' "$hash" >> "$run/release.sha256"
  check_elf "$file"
done
"$release/xtask" gate fixtures
bash scripts/lib/stage-and-smoke.sh "$sha" "$release" "$run" "${HUNTSMAN_SMOKE_PORT:-18765}"
sha256sum -c "$run/release.sha256"
export HUNTSMAN_AUDIT_PARENT="$run"
HUNTSMAN_EXPECTED_BINARY_SHA256=$(awk 'NR==1 {print $1}' "$run/release.sha256")
export HUNTSMAN_EXPECTED_BINARY_SHA256
bash scripts/verify-endurance.sh "$sha"
audits=("$run"/dingo-endurance-*)
[[ ${#audits[@]} == 1 ]]
audit=${audits[0]}
(cd "$audit"; sha256sum -c SHA256SUMS)
grep -Fxq "PIN=$sha" "$audit/receipt.txt"
grep -Fxq 'RESULT=PASS' "$audit/receipt.txt"
grep -Fxq 'EXIT=0' "$audit/receipt.txt"
head -n 1 "$run/release.sha256" | cmp - "$audit/candidate.sha256"
bash scripts/verify-endurance.sh --validate-log "$audit/endurance.log"
sha256sum -c "$run/release.sha256" "$run/checker.sha256"
actual=$(git rev-parse HEAD)
status=$(git status --porcelain --untracked-files=all)
[[ $actual == "$sha" && -z $status ]]
printf 'STAGED_RUNTIME_PASS=%s\n' "$sha"
