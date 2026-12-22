#!/usr/bin/env python3
"""Create and verify a commit-pinned HUNTSMAN-DINGO source ZIP.

Uses Git object data rather than the mutable working tree. Includes all files
tracked by the selected commit (including dotfiles); excludes untracked files,
secrets outside Git, generated builds, and Git history. Requires Python 3 + Git.
"""
import argparse
import datetime
import hashlib
import json
import pathlib
import subprocess
import sys
import zipfile


def git(*args):
    return subprocess.check_output(["git", *args], stderr=subprocess.PIPE)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=pathlib.Path, default=pathlib.Path(__file__).resolve().parent.parent)
    parser.add_argument("--ref", default="HEAD")
    parser.add_argument("--output", type=pathlib.Path)
    args = parser.parse_args()
    repo = args.repo.resolve()
    def run(*parts):
        return git("-C", str(repo), *parts)
    sha = run("rev-parse", "--verify", f"{args.ref}^{{commit}}").decode().strip()
    paths = [p for p in run("ls-tree", "-r", "-z", "--name-only", sha).split(b"\0") if p]
    destination = args.output or pathlib.Path.cwd() / f"HUNTSMAN-DINGO-{sha}.zip"
    destination = destination.resolve()
    destination.parent.mkdir(parents=True, exist_ok=True)
    if destination.exists():
        raise SystemExit(f"Refusing to overwrite existing archive: {destination}")
    ledger = []
    with zipfile.ZipFile(destination, "x", compression=zipfile.ZIP_DEFLATED, compresslevel=6, allowZip64=True) as z:
        for raw in paths:
            path = raw.decode("utf-8", "surrogateescape")
            if path.startswith("/") or ".." in pathlib.PurePosixPath(path).parts:
                raise ValueError(f"Unsafe tracked path: {path!r}")
            content = run("show", f"{sha}:{path}")
            z.writestr(f"source/{path}", content)
            ledger.append({"path": f"source/{path}", "bytes": len(content), "sha256": hashlib.sha256(content).hexdigest()})
        manifest = {"schema": "huntsman-source-archive-v1", "repository": "matthewdiegmann1991-dev/Huntsman-Dingo", "commit": sha, "scope": "all tracked files in selected commit; no Git history or untracked local files", "created_utc": datetime.datetime.now(datetime.timezone.utc).isoformat(), "files": ledger}
        z.writestr("MANIFEST.json", json.dumps(manifest, indent=2) + "\n")
    with zipfile.ZipFile(destination) as z:
        assert z.testzip() is None
        assert set(z.namelist()) == {r["path"] for r in ledger} | {"MANIFEST.json"}
        for item in ledger:
            assert hashlib.sha256(z.read(item["path"])).hexdigest() == item["sha256"]
    digest = hashlib.sha256()
    with destination.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            digest.update(chunk)
    print(f"ARCHIVE={destination}\nCOMMIT={sha}\nFILES={len(ledger)}\nSHA256={digest.hexdigest()}\nVERIFICATION=PASS")


if __name__ == "__main__":
    main()
