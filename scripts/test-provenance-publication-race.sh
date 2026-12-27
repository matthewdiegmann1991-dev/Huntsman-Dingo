#!/usr/bin/env bash
# Host orchestration regression only: the executable is a controlled stub.
set -Eeuo pipefail
umask 077
script="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)/check-provenance-publication-race.sh"
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
export HOME="$tmp/home"
mkdir -p "$HOME" "$tmp/candidate"
cd "$tmp/candidate"
git init -q --template=''
printf 'fixture\n' > tracked
git add tracked
git -c user.name=Fixture -c user.email=fixture@example.invalid -c core.hooksPath=/dev/null commit -qm fixture
sha="$(git rev-parse HEAD)"
printf 'local dirty change\n' >> tracked
before="$(sha256sum tracked)"
cat > "$tmp/provenance-audit" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
out="${@: -1}"
history="${out%.json}.history.jsonl"
mode="${MOCK_PROBE:-pass}"
if [[ "$mode" == multi-winner && "$out" == */race/* ]] ||
   (set -C; printf '{"classification":"add"}\n' > "$history") 2>/dev/null; then
    printf '{"schema":"huntsman-rust-provenance-audit-v2"}\n' > "$out"
    if [[ "$mode" == leak ]]; then printf 'leak' > "${out%/*}/.report.tmp"; fi
    if [[ "$mode" == differing-history && "$out" == */race/* ]]; then printf 'changed\n' > "$history"; fi
    printf '{"status":"PASS"}\n'
else
    if [[ "$mode" == corrupt && -f "$out" ]]; then printf 'corrupt\n' >> "$out"; fi
    if [[ "$mode" == unexpected ]]; then echo 'PermissionDenied'; exit 1; fi
    echo 'AlreadyExists: os error 17' >&2
    exit 1
fi
STUB
chmod 700 "$tmp/provenance-audit"
run() {
    local mode="$1" want="$2" pin="${3:-$sha}" rc=0
    MOCK_PROBE="$mode" bash "$script" "$pin" "$tmp/provenance-audit" > "$tmp/$mode.log" 2>&1 || rc=$?
    if [[ "$want" != "$rc" ]]; then
        cat "$tmp/$mode.log" >&2
        printf 'FAIL mode=%s expected=%s actual=%s\n' "$mode" "$want" "$rc" >&2
        exit 1
    fi
    if [[ "$want" == 0 ]]; then
        grep -Fq "PROVENANCE_RACE_PASS=$sha" "$tmp/$mode.log"
    else
        ! grep -Fq "PROVENANCE_RACE_PASS=" "$tmp/$mode.log"
    fi
    [[ "$(sha256sum tracked)" == "$before" ]]
    printf 'PASS publication probe fixture %s exit=%s\n' "$mode" "$rc"
}
run pass 0
run multi-winner 1
run unexpected 1
run differing-history 1
run corrupt 1
run leak 1
run wrong-pin 2 0000000000000000000000000000000000000000
printf 'PROVENANCE_RACE_HARNESS_FIXTURE_PASS=7 (stub executable, not native Rust acceptance)\n'
