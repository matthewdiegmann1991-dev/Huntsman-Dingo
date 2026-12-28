#!/usr/bin/env python3
"""Regression tests using a disposable Git repository and real ZIP files."""
import importlib.util
import json
import pathlib
import stat
import subprocess
import sys
import tempfile
import unittest
import zipfile

SCRIPT = pathlib.Path(__file__).with_name("archive-verified-source.py")
SPEC = importlib.util.spec_from_file_location("source_archive", SCRIPT)
archive = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(archive)


class ArchiveTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = pathlib.Path(self.tmp.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        subprocess.run(["git", "-C", str(self.repo), "init", "-q"], check=True)
        (self.repo / "sample.txt").write_text("synthetic source\n")
        subprocess.run(["git", "-C", str(self.repo), "add", "sample.txt"], check=True)
        subprocess.run(["git", "-C", str(self.repo), "-c", "user.name=Fixture",
                        "-c", "user.email=fixture@example.invalid",
                        "commit", "-qm", "fixture"], check=True)
        self.commit = archive.git(self.repo, "rev-parse", "HEAD").decode().strip()
        self.path = self.root / "source.zip"
        subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                        "--ref", self.commit, "--output", str(self.path)],
                       check=True, capture_output=True)

    def rewrite_manifest(self, edit, mode=None):
        changed = self.root / "changed.zip"
        with zipfile.ZipFile(self.path) as original, zipfile.ZipFile(changed, "w") as result:
            for info in original.infolist():
                data = original.read(info.filename)
                if info.filename == "MANIFEST.json":
                    data = edit(data)
                    if mode is not None:
                        info.external_attr = mode << 16
                result.writestr(info, data)
        return changed

    def test_valid_archive(self):
        self.assertEqual(archive.verify(self.repo, self.commit, self.path), 1)

    def test_wrong_repository_label_rejected(self):
        def change(data):
            record = json.loads(data)
            record["repository"] = "unrelated/other"
            return json.dumps(record).encode()
        with self.assertRaisesRegex(ValueError, "Manifest metadata"):
            archive.verify(self.repo, self.commit, self.rewrite_manifest(change))

    def test_wrong_schema_or_scope_rejected(self):
        for field in ("schema", "scope"):
            with self.subTest(field=field):
                def change(data):
                    record = json.loads(data)
                    record[field] = "incorrect"
                    return json.dumps(record).encode()
                with self.assertRaisesRegex(ValueError, "Manifest metadata"):
                    archive.verify(self.repo, self.commit, self.rewrite_manifest(change))

    def test_duplicate_json_key_rejected(self):
        with self.assertRaisesRegex(ValueError, "Duplicate JSON key"):
            archive.verify(self.repo, self.commit,
                           self.rewrite_manifest(lambda x: b'{"commit":"wrong",' + x[1:]))

    def test_manifest_not_a_regular_file_rejected(self):
        with self.assertRaisesRegex(ValueError, "Manifest file mode"):
            archive.verify(self.repo, self.commit, self.rewrite_manifest(
                lambda x: x, stat.S_IFLNK | 0o777))

    def test_verify_existing_archive_cli(self):
        result = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                                 "--ref", self.commit, "--verify", str(self.path)],
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("VERIFICATION=PASS", result.stdout)


if __name__ == "__main__":
    unittest.main()
