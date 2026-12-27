#!/usr/bin/env bash
# Host regression only. Exercise release deployment and restart with a temporary HOME.
set -Eeuo pipefail
umask 077
cd "$(dirname "${BASH_SOURCE[0]}")/.."
pin=$(git rev-parse HEAD)
release="$PWD/target/verification/release"
run=$(mktemp -d)
trap 'rm -rf -- "$run"' EXIT
"$release/xtask" gate fixtures
if bash scripts/lib/stage-and-smoke.sh 0000000000000000000000000000000000000000 "$release" "$run" 18765 > "$run/wrong.log" 2>&1; then
  echo 'Wrong source pin accepted' >&2
  exit 1
fi
[[ ! -e "$run/install.log" ]]
bash scripts/lib/stage-and-smoke.sh "$pin" "$release" "$run" 18765 | tee "$run/smoke.log"
grep -Fxq "STAGED_SERVICE_PASS=$pin" "$run/smoke.log"
grep -Fxq 'PRODUCTION_INSTALL=NOT_RUN' "$run/install.log"
grep -Fxq 'INVALID_INCIDENT_REJECTION_PASS' "$run/smoke.log"
grep -Fq 'GRAPH_PERSISTENCE_RESTART_PASS' "$run/smoke.log"
echo 'HOST_STAGED_RELEASE_PASS'

# Use the same workspace test selection as Android, with the short Linux test.
export CARGO_TARGET_DIR="$PWD/target/verification"
export CARGO_TERM_COLOR=never
test_name=endurance::owned_loopback_endurance_short_contract
args=(test --locked --release --workspace --test loopback_http_contract -j 1)
sha256sum "$release/huntsman-dingo" > "$run/binary.sha256"
cargo "${args[@]}" --no-run
sha256sum -c "$run/binary.sha256"
identity=$(stat -Lc '%d:%i' "$release/huntsman-dingo")
flags=(--exact "$test_name" --nocapture --test-threads=1)
if HUNTSMAN_EXPECTED_EXECUTABLE=0:0 cargo "${args[@]}" -- "${flags[@]}" >"$run/wrong-identity.log" 2>&1; then
  echo 'Incorrect executable identity accepted' >&2
  exit 1
fi
grep -Fq 'candidate differs from the preflight executable' "$run/wrong-identity.log"
HUNTSMAN_EXPECTED_EXECUTABLE="$identity" cargo "${args[@]}" -- "${flags[@]}" 2>&1 | tee "$run/short.log"
bash scripts/verify-endurance.sh --validate-host-log "$run/short.log" "$identity"
sha256sum -c "$run/binary.sha256"
[[ $(stat -Lc '%d:%i' "$release/huntsman-dingo") == "$identity" ]]
echo HOST_RELEASE_IDENTITY_PASS
