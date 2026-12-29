#!/usr/bin/env python3
"""Real readelf tests using synthetic ELF headers, never executing a binary."""
import pathlib
import struct
import subprocess
import sys
import tempfile
import unittest

VERIFIER = pathlib.Path(__file__).with_name("check-android-elf.py")


class ElfBoundsTests(unittest.TestCase):
    def check_fixture(self, expected, *, offset=0, vaddr=0,
                      filesz=512, memsz=512, length=512, alignment=16384):
        with tempfile.TemporaryDirectory() as directory:
            path = pathlib.Path(directory) / "fixture"
            ident = b"\x7fELF" + bytes([2, 1, 1, 0]) + b"\0" * 8
            header = struct.pack("<16sHHIQQQIHHHHHH", ident, 3, 183, 1,
                                 0, 64, 0, 0, 64, 56, 1, 64, 0, 0)
            load = struct.pack("<IIQQQQQQ", 1, 5, offset, vaddr, vaddr,
                               filesz, memsz, alignment)
            path.write_bytes((header + load).ljust(length, b"\0"))
            path.chmod(0o755)
            result = subprocess.run(
                [sys.executable, str(VERIFIER), directory, "--readelf", "readelf"],
                capture_output=True, text=True, check=False)
            self.assertEqual(result.returncode, expected,
                             result.stdout + result.stderr)
            self.assertEqual("ANDROID_ELF_CROSSCHECK_PASS" in result.stdout,
                             expected == 0)

    def test_valid_segment(self):
        self.check_fixture(0)

    def test_truncated_file(self):
        self.check_fixture(1, length=256)

    def test_segment_larger_than_memory(self):
        self.check_fixture(1, memsz=128)

    def test_append_padding_preserves_result(self):
        self.check_fixture(0, length=1024)

    def test_aligned_relocation_preserves_result(self):
        self.check_fixture(0, offset=16384, vaddr=32768, length=16896)

    def test_relocated_segment_past_end(self):
        self.check_fixture(1, offset=16384, vaddr=32768, length=16384)

    def test_zero_file_size_has_no_file_extent(self):
        self.check_fixture(0, offset=16384, vaddr=32768, filesz=0,
                           memsz=512, length=512)

    def test_alignment_still_enforced(self):
        self.check_fixture(1, alignment=4096)


if __name__ == "__main__":
    unittest.main()
