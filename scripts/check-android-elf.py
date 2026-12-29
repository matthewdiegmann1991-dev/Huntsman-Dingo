#!/usr/bin/env python3
"""Verify Android AArch64 release executables have 16 KiB-compatible PT_LOAD alignment."""
from __future__ import annotations

import argparse
import os
from pathlib import Path
import re
import subprocess
import sys

MIN_ALIGNMENT = 16 * 1024


def output(readelf: str, option: str, path: Path) -> str:
    result = subprocess.run(
        [readelf, option, str(path)],
        check=False,
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        raise RuntimeError(
            f"{readelf} {option} failed for {path.name}: {result.stderr.strip()}"
        )
    return result.stdout


def verify(readelf: str, path: Path) -> int:
    header = output(readelf, "-h", path)
    if not re.search(r"^\s*Class:\s+ELF64\s*$", header, re.MULTILINE):
        raise RuntimeError(f"{path.name}: expected ELF64")
    if not re.search(r"^\s*Machine:\s+AArch64\s*$", header, re.MULTILINE):
        raise RuntimeError(f"{path.name}: expected AArch64")

    program_headers = output(readelf, "-lW", path)
    file_length = path.stat().st_size
    loads = 0
    for line in program_headers.splitlines():
        fields = line.split()
        if not fields or fields[0] != "LOAD":
            continue
        if len(fields) < 8:
            raise RuntimeError(f"{path.name}: malformed PT_LOAD row: {line}")
        try:
            offset = int(fields[1], 16)
            virtual_address = int(fields[2], 16)
            file_size = int(fields[4], 16)
            memory_size = int(fields[5], 16)
            alignment = int(fields[-1], 16)
        except ValueError as error:
            raise RuntimeError(f"{path.name}: invalid PT_LOAD number: {line}") from error
        # ELF gABI: nonempty file-backed bytes must exist, and the
        # memory image may be larger (zero-filled), never smaller.
        if not 0 <= file_size <= memory_size:
            raise RuntimeError(f"{path.name}: PT_LOAD file size exceeds memory size")
        if offset < 0 or virtual_address < 0:
            raise RuntimeError(f"{path.name}: invalid PT_LOAD offset/vaddr")
        if file_size and offset + file_size > file_length:
            raise RuntimeError(f"{path.name}: PT_LOAD file extent exceeds file length")
        if alignment < MIN_ALIGNMENT or alignment & (alignment - 1):
            raise RuntimeError(
                f"{path.name}: PT_LOAD alignment {alignment} is not a power of two >= 16384"
            )
        if offset % alignment != virtual_address % alignment:
            raise RuntimeError(
                f"{path.name}: PT_LOAD offset/vaddr are incongruent modulo {alignment}"
            )
        loads += 1
    if loads == 0:
        raise RuntimeError(f"{path.name}: no PT_LOAD segments found")

    # The Android CI feature statically bundles SQLite. Reject an accidental
    # runtime dependency on a non-NDK system SQLite shared object.
    if path.name == "huntsman-dingo":
        dynamic = output(readelf, "-d", path)
        if "libsqlite3.so" in dynamic:
            raise RuntimeError("huntsman-dingo unexpectedly depends on libsqlite3.so")
    print(f"ELF_16K_PASS file={path.name} load_segments={loads}")
    return loads


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("--readelf", default="llvm-readelf")
    args = parser.parse_args()
    if not args.directory.is_dir():
        parser.error(f"not a directory: {args.directory}")
    candidates = sorted(
        path
        for path in args.directory.iterdir()
        if path.is_file() and not path.is_symlink() and os.access(path, os.X_OK)
    )
    if not candidates:
        print("FAIL: no release executables found", file=sys.stderr)
        return 1
    total = 0
    for path in candidates:
        total += verify(args.readelf, path)
    print(f"ANDROID_ELF_CROSSCHECK_PASS executables={len(candidates)} load_segments={total}")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, RuntimeError) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
