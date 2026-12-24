#!/data/data/com.termux/files/usr/bin/bash
set -euo pipefail
repo='https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git'
command -v getprop >/dev/null
command -v sha256sum >/dev/null
[[ "$(uname -m)" == aarch64 && "$EUID" != 0 ]]
[[ "${PREFIX:-}" == /data/data/com.termux/files/usr ]]
[[ -n "$(getprop ro.build.version.release)" ]]
for x in awk curl grep mktemp cmp; do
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
origin="$(git -C "$root" remote get-url origin)"
case "$origin" in
  https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo|https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git|git@github.com:matthewdiegmann1991-dev/Huntsman-Dingo.git) ;;
  *) echo 'BLOCKED: origin is not canonical Huntsman-Dingo' >&2; exit 3 ;;
esac
[[ -z "$(git -C "$root" status --porcelain)" ]] || { echo "Verification requires a clean checkout" >&2; exit 4; }
mode="${HUNTSMAN_VERIFY_MODE:-online}"
[[ "$mode" == online || "$mode" == offline ]] || {
  echo "BLOCKED: HUNTSMAN_VERIFY_MODE must be online or offline" >&2
  exit 3
}
local_head="$(git -C "$root" rev-parse HEAD)"
stage_home="${HUNTSMAN_VERIFY_STAGE_HOME:-}"
if [[ -n "$stage_home" ]]; then
  [[ "$mode" == offline ]] || { echo 'BLOCKED: staging requires offline verification' >&2; exit 3; }
  [[ "${stage_home%/*}" == "$HOME" && "${stage_home##*/}" =~ ^huntsman-installer-stage\.[[:alnum:]]{6}$ &&
     -d "$stage_home/.local/bin" &&
     ! -L "$stage_home" && ! -L "$stage_home/.local" && ! -L "$stage_home/.local/bin" ]] ||
    { echo 'BLOCKED: invalid staging home' >&2; exit 3; }
  install_bin="$stage_home/.local/bin"
  receipt="$stage_home/staged-receipt"
  [[ -f "$receipt" && ! -L "$receipt" &&
     -f "$stage_home/staged-sha256.txt" && ! -L "$stage_home/staged-sha256.txt" ]] ||
    { echo 'FAIL: missing staged receipt or hashes' >&2; exit 5; }
  expected_tree="$(git -C "$root" rev-parse HEAD^{tree})"
  grep -Fxq "STAGED_BASE=$local_head" "$receipt" &&
  grep -Fxq "STAGED_TREE=$expected_tree" "$receipt" ||
    { echo 'FAIL: staged revision/tree mismatch' >&2; exit 5; }
  (cd "$install_bin"; sha256sum -c "$stage_home/staged-sha256.txt") ||
    { echo 'FAIL: staged file hashes differ' >&2; exit 5; }
  # Confirm that staged files are the exact artifacts built from this checkout.
  for name in huntsman-dingo manifest-compare hse-node doctor dingo_ui huntsman-service; do
    target_dir="${CARGO_TARGET_DIR:-$root/target}"
    [[ "$target_dir" == /* ]] || target_dir="$root/$target_dir"
    source_file="$target_dir/release/$name"
    [[ "$name" != huntsman-service ]] || source_file="$root/scripts/huntsman-service.sh"
    [[ -f "$source_file" && -f "$install_bin/$name" ]] ||
      { echo "FAIL: missing build or staged artifact: $name" >&2; exit 5; }
    cmp -s -- "$source_file" "$install_bin/$name" ||
      { echo "FAIL: staged artifact differs from checkout build: $name" >&2; exit 5; }
  done
  remote="$local_head"
else
  install_bin="$HOME/.local/bin"
  installed="$(cat "$HOME/.local/state/huntsman-dingo/installed-github-sha")"
  [[ "$installed" =~ ^[0-9a-f]{40}$ && "$installed" == "$local_head" ]] || {
    echo "FAIL: installed revision does not match local source HEAD" >&2
    exit 5
  }
  remote="$local_head"
  if [[ "$mode" == online ]]; then
    remote="$(git ls-remote --exit-code "$repo" refs/heads/main | cut -f1)"
    [[ "$remote" == "$local_head" ]] || {
      echo "FAIL: installed revision differs from published GitHub main" >&2
      exit 5
    }
  fi
  receipt="$HOME/.local/state/huntsman-dingo/installed-receipt"
  [[ -f "$receipt" ]] || { echo 'Missing installation receipt' >&2; exit 5; }
  recorded="$(cat -- "$receipt")"
  observed="$(
    printf '%s\n' "$remote"
    cd "$install_bin"
    sha256sum huntsman-dingo manifest-compare hse-node doctor dingo_ui huntsman-service
  )" || { echo 'Could not hash installed files' >&2; exit 5; }
  [[ "$observed" == "$recorded" ]] || { echo 'Installed receipt mismatch' >&2; exit 5; }
fi
binary="$install_bin/huntsman-dingo"
for name in huntsman-dingo manifest-compare hse-node doctor dingo_ui huntsman-service; do
  [[ -f "$install_bin/$name" && -x "$install_bin/$name" ]] ||
    { echo "FAIL: missing executable $name" >&2; exit 5; }
done
# Android guide: https://developer.android.com/guide/practices/page-sizes
# This checks executable PT_LOAD headers, not runtime support or shared libraries.
check_elf() {
  local file="$1" header segments type align seen=0
  header="$(LC_ALL=C "$readelf" -h "$file")" || return 1
  [[ "$header" =~ Class:[[:blank:]]+ELF64 ]] || return 1
  [[ "$header" =~ Machine:[[:blank:]]+AArch64 ]] || return 1
  segments="$(LC_ALL=C "$readelf" -lW "$file")" || return 1
  while IFS= read -r line; do
    local -a fields=()
    read -ra fields <<< "$line"
    type="${fields[0]:-}"
    [[ "$type" == LOAD ]] || continue
    align="${fields[-1]}"
    [[ "$align" =~ ^0x[0-9a-fA-F]{1,8}$ ]] || return 1
    (( align >= 16384 && (align & (align - 1)) == 0 )) || return 1
    seen=$((seen + 1))
  done <<< "$segments"
  ((seen > 0)) || return 1
  printf 'ELF_LOAD_ALIGNMENT_PASS file=%s segments=%s minimum_bytes=16384\n' "${file##*/}" "$seen"
}
for name in huntsman-dingo manifest-compare hse-node doctor dingo_ui; do
  check_elf "$install_bin/$name" || { echo "FAIL: $name is not a verified 16 KiB-aligned AArch64 ELF" >&2; exit 6; }
done
printf 'DEVICE_PAGE_SIZE_BYTES=%s\n' "$(getconf PAGE_SIZE 2>/dev/null || printf unavailable)"
runtime_home="$HOME"
if [[ -n "$stage_home" ]]; then
  runtime_home="$stage_home"
fi
status="$(HOME="$runtime_home" "$binary" status)"
[[ "$status" == *'"status":"ready"'* ]]
port="${1:-8080}"
[[ "$port" =~ ^[0-9]{1,5}$ ]] && ((10#$port >= 1024 && 10#$port <= 65535))
port="$((10#$port))"
base="http://127.0.0.1:$port"
scratch="$(mktemp -d)"
HOME="$runtime_home" "$binary" serve "$port" >"$scratch/server.log" 2>&1 &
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
printf 'HTTP_SMOKE_PASS Android=%s arch=%s revision=%s verification_mode=%s port=%s; Chrome and sustained load not tested\n' "$(getprop ro.build.version.release)" "$(uname -m)" "$remote" "$mode" "$port"
