#!/usr/bin/env python3
"""Exercise the completion validator against isolated synthetic receipts."""
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

VALIDATOR = pathlib.Path(__file__).with_name("validate-completion.py")
BASE = {"git_sha": "a" * 40, "command": "cargo test", "exit_code": 0,
        "status": "PASS"}


class CompletionReceiptTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        root = pathlib.Path(self.temp.name)
        scripts = root / "scripts"
        scripts.mkdir()
        self.validator = scripts / VALIDATOR.name
        shutil.copyfile(VALIDATOR, self.validator)
        ledger = root / "docs" / "completion"
        ledger.mkdir(parents=True)
        for name in ("PROJECT-STATUS.md", "NEXT-ACTION.md", "MILESTONES.md",
                     "RELEASE-ACCEPTANCE.md", "CHANGELOG.md"):
            (ledger / name).touch()
        for name in ("COMPLETION-MATRIX.csv", "PARITY-MATRIX.csv",
                     "INTEGRATION-REGISTER.csv"):
            (ledger / name).write_text("id\n")
        (ledger / "FEATURE-INVENTORY.json").write_text('{"features":[]}')
        self.results = ledger / "BUILD-RESULTS.jsonl"

    def check(self, text, expected):
        self.results.write_text(text + "\n")
        result = subprocess.run([sys.executable, "-B", str(self.validator)],
                                capture_output=True, text=True, check=False)
        self.assertEqual(result.returncode, expected, result.stdout + result.stderr)
        self.assertEqual("PASS: completion tracking structure" in result.stdout,
                         expected == 0)

    def row(self, expected, **changes):
        self.check(json.dumps(dict(BASE, **changes)), expected)

    def test_valid_and_reported(self):
        self.row(0)
        self.row(0, status="PASS_REPORTED")

    def test_equivalent_serialisations(self):
        self.check(json.dumps(BASE, sort_keys=True, separators=(",", ":")), 0)
        self.check("  " + json.dumps(BASE) + "  ", 0)

    def test_nonzero_pass(self):
        for status in ("PASS", "PASS_REPORTED"):
            with self.subTest(status=status):
                self.row(1, status=status, exit_code=101)

    def test_boolean_or_string_exit(self):
        for code in (False, "0"):
            with self.subTest(code=code):
                self.row(1, exit_code=code)

    def test_missing_result(self):
        self.row(1, exit_code=None)
        self.row(0, status="NOT_TESTED", exit_code=None)

    def test_invalid_revision(self):
        self.row(1, git_sha="not-a-commit")

    def test_blank_command(self):
        self.row(1, command=" ")

    def test_duplicate_keys(self):
        self.check(json.dumps(BASE)[:-1] + ',"exit_code":0}', 1)

    def test_failed_result_remains_recordable(self):
        self.row(0, status="FAIL", exit_code=101)


if __name__ == "__main__":
    unittest.main()
