#!/usr/bin/env python3
"""Regression tests using a disposable Git repository and real ZIP files."""
import importlib.util
import json
import pathlib
import re
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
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
        (self.repo / "second.txt").write_text("independent fixture\n")
        subprocess.run(["git", "-C", str(self.repo), "add", "sample.txt",
                        "second.txt"], check=True)
        subprocess.run(["git", "-C", str(self.repo), "-c", "user.name=Fixture",
                        "-c", "user.email=fixture@example.invalid",
                        "commit", "-qm", "fixture"], check=True)
        self.commit = archive.git(self.repo, "rev-parse", "HEAD").decode().strip()
        self.path = self.root / "source.zip"
        subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                        "--ref", self.commit, "--output", str(self.path)],
                       check=True, capture_output=True)

    def rewrite_member(self, member, edit, mode=None):
        changed = self.root / "changed.zip"
        with zipfile.ZipFile(self.path) as original, zipfile.ZipFile(changed, "w") as result:
            for info in original.infolist():
                data = original.read(info.filename)
                if info.filename == member:
                    data = edit(data)
                    if mode is not None:
                        info.external_attr = mode << 16
                result.writestr(info, data)
        return changed

    def rewrite_manifest(self, edit, mode=None):
        return self.rewrite_member("MANIFEST.json", edit, mode)

    def test_valid_archive(self):
        self.assertEqual(archive.verify(self.repo, self.commit, self.path), 2)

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

    def test_wrong_entry_size_rejected_before_payload_read(self):
        changed = self.rewrite_member("source/sample.txt", lambda data: data * 4096)
        with mock.patch.object(zipfile.ZipFile, "open",
                               side_effect=AssertionError("untrusted payload opened")):
            with self.assertRaisesRegex(ValueError, "Archive entry size mismatch"):
                archive.verify(self.repo, self.commit, changed)

    def test_oversized_manifest_rejected_before_payload_read(self):
        changed = self.rewrite_manifest(lambda data: data + b" " * (128 * 1024))
        with mock.patch.object(zipfile.ZipFile, "open",
                               side_effect=AssertionError("untrusted payload opened")):
            with self.assertRaisesRegex(ValueError, "Manifest size exceeds bound"):
                archive.verify(self.repo, self.commit, changed)

    def test_crc_still_checked(self):
        changed = self.root / "crc.zip"
        with zipfile.ZipFile(self.path) as original, zipfile.ZipFile(changed, "w") as result:
            for info in original.infolist():
                data = original.read(info.filename)
                info.compress_type = zipfile.ZIP_STORED
                result.writestr(info, data)
        payload = changed.read_bytes()
        self.assertIn(b"synthetic source\n", payload)
        changed.write_bytes(payload.replace(b"synthetic source\n", b"corrupted source\n", 1))
        with self.assertRaisesRegex(ValueError, "ZIP CRC verification failed"):
            archive.verify(self.repo, self.commit, changed)

    def test_metamorphic_equivalent_representations(self):
        # Transport details may vary without changing pinned Git contents.
        for reverse, stored, reformat in (
            (True, False, False),
            (False, True, False),
            (False, False, True),
            (True, True, True),
        ):
            with self.subTest(reverse=reverse, stored=stored, reformat=reformat):
                changed = self.root / "equivalent.zip"
                with (zipfile.ZipFile(self.path) as original,
                      zipfile.ZipFile(changed, "w") as result):
                    infos = original.infolist()
                    for info in reversed(infos) if reverse else infos:
                        data = original.read(info)
                        if stored:
                            info.compress_type = zipfile.ZIP_STORED
                        if reformat and info.filename == "MANIFEST.json":
                            record = json.loads(data)
                            record["files"].reverse()
                            data = json.dumps(record, sort_keys=True,
                                              separators=(",", ":")).encode()
                        result.writestr(info, data)
                self.assertEqual(archive.verify(self.repo, self.commit, changed), 2)

    def test_metamorphic_same_size_content_change_rejected(self):
        changed = self.rewrite_member("source/sample.txt",
                                      lambda data: bytes([data[0] ^ 1]) + data[1:])
        with self.assertRaisesRegex(ValueError, "Archive entry mismatch"):
            archive.verify(self.repo, self.commit, changed)

    def test_metamorphic_file_mode_change_rejected(self):
        changed = self.rewrite_member("source/sample.txt", lambda data: data,
                                      stat.S_IFREG | 0o755)
        with self.assertRaisesRegex(ValueError, "Archive entry mode mismatch"):
            archive.verify(self.repo, self.commit, changed)

    def test_metamorphic_missing_member_rejected(self):
        changed = self.root / "missing.zip"
        with (zipfile.ZipFile(self.path) as original,
              zipfile.ZipFile(changed, "w") as result):
            for info in original.infolist():
                if info.filename != "source/sample.txt":
                    result.writestr(info, original.read(info))
        with self.assertRaisesRegex(ValueError, "Archive membership mismatch"):
            archive.verify(self.repo, self.commit, changed)

    def test_verify_existing_archive_cli(self):
        result = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                                 "--ref", self.commit, "--verify", str(self.path)],
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("VERIFICATION=PASS", result.stdout)


class WorkflowActionPinTests(unittest.TestCase):
    @staticmethod
    def unpinned_actions(source):
        invalid = []
        for line in source.splitlines():
            match = re.match(r"^\s*(?:-\s*)?uses:\s*(\S+)", line)
            if not match:
                continue
            action = match.group(1).strip("'\"")
            # Match the action reference itself, not an unrelated SHA in a comment.
            if action.startswith("./"):
                continue  # Local actions are versioned by the checked-out commit.
            if not re.fullmatch(r"[^@\s]+@[0-9a-f]{40}", action):
                invalid.append(line.strip())
        return invalid

    def test_all_workflow_actions_are_commit_pinned(self):
        workflows = SCRIPT.parent.parent / ".github" / "workflows"
        self.assertTrue(workflows.is_dir())
        for workflow in sorted(path for path in workflows.iterdir() if path.suffix in {".yml", ".yaml"}):
            with self.subTest(workflow=workflow.name):
                self.assertEqual(
                    self.unpinned_actions(workflow.read_text(encoding="utf-8")),
                    [],
                )

    def test_rejects_comment_sha_spoof_and_suffix(self):
        sha = "d23441a48e516b6c34aea4fa41551a30e30af803"
        for line in (
            f"- uses: actions/checkout@v4 # @{sha}",
            f"- uses: actions/checkout@{sha}extra",
            "- uses: actions/checkout@main",
        ):
            with self.subTest(line=line):
                self.assertEqual(self.unpinned_actions(line), [line])

    def test_allows_local_action_and_quoted_pinned_reference(self):
        sha = "d23441a48e516b6c34aea4fa41551a30e30af803"
        self.assertEqual(
            self.unpinned_actions(
                f"- uses: 'actions/checkout@{sha}'\\n- uses: ./local-action"
            ),
            [],
        )

    def test_rejects_mutable_action_tag(self):
        self.assertEqual(
            self.unpinned_actions("      - uses: actions/checkout@v4"),
            ["- uses: actions/checkout@v4"],
        )
        self.assertEqual(
            self.unpinned_actions(
                "      - uses: actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803 # v6"
            ),
            [],
        )


if __name__ == "__main__":
    unittest.main()
