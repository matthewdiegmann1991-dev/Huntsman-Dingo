#!/data/data/com.termux/files/usr/bin/bash
set -euo pipefail
repo='https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git'
command -v getprop >/dev/null
command -v sha256sum >/dev/null
[[ "$(uname -m)" == aarch64 && "$EUID" != 0 ]]
[[ "${PREFIX:-}" == /data/data/com.termux/files/usr ]]
[[ -n "$(getprop ro.build.version.release)" ]]
for x in awk curl grep mktemp; do
  command -v "$x" >/dev/null || { echo "BLOCKED: missing prerequisite $x" >&2; exit 3; }
done
if command -v llvm-readelf >/dev/null; then
  readelf=llvm-readelf
elif command -v readelf >/dev/null; then
  readelf=readelf
else
  echo 'BLOCKED: install the Termux llvm or binutils package for ELF inspection' >&2
  exit 3
fi
root="$(git rev-parse --show-toplevel)"
remote="$(git ls-remote "$repo" refs/heads/main | cut -f1)"
[[ "$remote" =~ ^[0-9a-f]{40}$ ]] || { echo 'Could not resolve canonical main' >&2; exit 4; }
binary="$HOME/.local/bin/huntsman-dingo"
receipt="$HOME/.local/state/huntsman-dingo/installed-receipt"
[[ -f "$receipt" ]] || { echo 'Missing installation receipt; reinstall the verified revision first' >&2; exit 5; }
recorded="$(cat -- "$receipt")"

# Compare both passes against the same pinned revision and original receipt.
verify_install_binding() {
  local origin actual status installed receipt_now observed name
  origin="$(git -C "$root" remote get-url origin)" || return 1
  actual="$(git -C "$root" rev-parse --verify HEAD)" || return 1
  status="$(git -C "$root" status --porcelain --untracked-files=all)" || return 1
  [[ "$origin" == "$repo" && "$actual" == "$remote" && -z "$status" ]] || return 1
  installed="$(cat -- "$HOME/.local/state/huntsman-dingo/installed-github-sha")" || return 1
  receipt_now="$(cat -- "$receipt")" || return 1
  [[ "$installed" == "$remote" && "$receipt_now" == "$recorded" ]] || return 1
  for name in huntsman-dingo manifest-compare hse-node doctor dingo_ui huntsman-service; do
    [[ -f "$HOME/.local/bin/$name" && -x "$HOME/.local/bin/$name" ]] || return 1
  done
  observed="$(
    cd -- "$HOME/.local/bin" || exit 1
    printf '%s\n' "$remote"
    sha256sum huntsman-dingo manifest-compare hse-node doctor dingo_ui huntsman-service
  )" || return 1
  [[ "$observed" == "$recorded" ]]
}
verify_install_binding || { echo 'FAIL: source or installed files do not match the initial revision receipt' >&2; exit 5; }
# Android guide: https://developer.android.com/guide/practices/page-sizes
# This checks executable PT_LOAD headers, not runtime support or shared libraries.
check_elf() {
  local file="$1" header segments type align offset vaddr offset_low vaddr_low seen=0
  header="$(LC_ALL=C "$readelf" -h "$file")" || return 1
  [[ "$header" =~ Class:[[:blank:]]+ELF64 ]] || return 1
  [[ "$header" =~ Machine:[[:blank:]]+AArch64 ]] || return 1
  segments="$(LC_ALL=C "$readelf" -lW "$file")" || return 1
  while IFS= read -r line; do
    local -a fields=()
    read -ra fields <<< "$line"
    type="${fields[0]:-}"
    [[ "$type" == LOAD ]] || continue
    ((${#fields[@]} >= 8)) || return 1
    offset="${fields[1]}"
    vaddr="${fields[2]}"
    [[ "$offset" =~ ^0x[0-9a-fA-F]{1,16}$ && "$vaddr" =~ ^0x[0-9a-fA-F]{1,16}$ ]] || return 1
    align="${fields[-1]}"
    [[ "$align" =~ ^0x[0-9a-fA-F]{1,8}$ ]] || return 1
    (( align >= 16384 && (align & (align - 1)) == 0 )) || return 1
    # ELF gABI: p_offset and p_vaddr must be congruent modulo p_align.
    # The accepted alignment is a power of two within 32 bits; low 32-bit
    # residues suffice, avoiding signed overflow for unsigned ELF64 fields.
    offset_low="00000000${offset#0x}"
    vaddr_low="00000000${vaddr#0x}"
    offset_low="${offset_low: -8}"
    vaddr_low="${vaddr_low: -8}"
    (( (16#$offset_low & (align - 1)) == (16#$vaddr_low & (align - 1)) )) || return 1
    seen=$((seen + 1))
  done <<< "$segments"
  ((seen > 0)) || return 1
  printf 'ELF_LOAD_ALIGNMENT_PASS file=%s segments=%s minimum_bytes=16384\n' "${file##*/}" "$seen"
}
for name in huntsman-dingo manifest-compare hse-node doctor dingo_ui; do
  check_elf "$HOME/.local/bin/$name" || { echo "FAIL: $name is not a verified 16 KiB-aligned AArch64 ELF" >&2; exit 6; }
done
printf 'DEVICE_PAGE_SIZE_BYTES=%s\n' "$(getconf PAGE_SIZE 2>/dev/null || printf unavailable)"
status="$("$binary" status)"
[[ "$status" == *'"status":"ready"'* ]]
port="${1:-8080}"
[[ "$port" =~ ^[0-9]{1,5}$ ]] && ((10#$port >= 1024 && 10#$port <= 65535))
port="$((10#$port))"
base="http://127.0.0.1:$port"
scratch="$(mktemp -d)"
"$binary" serve "$port" >"$scratch/server.log" 2>&1 &
pid=$!
cleanup() {
  local rc=$?
  kill "$pid" 2>/dev/null || :
  wait "$pid" 2>/dev/null || :
  if ((rc == 0)); then
    rm -f -- "$scratch/server.log" "$scratch/page"
    rmdir -- "$scratch"
  else
    printf 'HTTP smoke failed; log: %s/server.log\n' "$scratch" >&2
  fi
}
trap cleanup EXIT
probe() { curl --noproxy '*' --fail --silent --max-time 2 "$@"; }
owns_listener() { [[ "$(probe "$base/api/service")" == "$pid" ]]; }
for _ in {1..10}; do
  owns_listener && break
  kill -0 "$pid" 2>/dev/null || break
  sleep 0.2
done
owns_listener || { echo "Port $port did not serve the verification process" >&2; exit 6; }
reply="$(probe "$base/api/status")"
[[ "$reply" == "$status" ]]
probe --output "$scratch/page" "$base/"
grep -Fq 'Investigation workspace' "$scratch/page"
owns_listener || exit 6
# Kernel peak resident size since this exact smoke process started.
peak="$(LC_ALL=C awk '$1 == "VmHWM:" && $2 ~ /^[0-9]+$/ && $3 == "kB" { print $2 }' "/proc/$pid/status")" ||
  { echo 'BLOCKED: kernel peak RSS could not be read' >&2; exit 7; }
[[ "$peak" =~ ^[1-9][0-9]{0,8}$ ]] || { echo 'BLOCKED: kernel peak RSS unavailable' >&2; exit 7; }
printf 'SMOKE_PEAK_RSS_KIB=%s LIMIT_KIB=131072\n' "$peak"
((10#$peak <= 131072)) || { echo 'FAIL: peak RSS exceeded 128 MiB during smoke' >&2; exit 7; }
verify_install_binding || { echo 'FAIL: source or installed files changed during smoke' >&2; exit 5; }
printf 'SOURCE_AND_INSTALLED_BINDING_PASS github=%s\n' "$remote"
printf 'HTTP_SMOKE_PASS Android=%s arch=%s github=%s port=%s; Chrome and sustained load not tested\n' "$(getprop ro.build.version.release)" "$(uname -m)" "$remote" "$port"
