#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CONFIG="${ROOT}/config/geoint/endpoints.json"
TIMEOUT="${HUNTSMAN_GEOINT_TIMEOUT:-15}"
CONNECT_TIMEOUT="${HUNTSMAN_GEOINT_CONNECT_TIMEOUT:-5}"
UA="${HUNTSMAN_GEOINT_USER_AGENT:-Huntsman-Dingo-GEOINT/0.1}"
command -v curl >/dev/null 2>&1 || { echo "FAIL: curl is required" >&2; exit 2; }
command -v jq >/dev/null 2>&1 || { echo "FAIL: jq is required" >&2; exit 2; }
jq -e '.schema_version == 1 and (.endpoints | type == "array")' "$CONFIG" >/dev/null
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
printf 'id\tprotocol\tstatus\thttp\tseconds\turl\n'
failed=0
while IFS=$'\t' read -r id protocol url probe kind; do
  [[ -n "$id" ]] || continue
  body="$tmp/$id.body"
  meta="$tmp/$id.meta"
  if curl --silent --show-error --proto '=https' --proto-redir '=https' --location --max-redirs 3 --connect-timeout "$CONNECT_TIMEOUT" --max-time "$TIMEOUT" --user-agent "$UA" --header 'Accept: application/json, application/xml, text/xml;q=0.9, */*;q=0.5' --output "$body" --write-out '%{http_code}\t%{time_total}' "$probe" >"$meta" 2>/dev/null; then
    IFS=$'\t' read -r code elapsed <"$meta"
    state=PASS
    if [[ "$code" != 2* ]]; then state=HTTP_FAIL; fi
    if [[ "$state" == PASS && "$kind" == arcgis-json ]]; then
      jq -e 'type == "object" and (has("error") | not) and (has("currentVersion") or has("layers") or has("serviceDescription") or has("serviceItemId"))' "$body" >/dev/null 2>&1 || state=CONTENT_FAIL
    elif [[ "$state" == PASS && "$kind" == ogc-xml ]]; then
      grep -Eiq 'Capabilities|ExceptionReport|ServiceExceptionReport' "$body" || state=CONTENT_FAIL
      grep -Eiq 'ExceptionReport|ServiceExceptionReport' "$body" && state=CONTENT_FAIL || true
    fi
  else
    code=000; elapsed=0; state=NETWORK_FAIL
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$id" "$protocol" "$state" "$code" "$elapsed" "$url"
  [[ "$state" == PASS ]] || failed=$((failed+1))
done < <(jq -r '.endpoints[] | select(.enabled == true and .healthcheck_url != null) | [.id,.protocol,.url,.healthcheck_url,.healthcheck_kind] | @tsv' "$CONFIG")
echo "FAILED_ENDPOINTS=$failed" >&2
(( failed == 0 ))
