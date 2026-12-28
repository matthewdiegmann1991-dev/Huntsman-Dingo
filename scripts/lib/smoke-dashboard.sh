#!/usr/bin/env bash
# Shared staged and installed exercise. Always use an isolated state directory.
set -Eeuo pipefail
umask 077
binary="$HOME/.local/bin/huntsman-dingo"
service="$HOME/.local/bin/huntsman-service"
for file in "$binary" "$service"; do
  [[ -f "$file" && -x "$file" && ! -L "$file" ]] || exit 5
done
status="$("$binary" status)"
[[ "$status" == *'"status":"ready"'* ]]
port="$1"
[[ "$port" =~ ^[0-9]{1,5}$ ]] || exit 2
((10#$port >= 1024 && 10#$port <= 65535)) || exit 2
port="$((10#$port))"
base="http://127.0.0.1:$port"
scratch="$(mktemp -d)"
mkdir -m 700 "$scratch/state"
export HUNTSMAN_STATE_DIR="$scratch/state"
unset HUNTSMAN_INVESTIGATIONS_DB
pidfile="$scratch/state/instance-$port.pid"
pid=''
probe() { curl --noproxy '*' --fail --silent --max-time 2 "$@"; }
owns_listener() {
  [[ -s "$pidfile" ]] || return 1
  pid="$(cat -- "$pidfile")" || return 1
  [[ "$pid" =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  [[ "/proc/$pid/exe" -ef "$binary" ]] || return 1
  [[ "$(probe "$base/api/service")" == "$pid" ]]
}
start_service() {
  bash "$service" start "$port"
  for _ in {1..20}; do
    owns_listener && return 0
    sleep 0.2
  done
  echo "Service did not become ready on port $port" >&2
  return 1
}
stop_service() {
  bash "$service" stop "$port"
  pid=''
}
cleanup() {
  local rc=$?
  trap - EXIT
  if [[ -s "$pidfile" ]]; then
    bash "$service" stop "$port" >/dev/null 2>&1 || :
  fi
  if ((rc == 0)); then
    rm -rf -- "$scratch"
  else
    printf 'HTTP and persistence smoke failed; service state/logs: %s/state\n' "$scratch" >&2
  fi
  exit "$rc"
}
trap cleanup EXIT
trap 'printf "SMOKE_FAIL line=%s exit=%s\n" "$LINENO" "$?" >&2' ERR
start_service
reply="$(probe "$base/api/status")"
[[ "$reply" == "$status" ]]
probe --output "$scratch/page" "$base/"
grep -Fq 'Investigation workspace' "$scratch/page"
grep -Fq 'case-create' "$scratch/page"
grep -Fq 'graph-load' "$scratch/page"
grep -Fq 'graph-export' "$scratch/page"

create_payload='{"title":"Huntsman Termux smoke fixture"}'
create_status="$(curl --noproxy '*' --silent --show-error --output "$scratch/create.json" \
  --write-out '%{http_code}' --max-time 3 -H "Origin: $base" \
  -H 'Content-Type: application/json' --data-binary "$create_payload" \
  "$base/api/investigations")"
[[ "$create_status" == 201 ]] || {
  echo "Investigation creation failed: HTTP $create_status" >&2
  cat "$scratch/create.json" >&2
  exit 6
}
case_id="$(sed -n 's/.*"id":\([1-9][0-9]*\).*/\1/p' "$scratch/create.json")"
[[ "$case_id" =~ ^[1-9][0-9]*$ ]] || { echo 'Invalid investigation receipt' >&2; exit 6; }

investigations="$(probe "$base/api/investigations")"
grep -Fq 'Huntsman Termux smoke fixture' <<< "$investigations"

import_fixture() {
  local name=$1 inserted=$2 rejected=$3 payload http
  printf -v payload '{"Name":"%s","BreachDate":"2024-02-29","IsVerified":true,"DataClasses":["Names"]}' "$name"
  http="$(curl --noproxy '*' --silent --show-error --output "$scratch/import.json" \
    --write-out '%{http_code}' --max-time 3 -H "Origin: $base" \
    -H 'Content-Type: application/json' -H "X-Huntsman-Case: $case_id" \
    --data-binary "$payload" "$base/api/incidents/hibp")"
  if [[ $http != 200 ]] ||
     ! grep -Eq '"inserted":'"$inserted"'[,}]' "$scratch/import.json" ||
     ! grep -Eq '"rejected":'"$rejected"'[,}]' "$scratch/import.json"; then
    printf 'Import receipt mismatch HTTP=%s expected inserted=%s rejected=%s\n' "$http" "$inserted" "$rejected" >&2
    cat "$scratch/import.json" >&2
    exit 6
  fi
}
# HTTP 200 acknowledges a batch even when every row failed validation.
import_fixture 'Huntsman Termux smoke incident' 0 1
echo 'INVALID_INCIDENT_REJECTION_PASS'
import_fixture HuntsmanTermuxSmokeIncident 1 0
graph="$(probe "$base/api/graph?investigation_id=$case_id")"
grep -Fq 'HuntsmanTermuxSmokeIncident' <<< "$graph"

stop_service
start_service
[[ -n "$pid" ]] || {
  echo 'Service restart did not establish a process identity' >&2
  exit 6
}
investigations="$(probe "$base/api/investigations")"
grep -Fq 'Huntsman Termux smoke fixture' <<< "$investigations"
incidents="$(probe "$base/api/incidents")"
grep -Fq 'HuntsmanTermuxSmokeIncident' <<< "$incidents"
graph="$(probe "$base/api/graph?investigation_id=$case_id")"
grep -Fq 'HuntsmanTermuxSmokeIncident' <<< "$graph"
owns_listener || { echo 'Restarted service identity did not match its PID record' >&2; exit 6; }

peak="$(LC_ALL=C awk '$1 == "VmHWM:" && $2 ~ /^[0-9]+$/ && $3 == "kB" { print $2 }' "/proc/$pid/status")" ||
  { echo 'BLOCKED: kernel peak RSS could not be read' >&2; exit 7; }
[[ "$peak" =~ ^[1-9][0-9]{0,8}$ ]] || { echo 'BLOCKED: kernel peak RSS unavailable' >&2; exit 7; }
printf 'SMOKE_PEAK_RSS_KIB=%s LIMIT_KIB=131072\n' "$peak"
((10#$peak <= 131072)) || { echo 'FAIL: peak RSS exceeded 128 MiB during smoke' >&2; exit 7; }
stop_service
[[ ! -e "$pidfile" && ! -e "$pidfile.identity" ]]
printf 'INVESTIGATION_CREATE_PASS id=%s\n' "$case_id"
printf 'INCIDENT_IMPORT_PASS id=%s\n' "$case_id"
printf 'GRAPH_PERSISTENCE_RESTART_PASS id=%s\n' "$case_id"
