#!/usr/bin/env bash
# Execute one verification gate and emit a machine-readable evidence record.
set -uo pipefail

if [[ $# -lt 2 ]]; then
  printf 'usage: %s <gate-name> [--quiet] <command> [args...]\n' "$0" >&2
  exit 64
fi

gate="$1"
shift
quiet=0
if [[ "${1:-}" == "--quiet" ]]; then
  quiet=1
  shift
fi
if [[ $# -eq 0 || ! "$gate" =~ ^[a-z0-9-]+$ ]]; then
  printf 'invalid gate name or missing command\n' >&2
  exit 64
fi

commit="$(git rev-parse --verify HEAD)"
platform="$(uname -s)-$(uname -m)"
started="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
printf -v rendered_command '%q ' "$@"
printf 'GATE_START name=%s commit=%s utc_start=%s platform=%s command=%s\n' \
  "$gate" "$commit" "$started" "$platform" "$rendered_command"

if (( quiet )); then
  "$@" >/dev/null
else
  "$@"
fi
status=$?

finished="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
printf 'GATE_RESULT name=%s commit=%s exit_code=%d utc_end=%s platform=%s\n' \
  "$gate" "$commit" "$status" "$finished" "$platform"
if (( status != 0 )); then
  printf 'GATE_FAIL name=%s exit_code=%d\n' "$gate" "$status" >&2
fi
exit "$status"
