#!/usr/bin/env python3
"""Compare two local UTF-8 CSV snapshots. No network or third-party modules."""
import argparse
import csv
import hashlib
import io
import json
import re
import sys
from collections import Counter
from datetime import date
from decimal import Decimal
from pathlib import Path

MAX_BYTES = 8 * 1024 * 1024
MAX_ROWS = 20_000
MAX_COLUMNS = 64
MAX_CELLS = 200_000
MONEY = {"authorised", "executed", "currency"}
DATES = {"expiry_date", "valid_from"}


def calendar_day(value):
    if not re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}|[0-9]{8}", value):
        raise ValueError("expected YYYY-MM-DD or YYYYMMDD")
    return date.fromisoformat(value)


def amount(value):
    if not re.fullmatch(r"[0-9]{1,38}(?:\.[0-9]{1,18})?", value):
        raise ValueError("expected non-negative decimal amount")
    return Decimal(value)


def parse(path, key, financial):
    # Hash the very bytes parsed, even if the original path is later replaced.
    if not path.is_file():
        raise ValueError("expected regular file")
    with path.open("rb") as source:
        raw = source.read(MAX_BYTES + 1)
    if len(raw) > MAX_BYTES:
        raise ValueError("snapshot exceeds byte limit")
    reader = csv.reader(io.TextIOWrapper(io.BytesIO(raw), encoding="utf-8-sig",
                                         newline=""), strict=True)
    fields = [s.strip().casefold() for s in next(reader, [])]
    if not fields or len(fields) > MAX_COLUMNS or any(not s.isprintable() or not s for s in fields):
        raise ValueError("missing, empty or excessive columns")
    if len(fields) != len(set(fields)):
        raise ValueError("duplicate column")
    if not key:
        candidates = set(fields) & {"id", "record_id", "order_id"}
        if len(candidates) != 1:
            raise ValueError("specify a unique --id-column")
        key = candidates.pop()
    if key not in fields or key in DATES or (financial and key in MONEY):
        raise ValueError("invalid ID column")
    if financial and not MONEY.issubset(fields):
        raise ValueError("financial mode requires authorised, executed and currency")
    rows = {}
    count = 0
    for count, values in enumerate(reader, 1):
        if count > MAX_ROWS or count * len(fields) > MAX_CELLS:
            raise ValueError("snapshot exceeds row or cell limit")
        if len(values) != len(fields) or any("\0" in v for v in values):
            raise ValueError(f"line {reader.line_num}: invalid row shape or NUL")
        row = dict(zip(fields, values))
        identity = row[key]
        if not identity or identity != identity.strip() or not identity.isprintable():
            raise ValueError(f"line {reader.line_num}: invalid ID")
        for name in DATES & row.keys():
            if row[name]:
                row[name] = calendar_day(row[name])
            elif financial and name == "expiry_date":
                raise ValueError("missing financial expiry_date")
        if row.get("valid_from") and row.get("expiry_date") and row["valid_from"] > row["expiry_date"]:
            raise ValueError("reversed validity interval")
        if financial:
            for name in ("authorised", "executed"):
                row[name] = amount(row[name])
            if not re.fullmatch("[a-zA-Z]{3}", row["currency"]):
                raise ValueError("invalid currency code format")
            row["currency"] = row["currency"].upper()
        if "group" in row and not row["group"].strip():
            raise ValueError("empty group")
        if identity in rows and rows[identity] != row:
            raise ValueError(f"line {reader.line_num}: conflicting duplicate ID")
        rows[identity] = row
    if not count:
        raise ValueError("empty snapshot cannot establish coverage")
    receipt = {"path": str(path), "sha256": hashlib.sha256(raw).hexdigest(),
               "rows": count, "unique": len(rows), "duplicates": count - len(rows)}
    return rows, key, set(fields), receipt


def validity(row, cutoff):
    if row.get("valid_from") and row["valid_from"] > cutoff:
        return "not_yet_valid"
    if not row.get("expiry_date"):
        return "unknown"
    return "expired" if row["expiry_date"] < cutoff else "within_expiry"


def compare(prior, later, cutoff, key=None, financial=False, prior_sha256=None, summary=False):
    day = calendar_day(cutoff)
    before, key, fields, first = parse(prior, key.strip().casefold() if key else None, financial)
    if prior_sha256 is not None:
        if not re.fullmatch(r"[a-fA-F0-9]{64}", prior_sha256):
            raise ValueError("invalid prior digest")
        if first["sha256"] != prior_sha256.lower():
            raise ValueError("prior snapshot digest mismatch")
    after, _, other_fields, second = parse(later, key, financial)
    if fields != other_fields:
        raise ValueError("snapshot schemas differ")
    shared = before.keys() & after.keys()
    moved = {i for i in shared if any(before[i].get(k) != after[i].get(k)
                                      for k in ("group", "currency"))}
    comparable = shared - moved if financial else set()
    review = {
        "moved_ids": sorted(moved),
        "comparable_balances": len(comparable),
        "executed_decrease_ids": sorted(
            i for i in comparable if after[i]["executed"] < before[i]["executed"]),
        "expiry_removed_ids": sorted(
            i for i in shared if before[i].get("expiry_date") and not after[i].get("expiry_date")),
        "expired_to_current_window_ids": sorted(
            i for i in shared if validity(before[i], day) == "expired"
            and validity(after[i], day) == "within_expiry"),
    }
    cohorts = {}
    changes = {}
    exclusion = {}
    for identity, row in sorted(before.items()):
        current = after.get(identity)
        cohort = (row.get("group"), row.get("currency"))
        stats = cohorts.setdefault(cohort, {"total": 0, "eligible": 0, "reappeared": 0,
                                            "absent": 0, "absent_ids": []})
        stats.setdefault("same_cohort_reappeared", 0)
        stats["total"] += 1
        if current is not None and row != current:
            changes[identity] = sorted(k for k in fields if row[k] != current[k])
        state = validity(row, day)
        if state in {"not_yet_valid", "expired"} or ("expiry_date" in fields and state == "unknown"):
            exclusion[identity] = state
            continue
        if financial and row["authorised"] <= row["executed"]:
            exclusion[identity] = "no_positive_balance"
            continue
        stats["eligible"] += 1
        if current is None:
            stats["absent"] += 1
            stats["absent_ids"].append(identity)
        else:
            stats["reappeared"] += 1
            if identity not in moved:
                stats["same_cohort_reappeared"] += 1
    for stats in cohorts.values():
        stats["all_eligible_absent"] = stats["absent"] == stats["eligible"] > 0
    relation = "overlapping_ids"
    if first["sha256"] == second["sha256"]:
        relation = "identical_bytes"
    elif before == after:
        relation = "equivalent_records"
    elif not shared:
        relation = "disjoint_ids"
    result = {
        "review": review,
        "schema": 1, "status": "PASS", "cutoff": day.isoformat(), "id_column": key,
        "financial": financial, "sources": [first, second],
        "scope": "ID continuity in supplied snapshots only; completeness and cause unknown",
        "coverage": "UNKNOWN",
        "validity": [dict(Counter(validity(r, day) for r in data.values()))
                     for data in (before, after)],
        "retained_expired_ids": sorted(
            identity for identity in before.keys() & after.keys()
            if validity(after[identity], day) == "expired"
        ),
        "added_ids": sorted(after.keys() - before.keys()),
        "missing_ids": sorted(before.keys() - after.keys()),
        "changed_fields": changes,
        "excluded_from_prior_cohorts": exclusion,
        "cohorts": [{"group": g, "currency": c, **stats}
                    for (g, c), stats in sorted(cohorts.items())],
    }

    counts = {
        "schema": 1, "status": "PASS", "coverage": "UNKNOWN", "cutoff": day.isoformat(),
        "financial": financial, "input_relation": relation, "shared": len(shared),
        "unchanged": len(shared) - len(changes), "changed": len(changes),
        "added": len(result["added_ids"]), "missing": len(result["missing_ids"]),
        "eligible": len(before) - len(exclusion),
        "eligible_absent": len(set(result["missing_ids"]) - exclusion.keys()),
        "cohorts_with_eligible": sum(s["eligible"] > 0 for s in cohorts.values()),
        "cohorts_all_eligible_absent": sum(s["all_eligible_absent"] for s in cohorts.values()),
        "moved": len(moved), "retained_expired": len(result["retained_expired_ids"]),
        "expiry_removed": len(review["expiry_removed_ids"]),
        "expired_to_current_window": len(review["expired_to_current_window_ids"]),
        "comparable_balances": len(comparable),
        "executed_decreases": len(review["executed_decrease_ids"]),
    }
    if summary:
        return counts
    result["summary"] = counts
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("prior_csv", type=Path)
    parser.add_argument("later_csv", type=Path)
    parser.add_argument("--cutoff", required=True, help="Inclusive calendar day (YYYY-MM-DD)")
    parser.add_argument("--id-column", help="Stable identifier, auto-detected if unambiguous")
    parser.add_argument("--summary", action="store_true", help="Only print aggregate counts")
    parser.add_argument("--prior-sha256", help="Verify an earlier snapshot receipt")
    parser.add_argument("--financial", action="store_true",
                        help="Validate money and restrict eligibility to authorised > executed")
    args = parser.parse_args()
    try:
        report = compare(args.prior_csv, args.later_csv, args.cutoff,
                         args.id_column, args.financial, args.prior_sha256, args.summary)
    except (OSError, ValueError, csv.Error) as error:
        print(json.dumps({"status": "BLOCKED", "error": str(error)}), file=sys.stderr)
        return 2
    print(json.dumps(report, sort_keys=True, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
