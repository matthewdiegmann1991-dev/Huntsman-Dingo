"""Synthetic acceptance and negative-control tests for incd_reporting_gap."""
import importlib.util
import tempfile
import unittest
from pathlib import Path

MODULE = Path(__file__).with_name("incd_reporting_gap.py")
spec = importlib.util.spec_from_file_location("incd_reporting_gap", MODULE)
audit_module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(audit_module)

HEADER = "order_id,group,expiry_date,authorised,executed,currency\n"


class ReportingGapTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def write(self, name, lines):
        p = self.root / name
        p.write_text(HEADER + "".join(lines), encoding="utf-8")
        return p

    def test_positive_and_negative_controls(self):
        prior = self.write("prior.csv", [
            "4500000001,G45,2019-06-30,100,50,ILS\n",
            "4500000002,G96,2019-06-30,100,50,ILS\n",
            "4500000003,G20,2019-06-30,100,50,ILS\n",
            "4500000004,G20,2019-06-30,100,100,ILS\n",
            "4500000005,G44,2019-06-29,100,50,ILS\n",
            "4500000006,G45,2019-06-30,100,50,USD\n",
        ])
        later = self.write("later.csv", [
            "4500000002,G96,2019-09-30,100,70,ILS\n",
            "4500000003,G20,2019-09-30,100,70,ILS\n",
        ])
        counts = audit_module.audit(audit_module.load(prior), audit_module.load(later), "2019-06-30")
        self.assertEqual((counts["cyber"]["eligible"], counts["cyber"]["absent"]), (2, 1))
        self.assertEqual((counts["other"]["eligible"], counts["other"]["absent"]), (1, 0))
        self.assertEqual(counts["cyber"]["absent_ids"], ["4500000001"])

    def test_conflicting_duplicate_rejected(self):
        p = self.write("bad.csv", [
            "4500000001,G45,2019-06-30,100,50,ILS\n",
            "4500000001,G45,2019-06-30,100,51,ILS\n",
        ])
        with self.assertRaisesRegex(ValueError, "conflicting duplicate"):
            audit_module.load(p)

    def test_identical_duplicate_deduplicated(self):
        line = "4500000001,G45,2019-06-30,100,50,ILS\n"
        p = self.write("dup.csv", [line, line])
        self.assertEqual(len(audit_module.load(p)), 1)

    def test_invalid_numeric_rejected(self):
        p = self.write("nan.csv", ["4500000001,G45,2019-06-30,NaN,50,ILS\n"])
        with self.assertRaisesRegex(ValueError, "invalid monetary bounds"):
            audit_module.load(p)

    def test_hash_changes_when_input_changes(self):
        p = self.write("hash.csv", [])
        before = audit_module.sha256(p)
        p.write_text(HEADER + "extra", encoding="utf-8")
        self.assertNotEqual(before, audit_module.sha256(p))


if __name__ == "__main__":
    unittest.main()
