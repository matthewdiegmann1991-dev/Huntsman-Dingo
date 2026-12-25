# WiGLE evidence importer

Local-first importer for WiGLE SQLite, CSV, KML and GPX exports. No upload path exists.
## Build
cargo build --locked --release -p huntsman-dingo --bin wigle-import

## Import
wigle-import INPUT --vault PRIVATE_ORIGINALS_DIR --db DERIVED_EVIDENCE.sqlite3

Originals are copied into a SHA-256 content-addressed vault with exclusive creation. On Unix/Android the vault directory is set to owner-only mode 0700 and preserved files to read-only mode 0400; the derived database is owner-only mode 0600. Existing vault objects are re-hashed before reuse. The source path is opened read-only and never written. This is write-protection and tamper evidence, not hardware WORM: the owner or root can still change permissions. The importer refuses an output database that aliases the input.

The derived database stores source manifests, discovered SQLite table schemas, raw source rows, normalised observations and route points. Re-imports are idempotent on source digest plus source-table plus source-record identity. Unknown columns remain in raw JSON. WiGLE CSV metadata headers are retained.

WiGLE's documented FirstSeen CSV value is UTC, but the importer currently takes a deliberately conservative normalisation approach: it copies a value into first_seen_utc only when the source text carries an explicit Z designator. The timezone-naive CSV FirstSeen value is retained exactly in first_seen_raw and is not promoted into first_seen_utc. GPX timestamps retain their original RFC3339 text. No timestamp is rewritten in source evidence.

SQLite imports use read-only mode, run quick_check, enumerate tables and columns dynamically, preserve all table rows, and join the standard WiGLE location.bssid field to network metadata when available. Original SQLite remains authoritative.

KML and GPX extraction is deliberately conservative. DTD/entity declarations are rejected. Extracted records are analytical derivatives, not replacements for the original XML. The parser is not a full XML schema validator.

## Evidence handling
- Keep the vault and derived database private and outside the Git checkout.
- Never commit observations, exports, BSSIDs, SSIDs or precise coordinates.
- SHA-256 identifies bytes; it does not prove collection time, location or collector identity.
- Preserve raw timestamps, RSSI, coordinates and accuracy alongside normalised values.
- Do not infer network ownership or a person's presence from a detected BSSID.

## Device audit boundary
This importer cannot inspect WiGLE's private Android SharedPreferences or change device settings. Exact installed values require an on-device audit or screenshots. Upstream source defaults are not evidence of the values configured on a particular handset.
## Android AArch64 smoke test

From the repository root on the OPPO/Termux device, run:

bash scripts/wigle-termux-smoke-test.sh

The script builds the native binary, generates synthetic SQLite/CSV/KML/GPX fixtures, checks the derived database, network/location join, route extraction, content-addressed vault hashes and repeat-import idempotency. It does not start Wi-Fi scans, read WiGLE private app data, use real observations, or change device settings. Temporary fixtures and the derived database are removed at exit. This is a local acceptance test; it has not been run until executed on the handset.

The derived observation schema keeps the original BSSID text and a separate canonical lowercase colon-delimited BSSID when the value is a valid 48-bit MAC. GPX HDOP is stored separately as a dimensionless value; it is never mislabeled as accuracy in metres. Explicit non-UTC timestamp offsets and timezone-naive timestamps remain in the raw timestamp and are not copied into the UTC-normalised field. Only timestamps explicitly marked with Z are currently populated in first_seen_utc; numeric SQLite epoch values remain unchanged in the raw field pending a schema-specific, verified epoch-unit conversion. Only explicit AccuracyMeters fields and WiGLE SQLite location.accuracy values are normalised to metres; ambiguous XML accuracy fields remain in raw source data.

## Refactor hardening notes

The importer reads from an opened source-file handle and compares the handle metadata before and after acquisition. It rejects a derived database that aliases the source (including Unix hard links), refuses symlink/special-file database destinations, and creates new Unix database files with owner-only permissions. Existing derived databases are tightened to mode 0600 before opening. SQLite source connections use read-only/query-only mode and disable trusted-schema execution. Database contention has a bounded five-second busy timeout.

Route coordinates are normalised only when both latitude and longitude are within geographic bounds. Invalid source coordinate values remain in the raw JSON record and are not silently presented as valid positions. These protections do not make the importer a full XML parser or a fully streaming importer. SQLite table rows are now processed incrementally, avoiding a second in-memory copy of each large table; the network metadata join index remains in memory. Source bytes are still buffered for hashing and vault preservation, while CSV/XML parsing retains parsed records in memory, all bounded by the 512 MiB source limit. Large exports can therefore still require substantial free RAM on Android.

Run `bash scripts/test-wigle-audit-manifest.sh` to verify relative-path manifest generation and tamper detection. The workflow runs this regression on isolated `refactor/wigle-integration-*` branches.
