# Incident evidence compatibility registry
Registry version: 2 (2026-12-21). Evidence level: SOURCE-INSPECTED; Rust CI #42 PASSED ON UBUNTU; NOT NATIVE-VERIFIED.

This registry describes narrow implemented parser profiles in `crates/huntsman-dingo/src/incident.rs`, not blanket provider interoperability. A parser's existence does not establish acceptance against a provider's latest official export, successful device execution, or complete preservation of source fields.

| Format / provider profile | Version / adapter | Accepted subset | Compatibility | Fixture and verification | Limitations |
|---|---|---|---|---|---|
| Have I Been Pwned breach metadata | `hibp-v3/1`, `Hibp` | Name, BreachDate, IsVerified, limited DataClasses | PARTIALLY SUPPORTED | Source-inspected; current external schema and physical Termux test unverified | Rejects other data classes; omitted fields counted, not preserved |
| Owned exposure | `owned-v1/1`, `Owned` | Restricted JSON, simple CSV/TSV without quoting | PARTIALLY SUPPORTED | Source-inspected; physical Termux unverified | Not general RFC 4180 CSV; owned profile only |
| STIX | `stix-2.1/1`, `Stix` | Individual incident objects with strict timestamps | PARTIALLY SUPPORTED | Source-inspected; external schema verification outstanding | Not a general STIX bundle/TAXII client; markings rejected |
| Elastic Common Schema | `ecs-alert/1`, `Ecs` | Alert profile, versions 8.11.0, 8.17.0, 9.0.0 | PARTIALLY SUPPORTED | Source-inspected; external schema verification outstanding | Restricted event categories; other fields counted, not retained |
| Common Event Format | `cef-0/1`, `Cef` | CEF:0 with externalId and rt | PARTIALLY SUPPORTED | Source-inspected; external schema verification outstanding | Escaping and additional extensions rejected |
| Open Cybersecurity Schema Framework | `ocsf-1.3.0/1`, `Ocsf` | Incident Finding class profile | PARTIALLY SUPPORTED | Source-inspected; external schema verification outstanding | Narrow class/version; additional fields counted |
| JSON array catalogue | `catalogue` | Incremental framing for bounded JSON elements | PARTIALLY SUPPORTED | Source-inspected; device memory test outstanding | Not arbitrary JSON documents |
| JSONL / NDJSON | Generic record framing | Must be checked per import route | UNVERIFIED | No format-wide interoperability established | Adapter-specific acceptance |
| XML, YAML, email, HTML, PDF, XLSX, SQLite external databases, TAXII | None established in inspected incident parser | None established | UNKNOWN | No device verification | Requires bounded adapters and security review |

## Required evidence for promotion to SUPPORTED
1. Link authoritative schema/version documentation, date checked and licensing requirements.
2. Record exact adapter source revision and deterministic positive/negative fixtures.
3. Demonstrate supported-field roundtrip, rejected-field diagnostics, and no silent loss.
4. Test malformed input, oversize records, duplicate reports, conflict resolution, interrupted import and transactional recovery.
5. Record physical Android AArch64 Termux revision, commands, exit codes, elapsed time, peak RSS, SQLite growth and actual UI/API checks.
6. Promote status only for the precise version and subset tested.

## Known architecture constraints
- The existing incident store is `hd_incident_v1`, linked to investigations. Do not introduce a competing store.
- The existing `/api/graph` route reads bounded persisted incident relationships when the opt-in investigation SQLite store is configured; explicit `include_synthetic=true` selects the synthetic fixture. The integration passed Ubuntu Rust CI run #42 at commit `a943f95a48240236c09b8446f9e3cf33cf811382`, including its investigation-scoping regression test. This is not evidence of physical Android or Chrome acceptance.
- `ignored_fields` is a count, not lossless preservation. Do not treat it as complete provenance.
- Current HTTP import endpoint has a bounded page limit; that does not prove streaming upload for arbitrary large files.
- Authentication secrets, raw credentials and restricted records must never be indexed in general-purpose incident search.
- Native release status: UNKNOWN until a physical Termux acceptance receipt is attached.

## Next implementation acceptance
Extend the current module incrementally: typed versioned source metadata, digest-backed original-document references, field-level unsupported-data diagnostics, safe incremental import checkpoints, and additional persisted graph relationships. Preserve existing routes and tests. No new runtime language or cloud dependency.

## Validation ledger

| Surface | Evidence | Result | Limit |
|---|---|---|---|
| Ubuntu Rust CI | [GitHub Actions run #42](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/50672572144), commit `a943f95a48240236c09b8446f9e3cf33cf811382` | PASS: fmt, locked metadata, check, clippy, tests, release, source revision | Linux runner; no Android Bionic acceptance |
| Documentation update | [GitHub Actions run #43](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/50673063929) | PENDING at time of registry edit | Do not infer result before workflow completion |
| Physical Termux | No native execution receipt for current main | UNKNOWN | Build, 16 KiB ELF inspection, peak RSS, localhost API, Chrome UI unverified |
| External provider schemas | No current authoritative provider-version fixture verification attached | UNVERIFIED | No provider promoted to SUPPORTED |

