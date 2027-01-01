"""Offline SQLite contract tests for incident.rs. Run with python3 or python3 -O."""
import re
import sqlite3
import tempfile
import unittest
from contextlib import closing
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCE = (ROOT / "crates/huntsman-dingo/src/incident.rs").read_text(encoding="utf8")
SCHEMA, = re.findall(r'const SCHEMA: &str = "([^"]+)";', SOURCE)
RECENT = SOURCE.split("pub fn recent(", 1)[1].split("let bounds", 1)[0]
SCOPED, GLOBAL = re.findall(r'"(SELECT seq,[^"]+)"', RECENT)
MAX = 2**63 - 1


def insert(db, start, count):
    db.executemany(
        "INSERT INTO hd_incident_v1(seq,investigation,provider,incident,observation)"
        " VALUES(?,?,'fixture',?,'{}')",
        ((i, 1 + (i + 1) % 2, str(i)) for i in range(start, start + count)),
    )


class IncidentReplay(unittest.TestCase):
    def exercise(self, mode, size, scoped):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "case.db"
            with closing(sqlite3.connect(path)) as reader, closing(
                sqlite3.connect(path, timeout=0)
            ) as writer:
                actual = reader.execute("PRAGMA journal_mode=" + mode).fetchone()[0]
                self.assertEqual(actual, mode)
                reader.executescript(
                    "CREATE TABLE investigations(id INTEGER PRIMARY KEY);"
                    "INSERT INTO investigations VALUES(1),(2);" + SCHEMA
                )
                writer.execute("PRAGMA foreign_keys=ON")
                total = 2 * size if scoped else size
                with writer:
                    insert(writer, 1, total)
                expected = list(range(1, total + 1, 2 if scoped else 1))[::-1]

                def page(ceiling):
                    rows = (reader.execute(SCOPED, (ceiling, 1)) if scoped
                            else reader.execute(GLOBAL, (ceiling,)))
                    return [(r[0], r[1]) for r in rows]

                def check(ceiling, ids):
                    actual = page(ceiling)
                    self.assertEqual(actual, [(i, 1 + (i + 1) % 2) for i in ids])
                    return actual

                reader.execute("BEGIN")
                first = expected[:50]
                initial = check(MAX, first)
                insert(writer, total + 1, 100)
                check(MAX, first)
                if mode == "wal":
                    writer.commit()
                    check(MAX, first)
                    reader.commit()
                else:
                    with self.assertRaises(sqlite3.OperationalError) as err:
                        writer.commit()
                    self.assertEqual(err.exception.sqlite_errorcode, sqlite3.SQLITE_BUSY)
                    reader.commit()
                    writer.commit()

                latest = list(range(1, total + 101, 2 if scoped else 1))[::-1]
                check(MAX, latest[:50])
                if first:
                    ceiling = initial[-1][0] - 1
                    for offset in range(50, size, 50):
                        chunk = expected[offset:offset + 50]
                        rows = check(ceiling, chunk)
                        ceiling = rows[-1][0] - 1
                    check(ceiling, [])
                check(0, [])

    def test_pages(self):
        self.assertIn("before.map_or(i64::MAX, |seq| seq - 1)", RECENT)
        for mode in ("delete", "wal"):
            for scoped in (True, False):
                for size in (0, 1, 49, 50, 51, 99, 100, 101, 10000):
                    with self.subTest(mode=mode, scoped=scoped, size=size):
                        self.exercise(mode, size, scoped)


if __name__ == "__main__":
    unittest.main()
