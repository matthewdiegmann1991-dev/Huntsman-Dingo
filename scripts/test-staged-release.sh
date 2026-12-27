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
