# WiGLE evidence importer

Local-first importer for WiGLE SQLite, CSV, KML and GPX exports. No upload path exists.
## Build
cargo build --locked --release -p huntsman-dingo --bin wigle-import

## Import
wigle-import INPUT --vault PRIVATE_ORIGINALS_DIR --db DERIVED_EVIDENCE.sqlite3

Originals are copied into a SHA-256 content-addressed vault with exclusive creation. On Unix/Android the vault directory is set to owner-only mode 0700 and preserved files to read-only mode 0400; the derived database is owner-only mode 0600. Existing vault objects are re-hashed before reuse. The source path is opened read-only and never written. This is write-protection and tamper evidence, not hardware WORM: the owner or root can still change permissions. The importer refuses an output database that aliases the input.

The derived database stores source manifests, discovered SQLite table schemas, raw source rows, normalised observations and route points. Re-imports are idempotent on source digest plus source-table plus source-record identity. Unknown columns remain in raw JSON. WiGLE CSV metadata headers are retained.

WiGLE's documented FirstSeen CSV value is UTC. The importer retains the exact source value and adds a UTC candidate only for the unambiguous YYYY-MM-DD HH:MM:SS form. GPX timestamps retain their original RFC3339 text. No timestamp is rewritten in source evidence.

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


## Address provenance and cross-export matching

The derived observation schema records `address_kind` (`wifi`, `bluetooth`, or unknown) when the source table or explicit source type identifies the radio technology. It also records the IEEE 802 MAC address-bit classification in `mac_address_scope`: multicast/group, locally administered unicast, or universally administered unicast candidate. A locally administered bit is evidence of local administration only; it does **not** prove that an address was randomised, identify a device, or establish ownership.

`observation_fingerprints` stores SHA-256 fingerprints for records with a valid 48-bit address and an explicit source timestamp. The fingerprint includes address, inferred radio kind, SSID, frequency, RSSI, coordinates and the unmodified timestamp. It links matching records across source files without merging, deleting, or suppressing the original observations. This is exact-field matching, not fuzzy deduplication; changes in any included field can prevent a match. Raw source records remain authoritative.


## BLE evidence and temporal cross-export correlation

Bluetooth-classified records are additionally copied into the derived `ble_observations` table. The row retains source SHA-256, source record key, raw and normalized address, address-bit scope, raw timestamp, separately qualified UTC timestamp, RSSI, transmit power, service UUIDs, manufacturer data, local name and raw JSON. The original `source_rows` and `observations` remain intact. This is an evidence index, not a claim that every source format's BLE schema is fully understood.

Cross-source matches are stored in `observation_matches` and never collapse source records:

- **confirmed** means the canonical fingerprint is identical. It is an exact data match, not proof that the physical transmitter is the same device.
- **candidate** means the normalized address and radio classification agree and both records have parseable explicit UTC timestamps within 120 seconds, but their canonical fingerprints differ. Human review is required.
- Records without valid normalized addresses, recognized radio type, or explicit parseable UTC timestamps are not time-correlated. Naive timestamps are not silently treated as UTC.
- RSSI, local name and manufacturer data remain evidence fields; RSSI differences do not silently discard observations.

The temporal SQL uses SQLite's ISO-8601 timestamp parser. Timestamp strings that SQLite cannot parse remain preserved as raw evidence but do not produce temporal matches. MAC address scope is a bit-level classification only; it cannot establish MAC randomisation, hardware identity, ownership or physical-device continuity.
