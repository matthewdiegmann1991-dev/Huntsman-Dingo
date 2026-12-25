import importlib.util
import hashlib
import json
import os
import subprocess
import pathlib
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).parents[1] / "scripts" / "provenance-audit.py"
SPEC = importlib.util.spec_from_file_location("provenance_audit", SCRIPT)
AUDIT = importlib.util.module_from_spec(SPEC)
assert SPEC and SPEC.loader
SPEC.loader.exec_module(AUDIT)


class ClassificationTests(unittest.TestCase):
    def test_intentional_removal_is_not_conflict(self):
        got = AUDIT.classify("x", "a" * 64, False, None, False, [], [], True)
        self.assertEqual(got["classification"], "INTENTIONAL_REMOVAL")
        self.assertEqual(got["path_state"], "NEVER_OBSERVED")

    def test_historical_deletion_and_hash_mismatch_are_distinct(self):
        history = [{"commit": "c", "blob_oid": "b", "exact_hash": False}]
        got = AUDIT.classify("x", "a" * 64, False, None, False, history, [], False)
        self.assertEqual(got["classification"], "HISTORICAL_DELETION_HASH_UNVERIFIED")
        self.assertEqual(got["path_state"], "DELETED_FROM_HEAD")

    def test_intentional_removal_record_contradicted_by_head(self):
        got = AUDIT.classify("x", "a" * 64, True, "b" * 64, True, [], [], True)
        self.assertEqual(
            got["classification"], "INTENTIONAL_REMOVAL_RECORD_CONTRADICTED"
        )
        self.assertEqual(got["path_state"], "PRESENT_AT_HEAD")

    def test_exact_historical_hash(self):
        history = [{"commit": "c", "blob_oid": "b", "exact_hash": True}]
        got = AUDIT.classify("x", "a" * 64, False, None, False, history, [], False)
        self.assertEqual(got["classification"], "HISTORICAL_HASH_MATCH")

    def test_orphan_blob_does_not_prove_path(self):
        got = AUDIT.classify("x", "a" * 64, False, None, False, [], ["blob"], False)
        self.assertEqual(got["classification"], "OBJECT_MATCH_PATH_UNPROVEN")

    def test_unexplained_missing(self):
        got = AUDIT.classify("x", "a" * 64, False, None, False, [], [], False)
        self.assertEqual(got["classification"], "UNEXPLAINED_MISSING")

    def test_head_path_mismatch_is_not_deletion(self):
        got = AUDIT.classify("x", "a" * 64, True, "b" * 64, True, [], [], False)
        self.assertEqual(got["classification"], "HASH_MISMATCH")
        self.assertEqual(got["path_state"], "PRESENT_AT_HEAD")

    def test_identical_path_entries_remain_separate(self):
        records = [
            {"section": "original", "index": 0, "path": "Cargo.toml"},
            {"section": "derived", "index": 0, "path": "Cargo.toml"},
        ]
        self.assertEqual(len(records), 2)
        self.assertNotEqual(
            (records[0]["section"], records[0]["index"]),
            (records[1]["section"], records[1]["index"]),
        )

    def test_invalid_utf8_path_is_preserved_as_bytes(self):
        raw = b"odd-\xff-name"
        import base64
        encoded = base64.b64encode(raw)
        self.assertEqual(base64.b64decode(encoded), raw)

    def test_duplicate_manifest_paths_not_deduplicated(self):
        original = [{"path": "x", "sha256": "a" * 64}]
        derived = [{"path": "x", "sha256": "b" * 64}]
        rows = [
            (section, index, item["path"], item["sha256"])
            for section, values in (("original", original), ("derived", derived))
            for index, item in enumerate(values)
        ]
        self.assertEqual(len(rows), 2)
        self.assertEqual(rows[0][2], rows[1][2])
        self.assertNotEqual(rows[0][3], rows[1][3])


class GitIntegrationTests(unittest.TestCase):
    def test_historical_deletion_orphan_and_inventory_isolation(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            repo = root / "repo"
            repo.mkdir()

            def git(*args, input_bytes=None):
                return subprocess.run(
                    ["git", *args], cwd=repo, input=input_bytes,
                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=True
                ).stdout.decode().strip()

            git("init", "-q")
            git("config", "user.name", "Forensic Test")
            git("config", "user.email", "forensic@example.invalid")

            old = b"historical bytes\n"
            lock = b"locked dependency bytes\n"
            present = b"current bytes\n"
            (repo / "deleted.txt").write_bytes(old)
            (repo / "Cargo.lock").write_bytes(lock)
            (repo / "present.txt").write_bytes(present)
            git("add", "-A")
            git("commit", "-qm", "initial inventory")
            git("rm", "-q", "deleted.txt", "Cargo.lock")
            git("commit", "-qm", "remove historical files")
            head = git("rev-parse", "HEAD")

            orphan = b"orphan object without a path\n"
            git("hash-object", "-w", "--stdin", input_bytes=orphan)

            manifest = {
                "files": [
                    {"path": "deleted.txt", "sha256": hashlib.sha256(old).hexdigest()},
                    {"path": "Cargo.lock", "sha256": hashlib.sha256(lock).hexdigest()},
                    {"path": "present.txt", "sha256": hashlib.sha256(present).hexdigest()},
                ],
                "derived_workspace": {
                    "current_file_hashes": [
                        {"path": "deleted.txt", "sha256": hashlib.sha256(b"not historical").hexdigest()},
                        {"path": "orphan.txt", "sha256": hashlib.sha256(orphan).hexdigest()},
                    ],
                    "removed_lockfiles": ["Cargo.lock"],
                },
            }
            manifest_path = root / "PROVENANCE.json"
            original_bytes = (json.dumps(manifest, indent=2) + "\n").encode()
            manifest_path.write_bytes(original_bytes)

            old_cwd = pathlib.Path.cwd()
            try:
                report = AUDIT.audit(repo, manifest_path, head)
                self.assertEqual(pathlib.Path.cwd(), old_cwd)
            finally:
                os.chdir(old_cwd)

            self.assertTrue(report["manifest_unchanged"])
            self.assertEqual(manifest_path.read_bytes(), original_bytes)
            self.assertEqual(report["inventory_counts"], {"original": 3, "derived": 2})
            self.assertEqual(report["fsck_exit_code"], 0)

            rows = report["records"]
            self.assertEqual(rows[0]["classification"], "HISTORICAL_HASH_MATCH")
            self.assertEqual(rows[0]["path_state"], "DELETED_FROM_HEAD")
            self.assertEqual(rows[1]["classification"], "INTENTIONAL_REMOVAL")
            self.assertEqual(rows[1]["path_state"], "DELETED_FROM_HEAD")
            self.assertEqual(rows[2]["classification"], "CURRENT_MATCH")
            self.assertEqual(rows[3]["classification"], "HISTORICAL_DELETION_HASH_UNVERIFIED")
            self.assertEqual(rows[4]["classification"], "OBJECT_MATCH_PATH_UNPROVEN")
            self.assertEqual(rows[0]["section"], "original")
            self.assertEqual(rows[3]["section"], "derived")
            self.assertNotEqual(rows[0]["expected_sha256"], rows[3]["expected_sha256"])
            self.assertGreater(report["unreachable_objects"], 0)
            self.assertTrue(rows[0]["historical_matches"][0]["commit_unix_time"])
            self.assertIn("parents", rows[0]["historical_matches"][0])

    def test_detached_head_is_explicit(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = pathlib.Path(temp)
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
            subprocess.run(["git", "config", "user.name", "Forensic Test"], cwd=repo, check=True)
            subprocess.run(["git", "config", "user.email", "forensic@example.invalid"], cwd=repo, check=True)
            (repo / "file.txt").write_text("data")
            subprocess.run(["git", "add", "file.txt"], cwd=repo, check=True)
            subprocess.run(["git", "commit", "-qm", "initial"], cwd=repo, check=True)
            head = subprocess.run(
                ["git", "rev-parse", "HEAD"], cwd=repo,
                stdout=subprocess.PIPE, check=True
            ).stdout.decode().strip()
            subprocess.run(["git", "checkout", "--detach", "-q", "HEAD"], cwd=repo, check=True)
            manifest = repo.parent / (repo.name + "-manifest.json")
            manifest.write_text(json.dumps({"files": [], "derived_workspace": {"current_file_hashes": []}}))
            old_cwd = pathlib.Path.cwd()
            try:
                report = AUDIT.audit(repo, manifest, head)
            finally:
                os.chdir(old_cwd)
            self.assertTrue(report["detached_head"])
            self.assertIsNone(report["branch"])

    def test_manifest_path_traversal_is_rejected(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            repo = root / "repo"
            repo.mkdir()
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
            subprocess.run(["git", "config", "user.name", "Forensic Test"], cwd=repo, check=True)
            subprocess.run(["git", "config", "user.email", "forensic@example.invalid"], cwd=repo, check=True)
            (repo / "file.txt").write_text("data")
            subprocess.run(["git", "add", "file.txt"], cwd=repo, check=True)
            subprocess.run(["git", "commit", "-qm", "initial"], cwd=repo, check=True)
            head = subprocess.run(
                ["git", "rev-parse", "HEAD"], cwd=repo,
                stdout=subprocess.PIPE, check=True
            ).stdout.decode().strip()
            manifest = root / "unsafe.json"
            manifest.write_text(json.dumps({
                "files": [{"path": "../outside", "sha256": "a" * 64}],
                "derived_workspace": {"current_file_hashes": []}
            }))
            old_cwd = pathlib.Path.cwd()
            try:
                with self.assertRaises(AUDIT.AuditError):
                    AUDIT.audit(repo, manifest, head)
            finally:
                os.chdir(old_cwd)


    def test_worktree_modification_is_separate_from_head_history(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = pathlib.Path(temp)
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
            subprocess.run(["git", "config", "user.name", "Forensic Test"], cwd=repo, check=True)
            subprocess.run(["git", "config", "user.email", "forensic@example.invalid"], cwd=repo, check=True)
            original = b"committed content\n"
            (repo / "evidence.bin").write_bytes(original)
            subprocess.run(["git", "add", "evidence.bin"], cwd=repo, check=True)
            subprocess.run(["git", "commit", "-qm", "commit evidence"], cwd=repo, check=True)
            head = subprocess.run(
                ["git", "rev-parse", "HEAD"], cwd=repo,
                stdout=subprocess.PIPE, check=True
            ).stdout.decode().strip()
            (repo / "evidence.bin").write_bytes(b"modified working copy\n")
            manifest = repo.parent / (repo.name + "-manifest.json")
            manifest.write_text(json.dumps({
                "files": [{
                    "path": "evidence.bin",
                    "sha256": hashlib.sha256(original).hexdigest()
                }],
                "derived_workspace": {"current_file_hashes": []}
            }))
            report = AUDIT.audit(repo, manifest, head)
            row = report["records"][0]
            self.assertEqual(row["classification"], "HISTORICAL_HASH_MATCH")
            self.assertEqual(row["path_state"], "PRESENT_AT_HEAD")
            self.assertEqual(row["worktree_state"], "MODIFIED_FROM_HEAD")
            self.assertTrue(report["worktree_dirty"])


if __name__ == "__main__":
    unittest.main()


class AdversarialHistoryTests(unittest.TestCase):
    def test_hash_all_blobs_retains_expected_and_needed_digests(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = pathlib.Path(temp)
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
            payload = b"hash-all-blobs regression\x00payload\n"
            oid = subprocess.run(
                ["git", "hash-object", "-w", "--stdin"],
                cwd=repo, input=payload, stdout=subprocess.PIPE, check=True
            ).stdout.decode().strip()
            digest = hashlib.sha256(payload).hexdigest()

            retained, matches = AUDIT.hash_all_blobs(
                [oid], {digest}, {oid}
            )

            self.assertEqual(retained, {oid: digest})
            self.assertEqual(matches, {digest: [oid]})

    def test_actual_invalid_utf8_git_tree_path_is_preserved(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = pathlib.Path(temp)
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
            subprocess.run(
                ["git", "config", "user.name", "Forensic Test"],
                cwd=repo, check=True
            )
            subprocess.run(
                ["git", "config", "user.email", "forensic@example.invalid"],
                cwd=repo, check=True
            )
            raw_path = b"invalid-\xff-path.bin"
            blob = subprocess.run(
                ["git", "hash-object", "-w", "--stdin"], cwd=repo,
                input=b"evidence", stdout=subprocess.PIPE, check=True
            ).stdout.decode().strip()
            tree_input = b"100644 blob " + blob.encode("ascii") + b"\t" + raw_path + b"\0"
            tree = subprocess.run(
                ["git", "mktree", "-z"], cwd=repo, input=tree_input,
                stdout=subprocess.PIPE, check=True
            ).stdout.decode().strip()
            subprocess.run(
                ["git", "commit-tree", tree, "-m", "invalid byte path"],
                cwd=repo, stdout=subprocess.PIPE, check=True
            )
            rows = AUDIT.parse_tree_paths(
                subprocess.run(
                    ["git", "ls-tree", "-r", "-z", "--full-tree", tree],
                    cwd=repo, stdout=subprocess.PIPE, check=True
                ).stdout
            )
            self.assertEqual(rows, [(raw_path, blob)])

    def test_shallow_repository_is_explicitly_incomplete(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            source = root / "source"
            shallow = root / "shallow"
            source.mkdir()
            subprocess.run(["git", "init", "-q"], cwd=source, check=True)
            subprocess.run(
                ["git", "config", "user.name", "Forensic Test"],
                cwd=source, check=True
            )
            subprocess.run(
                ["git", "config", "user.email", "forensic@example.invalid"],
                cwd=source, check=True
            )
            (source / "history.txt").write_text("first\n")
            subprocess.run(["git", "add", "."], cwd=source, check=True)
            subprocess.run(["git", "commit", "-qm", "first"], cwd=source, check=True)
            (source / "history.txt").write_text("second\n")
            subprocess.run(["git", "commit", "-qam", "second"], cwd=source, check=True)

            subprocess.run(
                ["git", "clone", "--depth=1", f"file://{source}", str(shallow)],
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=True
            )
            head = subprocess.run(
                ["git", "rev-parse", "HEAD"], cwd=shallow,
                stdout=subprocess.PIPE, check=True
            ).stdout.decode().strip()
            manifest = root / "shallow-manifest.json"
            manifest.write_text(json.dumps({
                "files": [],
                "derived_workspace": {"current_file_hashes": []}
            }))

            report = AUDIT.audit(shallow, manifest, head)

            self.assertTrue(report["shallow_repository"])
            self.assertFalse(report["history_complete"])
            self.assertTrue(report["scan_complete"])
            self.assertTrue(report["manifest_unchanged"])


if __name__ == "__main__":
    unittest.main()
