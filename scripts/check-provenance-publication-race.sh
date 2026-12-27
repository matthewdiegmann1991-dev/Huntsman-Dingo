#!/usr/bin/env bash
# Test the exact built provenance-audit executable with synthetic evidence.
# A successful run is a publication regression receipt, not a runtime service gate.
set -Eeuo pipefail
umask 077
export TZ=Australia/Brisbane GIT_OPTIONAL_LOCKS=0
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_NAMESPACE
fail() { printf 'PROVENANCE_RACE_FAIL: %s\n' "$*" >&2; exit 1; }
block() { printf 'BLOCKED: %s\n' "$*" >&2; exit 2; }
[[ $# == 2 && "$1" =~ ^[0-9a-f]{40}$ && "$2" == /* ]] || block 'expected SHA and absolute release binary path required'
expected="$1"
binary="$2"
[[ "$(git rev-parse --verify HEAD)" == "$expected" ]] || block 'candidate HEAD mismatch'
[[ -f "$binary" && -x "$binary" && ! -L "$binary" ]] || block 'regular release binary required'
binary_hash="$(sha256sum -- "$binary")"
base="$HOME/.cache/huntsman-provenance"
mkdir -p -- "$base"
fixture="$(mktemp -d "$base/huntsman-race.XXXXXXXX")"
printf 'PROVENANCE_RACE_START=%s\nPROVENANCE_RACE_EVIDENCE=%s\nPROVENANCE_RACE_BINARY=%s\n' "$(date -Is)" "$fixture" "$binary_hash"
trap 'rc=$?; printf "PROVENANCE_RACE_EXIT=%s EVIDENCE=%s\n" "$rc" "$fixture"' EXIT
mkdir -p "$fixture/repo" "$fixture/reference" "$fixture/race"
git -C "$fixture/repo" init -q --template=''
printf 'synthetic evidence\n' > "$fixture/repo/sample.txt"
git -C "$fixture/repo" add sample.txt
git -C "$fixture/repo" -c user.name=Native-Test -c user.email=native-test@example.invalid \
    -c commit.gpgsign=false -c core.hooksPath=/dev/null commit -qm fixture
digest="$(sha256sum "$fixture/repo/sample.txt")"
digest="${digest%% *}"
printf '{"files":[{"path":"sample.txt","sha256":"%s"}],"derived_workspace":{"current_file_hashes":[{"path":"sample.txt","sha256":"%s"}]}}\n' \
    "$digest" "$digest" > "$fixture/manifest.json"
sha256sum "$fixture/repo/sample.txt" "$fixture/manifest.json" > "$fixture/source.sha256"
source_head="$(git -C "$fixture/repo" rev-parse HEAD)"
args=(--repo "$fixture/repo" --manifest "$fixture/manifest.json")
"$binary" "${args[@]}" --output "$fixture/reference/report.json" > "$fixture/reference.stdout" 2> "$fixture/reference.stderr"
grep -Fq '"status":"PASS"' "$fixture/reference.stdout" || fail 'reference receipt missing'
[[ -s "$fixture/reference/report.json" && -s "$fixture/reference/report.history.jsonl" ]] || fail 'reference outputs missing'
pids=()
for id in 1 2 3 4; do
    "$binary" "${args[@]}" --output "$fixture/race/report.json" > "$fixture/$id.stdout" 2> "$fixture/$id.stderr" &
    pids+=("$!")
done
winners=0
conflicts=0
invalid=0
for i in "${!pids[@]}"; do
    id=$((i + 1))
    if wait "${pids[i]}"; then
        rc=0
        winners=$((winners + 1))
        grep -Fq '"status":"PASS"' "$fixture/$id.stdout" || invalid=1
    else
        rc=$?
        if grep -Eq 'AlreadyExists|File exists|os error 17' "$fixture/$id.stderr"; then
            conflicts=$((conflicts + 1))
        else
            invalid=1
        fi
    fi
    printf 'RACE_PUBLISHER=%s EXIT=%s\n' "$id" "$rc"
done
[[ "$winners" == 1 && "$conflicts" == 3 && "$invalid" == 0 ]] ||
    fail "expected one winner and three conflicts; actual winners=$winners conflicts=$conflicts invalid=$invalid"
[[ -s "$fixture/race/report.json" && -s "$fixture/race/report.history.jsonl" ]] || fail 'race outputs missing'
grep -Fq 'huntsman-rust-provenance-audit-v2' "$fixture/race/report.json" || fail 'report schema missing'
cmp -s "$fixture/reference/report.history.jsonl" "$fixture/race/report.history.jsonl" || fail 'history differs from serial reference'
sha256sum "$fixture/race/report.json" "$fixture/race/report.history.jsonl" > "$fixture/published.sha256"
if "$binary" "${args[@]}" --output "$fixture/race/report.json" > "$fixture/repeat.stdout" 2> "$fixture/repeat.stderr"; then
    fail 'repeat publication succeeded despite existing evidence'
else
    printf 'REPEAT_EXIT=%s\n' "$?"
    grep -Eq 'AlreadyExists|File exists|os error 17' "$fixture/repeat.stderr" || fail 'repeat failed for unexpected reason'
fi
sha256sum -c "$fixture/published.sha256" || fail 'published evidence changed'
sha256sum -c "$fixture/source.sha256" || fail 'synthetic source evidence changed'
leftovers="$(find "$fixture/reference" "$fixture/race" -maxdepth 1 -name '.*.tmp' -print -quit)"
[[ -z "$leftovers" ]] || fail 'temporary publication file leaked'
[[ "$(git -C "$fixture/repo" rev-parse HEAD)" == "$source_head" &&
   -z "$(git -C "$fixture/repo" status --porcelain --untracked-files=all)" ]] || fail 'synthetic repository changed'
[[ "$(sha256sum -- "$binary")" == "$binary_hash" ]] || fail 'release binary changed'
[[ "$(git rev-parse --verify HEAD)" == "$expected" ]] || fail 'candidate HEAD changed'
printf 'PROVENANCE_RACE_PASS=%s winners=1 conflicts=3 history=identical repeat=no-replace cleanup=pass\n' "$expected"
