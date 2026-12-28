#!/usr/bin/env bash
# Reproducible, synthetic-only checkpoint acceptance for Termux and hosted Linux.
set -euo pipefail
umask 077

PIN=08c4025f5a209955a4b91c61d850b91464c33b2b
BASE="https://raw.githubusercontent.com/matthewdiegmann1991-dev/Huntsman-Dingo/$PIN"
MODE=download
ROOT=
case "${1:-}" in
  '') ;;
  --download) [[ $# -eq 1 ]] || exit 2 ;;
  --local)
    [[ $# -eq 2 && -d "$2" ]] || { echo "usage: $0 --local REPOSITORY_ROOT" >&2; exit 2; }
    MODE=local
    ROOT="$(cd "$2" && pwd -P)"
    ;;
  *) echo "usage: $0 [--download | --local REPOSITORY_ROOT]" >&2; exit 2 ;;
esac

WORK="$(mktemp -d "${HUNTSMAN_ACCEPTANCE_PARENT:-$HOME}/huntsman-checkpoint-v6.XXXXXXXX")"
cd "$WORK"
mkdir logs tmp
export TMPDIR="$WORK/tmp"
printf 'gate\tstatus\texit_code\telapsed_seconds\n' > RESULT.tsv
PLATFORM=unknown
COMPLETE=0

finish() {
  local rc="$1" final_status=FAIL
  trap - EXIT
  set +e
  if [[ "$rc" -eq 0 && "$COMPLETE" -eq 1 ]]; then
    final_status=PASS
  elif [[ "$rc" -eq 69 ]]; then
    final_status=BLOCKED
  fi
  printf 'status=%s\nplatform=%s\nsource_commit=%s\n' "$final_status" "$PLATFORM" "$PIN" > ACCEPTANCE.txt
  if command -v sha256sum >/dev/null &&
     find . -maxdepth 2 -type f ! -name EVIDENCE.sha256 -print0 |
       sort -z | xargs -0 -r sha256sum > EVIDENCE.sha256 &&
     sha256sum -c EVIDENCE.sha256 >/dev/null; then
    printf 'EVIDENCE_MANIFEST=PASS\n'
  else
    if [[ "$final_status" == PASS ]]; then
      final_status=FAIL
      rc=1
      printf 'status=FAIL\nplatform=%s\nsource_commit=%s\n' "$PLATFORM" "$PIN" > ACCEPTANCE.txt
    fi
    printf 'EVIDENCE_MANIFEST=FAIL\n'
  fi
  [[ "$final_status" != FAIL || "$rc" -ne 0 ]] || rc=1
  printf 'CHECKPOINT_ACCEPTANCE=%s\nPLATFORM=%s\nDIRECTORY=%s\n' "$final_status" "$PLATFORM" "$WORK"
  if [[ "$final_status" == PASS && "$PLATFORM" == android-aarch64 ]]; then
    printf 'ANDROID_NATIVE=PASS\n'
  else
    printf 'ANDROID_NATIVE=UNKNOWN\n'
  fi
  exit "$rc"
}
trap 'finish "$?"' EXIT

for cmd in rustc sqlite3 sha256sum timeout date find sort xargs grep cp cut uname; do
  if ! command -v "$cmd" >/dev/null; then
    printf 'prerequisite_%s\tBLOCKED\t69\t0\n' "$cmd" >> RESULT.tsv
    exit 69
  fi
done
if [[ "$MODE" == download ]] && ! command -v curl >/dev/null; then
  printf 'prerequisite_curl\tBLOCKED\t69\t0\n' >> RESULT.tsv
  exit 69
fi

gate() {
  local name="$1" start rc=0 status=PASS
  shift
  start="$(date +%s)"
  timeout --kill-after=5s 180s "$@" >"logs/$name.log" 2>&1 || rc=$?
  [[ "$rc" -eq 0 ]] || status=FAIL
  printf '%s\t%s\t%s\t%s\n' "$name" "$status" "$rc" "$(( $(date +%s) - start ))" >> RESULT.tsv
  printf '%s=%s (exit=%s)\n' "$name" "$status" "$rc"
  if [[ "$rc" -ne 0 ]]; then
    cat "logs/$name.log" >&2
    return "$rc"
  fi
}

gate rust_version rustc -vV
gate sqlite_version sqlite3 --version
gate architecture uname -m
if grep -Fxq 'host: aarch64-linux-android' logs/rust_version.log &&
   grep -Fxq 'aarch64' logs/architecture.log; then
  PLATFORM=android-aarch64
  if [[ -x /system/bin/getprop ]]; then
    gate android_sdk /system/bin/getprop ro.build.version.sdk
    sdk="$(cat logs/android_sdk.log)"
    if [[ ! "$sdk" =~ ^[0-9]+$ || "$sdk" -lt 30 ]]; then
      printf 'android_api_30	BLOCKED	69	0
' >> RESULT.tsv
      exit 69
    fi
  fi
else
  PLATFORM="$(uname -s)-$(uname -m)"
fi

if [[ "$MODE" == local ]]; then
  gate source_copy cp "$ROOT/scripts/knowledge-checkpoint.rs" checkpoint.rs
  gate fixture_copy cp "$ROOT/crates/huntsman-dingo/tests/fixtures/knowledge_checkpoint.sql" fixture.sql
else
  gate source_download curl -fsS --location --proto '=https' --proto-redir '=https' --max-time 60 "$BASE/scripts/knowledge-checkpoint.rs" -o checkpoint.rs
  gate fixture_download curl -fsS --location --proto '=https' --proto-redir '=https' --max-time 60 "$BASE/crates/huntsman-dingo/tests/fixtures/knowledge_checkpoint.sql" -o fixture.sql
fi
cat > INPUTS.sha256 <<'SHA'
e6a20880f073d305e354220b00d77da86e25ad1ca8cf29b0bdd5ac070f1bf62f  checkpoint.rs
486b8c0958bfb35ce49cd31534538483b2a1fcb5d30353873ae671444edce243  fixture.sql
SHA
gate input_integrity sha256sum -c INPUTS.sha256
gate compile_tests rustc --edition=2021 --test checkpoint.rs -o tests
gate unit_tests ./tests
gate compile_release rustc --edition=2021 -C opt-level=2 checkpoint.rs -o checkpoint
gate create_fixture sqlite3 -init /dev/null -batch -bail fixture.sqlite < fixture.sql
sha256sum fixture.sqlite > PARENT.sha256
EXPECTED="$(cut -d' ' -f1 PARENT.sha256)"
gate self_test ./checkpoint self-test fixture.sqlite "$EXPECTED"
gate parent_integrity sha256sum -c PARENT.sha256

cp fixture.sqlite history.sqlite
gate build_history sqlite3 -init /dev/null -batch -bail history.sqlite <<'SQL'
INSERT INTO local_artifact VALUES('ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',3,X'616263','2000-01-01T00:00:00Z','UNKNOWN');
INSERT INTO snapshot_import_receipt VALUES(1,printf('%064d',0),'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',1,'2000-01-01T00:00:00Z','LOCAL_INTEGRITY_ONLY');
SQL

digest() { sha256sum "$1" | cut -d' ' -f1; }
gate valid_history ./checkpoint audit history.sqlite "$(digest history.sqlite)"

reject() {
  local name="$1" mutation="$2" diagnostic="$3" db rc=0 before start status=FAIL
  db="$name.sqlite"
  cp history.sqlite "$db"
  gate "mutate_$name" sqlite3 -init /dev/null -batch -bail "$db" "$mutation"
  before="$(digest "$db")"
  start="$(date +%s)"
  timeout --kill-after=5s 180s ./checkpoint audit "$db" "$before" >"logs/$name.log" 2>&1 || rc=$?
  if [[ "$rc" -eq 1 ]] && grep -Fq "$diagnostic" "logs/$name.log" &&
     [[ "$(digest "$db")" == "$before" ]] &&
     ! grep -Fq 'PINNED_AUDIT=PASS' "logs/$name.log"; then
    status=PASS
  fi
  printf '%s\t%s\t%s\t%s\n' "$name" "$status" "$rc" "$(( $(date +%s) - start ))" >> RESULT.tsv
  printf '%s=%s (exit=%s)\n' "$name" "$status" "$rc"
  [[ "$status" == PASS ]] || { cat "logs/$name.log" >&2; return 1; }
}

reject orphan 'DELETE FROM snapshot_import_receipt;' 'missing or out-of-order first insertion receipt'
reject duplicate_only 'UPDATE snapshot_import_receipt SET inserted=0;' 'missing or out-of-order first insertion receipt'
reject reordered 'UPDATE snapshot_import_receipt SET sequence=2; INSERT INTO snapshot_import_receipt SELECT 1,parent_sha256,artifact_sha256,0,recorded_utc,assurance FROM snapshot_import_receipt WHERE sequence=2;' 'missing or out-of-order first insertion receipt'
reject gap 'UPDATE snapshot_import_receipt SET sequence=2;' 'non-contiguous import receipt sequence'
reject negative 'UPDATE snapshot_import_receipt SET sequence=-1;' 'non-contiguous import receipt sequence'
gate final_parent_integrity sha256sum -c PARENT.sha256
gate final_input_integrity sha256sum -c INPUTS.sha256
COMPLETE=1
