#!/usr/bin/env python3
"""Create and verify a commit-pinned source ZIP, including Git file modes."""
import argparse
import datetime
import hashlib
import json
import os
import pathlib
import stat
import subprocess
import tempfile
import zipfile

MANIFEST_METADATA = {
    "schema": "huntsman-source-archive-v1",
    "repository": "matthewdiegmann1991-dev/Huntsman-Dingo",
    "scope": "all tracked files; no Git history or untracked files",
}

MODES = {
    "100644": stat.S_IFREG | 0o644,
    "100755": stat.S_IFREG | 0o755,
    "120000": stat.S_IFLNK | 0o777,
}


def git(repo, *args):
    return subprocess.check_output(
        ["git", "-C", str(repo), *args], stderr=subprocess.PIPE
    )


def digest(content):
    return hashlib.sha256(content).hexdigest()


def entries(repo, commit):
    seen = set()
    for raw in git(repo, "ls-tree", "-r", "-z", commit).split(b"\0"):
        if not raw:
            continue
        header, raw_path = raw.split(b"\t", 1)
        mode, kind, oid = header.decode("ascii").split()
        path = raw_path.decode("utf-8")
        if kind != "blob" or mode not in MODES:
            raise ValueError(f"Unsupported tracked entry: {path!r}")
        if (
            not path
            or path.startswith("/")
            or "\\" in path
            or any(part in ("", ".", "..") for part in path.split("/"))
            or path in seen
        ):
            raise ValueError(f"Invalid or duplicate tracked path: {path!r}")
        seen.add(path)
        yield path, mode, oid


def write_entry(z, name, content, mode):
    info = zipfile.ZipInfo(name)
    info.create_system = 3
    info.external_attr = mode << 16
    info.compress_type = zipfile.ZIP_DEFLATED
    z.writestr(info, content, compresslevel=6)


def unique_json_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"Duplicate JSON key: {key}")
        result[key] = value
    return result


def read_checked_member(archive, info):
    try:
        # ZipFile.read validates CRC at end of member; avoid a redundant
        # decompression pass through every source file.
        return archive.read(info)
    except zipfile.BadZipFile as exc:
        raise ValueError("ZIP CRC verification failed") from exc


def verify(repo, commit, archive):
    expected = {}
    for path, mode, oid in entries(repo, commit):
        data = git(repo, "cat-file", "blob", oid)
        name = f"source/{path}"
        expected[name] = (
            {"path": name, "bytes": len(data), "sha256": digest(data),
             "git_mode": mode, "git_blob": oid},
            MODES[mode],
        )
    with zipfile.ZipFile(archive) as z:
        names = z.namelist()
        if len(names) != len(set(names)) or set(names) != (
            set(expected) | {"MANIFEST.json"}
        ):
            raise ValueError("Archive membership mismatch")
        # Preflight all member sizes against trusted Git bytes before opening
        # any compressed payload. Bound the manifest relative to the expected
        # ledger, allowing canonical indentation and modest metadata overhead.
        for name, (record, mode) in expected.items():
            info = z.getinfo(name)
            if info.file_size != record["bytes"]:
                raise ValueError(f"Archive entry size mismatch: {name}")
            if info.create_system != 3 or info.external_attr >> 16 != mode:
                raise ValueError(f"Archive entry mode mismatch: {name}")
        info = z.getinfo("MANIFEST.json")
        if info.create_system != 3 or info.external_attr >> 16 != MODES["100644"]:
            raise ValueError("Manifest file mode mismatch")
        ledger_size = len(json.dumps(
            [record for record, _ in expected.values()], indent=2
        ).encode("utf-8"))
        if info.file_size > 64 * 1024 + 2 * ledger_size:
            raise ValueError("Manifest size exceeds bound")
        manifest = json.loads(read_checked_member(z, info),
                              object_pairs_hook=unique_json_object)
        if not isinstance(manifest, dict) or any(
            manifest.get(k) != v for k, v in MANIFEST_METADATA.items()
        ):
            raise ValueError("Manifest metadata mismatch")
        if manifest["commit"] != commit:
            raise ValueError("Archive revision mismatch")
        records = manifest["files"]
        by_name = {item["path"]: item for item in records}
        if len(by_name) != len(records) or set(by_name) != set(expected):
            raise ValueError("Manifest membership mismatch")
        for name, (record, mode) in expected.items():
            info = z.getinfo(name)
            data = read_checked_member(z, info)
            if (
                by_name[name] != record
                or info.create_system != 3
                or info.external_attr >> 16 != mode
                or len(data) != record["bytes"]
                or digest(data) != record["sha256"]
            ):
                raise ValueError(f"Archive entry mismatch: {name}")
    return len(expected)


def print_receipt(output, commit, count):
    checksum = hashlib.sha256()
    with output.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            checksum.update(chunk)
    print(f"ARCHIVE={output}\nCOMMIT={commit}\nFILES={count}"
          f"\nSHA256={checksum.hexdigest()}\nVERIFICATION=PASS")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=pathlib.Path,
                        default=pathlib.Path(__file__).resolve().parent.parent)
    parser.add_argument("--ref", default="HEAD")
    operation = parser.add_mutually_exclusive_group()
    operation.add_argument("--output", type=pathlib.Path)
    operation.add_argument("--verify", type=pathlib.Path,
                           help="Verify an existing ZIP against the selected local Git commit")
    args = parser.parse_args()
    repo = args.repo.resolve()
    commit = git(repo, "rev-parse", "--verify", "--end-of-options",
                 f"{args.ref}^{{commit}}").decode().strip()
    if args.verify is not None:
        existing = args.verify.absolute()
        count = verify(repo, commit, existing)
        print_receipt(existing, commit, count)
        return
    output = args.output or pathlib.Path.cwd() / f"HUNTSMAN-DINGO-{commit}.zip"
    output = output.absolute()
    output.parent.mkdir(parents=True, exist_ok=True)
    if os.path.lexists(output):
        raise FileExistsError(f"Refusing to overwrite {output}")
    fd, name = tempfile.mkstemp(prefix=".archive-", dir=output.parent)
    os.close(fd)
    temporary = pathlib.Path(name)
    try:
        ledger = []
        with zipfile.ZipFile(temporary, "w", allowZip64=True) as z:
            for path, mode, oid in entries(repo, commit):
                data = git(repo, "cat-file", "blob", oid)
                member = f"source/{path}"
                write_entry(z, member, data, MODES[mode])
                ledger.append({"path": member, "bytes": len(data),
                               "sha256": digest(data), "git_mode": mode,
                               "git_blob": oid})
            manifest = {
                **MANIFEST_METADATA,
                "commit": commit,
                "created_utc": datetime.datetime.now(
                    datetime.timezone.utc).isoformat(),
                "files": ledger,
            }
            write_entry(z, "MANIFEST.json",
                        (json.dumps(manifest, indent=2) + "\n").encode(),
                        stat.S_IFREG | 0o644)
        count = verify(repo, commit, temporary)
        # Publish only a verified archive, without overwriting another file.
        os.link(temporary, output)
    finally:
        temporary.unlink(missing_ok=True)
    print_receipt(output, commit, count)


if __name__ == "__main__":
    main()
