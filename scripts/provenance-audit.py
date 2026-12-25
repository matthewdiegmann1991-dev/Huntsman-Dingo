#!/usr/bin/env python3
"""Read-only, evidence-preserving Git provenance reconstruction.

Scans every object available in the local Git object database, including
unreachable objects. It distinguishes raw blob matches from path attribution.
The original manifest is never modified.
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
import pathlib
import subprocess
import stat
import sys
import time
import tempfile
from collections import Counter

SCHEMA = "huntsman-provenance-audit-v1"
DEFAULT_HEAD = "d3761811ecd68348798f33bf37e097c7f6ad08fd"


class AuditError(RuntimeError):
    pass


def git_environment() -> dict[str, str]:
    env = os.environ.copy()
    # Replacement refs must not rewrite historical object interpretation.
    env["GIT_NO_REPLACE_OBJECTS"] = "1"
    return env


def run_git(args: list[str], *, check: bool = True) -> bytes:
    p = subprocess.run(
        ["git", *args], stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        env=git_environment(),
    )
    if check and p.returncode:
        raise AuditError(
            f"git {' '.join(args)} failed ({p.returncode}): "
            + p.stderr.decode("utf-8", "backslashreplace").strip()
        )
    return p.stdout


def sha256_file(path: pathlib.Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def object_inventory() -> dict[str, str]:
    raw = run_git([
        "cat-file", "--batch-all-objects",
        "--batch-check=%(objectname) %(objecttype)"
    ])
    objects: dict[str, str] = {}
    for line in raw.splitlines():
        fields = line.split()
        if len(fields) != 2:
            raise AuditError("malformed batch-all-objects inventory")
        oid, kind = fields
        objects[oid.decode("ascii")] = kind.decode("ascii")
    return objects


def hash_all_blobs(
    blob_oids: list[str], expected_digests: set[str], needed_oids: set[str]
) -> tuple[dict[str, str], dict[str, list[str]]]:
    """Hash blobs incrementally with bounded memory and deterministic cleanup.

    stderr is redirected to a temporary file rather than PIPE: a child that
    fills an unread stderr pipe could otherwise deadlock while the parent
    waits for the next cat-file response. Both parent-side pipes are closed
    on success and every exceptional path.
    """
    if not blob_oids:
        return {}, {}

    retained: dict[str, str] = {}
    expected_matches: dict[str, list[str]] = {}

    with tempfile.TemporaryFile(mode="w+b") as stderr_file:
        proc = subprocess.Popen(
            ["git", "cat-file", "--batch"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=stderr_file,
            env=git_environment(),
        )
        try:
            if proc.stdin is None or proc.stdout is None:
                raise AuditError("git cat-file batch pipes were not created")

            for oid in blob_oids:
                proc.stdin.write(oid.encode("ascii") + b"\n")
                proc.stdin.flush()

                header = proc.stdout.readline().rstrip(b"\n").split()
                if len(header) != 3 or header[1] != b"blob":
                    raise AuditError(f"unexpected blob response for {oid}")

                try:
                    size = int(header[2])
                except ValueError as exc:
                    raise AuditError(f"invalid blob size for {oid}") from exc
                if size < 0:
                    raise AuditError(f"negative blob size for {oid}")

                digest = hashlib.sha256()
                remaining = size
                while remaining:
                    chunk = proc.stdout.read(min(1024 * 1024, remaining))
                    if not chunk:
                        raise AuditError(f"truncated blob {oid}")
                    digest.update(chunk)
                    remaining -= len(chunk)

                if proc.stdout.read(1) != b"\n":
                    raise AuditError(f"missing batch delimiter for {oid}")

                value = digest.hexdigest()
                if value in expected_digests:
                    expected_matches.setdefault(value, []).append(oid)
                if value in expected_digests or oid in needed_oids:
                    retained[oid] = value

            proc.stdin.close()
            code = proc.wait()
            stderr_file.seek(0)
            stderr = stderr_file.read()
            if code:
                raise AuditError(
                    f"git cat-file batch failed ({code}): "
                    + stderr.decode("utf-8", "backslashreplace")
                )
        except BaseException:
            if proc.poll() is None:
                proc.kill()
            proc.wait()
            raise
        finally:
            # Explicitly close both streams even if parsing, writing, or wait
            # fails. Closing a pipe twice is harmless but avoid it explicitly.
            for stream in (proc.stdin, proc.stdout):
                if stream is not None and not stream.closed:
                    stream.close()

    return retained, expected_matches

def parse_tree_paths(raw: bytes) -> list[tuple[bytes, str]]:
    """Parse ls-tree -rz output without decoding or normalising paths."""
    result = []
    for record in raw.split(b"\0"):
        if not record:
            continue
        try:
            metadata, path = record.split(b"\t", 1)
            mode, kind, oid = metadata.split()
        except ValueError as exc:
            raise AuditError("malformed NUL-delimited ls-tree record") from exc
        if kind == b"blob":
            result.append((path, oid.decode("ascii")))
    return result


def commit_metadata(oid: str) -> dict:
    fields = run_git([
        "show", "-s", "--format=%H%x09%P%x09%ct%x09%s", oid
    ]).decode("utf-8", "backslashreplace").rstrip("\n").split("\t", 3)
    if len(fields) != 4:
        raise AuditError(f"cannot parse commit metadata for {oid}")
    return {
        "commit": fields[0],
        "parents": fields[1].split() if fields[1] else [],
        "commit_unix_time": int(fields[2]),
        "subject": fields[3],
    }


def path_history(target_paths: set[bytes], commits: list[str]):
    observed: dict[bytes, list[dict]] = {p: [] for p in target_paths}
    head_blobs: dict[bytes, str] = {}
    metadata_cache = {}
    head = run_git(["rev-parse", "HEAD"]).decode().strip()
    for commit in commits:
        rows = parse_tree_paths(run_git([
            "ls-tree", "-r", "-z", "--full-tree", commit
        ]))
        for path, blob in rows:
            if path in target_paths:
                if commit not in metadata_cache:
                    metadata_cache[commit] = commit_metadata(commit)
                observed[path].append({
                    **metadata_cache[commit], "blob_oid": blob
                })
                if commit == head:
                    head_blobs[path] = blob
    return observed, head_blobs


def classify(path: str, expected: str, current_exists: bool,
             current_hash: str | None, head_present: bool,
             history: list[dict], object_matches: list[str],
             intentional: bool) -> dict:
    if intentional and (head_present or current_exists):
        final = "INTENTIONAL_REMOVAL_RECORD_CONTRADICTED"
    elif intentional:
        final = "INTENTIONAL_REMOVAL"
    elif current_exists and current_hash == expected:
        final = "CURRENT_MATCH"
    elif any(item.get("exact_hash") for item in history):
        final = "HISTORICAL_HASH_MATCH"
    elif head_present:
        final = "HASH_MISMATCH"
    elif history:
        final = "HISTORICAL_DELETION_HASH_UNVERIFIED"
    elif object_matches:
        final = "OBJECT_MATCH_PATH_UNPROVEN"
    else:
        final = "UNEXPLAINED_MISSING" if not current_exists else "HASH_UNVERIFIED"

    if head_present:
        path_state = "PRESENT_AT_HEAD"
    elif current_exists:
        path_state = "WORKTREE_ONLY"
    elif history:
        path_state = "DELETED_FROM_HEAD"
    else:
        path_state = "NEVER_OBSERVED"

    if current_exists and current_hash == expected:
        content_state = "CURRENT_HASH_MATCH"
    elif any(item.get("exact_hash") for item in history):
        content_state = "HISTORICAL_HASH_MATCH"
    elif object_matches:
        content_state = "OBJECT_HASH_MATCH"
    elif current_exists or head_present or history:
        content_state = "HASH_MISMATCH"
    else:
        content_state = "HASH_UNVERIFIED"

    return {
        "classification": final,
        "path_state": path_state,
        "content_state": content_state,
    }


def _audit_in_repo(repo: pathlib.Path, manifest_path: pathlib.Path,
                   expected_head: str | None,
                   baseline_head: str | None = None) -> dict:
    head = run_git(["rev-parse", "HEAD"]).decode().strip()
    if expected_head and head != expected_head:
        raise AuditError(f"HEAD mismatch: expected {expected_head}, found {head}")
    baseline_is_ancestor = None
    if baseline_head:
        run_git(["cat-file", "-e", f"{baseline_head}^{{commit}}"])
        ancestor = subprocess.run(
            ["git", "merge-base", "--is-ancestor", baseline_head, head],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            env=git_environment(),
        )
        if ancestor.returncode != 0:
            raise AuditError(
                f"baseline {baseline_head} is not an ancestor of current HEAD {head}"
            )
        baseline_is_ancestor = True

    branch_raw = subprocess.run(
        ["git", "symbolic-ref", "-q", "--short", "HEAD"],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        env=git_environment(),
    )
    branch = branch_raw.stdout.decode().strip() if branch_raw.returncode == 0 else None
    status = run_git(["status", "--porcelain=v1", "-z"])
    manifest_before = manifest_path.read_bytes()
    manifest_hash_before = hashlib.sha256(manifest_before).hexdigest()
    manifest = json.loads(manifest_before)
    if not isinstance(manifest, dict):
        raise AuditError("manifest root must be a JSON object")
    derived = manifest.get("derived_workspace")
    if not isinstance(manifest.get("files"), list):
        raise AuditError("manifest.files must be an array")
    if not isinstance(derived, dict):
        raise AuditError("manifest.derived_workspace must be an object")
    if not isinstance(derived.get("current_file_hashes"), list):
        raise AuditError("manifest.derived_workspace.current_file_hashes must be an array")
    removed_lockfiles = derived.get("removed_lockfiles", [])
    if (
        not isinstance(removed_lockfiles, list)
        or any(not isinstance(item, str) for item in removed_lockfiles)
    ):
        raise AuditError("manifest.derived_workspace.removed_lockfiles must be an array of paths")

    sections = {
        "original": manifest["files"],
        "derived": derived["current_file_hashes"],
    }
    intentional_paths = set(removed_lockfiles)

    records = []
    target_paths: set[bytes] = set()
    for section, entries in sections.items():
        if not isinstance(entries, list):
            raise AuditError(f"{section} inventory is not an array")
        for index, entry in enumerate(entries):
            path = entry.get("path")
            digest = entry.get("sha256")
            if not isinstance(path, str) or not isinstance(digest, str):
                raise AuditError(f"{section}[{index}] lacks path or sha256")
            if len(digest) != 64 or any(c not in "0123456789abcdefABCDEF" for c in digest):
                raise AuditError(f"{section}[{index}] has invalid SHA-256")
            pure_path = pathlib.PurePosixPath(path)
            if (
                not path or "\x00" in path or pure_path.is_absolute()
                or ".." in pure_path.parts
            ):
                raise AuditError(f"{section}[{index}] has unsafe repository path")
            raw_path = path.encode("utf-8")
            target_paths.add(raw_path)
            records.append({
                "section": section, "index": index, "path": path,
                "path_b64": base64.b64encode(raw_path).decode("ascii"),
                "expected_sha256": digest.lower(),
            })

    repo_root = repo.resolve()
    shallow_repository = (
        run_git(["rev-parse", "--is-shallow-repository"]).decode().strip() == "true"
    )
    replace_refs = run_git([
        "for-each-ref", "--format=%(refname)", "refs/replace"
    ]).decode().splitlines()
    grafts_path = pathlib.Path(
        run_git(["rev-parse", "--git-path", "info/grafts"]).decode().strip()
    )
    grafts_present = grafts_path.is_file() and grafts_path.stat().st_size > 0
    if grafts_present:
        raise AuditError(
            "legacy grafts file detected; remove or independently preserve it before forensic reconstruction"
        )

    objects = object_inventory()
    all_commits = sorted(oid for oid, kind in objects.items() if kind == "commit")
    all_blobs = sorted(oid for oid, kind in objects.items() if kind == "blob")
    observed, head_blobs = path_history(target_paths, all_commits)
    expected_digests = {r["expected_sha256"] for r in records}
    historical_path_oids = {
        item["blob_oid"]
        for path_records in observed.values()
        for item in path_records
    }
    needed_oids = set(head_blobs.values()) | historical_path_oids
    blob_hashes, digest_to_oids = hash_all_blobs(
        all_blobs, expected_digests, needed_oids
    )
    head_paths = set(head_blobs)

    reachable_raw = run_git(
        ["rev-list", "--all", "--reflog", "HEAD", "--objects"]
    )
    reachable = set()
    for line in reachable_raw.splitlines():
        if line:
            reachable.add(line.split(b" ", 1)[0].decode("ascii"))
    # rev-list emits commits, trees and blobs but not annotated tag objects.
    # Add referenced tag objects and recursively follow nested tag targets.
    tag_queue = [
        line.decode("ascii")
        for line in run_git(["for-each-ref", "--format=%(objectname)"]).splitlines()
        if line
    ]
    while tag_queue:
        oid = tag_queue.pop()
        if oid in reachable or oid not in objects:
            continue
        reachable.add(oid)
        if objects[oid] == "tag":
            tag_data = run_git(["cat-file", "tag", oid])
            target = next(
                (line[7:].decode("ascii") for line in tag_data.splitlines()
                 if line.startswith(b"object ")),
                None,
            )
            if target:
                tag_queue.append(target)
    unreachable = sorted(set(objects) - reachable)

    results = []
    for record in records:
        path = record["path"]
        raw_path = record["path"].encode("utf-8")
        expected = record["expected_sha256"]
        current = repo_root / pathlib.PurePosixPath(path)
        parent_real = current.parent.resolve()
        if not parent_real.is_relative_to(repo_root):
            raise AuditError(f"manifest path escapes repository through a symlink: {path}")
        try:
            mode = current.lstat().st_mode
            current_exists = True
            if stat.S_ISREG(mode):
                current_hash = sha256_file(current)
            elif stat.S_ISLNK(mode):
                current_hash = hashlib.sha256(os.fsencode(os.readlink(current))).hexdigest()
            else:
                current_hash = None
        except FileNotFoundError:
            current_exists = False
            current_hash = None
        history = []
        for item in observed[raw_path]:
            actual = blob_hashes.get(item["blob_oid"])
            history.append({
                **item,
                "blob_sha256": actual,
                "exact_hash": actual == expected,
                "object_reachability": (
                    "UNREACHABLE" if item["blob_oid"] in unreachable else "REACHABLE"
                ),
            })
        object_matches = digest_to_oids.get(expected, [])
        head_oid = head_blobs.get(raw_path)
        head_hash = blob_hashes.get(head_oid) if head_oid else None
        if raw_path in head_paths:
            worktree_state = (
                "MATCHES_HEAD" if current_exists and current_hash == head_hash
                else "MISSING_FROM_WORKTREE" if not current_exists
                else "MODIFIED_FROM_HEAD"
            )
        elif current_exists:
            worktree_state = "WORKTREE_ONLY"
        else:
            worktree_state = "ABSENT"
        state = classify(
            path, expected, current_exists, current_hash,
            raw_path in head_paths, history, object_matches,
            path in intentional_paths,
        )
        results.append({
            **record, **state,
            "current_exists": current_exists,
            "current_sha256": current_hash,
            "head_present": raw_path in head_paths,
            "head_blob_oid": head_oid,
            "head_blob_sha256": head_hash,
            "worktree_state": worktree_state,
            "historical_path_occurrences": len(history),
            "historical_matches": history,
            "matching_blob_oids": object_matches,
        })

    counts = {}
    for section in sections:
        counts[section] = dict(Counter(
            r["classification"] for r in results if r["section"] == section
        ))

    fsck = subprocess.run(
        ["git", "fsck", "--full"],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        env=git_environment(),
    )
    # Check the evidence file after every read-only repository check.
    manifest_after = manifest_path.read_bytes()
    manifest_hash_after = hashlib.sha256(manifest_after).hexdigest()
    if manifest_hash_before != manifest_hash_after:
        raise AuditError("original manifest changed during audit")

    return {
        "schema": SCHEMA,
        "generated_unix_time": int(time.time()),
        "repository": str(repo.resolve()),
        "head": head,
        "baseline_head": baseline_head,
        "baseline_is_ancestor": baseline_is_ancestor,
        "shallow_repository": shallow_repository,
        "history_complete": not shallow_repository,
        "replace_refs_detected": replace_refs,
        "replace_refs_disabled_for_audit": True,
        "legacy_grafts_detected": grafts_present,
        "branch": branch,
        "detached_head": branch is None,
        "worktree_dirty": bool(status),
        "worktree_status_porcelain_b64": base64.b64encode(status).decode("ascii"),
        "git_object_format": run_git(["rev-parse", "--show-object-format"]).decode().strip(),
        "manifest_path": str(manifest_path),
        "manifest_sha256_before": manifest_hash_before,
        "manifest_sha256_after": manifest_hash_after,
        "manifest_unchanged": manifest_hash_before == manifest_hash_after,
        "git_objects_total": len(objects),
        "git_commits_scanned": len(all_commits),
        "git_blobs_scanned": len(all_blobs),
        "unreachable_objects": len(unreachable),
        "fsck_exit_code": fsck.returncode,
        "fsck_stdout": fsck.stdout.decode("utf-8", "backslashreplace"),
        "fsck_stderr": fsck.stderr.decode("utf-8", "backslashreplace"),
        "inventory_counts": {name: len(rows) for name, rows in sections.items()},
        "section_classifications": counts,
        "records": results,
        "scan_complete": True,
    }


def audit(repo: pathlib.Path, manifest_path: pathlib.Path,
          expected_head: str | None,
          baseline_head: str | None = None) -> dict:
    """Run the audit without leaking a process-wide working-directory change."""
    previous_cwd = pathlib.Path.cwd()
    try:
        os.chdir(repo)
        return _audit_in_repo(
            repo.resolve(), manifest_path.resolve(),
            expected_head, baseline_head
        )
    finally:
        os.chdir(previous_cwd)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=pathlib.Path, default=pathlib.Path.cwd())
    parser.add_argument("--manifest", type=pathlib.Path, default=pathlib.Path("PROVENANCE.json"))
    parser.add_argument("--expected-head", default=None,
                        help="optional exact current HEAD assertion")
    parser.add_argument("--baseline-head", default=DEFAULT_HEAD,
                        help="required historical baseline commit; must be an ancestor of HEAD")
    parser.add_argument("--output", type=pathlib.Path, required=True)
    args = parser.parse_args()

    output = args.output.resolve()
    if output.exists():
        raise AuditError(f"refusing to overwrite existing report: {output}")
    manifest = args.manifest if args.manifest.is_absolute() else args.repo / args.manifest
    report = audit(
        args.repo.resolve(), manifest.resolve(),
        args.expected_head, args.baseline_head
    )
    payload = (json.dumps(report, indent=2, ensure_ascii=True) + "\n").encode()
    # Exclusive creation prevents races and accidental evidence replacement.
    with output.open("xb") as stream:
        stream.write(payload)
        stream.flush()
        os.fsync(stream.fileno())
    print(json.dumps({
        "status": "PASS" if (
            report["scan_complete"] and report["manifest_unchanged"]
            and report["history_complete"] and report["fsck_exit_code"] == 0
        ) else "FAIL",
        "head": report["head"],
        "baseline_head": report["baseline_head"],
        "detached_head": report["detached_head"],
        "history_complete": report["history_complete"],
        "objects": report["git_objects_total"],
        "commits": report["git_commits_scanned"],
        "blobs": report["git_blobs_scanned"],
        "fsck_exit_code": report["fsck_exit_code"],
        "report": str(output),
    }, sort_keys=True))
    return 0 if (
        report["scan_complete"]
        and report["manifest_unchanged"]
        and report["history_complete"]
        and report["fsck_exit_code"] == 0
    ) else 1


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (AuditError, OSError, ValueError, json.JSONDecodeError) as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        raise SystemExit(1)
