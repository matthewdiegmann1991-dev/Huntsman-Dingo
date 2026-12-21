#!/data/data/com.termux/files/usr/bin/bash
# Test browser dispatch without opening a browser or touching a running service.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
export HUNTSMAN_STATE_DIR="$tmp"
for port in 8080 8081; do
  echo "$$" > "$tmp/instance-$port.pid"
done
ps() { echo 'huntsman-dingo serve'; }
curl() {
  case "${!#}" in
    */api/service) echo "${reply:-$$}" ;;
    */api/status) return "${status_code:-0}" ;;
    *) return 1 ;;
  esac
}
termux-open-url() {
  printf '%s\n' "$1" >> "$tmp/opened"
  echo launcher-output
  return "${launcher_code:-0}"
}
run_service() ( source scripts/huntsman-service.sh "$@" )
expect_exit() {
  local expected="$1" rc
  shift
  set +e
  ( set -e; run_service "$@" ) > "$tmp/out" 2>"$tmp/err"
  rc=$?
  set -e
  [[ "$rc" == "$expected" ]] || { cat "$tmp/err"; echo "Expected $expected, got $rc"; exit 1; }
}
expect_exit 0 open
[[ "$(cat "$tmp/out")" == http://127.0.0.1:8080/ ]]
expect_exit 0 open 08081
[[ "$(cat "$tmp/out")" == http://127.0.0.1:8081/ ]]
expect_exit 0 status
expect_exit 0 start
expect_exit 2 open 8080 ignored
for invalid in '' 0 1023 65536 8080+1 -1 123456 abc; do
  expect_exit 2 open "$invalid"
  rc=0
  bash scripts/verify-termux.sh "$invalid" >"$tmp/out" 2>"$tmp/err" || rc=$?
  [[ "$rc" == 2 ]] && grep -q 'Invalid port' "$tmp/err" || exit 1
done
reply=0 expect_exit 1 open
status_code=1 expect_exit 1 open
launcher_code=1 expect_exit 4 open
[[ "$(cat "$tmp/opened")" == $'http://127.0.0.1:8080/\nhttp://127.0.0.1:8081/\nhttp://127.0.0.1:8080/' ]]
echo DASHBOARD_OPEN_DISPATCH_PASS
