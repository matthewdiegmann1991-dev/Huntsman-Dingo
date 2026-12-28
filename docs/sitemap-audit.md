# Audit publication metadata offline

Use this command to review the quality of one local XML export or the changes
between two comparable exports. It never downloads files, follows entries,
generates targets or sends content elsewhere. No URL list is emitted.

```bash
huntsman-dingo sitemap-audit archive.xml --as-of 2026-12-28
huntsman-dingo sitemap-audit archive.xml later.xml --as-of 2026-12-28 --prior-sha256 "$EXPECTED_SHA256"
```

Obtain the optional pin from a trusted earlier receipt. The digest binds
the exact bytes parsed including line endings, not the publisher's identity.
The required day is a reproducible comparison boundary. It is independent
of the filesystem clock. The caller supplies file order and collection context.

## Interpret the counts

1. Check kind and input relation. A URL list describes entries. An index
   describes references to child documents. No child content is assumed.
   Identical bytes indicate replay. Equivalent metadata means the same
   unique decoded locations and supported date states with no unresolved
   conflicts or invalid dates. Ordering, extensions and duplicate counts
   may differ. Disjoint files need a scope check before interpreting omissions.
2. For each receipt, entries equal unique plus duplicates. Unique equals
   missing + invalid + conflicting + date_only + timestamp. These are counts
   of unique locations. A conflicting duplicate takes precedence over the
   other categories. Conflicts never vote, even when one date is repeated.
   Future is a subset of date_only and timestamp relative to the as-of day.
3. For two files, prior unique equals shared plus omitted. Later unique
   equals shared plus added. Shared is partitioned into advanced, regressed,
   equal, precision_changed, date_added, date_removed, both_missing and
   uncertain. Invalid or conflicting inputs are uncertain. Compare full
   timestamps by instant. Compare calendar days only to other calendar days.
4. An earlier date warrants review of the source exports. A date omitted
   from metadata does not mean content was removed. A reported modification
   time does not establish when a page was collected, whether it changed,
   whether it exists now, or whether its content remains valid.

PASS means the supported comparison completed. Coverage is always UNKNOWN.
The program does not infer completeness, independence of publishers, identity,
authority, credential validity or intent. Keep receipts private if counts or
file digests could reveal sensitive context.

## Supported input

The [Sitemaps protocol](https://www.sitemaps.org/protocol.html) defines the
XML vocabulary and optional lastmod field. This is a bounded audit profile,
not a complete XML schema or site conformance validator.

- Local regular UTF-8 XML files, up to 8 MiB, 400,000 XML nodes and
  50,000 entries each. No compressed inputs. A larger file needs an
  independently prepared smaller export. Never silently sample.
- Standard namespace and direct urlset/url or sitemapindex/sitemap
  children. Each entry needs one plain loc. At most one plain lastmod.
  DTD declarations are disabled. Extension fields are ignored.
- Compare trimmed, XML-decoded location text exactly. Lowercase http or
  https schemes, a host and fewer than 2,048 characters are required.
  Credentials, fragments, whitespace and backslashes are unsupported.
  Aliases, redirects and differing query order are not resolved.
- Use calendar dates (YYYY-MM-DD) or RFC 3339 timestamps with T, a
  known offset and up to nine fractional digits. Timestamps use UTC for
  the future-day check. Unsupported dates count as invalid. Date precision
  changes do not imply a change of chronological order.
- Invalid structure, mismatched kinds, empty inventory, pin failure or
  oversize input blocks the comparison. Check exit status before using stdout.

## Reproduce the independent checks

```bash
cargo run --locked -p xtask -- gate full
export HUNTSMAN_AUDIT_BINARY="$PWD/target/verification/release/huntsman-dingo"
python3 -B -m unittest discover -s scripts/investigations -p 'test_sitemap_audit.py' -v
```

Synthetic fixtures only. A separate XML parser and calendar library check
generated comparisons. The boundary test reverses 50,000 entries and changes
one date. A host run cannot certify Android performance.
