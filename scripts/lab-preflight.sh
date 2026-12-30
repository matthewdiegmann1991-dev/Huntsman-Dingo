#!/usr/bin/env bash
# Offline candidate preflight; not a network sandbox or authorisation grant.
set -euo pipefail
check() {
  if [[ $# -ne 3 ]]; then return 2; fi
  local mode=$1 target=$2 budget=$3
  [[ $budget == 0 ]] || return 3
  case "$mode:$target" in
    fixture:none|lab:127.0.0.1|lab:::1) return 0 ;;
    *) return 4 ;;
  esac
}
if [[ ${1-} == --self-test && $# -eq 1 ]]; then
  pass=0
  expect() {
    local expected=$1 actual=0; shift
    check "$@" || actual=$?
    if [[ $actual != "$expected" ]]; then
      printf 'FAIL: expected %s, got %s\n' "$expected" "$actual" >&2
      exit 1
    fi
    pass=$((pass+1))
  }
  expect 0 fixture none 0
  expect 0 lab 127.0.0.1 0
  expect 0 lab ::1 0
  expect 2 lab 127.0.0.1
  expect 3 lab 127.0.0.1 1
  expect 4 lab example.com 0
  expect 4 lab localhost 0
  expect 4 lab 127.0.0.1.example.com 0
  expect 4 external 127.0.0.1 0
  printf 'PASS: %s/%s offline policy cases\n' "$pass" 9
  exit 0
fi
rc=0
check "$@" || rc=$?
case "$rc" in
  0) printf '%s\n' 'PASS: offline profile check only; no network action taken.' ;;
  2) printf '%s\n' 'Usage: bash lab-preflight.sh {fixture|lab} {none|127.0.0.1|::1} 0' >&2 ;;
  3) printf '%s\n' 'BLOCKED: budget must be zero.' >&2 ;;
  4) printf '%s\n' 'BLOCKED: profile or literal target not allowed.' >&2 ;;
esac
exit "$rc"
