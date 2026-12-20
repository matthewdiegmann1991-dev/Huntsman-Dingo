# Incident compatibility registry v1

Only import approved public breach metadata. The provider label identifies the selected schema. It does not authenticate a file, validate a source claim or establish account or domain exposure.

| Format | Version | Adapter and fields | Fixture | Status | Cost and limitations |
|---|---|---|---|---|---|
| [HIBP breach object](https://haveibeenpwned.com/API/v3) | v3 | Hibp / 1, Name, BreachDate, IsVerified, DataClasses | incident::tests::replay_and_isolation | PARTIALLY SUPPORTED ([Ubuntu synthetic test](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/50665453544)) | UTF-8 object per line, 65536 bytes including newline. Eight class labels, strict TypedId names. No arrays or pretty printing. |
| JSONL, NDJSON | one object per physical line | ingest / 1 with Hibp | same fixture | PARTIALLY SUPPORTED ([Ubuntu synthetic test](https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo/actions/runs/50665453544)) | One SQLite autocommit per accepted line. No compression. |
| CSV, TSV, XML, YAML, text, email, HTML, PDF, spreadsheets, SQLite imports | unknown | none | none | UNKNOWN | No decoder |
| Syslog, STIX, TAXII envelopes, CEF, ECS, OCSF | unknown | none | none | UNKNOWN | No decoder |

## Reproduce

Use the existing private HUNTSMAN_INVESTIGATIONS_DB configuration. Set CASE_ID to an existing investigation ID. From the workspace root with a built binary on PATH run

```bash
cargo test --locked -p huntsman-dingo replay_and_isolation
huntsman-dingo incident-import-hibp "${CASE_ID:?existing investigation required}" <<'JSON'
{"Name":"Example","BreachDate":"2024-02-29","IsVerified":true,"DataClasses":["Passwords","Names"],"Token":"never-store"}
JSON
```

Repeat for one duplicate. Review the Incidents panel or GET /api/incidents on loopback. The export covers the latest 50 observations across all cases, before any browser filter. Unknown top-level fields are counted and omitted. Keep originals separately. Never supply private data in Name. No general search indexing.

A rejected line produces a failing exit after subsequent lines are processed. Previously committed rows survive interruptions. Replay the same input from the start. Uniqueness includes parser version and omitted field count. Changes append observations. No automatic conflict resolution, source independence inference or byte-offset resume. Acquisition time represents local insertion.

## Maintenance

Compare the linked schema against the fixture on each adapter change. Record field and version differences, add positive and negative examples, and rerun repository checks. Test interruption and replay on physical Android. Record input bytes, accepted and rejected rows, elapsed time, peak RSS and SQLite growth before claiming resource performance.

[SpiderFoot](https://github.com/smicallef/spiderfoot) lists CSV, JSON and GEXF export. [Maltego](https://docs.maltego.com/support/solutions/articles/15000058627-technical-data) lists XLSX, CSV, PDF and GraphML export. These are export baselines only. No comparative import benchmarks have been run.
