#!/usr/bin/env python3
"""Validate HUNTSMAN-DINGO file-based completion records without dependencies."""
from __future__ import annotations

import csv
import json
import pathlib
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

results = BASE / "BUILD-RESULTS.jsonl"
if results.exists():
    for index, line in enumerate(results.read_text(encoding="utf-8").splitlines(), 1):
        if line.strip():
            try:
                record = json.loads(line)
                for field in ("git_sha", "command", "exit_code", "status"):
                    if field not in record:
                        error(f"build record missing {field}: line {index}")
            except json.JSONDecodeError as exc:
                error(f"invalid JSONL line {index}: {exc}")

if ERRORS:
    for message in ERRORS:
        print(f"FAIL: {message}", file=sys.stderr)
    sys.exit(1)
print(f"PASS: completion tracking structure ({len(REQUIRED)} files)")
