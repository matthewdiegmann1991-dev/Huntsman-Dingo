#!/usr/bin/env python3
"""Validate HUNTSMAN-DINGO file-based completion records without dependencies."""
from __future__ import annotations

import csv
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
BASE = ROOT / "docs" / "completion"
REQUIRED = [
    "PROJECT-STATUS.md", "COMPLETION-MATRIX.csv", "PARITY-MATRIX.csv",
    "NEXT-ACTION.md", "FEATURE-INVENTORY.json", "MILESTONES.md",
    "BUILD-RESULTS.jsonl", "INTEGRATION-REGISTER.csv",
    "RELEASE-ACCEPTANCE.md", "CHANGELOG.md",
]
ERRORS: list[str] = []


def error(message: str) -> None:
    ERRORS.append(message)


for filename in REQUIRED:
    if not (BASE / filename).is_file():
        error(f"missing: {filename}")

for filename in ("COMPLETION-MATRIX.csv", "PARITY-MATRIX.csv", "INTEGRATION-REGISTER.csv"):
    path = BASE / filename
    if not path.exists():
        continue
    with path.open(encoding="utf-8", newline="") as stream:
        reader = csv.DictReader(stream)
        if not reader.fieldnames or len(reader.fieldnames) != len(set(reader.fieldnames)):
            error(f"invalid or duplicate CSV headers: {filename}")
        for line, row in enumerate(reader, 2):
            if None in row:
                error(f"extra CSV columns: {filename}:{line}")
            for key in ("completion_percent",):
                if key in row and row[key]:
                    try:
                        number = float(row[key])
                        if not 0 <= number <= 100:
                            raise ValueError("outside range")
                    except ValueError:
                        error(f"invalid percentage: {filename}:{line}")
            if row.get("verification_status") == "VERIFIED" and not row.get("evidence_sha"):
                error(f"VERIFIED without evidence: {filename}:{line}")
            if row.get("parity_status") in ("PARITY", "EXCEEDS") and not row.get("evidence_sha"):
                error(f"parity without evidence: {filename}:{line}")

inventory = BASE / "FEATURE-INVENTORY.json"
if inventory.exists():
    data = json.loads(inventory.read_text(encoding="utf-8"))
    features = data.get("features", [])
    ids = [feature.get("id") for feature in features]
    if len(ids) != len(set(ids)) or any(not x for x in ids):
        error("duplicate or missing feature IDs")
    for feature in features:
        if feature.get("verification_status") == "VERIFIED" and not feature.get("evidence"):
            error(f"feature verified without evidence: {feature.get('id')}")
        for field in ("source_files", "test_files"):
            for item in feature.get(field, []):
                if not (ROOT / item).is_file():
                    error(f"missing referenced {field}: {item}")

def unique_object(pairs):
    record = {}
    for key, value in pairs:
        if key in record:
            raise ValueError(f"duplicate JSON key: {key}")
        record[key] = value
    return record


def validate_build_record(record, index: int) -> None:
    if not isinstance(record, dict):
        error(f"build record must be an object: line {index}")
        return
    required = ("git_sha", "command", "exit_code", "status")
    missing = [field for field in required if field not in record]
    if missing:
        error(f"build record missing {', '.join(missing)}: line {index}")
        return
    sha = record["git_sha"]
    if not isinstance(sha, str) or not re.fullmatch(r"[0-9a-fA-F]{40}|[0-9a-fA-F]{64}", sha):
        error(f"invalid full commit SHA: line {index}")
    for field in ("command", "status"):
        if not isinstance(record[field], str) or not record[field].strip():
            error(f"invalid {field}: line {index}")
    code = record["exit_code"]
    if code is not None and type(code) is not int:
        error(f"exit code must be integer or null: line {index}")
    if record["status"] in ("PASS", "PASS_REPORTED") and (
        type(code) is not int or code != 0
    ):
        error(f"pass status requires integer exit code zero: line {index}")


results = BASE / "BUILD-RESULTS.jsonl"
if results.exists():
    for index, line in enumerate(results.read_text(encoding="utf-8").splitlines(), 1):
        if line.strip():
            try:
                record = json.loads(line, object_pairs_hook=unique_object)
                validate_build_record(record, index)
            except ValueError as exc:
                error(f"invalid JSONL line {index}: {exc}")

if ERRORS:
    for message in ERRORS:
        print(f"FAIL: {message}", file=sys.stderr)
    sys.exit(1)
print(f"PASS: completion tracking structure ({len(REQUIRED)} files)")
