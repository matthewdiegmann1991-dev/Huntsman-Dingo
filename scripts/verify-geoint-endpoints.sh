#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CONFIG="${ROOT}/config/geoint/endpoints.json"
PREFLIGHT="${ROOT}/scripts/validate-geoint-endpoints.py"

command -v curl >/dev/null 2>&1 || { echo "FAIL: curl is required" >&2; exit 2; }
command -v jq >/dev/null 2>&1 || { echo "FAIL: jq is required" >&2; exit 2; }
command -v python3 >/dev/null 2>&1 || { echo "FAIL: python3 is required" >&2; exit 2; }

TIMEOUT="${HUNTSMAN_GEOINT_TIMEOUT:-$(jq -r '.default_timeout_seconds' "$CONFIG")}"
CONNECT_TIMEOUT="${HUNTSMAN_GEOINT_CONNECT_TIMEOUT:-$(jq -r '.connect_timeout_seconds' "$CONFIG")}"
MAX_CONCURRENT="${HUNTSMAN_GEOINT_MAX_CONCURRENT:-$(jq -r '.max_concurrent_probes' "$CONFIG")}"
UA="${HUNTSMAN_GEOINT_USER_AGENT:-Huntsman-Dingo-GEOINT/0.1}"

for value in "$TIMEOUT" "$CONNECT_TIMEOUT" "$MAX_CONCURRENT"; do
  [[ "$value" =~ ^[0-9]+$ ]] || {
    echo "FAIL: timeout/concurrency settings must be integers" >&2
    exit 2
  }
done
(( TIMEOUT >= 1 && TIMEOUT <= 60 )) || { echo "FAIL: timeout outside 1..60" >&2; exit 2; }
(( CONNECT_TIMEOUT >= 1 && CONNECT_TIMEOUT <= 15 )) || { echo "FAIL: connect timeout outside 1..15" >&2; exit 2; }
(( MAX_CONCURRENT >= 1 && MAX_CONCURRENT <= 8 )) || { echo "FAIL: concurrency outside 1..8" >&2; exit 2; }
[[ "${#UA}" -le 128 && "$UA" != *$'\r'* && "$UA" != *$'\n'* ]] || {
  echo "FAIL: invalid user-agent value" >&2
  exit 2
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
python3 "$PREFLIGHT" "$CONFIG" "$tmp/probes.tsv"

probe_one() {
  local id="$1" protocol="$2" url="$3" probe="$4" kind="$5" host="$6" ips="$7"
  local body="$tmp/$id.body" meta="$tmp/$id.meta" code elapsed state
  local -a resolve_args=() addresses=()
  IFS=',' read -r -a addresses <<< "$ips"
  for address in "${addresses[@]}"; do
    if [[ "$address" == *:* ]]; then address="[$address]"; fi
    resolve_args+=(--resolve "$host:443:$address")
  done

  if curl --silent --show-error --proto '=https' --tlsv1.2 \
      --connect-timeout "$CONNECT_TIMEOUT" --max-time "$TIMEOUT" \
      --max-filesize 1048576 --user-agent "$UA" \
      --header 'Accept: application/json, application/xml, text/xml;q=0.9' \
      "${resolve_args[@]}" --output "$body" \
      --write-out '%{http_code}\t%{time_total}\n' "$probe" >"$meta" 2>/dev/null; then
    IFS=$'\t' read -r code elapsed <"$meta"
    state=PASS
    if [[ "$code" != 2* ]]; then
      state=HTTP_FAIL
    elif [[ "$kind" == "arcgis-json" ]]; then
      jq -e 'type == "object" and (has("error") | not) and (has("currentVersion") or has("layers") or has("serviceDescription") or has("serviceItemId"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "arcgis-directory-json" ]]; then
      jq -e 'type == "object" and (has("error") | not) and (has("folders") or has("services") or has("currentVersion"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "ckan-json" ]]; then
      jq -e 'type == "object" and .success == true and (.result.results | type == "array")' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "stac-json" ]]; then
      jq -e 'type == "object" and ((.stac_version | type == "string") or (.type == "FeatureCollection" and (.features | type == "array")))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "ogc-api-json" ]]; then
      jq -e 'type == "object" and ((.collections | type == "array") or (.features | type == "array") or (.links | type == "array"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "geonetwork-json" ]]; then
      jq -e 'type == "object" and (has("siteId") or has("metadata") or has("version"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "ogc-xml" ]]; then
      grep -Eiq 'Capabilities' "$body" || state=CONTENT_FAIL
      if grep -Eiq 'ExceptionReport|ServiceExceptionReport' "$body"; then state=CONTENT_FAIL; fi
    fi
  else
    code=000
    elapsed=0
    state=FETCH_FAIL
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$id" "$protocol" "$state" "$code" "$elapsed" "$url" >"$tmp/$id.result"
}

pids=()
while IFS=$'\t' read -r id protocol url probe kind host ips; do
  [[ -n "$id" ]] || continue
  probe_one "$id" "$protocol" "$url" "$probe" "$kind" "$host" "$ips" &
  pids+=("$!")
  if (( ${#pids[@]} >= MAX_CONCURRENT )); then
    wait "${pids[0]}" || true
    pids=("${pids[@]:1}")
  fi
done <"$tmp/probes.tsv"
for pid in "${pids[@]}"; do wait "$pid" || true; done

printf 'id\tprotocol\tstatus\thttp\tseconds\turl\n'
failed=0
total=0
while IFS=$'\t' read -r id protocol url probe kind host ips; do
  [[ -n "$id" ]] || continue
  total=$((total + 1))
  result="$tmp/$id.result"
  if [[ -f "$result" ]]; then
    line="$(cat "$result")"
    printf '%s\n' "$line"
    state="$(printf '%s\n' "$line" | cut -f3)"
  else
    printf '%s\t%s\tWORKER_FAIL\t000\t0\t%s\n' "$id" "$protocol" "$url"
    state=WORKER_FAIL
  fi
  [[ "$state" == PASS ]] || failed=$((failed + 1))
done <"$tmp/probes.tsv"

printf 'ENDPOINTS_CHECKED=%d FAILED_ENDPOINTS=%d\n' "$total" "$failed" >&2
(( total > 0 && failed == 0 ))
%{http_code}\t%{time_total}\n' "$probe" >"$meta" 2>/dev/null; then
    IFS=$'\t' read -r code elapsed <"$meta"
    state=PASS
    if [[ "$code" != 2* ]]; then
      state=HTTP_FAIL
    elif [[ "$kind" == "arcgis-json" ]]; then
      jq -e 'type == "object" and (has("error") | not) and (has("currentVersion") or has("layers") or has("serviceDescription") or has("serviceItemId"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "arcgis-directory-json" ]]; then
      jq -e 'type == "object" and (has("error") | not) and (has("folders") or has("services") or has("currentVersion"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "ckan-json" ]]; then
      jq -e 'type == "object" and .success == true and (.result.results | type == "array")' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "stac-json" ]]; then
      jq -e 'type == "object" and ((.stac_version | type == "string") or (.type == "FeatureCollection" and (.features | type == "array")))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "ogc-api-json" ]]; then
      jq -e 'type == "object" and ((.collections | type == "array") or (.features | type == "array") or (.links | type == "array"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "geonetwork-json" ]]; then
      jq -e 'type == "object" and (has("siteId") or has("metadata") or has("version"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "ogc-xml" ]]; then
      grep -Eiq 'Capabilities' "$body" || state=CONTENT_FAIL
      if grep -Eiq 'ExceptionReport|ServiceExceptionReport' "$body"; then state=CONTENT_FAIL; fi
    fi
  else
    code=000
    elapsed=0
    state=FETCH_FAIL
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$id" "$protocol" "$state" "$code" "$elapsed" "$url" >"$tmp/$id.result"
}

pids=()
while IFS=$'\t' read -r id protocol url probe kind host ips; do
  [[ -n "$id" ]] || continue
  probe_one "$id" "$protocol" "$url" "$probe" "$kind" "$host" "$ips" &
  pids+=("$!")
  if (( ${#pids[@]} >= MAX_CONCURRENT )); then
    wait "${pids[0]}" || true
    pids=("${pids[@]:1}")
  fi
done <"$tmp/probes.tsv"
for pid in "${pids[@]}"; do wait "$pid" || true; done

printf 'id\tprotocol\tstatus\thttp\tseconds\turl\n'
failed=0
total=0
while IFS=$'\t' read -r id protocol url probe kind host ips; do
  [[ -n "$id" ]] || continue
  total=$((total + 1))
  result="$tmp/$id.result"
  if [[ -f "$result" ]]; then
    line="$(cat "$result")"
    printf '%s\n' "$line"
    state="$(printf '%s\n' "$line" | cut -f3)"
  else
    printf '%s\t%s\tWORKER_FAIL\t000\t0\t%s\n' "$id" "$protocol" "$url"
    state=WORKER_FAIL
  fi
  [[ "$state" == PASS ]] || failed=$((failed + 1))
done <"$tmp/probes.tsv"

printf 'ENDPOINTS_CHECKED=%d FAILED_ENDPOINTS=%d\n' "$total" "$failed" >&2
(( total > 0 && failed == 0 ))
%{http_code}\t%{time_total}\n' "$probe" >"$meta" 2>/dev/null; then
    IFS=$'\t' read -r code elapsed <"$meta"
    state=PASS
    if [[ "$code" != 2* ]]; then
      state=HTTP_FAIL
    elif [[ "$kind" == "arcgis-json" ]]; then
      jq -e 'type == "object" and (has("error") | not) and (has("currentVersion") or has("layers") or has("serviceDescription") or has("serviceItemId"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "arcgis-directory-json" ]]; then
      jq -e 'type == "object" and (has("error") | not) and (has("folders") or has("services") or has("currentVersion"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "ckan-json" ]]; then
      jq -e 'type == "object" and .success == true and (.result.results | type == "array")' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "stac-json" ]]; then
      jq -e 'type == "object" and ((.stac_version | type == "string") or (.type == "FeatureCollection" and (.features | type == "array")))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "ogc-api-json" ]]; then
      jq -e 'type == "object" and ((.collections | type == "array") or (.features | type == "array") or (.links | type == "array"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "geonetwork-json" ]]; then
      jq -e 'type == "object" and (has("siteId") or has("metadata") or has("version"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "ogc-xml" ]]; then
      grep -Eiq 'Capabilities' "$body" || state=CONTENT_FAIL
      if grep -Eiq 'ExceptionReport|ServiceExceptionReport' "$body"; then state=CONTENT_FAIL; fi
    fi
  else
    code=000
    elapsed=0
    state=FETCH_FAIL
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$id" "$protocol" "$state" "$code" "$elapsed" "$url" >"$tmp/$id.result"
}

pids=()
while IFS=$'\t' read -r id protocol url probe kind host ips; do
  [[ -n "$id" ]] || continue
  probe_one "$id" "$protocol" "$url" "$probe" "$kind" "$host" "$ips" &
  pids+=("$!")
  if (( ${#pids[@]} >= MAX_CONCURRENT )); then
    wait "${pids[0]}" || true
    pids=("${pids[@]:1}")
  fi
done <"$tmp/probes.tsv"
for pid in "${pids[@]}"; do wait "$pid" || true; done

printf 'id\tprotocol\tstatus\thttp\tseconds\turl\n'
failed=0
total=0
while IFS=$'\t' read -r id protocol url probe kind host ips; do
  [[ -n "$id" ]] || continue
  total=$((total + 1))
  result="$tmp/$id.result"
  if [[ -f "$result" ]]; then
    line="$(cat "$result")"
    printf '%s\n' "$line"
    state="$(printf '%s\n' "$line" | cut -f3)"
  else
    printf '%s\t%s\tWORKER_FAIL\t000\t0\t%s\n' "$id" "$protocol" "$url"
    state=WORKER_FAIL
  fi
  [[ "$state" == PASS ]] || failed=$((failed + 1))
done <"$tmp/probes.tsv"

printf 'ENDPOINTS_CHECKED=%d FAILED_ENDPOINTS=%d\n' "$total" "$failed" >&2
(( total > 0 && failed == 0 ))
%{http_code}\t%{time_total}\n' "$probe" >"$meta" 2>/dev/null; then
    IFS=$'\t' read -r code elapsed <"$meta"
    state=PASS
    if [[ "$code" != 2* ]]; then
      state=HTTP_FAIL
    elif [[ "$kind" == "arcgis-json" ]]; then
      jq -e 'type == "object" and (has("error") | not) and (has("currentVersion") or has("layers") or has("serviceDescription") or has("serviceItemId"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "arcgis-directory-json" ]]; then
      jq -e 'type == "object" and (has("error") | not) and (has("folders") or has("services") or has("currentVersion"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "ckan-json" ]]; then
      jq -e 'type == "object" and .success == true and (.result.results | type == "array")' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "stac-json" ]]; then
      jq -e 'type == "object" and ((.stac_version | type == "string") or (.type == "FeatureCollection" and (.features | type == "array")))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "ogc-api-json" ]]; then
      jq -e 'type == "object" and ((.collections | type == "array") or (.features | type == "array") or (.links | type == "array"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "geonetwork-json" ]]; then
      jq -e 'type == "object" and (has("siteId") or has("metadata") or has("version"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$kind" == "ogc-xml" ]]; then
      grep -Eiq 'Capabilities' "$body" || state=CONTENT_FAIL
      if grep -Eiq 'ExceptionReport|ServiceExceptionReport' "$body"; then state=CONTENT_FAIL; fi
    fi
  else
    code=000
    elapsed=0
    state=FETCH_FAIL
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$id" "$protocol" "$state" "$code" "$elapsed" "$url" >"$tmp/$id.result"
}

pids=()
while IFS=$'\t' read -r id protocol url probe kind host ips; do
  [[ -n "$id" ]] || continue
  probe_one "$id" "$protocol" "$url" "$probe" "$kind" "$host" "$ips" &
  pids+=("$!")
  if (( ${#pids[@]} >= MAX_CONCURRENT )); then
    wait "${pids[0]}" || true
    pids=("${pids[@]:1}")
  fi
done <"$tmp/probes.tsv"
for pid in "${pids[@]}"; do wait "$pid" || true; done

printf 'id\tprotocol\tstatus\thttp\tseconds\turl\n'
failed=0
total=0
while IFS=$'\t' read -r id protocol url probe kind host ips; do
  [[ -n "$id" ]] || continue
  total=$((total + 1))
  result="$tmp/$id.result"
  if [[ -f "$result" ]]; then
    line="$(cat "$result")"
    printf '%s\n' "$line"
    state="$(printf '%s\n' "$line" | cut -f3)"
  else
    printf '%s\t%s\tWORKER_FAIL\t000\t0\t%s\n' "$id" "$protocol" "$url"
    state=WORKER_FAIL
  fi
  [[ "$state" == PASS ]] || failed=$((failed + 1))
done <"$tmp/probes.tsv"

printf 'ENDPOINTS_CHECKED=%d FAILED_ENDPOINTS=%d\n' "$total" "$failed" >&2
(( total > 0 && failed == 0 ))
