#!/usr/bin/env python3
"""Fail-closed, dependency-free audit of order continuity between two CSV exports.

Input columns: order_id, group, expiry_date, authorised, executed, currency.
Dates ISO YYYY-MM-DD; money parsed as Decimal. All rows represent one quarter.
Use --cutoff for the next quarter's final date. Multiple rows per order are
rejected when material fields disagree. Missing IDs and invalid values fail.
"""
import argparse
import csv
import hashlib
import json
from collections import Counter
from decimal import Decimal, InvalidOperation
from pathlib import Path

CYBER = frozenset(("G44", "G45", "G96"))
REQUIRED = ("order_id", "group", "expiry_date", "authorised", "executed", "currency")


def load(path):
    records = {}
    with open(path, newline="", encoding="utf-8-sig") as handle:
        reader = csv.DictReader(handle)
        if not reader.fieldnames or not set(REQUIRED).issubset(reader.fieldnames):
            raise ValueError(f"{path}: missing required columns")
        for line, row in enumerate(reader, 2):
            order = (row["order_id"] or "").strip()
            if not order.isdigit() or len(order) != 10:
                raise ValueError(f"{path}:{line}: invalid order ID")
            try:
                authorised = Decimal(row["authorised"])
                executed = Decimal(row["executed"])
            except (InvalidOperation, TypeError) as exc:
                raise ValueError(f"{path}:{line}: invalid money") from exc
            if not authorised.is_finite() or not executed.is_finite() or authorised < 0 or executed < 0:
                raise ValueError(f"{path}:{line}: invalid monetary bounds")
            group = (row["group"] or "").strip()
            currency = (row["currency"] or "").strip().upper()
            expiry = (row["expiry_date"] or "").strip()
            from datetime import date
            try:
                date.fromisoformat(expiry)
            except ValueError as exc:
                raise ValueError(f"{path}:{line}: invalid ISO date") from exc
            if not group or not currency:
                raise ValueError(f"{path}:{line}: missing classification or currency")
            value = (group, expiry, authorised, executed, currency)
            if order in records and records[order] != value:
                raise ValueError(f"{path}:{line}: conflicting duplicate {order}")
            records[order] = value
    return records


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def audit(prior, later, cutoff):
    from datetime import date
    date.fromisoformat(cutoff)
    result = {}
    for label, predicate in (
        ("cyber", lambda group: group in CYBER),
        ("other", lambda group: group not in CYBER),
    ):
        eligible = {
            order for order, (group, expiry, authorised, executed, currency) in prior.items()
            if predicate(group) and currency == "ILS" and expiry >= cutoff and authorised > executed
        }
        seen = eligible & later.keys()
        result[label] = {
            "eligible": len(eligible), "reappeared": len(seen),
            "absent": len(eligible - seen),
            "absent_ids": sorted(eligible - seen),
        }
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("prior_csv")
    parser.add_argument("later_csv")
    parser.add_argument("--cutoff", required=True, help="Next quarter end, YYYY-MM-DD")
    args = parser.parse_args()
    prior = load(args.prior_csv)
    later = load(args.later_csv)
    result = {
        "status": "PASS",
        "method": "order-ID set intersection; not proof of non-payment",
        "cutoff": args.cutoff,
        "sources": [
            {"path": str(Path(p)), "sha256": sha256(p)}
            for p in (args.prior_csv, args.later_csv)
        ],
        "counts": audit(prior, later, args.cutoff),
    }
    print(json.dumps(result, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
