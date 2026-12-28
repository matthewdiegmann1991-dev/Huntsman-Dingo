#!/data/data/com.termux/files/usr/bin/bash
set -euo pipefail
umask 077
repo='https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git'
command -v getprop >/dev/null
command -v sha256sum >/dev/null
[[ "$(uname -m)" == aarch64 && "$EUID" != 0 ]]
[[ "${PREFIX:-}" == /data/data/com.termux/files/usr ]]
[[ -n "$(getprop ro.build.version.release)" ]]
for x in awk curl grep mktemp sed; do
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
mode="${HUNTSMAN_VERIFY_MODE:-online}"
resolve_expected_revision() {
  local mode="$1" revision
  case "$mode" in
    online)
      revision="$(git ls-remote --exit-code "$repo" refs/heads/main | cut -f1)" || return 1
      ;;
    offline)
      revision="${HUNTSMAN_EXPECTED_SHA:-}"
      ;;
    *) return 1 ;;
  esac
  [[ "$revision" =~ ^[0-9a-f]{40}$ ]] || return 1
  printf '%s\n' "$revision"
}
remote="$(resolve_expected_revision "$mode")" || {
  echo 'BLOCKED: online main resolution failed or offline mode needs an exact HUNTSMAN_EXPECTED_SHA' >&2
  exit 4
}
binary="$HOME/.local/bin/huntsman-dingo"
service="$HOME/.local/bin/huntsman-service"
receipt="$HOME/.local/state/huntsman-dingo/installed-receipt"
[[ -x "$binary" && -x "$service" ]] || { echo 'Missing installed core binary or service manager' >&2; exit 5; }
[[ -f "$receipt" ]] || { echo 'Missing installation receipt' >&2; exit 5; }
recorded="$(cat -- "$receipt")"
verify_install_binding() {
  local origin actual status installed receipt_now observed name
  origin="$(git -C "$root" remote get-url origin)" || return 1
  actual="$(git -C "$root" rev-parse --verify HEAD)" || return 1
  status="$(git -C "$root" status --porcelain --untracked-files=all)" || return 1
  case "$origin" in
    "$repo"|"${repo%.git}"|git@github.com:matthewdiegmann1991-dev/Huntsman-Dingo.git) ;;
    *) return 1 ;;
  esac
  [[ "$actual" == "$remote" && -z "$status" ]] || return 1
  [[ ! -L "$receipt" && ! -L "$HOME/.local/state/huntsman-dingo/installed-github-sha" ]] || return 1
  installed="$(cat -- "$HOME/.local/state/huntsman-dingo/installed-github-sha")" || return 1
  receipt_now="$(cat -- "$receipt")" || return 1
  [[ "$installed" == "$remote" && "$receipt_now" == "$recorded" ]] || return 1
  for name in huntsman-dingo manifest-compare hse-node doctor dingo_ui huntsman-service; do
    [[ -f "$HOME/.local/bin/$name" && -x "$HOME/.local/bin/$name" && ! -L "$HOME/.local/bin/$name" ]] || return 1
  done
  observed="$(
    cd -- "$HOME/.local/bin" || exit 1
    printf '%s\n' "$remote"
    sha256sum huntsman-dingo manifest-compare hse-node doctor dingo_ui huntsman-service
  )" || return 1
  [[ "$observed" == "$recorded" ]]
}

verify_install_binding || { echo 'FAIL: source or installed files do not match the initial revision receipt' >&2; exit 5; }
source "$root/scripts/lib/check-elf.sh"
for name in huntsman-dingo manifest-compare hse-node doctor dingo_ui; do
  check_elf "$HOME/.local/bin/$name" || { echo "FAIL: $name is not a verified 16 KiB-aligned AArch64 ELF" >&2; exit 6; }
done
printf 'DEVICE_PAGE_SIZE_BYTES=%s\n' "$(getconf PAGE_SIZE 2>/dev/null || printf unavailable)"
port="${1:-8080}"
bash "$root/scripts/lib/smoke-dashboard.sh" "$port"
verify_install_binding || { echo 'FAIL: source or installed files changed during smoke' >&2; exit 5; }
if [[ "$mode" == online ]]; then
  [[ "$(resolve_expected_revision online)" == "$remote" ]] || {
    echo 'BLOCKED: canonical main changed or could not be rechecked during smoke' >&2
    exit 4
  }
  printf 'SOURCE_AND_INSTALLED_BINDING_PASS github=%s\n' "$remote"
  printf 'HTTP_SMOKE_PASS Android=%s arch=%s github=%s port=%s; Chrome interaction and sustained load not tested\n' "$(getprop ro.build.version.release)" "$(uname -m)" "$remote" "$port"
else
  printf 'LOCAL_SOURCE_AND_INSTALLED_BINDING_PASS revision=%s github_current=UNKNOWN\n' "$remote"
  printf 'HTTP_SMOKE_PASS Android=%s arch=%s revision=%s verification_mode=offline github_current=UNKNOWN port=%s; Chrome interaction and sustained load not tested\n' "$(getprop ro.build.version.release)" "$(uname -m)" "$remote" "$port"
fi
