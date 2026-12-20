# Incident compatibility registry v7

Only import approved public breach metadata or alias-only owned assessments. The provider label identifies the selected schema. It does not authenticate a file, validate a source claim or establish account or domain exposure.

| Format | Version | Adapter and fields | Fixture | Status | Cost and limitations |
|---|---|---|---|---|---|
| [HIBP breach object](https://haveibeenpwned.com/API/v3) | v3 | Hibp / 1, Name, BreachDate, IsVerified, DataClasses | incident::tests::replay_and_isolation | PARTIALLY SUPPORTED ([Ubuntu synthetic test](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/50665453544)) | UTF-8 object per line, 65536 bytes including newline. Eight class labels, strict TypedId names. Use catalogue mode for arrays. |
| JSONL, NDJSON | one object per physical line | ingest / 1 with Hibp | same fixture | PARTIALLY SUPPORTED ([Ubuntu synthetic test](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/50665453544)) | One SQLite autocommit per accepted line. No compression. |
| HIBP catalogue JSON | v3 | catalogue + Hibp / 1, same fields | catalogue_boundaries | PARTIALLY SUPPORTED on passing synthetic gate | 65536 bytes per item, 96 nesting levels. Structural errors stop the stream. |
| Nested JSONL, CSV, TSV | local owned-v1 | Owned / 1, fields below | owned_formats_share_identity | PARTIALLY SUPPORTED on passing synthetic gate | 65536 bytes per line. Headerless, no quoting, no multiline fields. |
| XML, YAML, text, email, HTML, PDF, spreadsheets, SQLite imports | unknown | none | none | UNKNOWN | No decoder |
| [STIX Incident](https://docs.oasis-open.org/cti/stix/v2.1/os/stix-v2.1-os.html) | 2.1 §4.6 | Stix / 1, id, created, modified, confidence, revoked | stix_version_and_privacy | PARTIALLY SUPPORTED under the synthetic gate | One UTF-8 object per line up to 65536 bytes, lowercase UUIDv4, UTC millisecond timestamps |
| [TAXII envelope](https://docs.oasis-open.org/cti/taxii/v2.1/os/taxii-v2.1-os.html) | 2.1 | Taxii, objects and more | envelope_replay_and_isolation | PARTIALLY SUPPORTED under synthetic gate | Offline single page, 256 KiB, 64 KiB per object |
| STIX Bundle | 2.1 | Bundle, type, UUIDv4 id and objects | envelope_replay_and_isolation | PARTIALLY SUPPORTED under synthetic gate | Same limits and incident subset |
| [Elastic ECS](https://www.elastic.co/docs/reference/ecs/ecs-event) | 8.11.0, 8.17.0, 9.0.0 | Ecs / 1, nested ecs.version, @timestamp, event.id, kind, category and optional severity | ecs_and_syslog_profiles | PARTIALLY SUPPORTED under synthetic gate | UTF-8 alerts, UTC milliseconds, 64 KiB per line |
| [Syslog](https://www.rfc-editor.org/rfc/rfc5424.html) | RFC 5424 v1 | unwrap_log, priority and timestamp plus ECS message | ecs_and_syslog_profiles | PARTIALLY SUPPORTED under synthetic gate | NILVALUE structured data, UTC milliseconds, ECS payload only |
| [CEF](https://learn.microsoft.com/en-us/azure/sentinel/cef-name-mapping) | 0 | Cef / 1, vendor, product, release, class, severity, externalId and rt | cef_receipt_and_replay | PARTIALLY SUPPORTED under synthetic gate | 64 KiB per line. Restricted header and two extension fields only |
| [OCSF Incident Finding](https://github.com/ocsf/ocsf-schema/blob/v1.3.0/events/findings/incident_finding.json) | 1.3.0 | Ocsf / 1, metadata.uid, product, time, activity, status, severity, suspected breach flag and finding IDs | ocsf_incident_profile | PARTIALLY SUPPORTED under synthetic gate | 64 KiB per line, 1–32 findings |

## Reproduce

Use the existing private HUNTSMAN_INVESTIGATIONS_DB configuration. Set CASE_ID to an existing investigation ID. From the workspace root with a built binary on PATH run

```bash
cargo test --locked -p huntsman-dingo replay_and_isolation
huntsman-dingo incident-import-hibp "${CASE_ID:?existing investigation required}" <<'JSON'
{"Name":"Example","BreachDate":"2024-02-29","IsVerified":true,"DataClasses":["Passwords","Names"],"Token":"never-store"}
JSON
```

Repeat for one duplicate. Review the Incidents panel or GET /api/incidents on loopback. The export covers the latest 50 observations across all cases, before any browser filter. Unknown top-level fields are counted and omitted. Keep originals separately. Never supply private data in Name. No general search indexing.

A rejected line produces a failing exit after subsequent lines are processed. Previously committed rows survive interruptions. Replay the same input from the start. Uniqueness includes parser version and omitted field count. Changes append observations. No automatic conflict resolution, source independence inference or checkpointing for ordinary line-based stdin. Acquisition time represents local insertion.

## Catalogue and owned evidence

Use incident-import-catalogue with an existing case ID and a UTF-8 HIBP array on standard input. Whitespace between elements and nested properties are accepted. Earlier delimited records stay committed if framing fails. Replay after repairing the document. The parser does not trust MIME labels.

Use incident-import-owned with the same case argument for local assessments. Supply aliases only, never account addresses or secrets. The positional columns in order are schema, incident, date, organisation, service, account status, domain status, remediation, report ID and positive revision. Account and domain status accept exposed, clear or unknown. Remediation accepts open, resolved or unknown. Extra fields fail validation. JSON and delimited forms normalise identically.

```bash
printf '%s\n' 'owned-v1,I1,2024-01-01,Org,Mail,exposed,unknown,open,R1,1' |
  huntsman-dingo incident-import-owned "${CASE_ID:?existing investigation required}"
cargo test --locked -p huntsman-dingo incident::tests
```

Relationships are one-hop projections per observation, computed at read time. A resolved revision does not erase a prior exposure. No ownership verification or independent corroboration occurs.

## Report history

Use incident-import-stix with the case ID and JSONL on stdin. Only unmarked Incident objects are accepted. The required name is validated then omitted and counted, along with unknown properties. Free text, extensions and references are not retained. Changes to omitted fields may normalise identically. For containers use the page importer below. STIX modified orders report versions. Revocation does not establish remediation. Source confidence never establishes independent confirmation.

GET /api/incidents adds a derived assessment to each row. For owned assessments the greatest numeric revision per report within each case, provider and incident supersedes earlier entries, regardless of import order. Divergent current revisions of the same report, inconsistent dates or opposing explicit statuses in the same service and organisation flag conflicts. Unknown statuses do not contradict a known status. A later correction triggers recomputation on read. Original observations remain available in SQLite.

The dashboard returns 50 rows. Each history lookup reads at most 129 observations through the existing uniqueness index and reports unknown beyond 128. This is a count limit, not a measured Android memory guarantee. Tests include revision_order_and_conflicts and stix_version_and_privacy. The local schema is not a vendor export standard.

## Local event imports

Run incident-import-ecs with an existing investigation ID and stdin, or choose ECS alerts in the dashboard. Use approved exports with opaque event IDs only. Nested JSON is required. No flattened ECS fields. Categories are limited to authentication, iam, intrusion_detection, malware, network, file, process, configuration and web. Version checks are a local allowlist, not certification of entire ECS releases. Messages, user data and transport identifiers are omitted. Omitted field counts refer to JSON keys at the three parsed levels. Source severity is unscaled. Alerts cannot confirm exposure.

Distinct transport metadata produces separate observations of the same event ID. Exact normalised replay is suppressed. No independent corroboration is inferred. Data that differs only in excluded fields can coalesce.

## CEF and OCSF profiles

Select CEF or OCSF on the dashboard, or use incident-import-cef or incident-import-ocsf followed by an existing investigation ID. Supply one UTF-8 record per line. Use approved exports with opaque IDs. Vendor and product names must be simple aliases accepted by TypedId. Both profiles require 13-digit Unix milliseconds. No general search indexing.

CEF accepts bare CEF:0 or the restricted RFC 5424 wrapper above. Use numeric severity 0–10 and exactly externalId and rt in either order. Escapes, additional extension keys and repeated keys are rejected. Event name is validated and omitted. Receipt time does not establish occurrence time.

OCSF accepts nested JSON class 2005, category 2, activity 1–3 with matching type UID, status 1–5 and severity 0–6. This local profile requires metadata.uid and product name plus vendor_name. Finding titles are required but omitted. The metadata UID identifies the event. No linkage between separate events is inferred. Closure describes a ticket only. Omitted field counts cover titles and unknown keys at parsed levels.

## Mobile batch imports

Choose a matching format for a file up to 256 KiB. The same loopback request checks apply to all eight modes. Each upload commits accepted rows together. Malformed array framing rolls back the whole upload. Rejected lines and unsupported objects do not prevent other valid records from committing. Read the result counts. CLI line imports retain per-row commits. See mobile_batch_rollback_and_replay.

## Import a local page

Open the dashboard at the IPv4 loopback address. Under Incident observations choose Import incident evidence and select TAXII page or STIX bundle, enter an existing investigation ID and select a file. Alternatively run this command with the file on standard input.

```bash
huntsman-dingo incident-import-page "${CASE_ID:?existing investigation required}"
```

The profile requires a nonempty objects array, rejects unknown envelope keys and uses content instead of extensions. The dashboard sends one same-origin POST with an explicit case header. No remote TAXII requests occur. More pages must be supplied individually. The opaque next token is discarded. Bundle ID is returned in the receipt only. Source objects are normalised by the existing STIX parser and share deduplication with JSONL. The original document stays outside the database. SHA-256 receipts are stored.

Malformed framing or a database error rolls back the page. Unsupported objects count as rejections and accepted siblings commit together. Check the counts even after a successful HTTP response. CLI exits unsuccessfully on partial acceptance. Replaying a page is safe after an interrupted response. Test with cargo test --locked -p huntsman-dingo envelope_replay_and_isolation.

## Source receipts and recovery

All dashboard modes, the CLI page importer and the explicit file command store SHA-256 over exact input bytes using ring 0.17.14. Batch receipts, links to accepted observations (including duplicates), and observations commit together in the existing investigations database. The dashboard and JSON export show at most eight recent batch links per observation. These links do not prove authenticity or independence. Previously imported observations have no source links until replay. Keep original documents separately.

For a regular file of line-oriented records, choose owned, hibp, stix, ecs, cef or ocsf. For example, with CASE_ID and REPORT set, run

```bash
huntsman-dingo incident-import-file "${CASE_ID:?}" owned "${REPORT:?}"
```

Repeat the command after interruption. The first pass hashes the document and up to 4096 batches. Each batch ends on a line boundary at about 192–256 KiB. Records exceeding 65536 bytes including line endings fail preflight. The second pass verifies each batch before writing. Unchanged committed batches skip parsing and insertion, but still incur read and hashing cost. A changed document receives a separate identity. Recovery is scoped to case, mode, document and offset. File version v1 fixes these boundaries and parser semantics. Bump the file mode version if they change.

Skipped counts previously accepted records, including duplicate input rows. Rejections persist on replay. Omitted-field counts describe newly parsed batches only. If a source changes while being read, earlier verified batches can remain committed. Use stable files and preserve originals. No byte-offset checkpointing for arrays, envelopes or streaming stdin. Repeated uploads share a receipt and retain its first acquisition time.

Regression tests document_digest_and_lineage and checkpoint_interruption_and_change cover known SHA-256 output, rollback, replay, changed input and case separation.

## Maintenance

Compare the linked schema against the fixture on each adapter change. Record field and version differences, add positive and negative examples, and rerun repository checks. Test interruption and replay on physical Android. Record input bytes, accepted and rejected rows, elapsed time, peak RSS and SQLite growth before claiming resource performance.

[SpiderFoot](https://github.com/smicallef/spiderfoot) lists CSV, JSON and GEXF export. [Maltego](https://docs.maltego.com/support/solutions/articles/15000058627-technical-data) lists XLSX, CSV, PDF and GraphML export. These are export baselines only. No comparative import benchmarks have been run.
