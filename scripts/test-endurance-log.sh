#!/usr/bin/env bash
set -Eeuo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
{
    printf 'test endurance::native_candidate_endurance_600s ... '
    for ((i=0; i<600; i++)); do
        printf 'slot=%d requests=%d rss_kib=3500 hwm_kib=5000\n' "$i" "$((2*i+2))"
    done
    echo 'CANDIDATE_LOOPBACK_PASS slots=600 requests=1200 failures=0 missed_slots=0 elapsed_ms=600000 peak_hwm_kib=131072'
    echo 'ok'
    echo 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; finished in 600.01s'
} > "$tmp/good"
check() { bash scripts/verify-endurance.sh --validate-log "$1"; }
check "$tmp/good"
for edit in '3d' '3p' 's/requests=1200/requests=1/' 's/131072/131073/' 's/131072/4999/'     's/600000/599999/' 's/3500/0/' 's/3500/5001/' 's/1 passed/0 passed/'     's/missed_slots=0/missed_slots=1/' 's/failures=0/failures=1/' '$d' '/^CANDIDATE/p'; do
    sed "$edit" "$tmp/good" > "$tmp/bad"
    if check "$tmp/bad" > /dev/null 2>&1; then echo "Accepted invalid log $edit"; exit 1; fi
done
echo ENDURANCE_LOG_FIXTURE_PASS
