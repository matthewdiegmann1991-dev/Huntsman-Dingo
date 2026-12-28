import datetime
import hashlib
import json
import os
import random
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import snapshot_audit as audit


class ComparisonTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.a = Path(folder.name) / "before.csv"
        self.b = Path(folder.name) / "after.csv"
        self.a.write_text("id,value\n01,x\n02,y\n")
        self.b.write_text("id,value\n01,x\n03,z\n")

    def compare(self, **options):
        binary = os.environ.get("HUNTSMAN_AUDIT_BINARY")
        if binary:
            args = [binary, "snapshot-audit", self.a, self.b, "--cutoff", "2026-06-30"]
            if options.get("financial"):
                args.append("--financial")
            if "key" in options:
                args.extend(["--id-column", options["key"]])
            if options.get("summary"):
                args.append("--summary")
            if "prior_sha256" in options:
                args.extend(["--prior-sha256", options["prior_sha256"]])
            native = subprocess.run(args, capture_output=True, timeout=10, check=False)
        try:
            report = audit.compare(self.a, self.b, "2026-06-30", **options)
        except (ValueError, audit.csv.Error):
            if binary:
                self.assertEqual(native.returncode, 1)
                self.assertFalse(native.stdout)
                self.assertEqual(json.loads(native.stderr)["status"], "BLOCKED")
            raise
        if binary:
            self.assertEqual(native.returncode, 0, native.stderr)
            self.assertEqual(json.loads(native.stdout), report)
        return report

    def test_unambiguous_identity_and_missing_coverage(self):
        result = self.compare()
        self.assertEqual(result["missing_ids"], ["02"])
        self.assertEqual(result["added_ids"], ["03"])
        self.assertEqual(result["coverage"], "UNKNOWN")
        self.assertEqual(result["validity"][0], {"unknown": 2})
        self.assertEqual(result["sources"][0]["sha256"], hashlib.sha256(self.a.read_bytes()).hexdigest())

    def test_generic_unicode_and_row_order(self):
        self.a.write_text("asset,value\n物件,old\nA,new\n", encoding="utf-8-sig")
        self.b.write_text("value,asset\nnew,A\nchanged,物件\n", encoding="utf-8")
        self.assertEqual(self.compare(key="asset")["changed_fields"], {"物件": ["value"]})

    def test_dates_are_calendar_days(self):
        self.a.write_text("id,expiry_date\nx,20260101\ny,20260630\nz,\n")
        self.b.write_text("id,expiry_date\ny,2026-06-30\n")
        result = self.compare()
        self.assertEqual(result["cohorts"][0]["eligible"], 1)
        self.assertEqual(result["cohorts"][0]["absent"], 0)
        self.assertEqual(result["excluded_from_prior_cohorts"], {"x": "expired", "z": "unknown"})
        self.assertFalse(result["changed_fields"])
        self.assertEqual(result["validity"][0], {"expired": 1, "within_expiry": 1, "unknown": 1})

    def test_future_and_invalid_intervals(self):
        self.a.write_text("id,valid_from,expiry_date\na,20260701,20261231\n")
        self.b.write_bytes(self.a.read_bytes())
        self.assertEqual(self.compare()["cohorts"][0]["eligible"], 0)
        for bad in ("20250229", "2026-01-01", "2026-W50-1"):
            self.a.write_text(f"id,valid_from,expiry_date\na,20260701,{bad}\n")
            with self.assertRaises(ValueError):
                self.compare()

    def test_financial_cohorts_and_decimal_precision(self):
        header = "order_id,group,expiry_date,authorised,executed,currency\n"
        self.a.write_text(header + "01,R,20260630,2.000000000000000001,2,aud\n"
                          "02,R,20261231,3,1,EUR\n03,S,20261231,5,5,EUR\n")
        self.b.write_text(header + "02,R,2026-12-31,3,1.0,EUR\n")
        result = self.compare(financial=True)
        self.assertEqual([(r["currency"], r["eligible"], r["absent"])
                          for r in result["cohorts"]], [("AUD", 1, 1), ("EUR", 1, 0), ("EUR", 0, 0)])
        self.assertFalse(result["changed_fields"])

    def test_untrusted_decimal(self):
        for value in ["NaN", "inf", "-1", "1e8", "1_000", ""]:
            with self.subTest(value=value), self.assertRaises(ValueError):
                audit.amount(value)

    def test_duplicate_columns(self):
        for header in ("id,executed,executed", "id,executed, EXECUTED "):
            self.a.write_text(header + "\nx,1,2\n")
            with self.assertRaisesRegex(ValueError, "duplicate column"):
                self.compare()

    def test_duplicates(self):
        self.a.write_text("id,value\n01,x\n01,x\n")
        self.assertEqual(self.compare()["sources"][0]["duplicates"], 1)
        self.a.write_text("id,value\n01,x\n01,y\n")
        with self.assertRaisesRegex(ValueError, "conflicting duplicate"):
            self.compare()

    def test_reject_incomplete_or_ambiguous_data(self):
        for data in ["id,value\n", "id,value\na\n", "id,value\na,b,c\n",
                     "id,value\n,x\n", "id,other\na,b\n", "id,record_id\na,b\n",
                     'id,value\nx,"unterminated', "id,value\nx,\0\n"]:
            self.b.write_text(data)
            with self.subTest(data=data), self.assertRaises((ValueError, audit.csv.Error)):
                self.compare()

    def test_cli_blocks_without_output(self):
        self.b.write_text("id,value\n")
        p = subprocess.run([sys.executable, audit.__file__, self.a, self.b,
                            "--cutoff", "20260630"], capture_output=True, check=False)
        self.assertEqual(p.returncode, 2)
        self.assertFalse(p.stdout)
        self.assertEqual(json.loads(p.stderr)["status"], "BLOCKED")

    def test_generated_continuity_against_set_oracle(self):
        rng = random.Random(246)

        def write(path, ids):
            rows = ["id,group,expiry_date,currency,authorised,executed"]
            for i in sorted(ids):
                expiry = datetime.date(2026, 6, 30) + datetime.timedelta(days=i % 3 - 1)
                code = ("AUD", "EUR", "USD")[i % 3]
                stamp = expiry.strftime(rng.choice(["%Y-%m-%d", "%Y%m%d"]))
                row = f"{i},{i % 5},{stamp},{code},100,{100 - i % 2}"
                rows.extend([row] * rng.randint(1, 2))
            path.write_text("\n".join(rows), encoding="utf-8")

        for case in range(250):
            with self.subTest(case=case):
                x, y = [set(rng.sample(range(100), rng.randint(1, 100))) for _ in range(2)]
                write(self.a, x)
                write(self.b, y)
                result = self.compare(financial=True)
                self.assertEqual(set(map(int, result["added_ids"])), y - x)
                self.assertEqual(set(map(int, result["missing_ids"])), x - y)
                self.assertFalse(result["changed_fields"])
                expected = {i for i in x if i % 2 == 1 and i % 3 != 0}
                cohorts = result["cohorts"]
                self.assertEqual(sum(c["eligible"] for c in cohorts), len(expected))
                self.assertEqual(sum(c["reappeared"] for c in cohorts), len(expected & y))
                absent = {int(i) for c in cohorts for i in c["absent_ids"]}
                self.assertEqual(absent, expected - y)

    def test_retention_is_independent_of_validity(self):
        self.a.write_text("record_id,expiry_date\nold,20240101\nnew,20240101\nlost,20240101\n")
        self.b.write_text("record_id,expiry_date\nold,2024-01-01\nnew,2027-01-01\nadded,20240101\n")
        report = self.compare()
        self.assertEqual(report["retained_expired_ids"], ["old"])
        self.assertEqual(report["changed_fields"], {"new": ["expiry_date"]})
        self.assertEqual(report["missing_ids"], ["lost"])
        self.assertEqual(report["cohorts"][0]["absent"], 0)

    def test_multiline_and_escaped_quotes(self):
        self.a.write_bytes(b'id,description\r\n"001","a,b\r\nc""d"\r\n')
        self.b.write_bytes(b'description,id\n"a,b\r\nc""d",001')
        self.assertFalse(self.compare()["changed_fields"])

    def test_rejected_financial_values(self):
        header = "id,authorised,executed,currency\n"
        self.b.write_text(header + "01,10,03.0,EUR\n")
        for invalid in ("NaN", "1e4", "-1", "1.", ".01", "9" * 39, "1." + "0" * 19):
            self.a.write_text(header + f"01,{invalid},2,EUR\n")
            with self.subTest(value=invalid), self.assertRaises(ValueError):
                self.compare(financial=True)

    def test_resource_limits_and_non_regular_files(self):
        self.b.write_text("id,value\n" + "A,b\n" * (audit.MAX_ROWS + 1))
        with self.assertRaises(ValueError):
            self.compare()
        self.b.write_bytes(b"x" * (audit.MAX_BYTES + 1))
        with self.assertRaises(ValueError):
            self.compare()
        if hasattr(os, "mkfifo"):
            self.b.unlink()
            os.mkfifo(self.b)
            with self.assertRaises(ValueError):
                self.compare()

    def test_full_size_continuity(self):
        self.a.write_text("id,value\n" + "".join(f"{i},ok\n" for i in range(20_000)))
        self.b.write_text("id,value\n" + "".join(f"{i},ok\n" for i in range(20_000) if i % 10))
        result = self.compare()
        self.assertEqual(len(result["missing_ids"]), 2000)
        self.assertEqual(result["cohorts"][0]["reappeared"], 18000)

    def test_detect_replays_and_disjoint_inputs(self):
        self.b.write_bytes(self.a.read_bytes())
        self.assertEqual(self.compare(summary=True)["input_relation"], "identical_bytes")
        self.b.write_text("value,id\ny,02\nx,01\nx,01\n")
        self.assertEqual(self.compare(summary=True)["input_relation"], "equivalent_records")
        self.b.write_text("id,value\n03,z\n")
        result = self.compare(summary=True)
        self.assertEqual(result["input_relation"], "disjoint_ids")
        self.assertEqual((result["shared"], result["eligible_absent"]), (0, 2))
        self.assertEqual(result["coverage"], "UNKNOWN")

    def test_receipt_pin_binds_exact_bytes(self):
        pin = self.compare()["sources"][0]["sha256"]
        self.compare(prior_sha256=pin.upper())
        self.a.write_text("id,value\n02,y\n01,x\n")
        for digest in (pin, "0" * 63, "!" * 64):
            with self.subTest(digest=digest), self.assertRaises(ValueError):
                self.compare(prior_sha256=digest)

    def test_financial_decreases_exclude_moves_but_include_closed_rows(self):
        h = "id,group,currency,authorised,executed\n"
        self.a.write_text(h + "a,R,AUD,10,10\nb,R,AUD,10,9\nc,R,AUD,10,8\nd,S,AUD,10,1\n")
        self.b.write_text(h + "a,R,AUD,10,9.999999999999999999\nb,R,EUR,10,1\nc,S,AUD,10,0\n")
        result = self.compare(financial=True)
        self.assertEqual(result["review"]["executed_decrease_ids"], ["a"])
        self.assertEqual(result["review"]["moved_ids"], ["b", "c"])
        self.assertEqual(result["summary"]["comparable_balances"], 1)
        self.assertEqual(result["summary"]["cohorts_all_eligible_absent"], 1)
        self.assertEqual(result["summary"]["cohorts_with_eligible"], 2)
        first, second = result["cohorts"]
        self.assertEqual((first["same_cohort_reappeared"], first["reappeared"]), (0, 2))
        self.assertTrue(second["all_eligible_absent"])
        self.assertEqual(self.compare()["review"]["executed_decrease_ids"], [])

    def test_expiry_removed_is_distinct_from_expiry_extended(self):
        self.a.write_text("id,expiry_date\na,20240101\nb,20240505\nc,20240101\n")
        self.b.write_text("id,expiry_date\na,\nb,20260630\nc,20240505\n")
        result = self.compare()
        self.assertEqual(result["review"]["expiry_removed_ids"], ["a"])
        self.assertEqual(result["review"]["expired_to_current_window_ids"], ["b"])
        self.assertEqual(result["retained_expired_ids"], ["c"])
        self.assertEqual(result["summary"]["cohorts_with_eligible"], 0)
        self.assertFalse(result["cohorts"][0]["all_eligible_absent"])

    def test_summary_omits_private_fields_and_paths(self):
        self.a.write_text("id,group,private_header\nprivate_id,private_group,private_value\n")
        self.b.write_text("id,group,private_header\nother,private_group,changed\n")
        counts = self.compare(summary=True)
        self.assertEqual(counts, self.compare()["summary"])
        for token in ("private", str(self.a), str(self.b), "sha256", "other"):
            self.assertNotIn(token, json.dumps(counts))

    def test_single_decrease_among_twenty_thousand(self):
        header = "id,group,authorised,executed,currency,expiry_date\n"
        self.a.write_text(header + "".join(
            f"{i},X,100,10,AUD,2030-12-31\n" for i in range(20_000)))
        self.b.write_text(header + "".join(
            f"{i},X,100,{('9.999999999999999999' if i == 18273 else '10')},AUD,20301231\n"
            for i in reversed(range(20_000))))
        report = self.compare(financial=True)
        self.assertEqual(report["review"]["executed_decrease_ids"], ["18273"])
        self.assertEqual(report["summary"]["unchanged"], 19_999)
        self.assertEqual(report["summary"]["comparable_balances"], 20_000)
        counts = self.compare(financial=True, summary=True)
        self.assertEqual(counts, report["summary"])
        self.assertEqual(counts["executed_decreases"], 1)
        self.assertNotIn("18273", json.dumps(counts))
