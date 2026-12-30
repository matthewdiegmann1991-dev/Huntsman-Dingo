#!/data/data/com.termux/files/usr/bin/bash
# Run using Bash in Termux. No installation, repository edits or remote writes.
set -Eeuo pipefail
umask 077
export TZ=Australia/Brisbane LC_ALL=C CARGO_TERM_COLOR=never RUST_BACKTRACE=1
sha=${1:-}
name=endurance::native_candidate_endurance_600s
work=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)

validate() {
    awk -v testname="$name" -v total="${2:-600}" -v expected="${3:-}" '
    function reject(msg) {print "Invalid evidence at line " NR ": " msg > "/dev/stderr"; bad=1; exit 1}
    function number(field,key, value) {
        if (index(field,key "=")!=1) reject(key)
        value=substr(field,length(key)+2)
        if (value !~ /^(0|[1-9][0-9]*)$/ || length(value)>12) reject(key)
        return value+0
    }
    {
        sub(/\r$/, "")
        prefix="test " testname " ... "
        if (index($0,prefix)==1) $0=substr($0,length(prefix)+1)
    }
    /^CHILD_BOUND/ {
        if (bound || n || done || NF!=3 || $1!="CHILD_BOUND" ||
            $3 !~ /^executable=[0-9]+:[0-9]+$/) reject("child binding")
        pid=number($2,"pid")
        if (!pid || (expected!="" && $3!="executable=" expected)) reject("executable identity")
        executable=$3
        bound=1; next
    }
    /^slot=/ {
        if (!bound || reaped || done || result || n>=total || NF!=5 ||
            number($1,"slot")!=n || number($2,"requests")!=2*(n+1)) reject("slot or request count")
        rss=number($3,"rss_kib"); hwm=number($4,"hwm_kib")
        if (!rss || rss>hwm || hwm>131072) reject("memory")
        elapsed=number($5,"completed_us")-n*1000000
        if (elapsed<0 || elapsed>=1000000) reject("slot deadline")
        if (elapsed>slowest) slowest=elapsed
        if (hwm>peak) peak=hwm
        n++; next
    }
    /^CHILD_REAPED/ {
        if (!bound || reaped || n!=total || NF!=4 || $1!="CHILD_REAPED" ||
            number($2,"pid")!=pid || $3!="signal=9" || $4!="listener=refused") reject("shutdown")
        reaped=1; next
    }
    /^CANDIDATE_LOOPBACK_PASS/ {
        if (!reaped || done || result || n!=total || NF!=7 || $1!="CANDIDATE_LOOPBACK_PASS" ||
            number($2,"slots")!=total || number($3,"requests")!=2*total ||
            $4!="failures=0" || $5!="missed_slots=0") reject("summary")
        ms=number($6,"elapsed_ms"); finalpeak=number($7,"peak_hwm_kib")
        if (ms<total*1000 || finalpeak<peak || finalpeak>131072) reject("duration or peak")
        done=1; next
    }
    /^test result:/ {
        if (!done || result || $0 !~ /^test result: ok[.] 1 passed; 0 failed; 0 ignored; 0 measured; [0-9]+ filtered out;/) reject("test result")
        result=1
    }
    END {
        if (bad || !result) exit 1
        printf "slots=%d requests=%d elapsed_ms=%d peak_hwm_kib=%d max_slot_offset_us=%d pid=%d %s\n",total,2*total,ms,finalpeak,slowest,pid,executable
    }' "$1"
}
if [[ ${1:-} == --validate-host-log ]]; then
    [[ $# == 3 && -f $2 && $3 =~ ^[0-9]+:[0-9]+$ ]] || exit 2
    name=endurance::owned_loopback_endurance_short_contract
    validate "$2" 2 "$3"
    echo HOST_LOG_ONLY_VALID
    exit 0
fi
if [[ ${1:-} == --validate-log ]]; then
    [[ $# == 2 && -f $2 ]] || exit 2
    validate "${2:?Specify a log file}"
    echo LOG_ONLY_VALID
    exit 0
fi
[[ $# == 1 && $sha =~ ^[a-f0-9]{40}$ ]] || {
    echo 'Usage: bash scripts/verify-endurance.sh EXPECTED_COMMIT_SHA' >&2
    exit 2
}
audit=$(mktemp -d "${HUNTSMAN_AUDIT_PARENT:-$HOME}/dingo-endurance-XXXXXXXX")
echo "AUDIT=$audit"
stage=preflight
outcome=BLOCKED
finish() {
    rc=$?
    trap - EXIT
    set +e
    cd "$audit" || exit 1
    if [[ $rc == 0 && $outcome != PASS ]]; then rc=1; fi
    if [[ $rc != 0 && $outcome == PASS ]]; then outcome=FAIL; fi
    printf 'RESULT=%s\nSTAGE=%s\nEXIT=%s\nPIN=%s\nFINISHED=%s\n'  "$outcome" "$stage" "$rc" "$sha" "$(date -Is)" > receipt.txt &&
    sha256sum ./* > .checksums && mv .checksums SHA256SUMS &&
    sha256sum -c SHA256SUMS > /dev/null || {
        echo "RESULT=FAIL evidence write or verification failed AUDIT=$audit" >&2
        exit 1
    }
    cat receipt.txt
    echo "AUDIT=$audit"
    exit "$rc"
}
trap finish EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP
trap 'echo "Failed at line $LINENO in $stage" >&2' ERR
for tool in git cargo rustc getprop sha256sum awk tee grep stat flock tail jq realpath; do
    command -v "$tool" >/dev/null || { echo "BLOCKED: Missing prerequisite: $tool" >&2; exit 77; }
done
[[ ${PREFIX:-} == /data/data/com.termux/files/usr && $(uname -m) == aarch64 && $EUID != 0 ]]
android=$(getprop ro.build.version.release)
[[ -n $android ]]
cd "$work"
[[ $(git rev-parse --show-toplevel) == "$work" ]]
exec 9<"$work"
flock -n 9 || { echo "Another endurance test is active" >&2; exit 77; }
check_source() {
    local head
    head=$(git rev-parse HEAD)
    [[ $head == "$sha" ]]
    git status --porcelain=v1 --untracked-files=all > "$audit/$1.status"
    [[ ! -s "$audit/$1.status" ]]
}
check_source before
export CARGO_TARGET_DIR="$work/target/verification"
target=aarch64-linux-android
bin="$CARGO_TARGET_DIR/$target/release/huntsman-dingo"
{
    echo "START=$(date -Is) ANDROID=$android"
    getprop ro.product.model
    git rev-parse HEAD 'HEAD^{tree}'
    rustc -Vv
    cargo -V
} | tee "$audit/environment.txt"
grep -Fxq 'host: aarch64-linux-android' "$audit/environment.txt"
[[ -z ${CARGO_BUILD_TARGET:-} && -z ${CARGO_TARGET_AARCH64_LINUX_ANDROID_RUNNER:-} ]]
args=(test --target "$target" --locked --release --workspace --test loopback_http_contract -j 1)
stage=build
outcome=FAIL
# Cargo JSON identifies the actual executable independently of human-readable
# output and of Cargo's internal test-binary layout (deps/ versus build/.../out).
# Do not invoke Cargo a second time: that could relink the application and
# invalidate the executable inode pinned below.
cargo "${args[@]}" --no-run --message-format=json > "$audit/build.jsonl" 2> "$audit/build.log"
cat "$audit/build.log"
# Require exactly one compiler artifact for this integration-test source.
# jq -s rejects malformed JSON; jq -e rejects missing or ambiguous artifacts.
if ! test_bin=$(jq -er -s --arg src "$work/crates/huntsman-dingo/tests/loopback_http_contract.rs" '
    [ .[] | select(.reason == "compiler-artifact")
      | select(.target.name == "loopback_http_contract")
      | select(.target.src_path == $src)
      | select(.target.kind | index("test"))
      | select(.executable != null and (.executable | type == "string"))
      | .executable
    ] | unique | if length == 1 then .[0] else error("expected exactly one endurance executable") end
' "$audit/build.jsonl"); then
    echo 'BLOCKED: missing or ambiguous Cargo endurance compiler artifact' >&2
    exit 77
fi
[[ -f $test_bin && -x $test_bin && ! -L $test_bin ]] || {
    echo 'BLOCKED: invalid endurance test executable' >&2
    exit 77
}
test_bin=$(realpath -- "$test_bin")
case "$test_bin" in
    "$CARGO_TARGET_DIR/$target/release/"*) ;;
    *) echo 'BLOCKED: endurance executable outside pinned target directory' >&2; exit 77 ;;
esac
sha256sum "$test_bin" > "$audit/test-executable.sha256"
stat -Lc '%d:%i %s' "$test_bin" > "$audit/test-before.identity"
[[ -f $bin && -x $bin && ! -L $bin ]]
sha256sum "$bin" > "$audit/candidate.sha256"
if [[ -n ${HUNTSMAN_EXPECTED_BINARY_SHA256:-} ]]; then
    [[ ${HUNTSMAN_EXPECTED_BINARY_SHA256} =~ ^[0-9a-f]{64}$ ]]
    [[ $(cut -d ' ' -f 1 "$audit/candidate.sha256") == "$HUNTSMAN_EXPECTED_BINARY_SHA256" ]]
fi
stat -Lc '%d:%i %s' "$bin" > "$audit/before.identity"
HUNTSMAN_EXPECTED_EXECUTABLE=$(stat -Lc '%d:%i' "$bin")
export HUNTSMAN_EXPECTED_EXECUTABLE
stage=endurance
trap - ERR
set +e
"$test_bin" --ignored --exact "$name" --nocapture --test-threads=1 2>&1 |
    tee "$audit/endurance.log" |
    awk '/slot=[0-9]+ requests=/ {if (++n%60==0) {print n "/600"; fflush()}; next} {print; fflush()}'
codes=("${PIPESTATUS[@]}")
set -e
trap 'echo "Failed at line $LINENO in $stage" >&2' ERR
printf 'cargo=%s tee=%s display=%s\n' "${codes[@]}" > "$audit/exits.txt"
if ((codes[1] || codes[2])); then exit 1; fi
if ((codes[0])); then
    tail -n 20 "$audit/endurance.log" >&2
    if grep -Fq 'BLOCKED:' "$audit/endurance.log"; then
        outcome=BLOCKED
        echo 'BLOCKED: runtime evidence unavailable' >&2
    fi
    exit "${codes[0]}"
fi
stage=verify
validate "$audit/endurance.log" 600 "$HUNTSMAN_EXPECTED_EXECUTABLE" | tee "$audit/metrics.txt"
sha256sum -c "$audit/candidate.sha256"
sha256sum -c "$audit/test-executable.sha256"
stat -Lc '%d:%i %s' "$test_bin" > "$audit/test-after.identity"
[[ $(<"$audit/test-before.identity") == "$(<"$audit/test-after.identity")" ]]
stat -Lc '%d:%i %s' "$bin" > "$audit/after.identity"
[[ $(<"$audit/before.identity") == "$(<"$audit/after.identity")" ]]
check_source after
stage=complete
outcome=PASS
