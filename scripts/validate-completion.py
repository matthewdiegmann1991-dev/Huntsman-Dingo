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


CSV_HEADERS = {
    "COMPLETION-MATRIX.csv": set("subsystem implementation_status verification_status "
                                 "completion_percent evidence_sha blocker next_action".split()),
    "PARITY-MATRIX.csv": set("benchmark capability implementation_status cli_status api_status "
                             "ui_status test_status parity_status evidence_sha remaining_gap".split()),
    "INTEGRATION-REGISTER.csv": set("source_repository source_ref pr_number feature "
                                    "implementation_status test_status merged_sha remaining_action".split()),
}
BUILD_STATUSES = ("PASS", "PASS_REPORTED", "FAIL", "BLOCKED", "UNKNOWN", "NOT_TESTED",
                  "PARTIAL", "CANCELLED", "NOT_APPLICABLE")


def full_sha(value) -> bool:
    return isinstance(value, str) and re.fullmatch(r"[0-9a-fA-F]{40}|[0-9a-fA-F]{64}", value) is not None


def reject_nonstandard_constant(value: str) -> None:
    raise ValueError(f"non-standard JSON constant: {value}")


def unique_object(pairs):
    record = {}
    for key, value in pairs:
        if key in record:
            raise ValueError(f"duplicate JSON key: {key}")
        record[key] = value
    return record


def repository_file(value) -> bool:
    """Require a relative reference whose resolved file remains in this checkout."""
    if not isinstance(value, str) or not value.strip():
        return False
    relative = pathlib.Path(value)
    if relative.is_absolute() or ".." in relative.parts:
        return False
    try:
        resolved = (ROOT / relative).resolve(strict=True)
        return resolved.is_relative_to(ROOT) and resolved.is_file()
    except (OSError, RuntimeError, ValueError):
        return False


# Validate every mandatory record's location before parsing any record.
for filename in REQUIRED:
    if not repository_file(str((BASE / filename).relative_to(ROOT))):
        error(f"invalid or missing completion file: {filename}")
if ERRORS:
    for message in ERRORS:
        print(f"FAIL: {message}", file=sys.stderr)
    sys.exit(1)

for filename, headers in CSV_HEADERS.items():
    path = BASE / filename
    if not path.exists():
        continue
    with path.open(encoding="utf-8", newline="") as stream:
        reader = csv.DictReader(stream)
        if not reader.fieldnames or len(reader.fieldnames) != len(set(reader.fieldnames)):
            error(f"invalid or duplicate CSV headers: {filename}")
            continue
        if not headers.issubset(reader.fieldnames):
            error(f"missing required CSV headers: {filename}")
            continue
        for line, row in enumerate(reader, 2):
            if None in row or None in row.values():
                error(f"incorrect CSV column count: {filename}:{line}")
                continue
            for field in ("evidence_sha", "merged_sha"):
                if row.get(field) and not full_sha(row[field]):
                    error(f"invalid {field}: {filename}:{line}")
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

def validate_inventory(path: pathlib.Path) -> None:
    try:
        data = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_object,
                          parse_constant=reject_nonstandard_constant)
    except ValueError as exc:
        error(f"invalid feature inventory: {exc}")
        return
    if not isinstance(data, dict) or type(data.get("schema_version")) is not int or data["schema_version"] != 1:
        error("invalid feature inventory schema")
        return
    if not full_sha(data.get("baseline")):
        error("invalid feature inventory baseline SHA")
    features = data.get("features")
    if not isinstance(features, list) or not features:
        error("feature inventory requires a nonempty features array")
        return
    ids = set()
    for feature in features:
        if not isinstance(feature, dict):
            error("feature must be an object")
            continue
        feature_id = feature.get("id")
        if (not isinstance(feature_id, str) or not feature_id
                or feature_id != feature_id.strip() or feature_id in ids):
            error("duplicate, missing or noncanonical feature ID")
            continue
        ids.add(feature_id)
        evidence_sha = feature.get("evidence_sha", "")
        if not isinstance(evidence_sha, str) or (evidence_sha and not full_sha(evidence_sha)):
            error(f"invalid feature evidence SHA: {feature_id}")
        evidence = feature.get("evidence", [])
        valid_evidence = isinstance(evidence, list) and all(
            isinstance(reference, str) and reference.strip() for reference in evidence
        )
        if not valid_evidence:
            error(f"invalid feature evidence references: {feature_id}")
        if feature.get("verification_status") == "VERIFIED" and (
            not valid_evidence or not evidence or not full_sha(evidence_sha)
        ):
            error(f"feature verified without valid evidence reference: {feature_id}")
        for field in ("source_files", "test_files"):
            items = feature.get(field, [])
            if not isinstance(items, list):
                error(f"invalid referenced {field}: {feature_id}")
                continue
            for item in items:
                if not repository_file(item):
                    error(f"invalid or missing repository {field}: {feature_id}")


inventory = BASE / "FEATURE-INVENTORY.json"
if inventory.exists():
    validate_inventory(inventory)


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
    if not full_sha(sha):
        error(f"invalid full commit SHA: line {index}")
    for field in ("command", "status"):
        if not isinstance(record[field], str) or not record[field].strip():
            error(f"invalid {field}: line {index}")
    if record["status"] not in BUILD_STATUSES:
        error(f"unknown build status: line {index}")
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
                record = json.loads(line, object_pairs_hook=unique_object,
                                    parse_constant=reject_nonstandard_constant)
                validate_build_record(record, index)
            except ValueError as exc:
                error(f"invalid JSONL line {index}: {exc}")

if ERRORS:
    for message in ERRORS:
        print(f"FAIL: {message}", file=sys.stderr)
    sys.exit(1)
print(f"PASS: completion tracking structure ({len(REQUIRED)} files)")
