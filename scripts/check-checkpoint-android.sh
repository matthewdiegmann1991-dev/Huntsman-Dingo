#!/usr/bin/env bash
# Cross-link the exact standalone checkpoint engine; never execute Android binaries here.
set -euo pipefail
umask 077

if [[ $# -ne 1 ]]; then
  printf 'usage: %s NDK_BIN_DIRECTORY\n' "$0" >&2
  exit 64
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
NDK_BIN="$(cd "$1" && pwd -P)"
cd "$ROOT"

SOURCE=scripts/knowledge-checkpoint.rs
READELF="$NDK_BIN/llvm-readelf"
WORK="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/checkpoint-android-cross.XXXXXXXX")"
trap 'rm -rf -- "$WORK"' EXIT
mkdir "$WORK/bin" "$WORK/evidence"

test -x "$READELF"
rustc -vV
sha256sum "$SOURCE"

build() {
  local api="$1" kind="$2" output="$3"
  local linker="$NDK_BIN/aarch64-linux-android${api}-clang"
  local -a args=(--edition=2021 --target aarch64-linux-android
    -C "linker=$linker" -C link-arg=-Wl,-z,max-page-size=16384)
  test -x "$linker"
  if [[ "$kind" == tests ]]; then
    args+=(--test)
  else
    args+=(-C opt-level=2)
  fi

  rustc "${args[@]}" "$SOURCE" -o "$WORK/bin/$output"
  "$READELF" --dyn-syms --wide "$WORK/bin/$output" > "$WORK/evidence/$output.symbols"
  "$READELF" -lW "$WORK/bin/$output" > "$WORK/evidence/$output.program-headers"
  "$READELF" -dW "$WORK/bin/$output" > "$WORK/evidence/$output.dynamic"
  grep -Eq 'UND[[:space:]]+renameat2(@[^[:space:]]+)?([[:space:]]|$)' "$WORK/evidence/$output.symbols"
  grep -Fq 'Requesting program interpreter: /system/bin/linker64' "$WORK/evidence/$output.program-headers"
  grep -Eq 'Shared library: \[libc\.so\]' "$WORK/evidence/$output.dynamic"
  printf 'CHECKPOINT_ANDROID_LINK=PASS api=%s kind=%s binary=%s renameat2_import=PASS interpreter=PASS\n' "$api" "$kind" "$output"
  sha256sum "$WORK/bin/$output"
}

# API 30 is the minimum supported Bionic version for renameat2.
# API 35 matches the current target device. Link the test harness as well.
build 30 release checkpoint-api30
build 35 release checkpoint-api35
build 35 tests checkpoint-tests-api35

python3 scripts/check-android-elf.py "$WORK/bin" --readelf "$READELF"
printf 'CHECKPOINT_ANDROID_CROSSLINK=PASS binaries=3 physical_execution=UNKNOWN\n'
