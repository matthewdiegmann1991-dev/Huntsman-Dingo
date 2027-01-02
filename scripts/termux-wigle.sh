#!/usr/bin/env bash
# Run with bash scripts/termux-wigle.sh [--endurance] in a clean checkout.
if [[ $- == *i* || ${BASH_SOURCE[0]} != "$0" ]]; then
    echo 'Run as a separate Bash script' >&2
    return 2
fi
set -Eeuo pipefail
umask 077
export TZ=Australia/Brisbane LC_ALL=C CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 CARGO_TERM_COLOR=never
SECONDS=0
case "$#:${1:-}" in 0:) endurance=0 ;; 1:--endurance) endurance=1 ;; *) exit 2 ;; esac
cd "$(dirname "${BASH_SOURCE[0]}")/.."
root=$(pwd -P)
cd "$root"
rev=$(git rev-parse HEAD)
base="$HOME/.local/state/huntsman-dingo/acceptance"
mkdir -p "$base"
out=$(mktemp -d "$base/$(date +%Y%m%d-%H%M%S).XXXXXXXX")
echo "REPORT=$out"
stage=preflight
record() { printf '%s\n' "$*" | tee -a "$out/summary.txt"; }
finish() {
    local rc=$?
    trap - EXIT
    set +e
    record "stage=$stage exit=$rc elapsed=${SECONDS}s" || rc=1
    (cd "$out" && sha256sum ./*.txt ./*.log > SHA256SUMS &&
        sha256sum -c SHA256SUMS) || rc=1
    echo "REPORT=$out"
    if ((rc==0)); then echo "PASS requested checks (see coverage in summary.txt)"
    else echo "FAIL $stage exit=$rc"; fi
    exit "$rc"
}
trap finish EXIT
touch "$out/probe.log"
clean() {
    local state head
    state=$(git status --porcelain --untracked-files=all)
    head=$(git rev-parse HEAD)
    [[ -z $state && $head == "$rev" ]]
}
clean
record "revision=$rev date=$(date -Is)"
rustc -vV | tee "$out/rust.txt"
grep -qx 'host: aarch64-linux-android' "$out/rust.txt"
cargo -V | tee -a "$out/rust.txt"
export CARGO_TARGET_DIR="$root/target" TMPDIR="$out/tmp"
mkdir "$TMPDIR"
stage=filesystem
touch "$TMPDIR/base"
ln -s "$TMPDIR/base" "$TMPDIR/sym"
test -L "$TMPDIR/sym"
if ln "$TMPDIR/base" "$TMPDIR/alias" 2>"$out/probe.log"; then
    hard=1
else
    grep -Eq 'Permission denied|Operation not permitted' "$out/probe.log"
    hard=0
    record 'BLOCKED three hard-link fixtures'
fi
run() {
    stage=$1
    shift
    "$@" 2>&1 | tee "$out/$stage.log"
    record "PASS $stage command exit=0"
}
stage=build
run build cargo build --release --workspace --locked --offline
bin="$CARGO_TARGET_DIR/release/huntsman-dingo"
sha256sum Cargo.lock "$bin" > "$out/release.txt"
run status timeout 60 "$bin" status
stage=contract
printf '%s\n' '{"name":"huntsman-dingo","version":"0.1.0","status":"ready","mode":"local-only"}' > "$out/expected-status.txt"
diff -u "$out/expected-status.txt" "$out/status.log"
run workspace cargo test --workspace --locked --offline --no-fail-fast -- --test-threads=1
stage=verify-workspace
awk '/^test wigle_import::/ {print $2}' "$out/workspace.log" | sort > "$out/observed.txt"
diff -u scripts/termux-wigle.names "$out/observed.txt"
awk '
/^test result:/ {
    if ($3!="ok." || $6!=0 || $10!=0 || $12!=0) bad++
    p+=$4; i+=$8
}
/^test .* \.\.\. ignored/ {skip++}
/^test endurance::native_candidate_endurance_600s \.\.\. ignored/ {e++}
/^test wigle_import::/ {
    if ($3!="...") bad++
    if ($2~/::hardlinked_(sources|vault|outputs)$/ && $4~/^ignored,?$/) h++
    else if ($4=="ok" && NF==4) w++
    else bad++
}
END {
    print "workspace passed=" p+0, "ignored=" i+0, "wigle=" w+0
    exit !(p==355 && i==4 && skip==4 && e==1 && h==3 && w==36 && !bad)
}' "$out/workspace.log" | tee -a "$out/summary.txt"
if ((hard)); then
    run hard cargo test --locked --offline -p huntsman-dingo --bin wigle-import hardlinked_ -- --ignored --test-threads=1
    stage=verify-hard
    grep '::hardlinked_' scripts/termux-wigle.names > "$out/hard.txt"
    awk '/^test .* \.\.\. ok$/ {print $2}' "$out/hard.log" | sort | diff -u "$out/hard.txt" -
    record 'PASS three hard-link fixtures'
fi
if ((endurance)); then
    HUNTSMAN_EXPECTED_EXECUTABLE=$(stat -Lc '%d:%i' "$bin")
    export HUNTSMAN_EXPECTED_EXECUTABLE
    run endurance cargo test --release --locked --offline -p huntsman-dingo --test loopback_http_contract -- --ignored --exact endurance::native_candidate_endurance_600s --test-threads=1
    stage=verify-endurance
    grep -Fx 'test endurance::native_candidate_endurance_600s ... ok' "$out/endurance.log"
    record 'PASS 600s endurance'
else
    record 'UNKNOWN 600s endurance (use --endurance)'
fi
stage=integrity
clean
sha256sum -c "$out/release.txt"
stage=complete
