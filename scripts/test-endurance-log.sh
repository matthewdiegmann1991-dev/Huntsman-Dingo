#!/usr/bin/env bash
set -Eeuo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
{
    printf 'test endurance::native_candidate_endurance_600s ... '
    echo 'CHILD_BOUND pid=100 executable=12:987654321012345678'
    for ((i=0; i<600; i++)); do
        printf 'slot=%d requests=%d rss_kib=3500 hwm_kib=5000 completed_us=%d\n' "$i" "$((2*i+2))" "$((1000000*i+999999))"
    done
    echo 'CHILD_REAPED pid=100 signal=9 listener=refused'
    echo 'CANDIDATE_LOOPBACK_PASS slots=600 requests=1200 failures=0 missed_slots=0 elapsed_ms=600000 peak_hwm_kib=131072'
    echo 'ok'
    echo 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; finished in 600.01s'
} > "$tmp/good"
check() { bash scripts/verify-endurance.sh --validate-log "$1"; }
check "$tmp/good"
edits=(
  '1d' '1p' '3d' '3p' 's/requests=1200/requests=1/' 's/131072/131073/'
  's/131072/4999/' 's/600000/599999/' 's/3500/0/' 's/3500/5001/'
  's/1 passed/0 passed/' 's/missed_slots=0/missed_slots=1/' 's/failures=0/failures=1/'
  '$d' '/^CANDIDATE/p' 's/completed_us=999999$/completed_us=1000000/'
  's/completed_us=1999999$/completed_us=999999/' '/^CHILD_REAPED/d' '/^CHILD_REAPED/p'
  's/REAPED pid=100/REAPED pid=101/' 's/signal=9/signal=15/' 's/refused/timeout/'
)
for edit in "${edits[@]}"; do
    sed "$edit" "$tmp/good" > "$tmp/bad"
    if check "$tmp/bad" > /dev/null 2>&1; then echo "Accepted invalid log $edit"; exit 1; fi
done
echo ENDURANCE_LOG_FIXTURE_PASS
