# Compare local evidence snapshots

Run on a host with Python 3.11+ and two UTF-8 CSV files. The audit makes no
network calls and adds no Android runtime requirement.

```sh
python3 scripts/investigations/snapshot_audit.py before.csv after.csv --cutoff 2026-06-30
python3 scripts/investigations/snapshot_audit.py a.csv b.csv --cutoff 20260630 --id-column reference --financial
python3 -B -m unittest discover -s scripts/investigations -p 'test_snapshot_audit.py' -v
```

Use the same columns in either order. Column names are trimmed and case-folded.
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
because it contains IDs and file paths. Exit 2 blocks invalid input.
Limits per snapshot are 8 MiB, 20,000 data rows, 64 columns and 200,000
data cells. The CSV parser also enforces its own field limit.

## Fault tree

Any branch can cause misplaced confidence in an evidence claim.

| Failure | Mechanism | Control and residual limitation |
| --- | --- | --- |
| False corroboration | One host appears with different case, root dot or IP spelling | Canonicalise in EntityGraph before counting. Distinct hosts can still repeat a single publisher. |
| Resource growth | BFS retained neighbours after the cap | Stop enqueuing at the cap and signal truncation. Depth remains independently bounded. |
| False absence | String dates, duplicate headers, partial or conflicting rows | Compare typed days, reject ambiguous columns and records, and separate missing IDs from eligible absences. Non-empty files may still be incomplete. |
| Wrong evidence attribution | A file changes before a second read for hashing | Hash and parse the same bounded bytes. Hashes alone cannot establish origin. |
| Misleading release result | Fake Cargo emits no compiler artifact | Model JSON discovery and direct execution. Verify rejection for absent, ambiguous, unrelated and out-of-tree executables. Synthetic checks cannot certify a device. |
