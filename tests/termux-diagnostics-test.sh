#!/usr/bin/env bash
# Offline regression tests for the rootless Termux diagnostics command.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
script="$root/tools/termux-diagnostics.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin"
cat > "$tmp/bin/curl" <<'MOCK'
#!/usr/bin/env bash
printf '%s\n' "$*" > "$HUNTSMAN_TEST_CURL_ARGS"
printf '%s' "${HUNTSMAN_TEST_HTTP_CODE:-200}"
exit "${HUNTSMAN_TEST_CURL_EXIT:-0}"
MOCK
chmod +x "$tmp/bin/curl"
export PATH="$tmp/bin:$PATH" HUNTSMAN_TEST_CURL_ARGS="$tmp/curl-args"
run_expect() {
  local expected="$1" endpoint="$2" actual
  set +e
  bash "$script" "$endpoint" > "$tmp/output" 2>&1
  actual=$?
  set -e
  if [[ "$actual" != "$expected" ]]; then
    printf 'FAIL expected exit %s got %s for %s\n' "$expected" "$actual" "$endpoint" >&2
    cat "$tmp/output" >&2
    exit 1
  fi
}
bash "$script" > "$tmp/default-output" 2>&1
grep -q '^endpoint=http://127.0.0.1:18865grep -q '^http_status=PASS$' "$tmp/output"
grep -q 'http://127.0.0.1:18865/api/status' "$tmp/curl-args"
grep -q -- '--noproxy \*' "$tmp/curl-args"
for endpoint in 'http://localhost:18865' 'http://[::1]:18865' 'http://example.com:18865' 'https://127.0.0.1:18865' 'http://127.0.0.1:0' 'http://127.0.0.1:65536' 'http://127.0.0.1:18865/path' 'http://127.0.0.1:18865?token=x' 'http://127.0.0.1:18865@evil.test'; do
  rm -f "$tmp/curl-args"
  run_expect 2 "$endpoint"
  if [[ -e "$tmp/curl-args" ]]; then
    echo 'FAIL invalid endpoint invoked curl' >&2
    exit 1
  fi
done
export HUNTSMAN_TEST_HTTP_CODE=503
run_expect 1 http://127.0.0.1:18865
grep -q '^http_status=FAIL$' "$tmp/output"
export HUNTSMAN_TEST_HTTP_CODE=200 HUNTSMAN_TEST_CURL_EXIT=7
run_expect 1 http://127.0.0.1:18865
grep -q '^http_status=FAIL curl_exit_7$' "$tmp/output"
printf 'PASS termux diagnostics offline regression tests\n'
 "$tmp/default-output"
grep -q 'http://127.0.0.1:18865/api/status' "$tmp/curl-args"
run_expect 0 http://127.0.0.1:18865
grep -q '^http_status=PASS$' "$tmp/output"
grep -q 'http://127.0.0.1:18865/api/status' "$tmp/curl-args"
grep -q -- '--noproxy \*' "$tmp/curl-args"
for endpoint in 'http://localhost:18865' 'http://[::1]:18865' 'http://example.com:18865' 'https://127.0.0.1:18865' 'http://127.0.0.1:0' 'http://127.0.0.1:65536' 'http://127.0.0.1:18865/path' 'http://127.0.0.1:18865?token=x' 'http://127.0.0.1:18865@evil.test'; do
  rm -f "$tmp/curl-args"
  run_expect 2 "$endpoint"
  if [[ -e "$tmp/curl-args" ]]; then
    echo 'FAIL invalid endpoint invoked curl' >&2
    exit 1
  fi
done
export HUNTSMAN_TEST_HTTP_CODE=503
run_expect 1 http://127.0.0.1:18865
grep -q '^http_status=FAIL$' "$tmp/output"
export HUNTSMAN_TEST_HTTP_CODE=200 HUNTSMAN_TEST_CURL_EXIT=7
run_expect 1 http://127.0.0.1:18865
grep -q '^http_status=FAIL curl_exit_7$' "$tmp/output"
printf 'PASS termux diagnostics offline regression tests\n'
