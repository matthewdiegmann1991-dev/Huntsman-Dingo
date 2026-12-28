# Compare local evidence snapshots

Use the installed Rust CLI on two regular UTF-8 CSV files. The audit runs
locally without Python, network access, database changes or a system clock
dependency. The explicit cutoff makes the analysis reproducible.

```sh
huntsman-dingo snapshot-audit before.csv after.csv --cutoff 2026-06-30
huntsman-dingo snapshot-audit a.csv b.csv --cutoff 20260630 --id-column reference --financial
```

## Review the exceptions first

```sh
huntsman-dingo snapshot-audit before.csv after.csv --cutoff 2026-06-30 --summary
```

The summary contains counts, comparison settings and input relation. It omits
file paths, hashes, IDs, field names, group labels and raw values. Small counts
can still reveal information. Without the flag, the JSON also contains this
same `summary`, the two receipts, full cohort details and `review` ID lists.

1. Check `input_relation` first. `identical_bytes` and `equivalent_records`
   distinguish an exact replay from equal normalised content. Neither proves
   independent collection. For `disjoint_ids`, check ID namespaces and export
   scope before interpreting missing rows. `overlapping_ids` means only that
   there is at least one common ID and a difference.
2. Inspect `cohorts_all_eligible_absent` relative to `cohorts_with_eligible`.
   A cohort is a prior group and currency pair. The flag requires at least
   one eligible prior ID and no such ID anywhere later. Cross-cohort moves
   count as reappearances but do not increase `same_cohort_reappeared`.
3. Compare expiry removals, retained expired IDs and expiry changes into
   the current window. Both files use the same cutoff. These are changes in
   reported metadata, not independent verification of a renewal.
4. With `--financial`, compare `executed_decreases` to `comparable_balances`.
   Compare every shared ID with unchanged group and currency, including
   previously settled or expired rows. Moves remain separate for review.
   A decrease alone does not establish a reversal, fraud or payment.
   Without financial mode the two counts are zero because the check is off.

Counts may overlap. Do not add them into a risk score. For a chain of
comparisons, retain the detailed report privately and supply its later
receipt (`sources[1].sha256`) when that file becomes the next baseline.

```sh
huntsman-dingo snapshot-audit after.csv next.csv --cutoff 2026-09-30 --prior-sha256 "$EXPECTED_SHA256"
```

The optional pin checks exact bytes, including line endings, before reading the
next file. Obtain the digest from a trusted earlier receipt. It cannot prove
the origin or completeness of either export. Preserve the same options and
ID namespace between comparisons.

## Worked example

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
