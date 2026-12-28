# Compare local evidence snapshots

Use the installed Rust CLI on two regular UTF-8 CSV files. The audit runs
locally without Python, network access, database changes or a system clock
dependency. The explicit cutoff makes the analysis reproducible.

```sh
huntsman-dingo snapshot-audit before.csv after.csv --cutoff 2026-06-30
huntsman-dingo snapshot-audit a.csv b.csv --cutoff 20260630 --id-column reference --financial
```

For example, consider two records in the earlier file.

```csv
id,valid_from,expiry_date
A,2021-01-01,2025-12-31
B,2021-01-01,2027-01-01
```

If the later export contains only A, unchanged, at the June 2026 cutoff,
`retained_expired_ids` contains A. The missing and eligible absent lists
contain only B. This distinguishes continued publication from validity.
Neither the presence of A nor the absence of B establishes operational usage,
revocation, payment or intent. The audit relies on dates supplied in CSV,
and does not extract or authenticate credentials or signatures.

### Independent reference

The optional host tool uses Python 3.11+ and a separate CSV parser, calendar
and decimal implementation. Linux CI compares full JSON reports from the
release binary against this reference on shared fixtures, including seeded
comparisons against independently constructed ID sets.

```sh
python3 scripts/investigations/snapshot_audit.py before.csv after.csv --cutoff 2026-06-30
python3 scripts/investigations/snapshot_audit.py a.csv b.csv --cutoff 20260630 --id-column reference --financial
python3 -B -m unittest discover -s scripts/investigations -p 'test_snapshot_audit.py' -v
```

Use the same columns in either order. Column names are trimmed and lowercased
in Rust. Use ASCII column names for portable matching with Python case folding.
Data values can be multilingual.
Provide one stable ID per record, unique across all groups and currencies in
both snapshots. IDs preserve case and leading zeroes. Automatic selection
requires exactly one of `id`, `record_id` or `order_id`. If keys are local to
a provider, construct a stable namespaced ID upstream. Do not infer identity
from similar names. Optional `group` and `currency` partition prior records.

Optional `valid_from` and `expiry_date` use inclusive calendar days. The
same cutoff applies to both files. An absent start is open. A missing expiry
column allows ordinary snapshot comparison. A blank expiry in an existing
column has unknown validity and is excluded from eligible counts. A date
within the expiry window cannot establish authenticity or current usage.

Use `--financial` for exact comparisons of non-negative `authorised` and
`executed` amounts in a three-letter `currency`. Only positive outstanding
balances qualify. Use plain decimals up to 38 integer and 18 fractional digits.
The audit performs no currency conversions. Include `expiry_date` for an
expiry filter. The financial profile rejects blank expiry values if present.

The JSON reports all missing, added and changed IDs independently of the
eligible cohort counts. Each excluded prior ID has a reason. Reappearance is by ID alone, including changed rows.
PASS means a completed comparison. Coverage remains UNKNOWN because the
inputs cannot establish whether a dataset is complete. Review source receipts
and changed fields before drawing conclusions. Protect the output as private
because it contains IDs and file paths. Invalid snapshots produce a BLOCKED JSON error on
stderr without a report (Rust exit 1, Python exit 2). Check exit status before
consuming output.
Limits per snapshot are 8 MiB, 20,000 data rows, 64 columns and 200,000
data cells. The native parser caps names at 128 UTF-8 bytes and fields at
131,072 bytes. Use doubled quotes within quoted fields, including multiline
values. Rust rejects stray quotes in unquoted fields. Python counts field
length in characters and may accept looser quoting. Use the native parser
for release decisions.

## Fault tree

Any branch can cause misplaced confidence in an evidence claim.

| Failure | Mechanism | Control and residual limitation |
| --- | --- | --- |
| False corroboration | One host appears with different case, root dot or IP spelling | Canonicalise in EntityGraph before counting. Distinct hosts can still repeat a single publisher. |
| Resource growth | BFS retained neighbours after the cap | Stop enqueuing at the cap and signal truncation. Depth remains independently bounded. |
| False absence | String dates, duplicate headers, partial or conflicting rows | Compare typed days, reject ambiguous columns and records, and separate missing IDs from eligible absences. Non-empty files may still be incomplete. |
| Wrong evidence attribution | A file changes before a second read for hashing | Hash and parse the same bounded bytes. Hashes alone cannot establish origin. |
| Misleading release result | Fake Cargo emits no compiler artifact | Model JSON discovery and direct execution. Verify rejection for absent, ambiguous, unrelated and out-of-tree executables. Synthetic checks cannot certify a device. |
