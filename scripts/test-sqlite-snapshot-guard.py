#!/usr/bin/env python3
"""Adversarial SQLite directory-swap model. Not a Rust integration test.

Use explicit checks so the test still verifies its claims under python -O.
"""
import argparse
import sqlite3
import tempfile
from pathlib import Path


def require(condition: bool, message: str) -> None:
    if not condition:
        raise RuntimeError(message)


def identity(path: Path) -> tuple[int, int, int, int, int]:
    s = path.stat()
    return (s.st_dev, s.st_ino, s.st_size, s.st_mtime_ns, s.st_ctime_ns)


def run(mutate_guard: bool = False) -> None:
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        active, alternate, parked = (root / n for n in ('active', 'alternate', 'parked'))
        for directory, value in ((active, 1), (alternate, 2)):
            directory.mkdir()
            with sqlite3.connect(directory / 'evidence.db') as db:
                db.execute('CREATE TABLE evidence(value INTEGER)')
                db.execute('INSERT INTO evidence VALUES (?)', (value,))
        path = active / 'evidence.db'
        original = identity(path)
        parent_original = identity(active)
        require(original == identity(path), 'initial evidence identity mismatch')
        require(parent_original == identity(active), 'initial directory identity mismatch')
        active.rename(parked)
        alternate.rename(active)
        try:
            with sqlite3.connect(path.as_uri() + '?mode=ro&immutable=1', uri=True) as db:
                selected = db.execute('SELECT value FROM evidence').fetchone()[0]
                require(selected == 2, 'SQLite failed to open the replacement')
        finally:
            active.rename(alternate)
            parked.rename(active)
        require(identity(path)[:2] == original[:2], 'original inode not restored')
        require(identity(active)[:2] == parent_original[:2], 'directory inode not restored')
        changed = identity(path) != original or identity(active) != parent_original
        if mutate_guard:
            changed = False  # Negative control: detection disabled.
        require(changed, 'post-open metadata guard failed to detect directory swap')
        print('PASS: replacement opened, original inode restored, metadata guard detected swap')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--mutate-guard', action='store_true', help='negative control: must fail')
    args = parser.parse_args()
    run(args.mutate_guard)
