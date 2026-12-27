#!/usr/bin/env bash
# Native Android provenance inspector. Read-only with respect to tracked sources.
set -Eeuo pipefail
cd "$(dirname "$0")/.." || exit 1
expected="${1:-6e701a62a033fd638425a5286fab59251f02f242}"
head="$(git rev-parse HEAD)"
if [[ "$head" != "$expected" ]]; then
  printf 'BLOCKED head mismatch: expected=%s actual=%s\n' "$expected" "$head" >&2
  exit 2
fi
git diff --quiet && git diff --cached --quiet || { echo 'BLOCKED: tracked changes' >&2; exit 2; }
base="${TMPDIR:-$HOME/.cache}"
mkdir -p "$base"
report_dir="$HOME/.cache/huntsman-inspector"
mkdir -p "$report_dir"
chmod 700 "$report_dir"
report="$report_dir/$(date +%Y%m%d-%H%M%S)-provenance.log"
probe_dir=''
cleanup() { if [[ -n "$probe_dir" && -d "$probe_dir" ]]; then rm -f -- "$probe_dir/source" "$probe_dir/link"; rmdir -- "$probe_dir" || true; fi; }
trap cleanup EXIT
{
  printf 'HEAD=%s\nDATE=%s\nARCH=%s\nTMPDIR=%s\n' "$head" "$(date -Is)" "$(uname -m)" "$base"
  printf 'RUSTC=%s\n' "$(rustc --version)"
  probe_dir="$(mktemp -d "$base/huntsman-inspector.XXXXXXXX")"
  printf 'probe\n' > "$probe_dir/source"
  if ln "$probe_dir/source" "$probe_dir/link"; then
    echo 'HARDLINK=PASS'
    if cmp -s "$probe_dir/source" "$probe_dir/link"; then echo 'HARDLINK_CONTENT=PASS'; else echo 'HARDLINK_CONTENT=FAIL'; fi
  else
    echo 'HARDLINK=FAIL'
  fi
  cleanup
  probe_dir=''
  export RUST_BACKTRACE=1
  echo 'PROVENANCE_TESTS=START'
  if cargo test --locked -j 1 -p manifest-compare --bin provenance-audit -- --nocapture; then
    echo 'PROVENANCE_TESTS=PASS'
  else
    code=$?
    printf 'PROVENANCE_TESTS=FAIL EXIT=%s\n' "$code"
    exit "$code"
  fi
  echo 'FULL_GATE=START'
  if cargo run --locked -p xtask -- gate full; then
    echo 'FULL_GATE=PASS'
  else
    code=$?
    printf 'FULL_GATE=FAIL EXIT=%s\n' "$code"
    exit "$code"
  fi
} 2>&1 | tee "$report"
printf 'REPORT=%s\n' "$report"
