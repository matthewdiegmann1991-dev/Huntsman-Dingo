#!/data/data/com.termux/files/usr/bin/bash
# Test only the verifier's ELF parser against synthetic readelf text.
# No binary is executed; this is not Android acceptance.
set -euo pipefail
umask 077
cd "$(dirname "${BASH_SOURCE[0]}")/.."
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
sed -n '/^check_elf() {/,/^}/p' scripts/verify-termux.sh > "$tmp/check"
test -s "$tmp/check"
source "$tmp/check"

readelf_fixture() {
  case "$1" in
    -h) printf '  Class: ELF64\n  Machine: AArch64\n' ;;
    -lW) printf '%s\n' "$segment_rows" ;;
    *) return 1 ;;
  esac
}
readelf=readelf_fixture
assert_case() {
  local expected="$1" label="$2" rc=0
  segment_rows="$3"
  check_elf fixture-elf > "$tmp/result" 2>&1 || rc=$?
  if [[ "$rc" != "$expected" ]]; then
    printf 'ELF_FIXTURE_FAIL case=%s expected=%s observed=%s\n' "$label" "$expected" "$rc" >&2
    cat "$tmp/result" >&2
    exit 1
  fi
}
assert_case 0 aligned 'LOAD 0x002000 0x006000 0x0 0x100 0x100 R E 0x4000'
assert_case 1 mismatched 'LOAD 0x002000 0x007000 0x0 0x100 0x100 R E 0x4000'
assert_case 0 larger 'LOAD 0x002000 0x012000 0x0 0x100 0x100 RW 0x10000'
assert_case 1 larger-mismatch 'LOAD 0x002000 0x006000 0x0 0x100 0x100 RW 0x10000'
assert_case 0 high-unsigned 'LOAD 0x8000000000002000 0xffffffffffffe000 0x0 0x100 0x100 R 0x4000'
assert_case 1 bad-offset 'LOAD invalid 0x006000 0x0 0x100 0x100 R 0x4000'
assert_case 1 short-row 'LOAD 0x4000'
assert_case 1 low-alignment 'LOAD 0x0000 0x0000 0x0 0x100 0x100 R 0x1000'
assert_case 1 no-load 'NOTE 0x0000 0x0000 0x0 0x100 0x100 R 0x4000'
printf 'ELF_HEADER_FIXTURE_PASS=9 (synthetic; not native acceptance)\n'
