#!/usr/bin/env python3
"""Exercise the completion validator against isolated synthetic receipts."""
import csv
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
        self.ledger = ledger
        self.matrix = ["subsystem", "implementation_status", "verification_status",
                       "completion_percent", "evidence_sha", "blocker", "next_action"]
        self.write_csv("COMPLETION-MATRIX.csv", self.matrix,
                       ["fixture", "UNKNOWN", "NOT_TESTED", "", "", "", ""])
        self.write_csv("PARITY-MATRIX.csv",
                       ["benchmark", "capability", "implementation_status", "cli_status",
                        "api_status", "ui_status", "test_status", "parity_status", "evidence_sha",
                        "remaining_gap"], ["fixture", "fixture", "UNKNOWN", "NOT_TESTED",
                        "NOT_TESTED", "NOT_TESTED", "NOT_TESTED", "NOT_TESTED", "", ""])
        self.write_csv("INTEGRATION-REGISTER.csv",
                       ["source_repository", "source_ref", "pr_number", "feature",
                        "implementation_status", "test_status", "merged_sha", "remaining_action"],
                       ["fixture", "", "1", "fixture", "UNKNOWN", "NOT_TESTED", "", ""])
        self.inventory = ledger / "FEATURE-INVENTORY.json"
        self.inventory.write_text(json.dumps({"schema_version": 1, "baseline": "a" * 40,
            "features": [{"id": "fixture", "verification_status": "NOT_TESTED",
                          "source_files": [], "test_files": [], "evidence": []}]}))
        self.results = ledger / "BUILD-RESULTS.jsonl"

    def write_csv(self, name, header, row):
        with (self.ledger / name).open("w", encoding="utf-8", newline="") as stream:
            csv.writer(stream).writerows([header, row])

    def check(self, text, expected):
        self.results.write_text(text + "\n")
        self.validate(expected)

    def validate(self, expected):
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

    def test_malformed_evidence_reference(self):
        self.write_csv("COMPLETION-MATRIX.csv", self.matrix,
                       ["fixture", "IMPLEMENTED", "VERIFIED", "100", "not-a-hash", "", ""])
        self.row(1)

    def test_truncated_csv_row(self):
        self.write_csv("COMPLETION-MATRIX.csv", self.matrix, ["fixture", "UNKNOWN"])
        self.row(1)

    def test_missing_required_csv_columns(self):
        self.write_csv("COMPLETION-MATRIX.csv", ["id"], ["fixture"])
        self.row(1)

    def test_missing_features(self):
        self.inventory.write_text('{}')
        self.row(1)

    def test_duplicate_inventory_key(self):
        original = self.inventory.read_text()
        # Last-key-wins parsing would leave an otherwise valid inventory.
        self.inventory.write_text('{"features":[{"id":"bad","verification_status":"VERIFIED"}],'
                                  + original[1:])
        self.row(1)

    def test_nonstandard_json_constants_in_build_record(self):
        for literal in ("NaN", "Infinity", "-Infinity"):
            with self.subTest(literal=literal):
                self.check(json.dumps(BASE)[:-1] + ',"duration":' + literal + '}', 1)

    def test_nonstandard_json_constants_in_inventory(self):
        original = self.inventory.read_text()
        for literal in ("NaN", "Infinity", "-Infinity"):
            with self.subTest(literal=literal):
                self.inventory.write_text(original[:-1] + ',"metric":' + literal + '}')
                self.row(1)

    def test_constant_words_in_strings_remain_valid(self):
        self.row(0, command="synthetic NaN Infinity -Infinity")

    def test_noncanonical_status(self):
        self.row(1, status="PASS ", exit_code=1)

    def feature(self, **changes):
        data = json.loads(self.inventory.read_text())
        data["features"][0].update(changes)
        self.inventory.write_text(json.dumps(data))

    def outside_file(self):
        outside = tempfile.TemporaryDirectory()
        self.addCleanup(outside.cleanup)
        path = pathlib.Path(outside.name) / "synthetic.txt"
        path.write_text("test-only evidence")
        return path

    def test_absolute_source_reference(self):
        self.feature(source_files=[str(self.outside_file())])
        self.row(1)

    def test_parent_source_reference(self):
        outside = self.outside_file()
        self.feature(source_files=[f"../{outside.parent.name}/{outside.name}"])
        self.row(1)

    def test_symlink_source_reference(self):
        root = pathlib.Path(self.temp.name)
        (root / "outside-link").symlink_to(self.outside_file())
        self.feature(test_files=["outside-link"])
        self.row(1)

    def test_nonarray_verified_evidence(self):
        self.feature(verification_status="VERIFIED", evidence="synthetic", evidence_sha="a" * 40)
        self.row(1)

    def test_blank_verified_evidence(self):
        self.feature(verification_status="VERIFIED", evidence=["  "], evidence_sha="a" * 40)
        self.row(1)

    def test_padded_feature_id(self):
        self.feature(id=" fixture ")
        self.row(1)

    def test_nonstring_optional_evidence_sha(self):
        for value in (None, False, 0, [], {}):
            with self.subTest(value=value):
                self.feature(evidence_sha=value)
                self.row(1)

    def test_explicit_empty_optional_evidence_sha(self):
        self.feature(evidence_sha="")
        self.row(0)

    def test_completion_file_outside_checkout(self):
        self.results.write_text(json.dumps(BASE) + "\n")
        with tempfile.TemporaryDirectory() as outside:
            for source in sorted(self.ledger.iterdir()):
                with self.subTest(filename=source.name):
                    target = pathlib.Path(outside) / source.name
                    source.rename(target)
                    try:
                        source.symlink_to(target)
                        self.validate(1)
                    finally:
                        source.unlink()
                        target.rename(source)

    def test_completion_directory_outside_checkout(self):
        self.results.write_text(json.dumps(BASE) + "\n")
        with tempfile.TemporaryDirectory() as outside:
            target = pathlib.Path(outside) / "completion"
            self.ledger.rename(target)
            try:
                self.ledger.symlink_to(target, target_is_directory=True)
                self.validate(1)
            finally:
                self.ledger.unlink()
                target.rename(self.ledger)

    def test_completion_file_inside_checkout(self):
        self.results.write_text(json.dumps(BASE) + "\n")
        source = self.ledger / "PROJECT-STATUS.md"
        target = pathlib.Path(self.temp.name) / "internal-status.md"
        source.rename(target)
        source.symlink_to(target)
        self.validate(0)

    def test_valid_internal_reference(self):
        root = pathlib.Path(self.temp.name)
        (root / "fixture.txt").write_text("test-only evidence")
        self.feature(source_files=["fixture.txt"], verification_status="VERIFIED",
                     evidence=["fixture.txt"], evidence_sha="a" * 40)
        self.row(0)


if __name__ == "__main__":
    unittest.main()
