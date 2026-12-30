#!/data/data/com.termux/files/usr/bin/bash
# Read-only local diagnostics for rootless Android/Termux.
# Usage: bash tools/termux-diagnostics.sh [http://127.0.0.1:18865]
set -uo pipefail
export LC_ALL=C
umask 077

endpoint="${1:-http://127.0.0.1:18865}"
case "$endpoint" in
  http://127.0.0.1:*) ;;
  *) printf 'FAIL endpoint must be loopback HTTP\n' >&2; exit 2 ;;
esac
# Match the Rust HTTP Host contract: numeric IPv4 loopback only.\n# Reject userinfo, fragments, queries, extra paths and shell metacharacters.
if [[ ! "$endpoint" =~ ^http://127[.]0[.]0[.]1:[0-9]{1,5}$ ]]; then
  printf 'FAIL invalid endpoint syntax\n' >&2
  exit 2
fi
port="${endpoint##*:}"
if (( 10#$port < 1 || 10#$port > 65535 )); then
  printf 'FAIL invalid port\n' >&2
  exit 2
fi

printf 'HUNTSMAN_DINGO_TERMUX_DIAGNOSTICS_V1\n'
printf 'timestamp_utc=%s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
printf 'architecture=%s\n' "$(uname -m)"
printf 'kernel=%s\n' "$(uname -r)"
printf 'android_sdk=%s\n' "$(getprop ro.build.version.sdk 2>/dev/null || true)"
printf 'termux_prefix_present=%s\n' "$([[ -d /data/data/com.termux/files/usr ]] && echo yes || echo no)"
printf 'endpoint=%s\n' "$endpoint"
if command -v rustc >/dev/null 2>&1; then
  printf 'rustc=%s\n' "$(rustc --version)"
else
  printf 'rustc=UNAVAILABLE\n'
fi
if command -v cargo >/dev/null 2>&1; then
  printf 'cargo=%s\n' "$(cargo --version)"
else
  printf 'cargo=UNAVAILABLE\n'
fi
if [[ -r /proc/meminfo ]]; then
  awk '/^MemTotal:/ {print "mem_total_kib=" $2} /^MemAvailable:/ {print "mem_available_kib=" $2}' /proc/meminfo
fi
if ! command -v curl >/dev/null 2>&1; then
  printf 'http_status=UNKNOWN curl_unavailable\n'
  exit 0
fi
# No response body, credentials, headers, query parameters or target IPs are recorded.
# --noproxy prevents ambient proxy configuration from redirecting loopback traffic.
status="$(curl --noproxy '*' --silent --output /dev/null --write-out '%{http_code}' --max-time 5 --connect-timeout 2 "$endpoint/api/status")"
rc=$?
if (( rc != 0 )); then
  printf 'http_status=FAIL curl_exit_%s\n' "$rc"
  exit 1
fi
printf 'http_status_code=%s\n' "$status"
if [[ "$status" == 200 ]]; then
  printf 'http_status=PASS\n'
else
  printf 'http_status=FAIL\n'
  exit 1
fi
