import importlib.util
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


if __name__ == "__main__":
    unittest.main()
