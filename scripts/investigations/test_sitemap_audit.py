"""Offline release acceptance. Parse only the synthetic fixtures created here."""
import hashlib
import json
import os
import random
import resource
import subprocess
import tempfile
import unittest
import xml.etree.ElementTree as ET
from collections import Counter
from datetime import date
from pathlib import Path

NS = "http://www.sitemaps.org/schemas/sitemap/0.9"
AS_OF = "2024-02-29"


def fixture(entries, index=False):
    root, tag = ("sitemapindex", "sitemap") if index else ("urlset", "url")
    body = []
    for key, stamp in entries:
        modified = "" if stamp is None else f"<lastmod>{stamp}</lastmod>"
        body.append(f"<{tag}><loc>https://private.invalid/{key}</loc>{modified}</{tag}>")
    return f'<{root} xmlns="{NS}">' + "".join(body) + f"</{root}>"


def reference(xml):
    """Independent date-only oracle using the Python XML and calendar libraries."""
    days = {}
    for child in ET.fromstring(xml):
        loc = child.findtext(f"{{{NS}}}loc")
        value = child.findtext(f"{{{NS}}}lastmod")
        try:
            parsed = date.fromisoformat(value) if value else None
        except ValueError:
            parsed = "invalid"
        days.setdefault(loc, set()).add(parsed)
    return {key: next(iter(values)) if len(values) == 1 else "conflict"
            for key, values in days.items()}


def direction(a, b):
    if isinstance(a, str) or isinstance(b, str):
        return "uncertain"
    if a is None:
        return "both_missing" if b is None else "date_added"
    if b is None:
        return "date_removed"
    return "equal" if a == b else ("regressed" if a > b else "advanced")


class SitemapReleaseTests(unittest.TestCase):
    def check_cli(self, xml, later=None, pin=None, blocked=False):
        with tempfile.TemporaryDirectory() as tmp:
            args = [os.environ["HUNTSMAN_AUDIT_BINARY"], "sitemap-audit"]
            for n, data in enumerate([xml] if later is None else [xml, later]):
                path = Path(tmp) / f"private-input-{n}.xml"
                path.write_bytes(data.encode())
                args.append(path)
            args.extend(["--as-of", AS_OF])
            if pin:
                args.extend(["--prior-sha256", pin])
            result = subprocess.run(args, capture_output=True, timeout=20, check=False)
            for hidden in [b"private.invalid", b"private-input", tmp.encode(), b"secret-value"]:
                self.assertNotIn(hidden, result.stdout + result.stderr)
            if blocked:
                self.assertEqual(result.returncode, 1)
                self.assertFalse(result.stdout)
                self.assertEqual(json.loads(result.stderr)["status"], "BLOCKED")
                return None
            self.assertEqual(result.returncode, 0, result.stderr)
            report = json.loads(result.stdout)
            self.assertEqual(report["coverage"], "UNKNOWN")
            self.assertEqual(report["prior"]["sha256"], hashlib.sha256(xml.encode()).hexdigest())
            for quality in [report["prior"], report["later"]]:
                if quality:
                    total = sum(quality[k] for k in ("date_only", "timestamp", "missing",
                                                      "conflicting", "invalid"))
                    self.assertEqual(total, quality["unique"])
                    self.assertEqual(total + quality["duplicates"], quality["entries"])
            return report

    def test_generated_comparisons(self):
        rng = random.Random(933)
        for _ in range(40):
            def generate():
                choices = [None, "2024-02-29", "2024-02-28", "2024-03-01", "bad"]
                return fixture([(rng.randrange(80), rng.choice(choices)) for _ in range(100)])
            first, second = generate(), generate()
            a, b = reference(first), reference(second)
            report = self.check_cli(first, second)
            diff = report["changes"]
            expected = Counter(direction(a[k], b[k]) for k in a.keys() & b.keys())
            self.assertEqual(diff["shared"], len(a.keys() & b.keys()))
            self.assertEqual(diff["added"], len(b.keys() - a.keys()))
            self.assertEqual(diff["omitted"], len(a.keys() - b.keys()))
            for key in diff.keys() - {"shared", "added", "omitted", "input_relation"}:
                self.assertEqual(diff[key], expected[key])
            for quality, entries in [(report["prior"], a), (report["later"], b)]:
                self.assertEqual(quality["unique"], len(entries))
                self.assertEqual(quality["future"], sum(isinstance(d, date) and
                                  d > date.fromisoformat(AS_OF) for d in entries.values()))

    def test_index_and_receipt(self):
        xml = fixture([("secret-value.xml", None)], index=True)
        report = self.check_cli(xml)
        self.assertEqual(report["prior"]["kind"], "sitemapindex")
        pin = report["prior"]["sha256"]
        self.check_cli(xml, pin=pin)
        self.check_cli(xml + " ", pin=pin, blocked=True)
        self.check_cli(xml, fixture([("x", None)]), blocked=True)

    def test_blocked(self):
        ok = fixture([("secret-value", None)])
        for bad in [fixture([]), ok[:-3], ok.replace(NS, "urn:wrong"),
                    ok.replace("https:", "file:"), ok.replace("private.", "user@private."),
                    ok.replace("<url>", "<url><loc>https://private.invalid/b</loc>"),
                    ok.replace("<url>", "<url><lastmod/><lastmod/>"),
                    '<!DOCTYPE urlset>' + ok, ok.replace("loc>", "label>"), "x" * (8*1024*1024+1)]:
            self.check_cli(bad, blocked=True)

    def test_time_and_precision(self):
        first = fixture([("a", "2024-02-29T23:00:00Z"), ("b", "2024-02-29")])
        second = fixture([("a", "2024-03-01T01:00:00+02:00"), ("b", "2024-02-29T00:00:00Z")])
        report = self.check_cli(first, second)
        self.assertEqual(report["later"]["future"], 0)
        self.assertEqual(report["changes"]["equal"], 1)
        self.assertEqual(report["changes"]["precision_changed"], 1)

    def test_protocol_entry_limit(self):
        entries = [(i, "2024-02-29") for i in range(50_000)]
        full = fixture(entries)
        changed = fixture(list(reversed(entries[:-1])) + [(49999, "2024-02-28")])
        delta = self.check_cli(full, changed)["changes"]
        self.assertEqual((delta["equal"], delta["regressed"]), (49_999, 1))
        print("SYNTHETIC_LINUX_CHILD_PEAK_KIB", resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)
        self.check_cli(fixture(entries + [("extra", None)]), blocked=True)

    def test_independence_and_extension_namespace(self):
        a = fixture([("a", None)])
        extra = '<x:lastmod xmlns:x="urn:example">2027-01-01</x:lastmod>'
        b = a.replace("</url>", extra + "</url>")
        self.assertEqual(self.check_cli(a, a)["changes"]["input_relation"], "identical_bytes")
        result = self.check_cli(a, b)
        self.assertEqual(result["changes"]["input_relation"], "equivalent_metadata")
        self.assertEqual(result["later"]["missing"], 1)
        self.assertEqual(self.check_cli(a, fixture([("b", None)]))["changes"]["input_relation"],
                         "disjoint_locations")
        self.check_cli(a.replace("<loc>", '<loc xmlns="urn:example">'), blocked=True)
