#!/data/data/com.termux/files/usr/bin/bash
# Synthetic, offline WiGLE importer smoke test for Android AArch64 / Termux.
# Does not scan Wi-Fi, access the WiGLE app sandbox, or use real observations.
set -eu
umask 077

set -o pipefail
unset PYTHONOPTIMIZE
WIGLE_TEST_MODE=native
case "$#:${1-}" in
    0:) ;;
    1:--host) WIGLE_TEST_MODE=host ;;
    *) printf 'Usage: bash %s [--host]\n' "$0" >&2; exit 2 ;;
esac
export WIGLE_TEST_MODE
if [ "$WIGLE_TEST_MODE" = native ]; then
    if [ "$(uname -m)" != aarch64 ] || [ ! -x /system/bin/getprop ] ||
        [ -z "$(/system/bin/getprop ro.build.version.sdk)" ] ||
        ! rustc -vV | grep -qx 'host: aarch64-linux-android'; then
        echo 'BLOCKED: native Android AArch64 required. Use --host for separate host validation.' >&2
        exit 2
    fi
fi
if [ ! -f Cargo.toml ] || [ ! -d crates/huntsman-dingo ]; then
    printf 'BLOCKED: run this script from the Huntsman-Dingo repository root\n'
    exit 2
fi
command -v cargo >/dev/null 2>&1 || { printf 'BLOCKED: cargo is unavailable\n'; exit 2; }
command -v python3 >/dev/null 2>&1 || { printf 'BLOCKED: python3 is unavailable\n'; exit 2; }

tmp="$(mktemp -d "$HOME/wigle-smoke.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT INT TERM
mkdir -m 700 "$tmp/fixtures" "$tmp/vault"

bin=$(cargo build --locked --release -p huntsman-dingo --bin wigle-import --message-format=json-render-diagnostics |
    python3 -c '
import json, sys
paths = [entry["executable"] for entry in map(json.loads, sys.stdin)
         if entry.get("reason") == "compiler-artifact"
         and entry["target"]["name"] == "wigle-import" and entry.get("executable")]
if len(paths) != 1:
    sys.exit("Expected one wigle-import executable from Cargo")
print(paths[0])')
test -x "$bin"

cat > "$tmp/fixtures/sample.csv" <<'CSV'
WigleWifi-1.6,model=synthetic-fixture,release=Android15
MAC,SSID,AuthMode,FirstSeen,Channel,Frequency,RSSI,CurrentLatitude,CurrentLongitude,AltitudeMeters,AccuracyMeters,RCOIs,MfgrId,Type
aa:bb:cc:dd:ee:ff,"Fixture AP, East",[WPA2-PSK],2026-12-26 01:02:03,6,2437,-61,-27.4,153.0,22,4.5,,0,WIFI
CSV

cat > "$tmp/fixtures/sample.kml" <<'KML'
<?xml version="1.0" encoding="UTF-8"?>
<kml><Document><Placemark><name>Fixture AP</name><ExtendedData>
<Data name="mac"><value>aa:bb:cc:dd:ee:ff</value></Data>
<Data name="rssi"><value>-62</value></Data>
</ExtendedData><Point><coordinates>153.0,-27.4,22</coordinates></Point>
</Placemark></Document></kml>
KML

cat > "$tmp/fixtures/sample.gpx" <<'GPX'
<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1"><wpt lat="-27.4" lon="153.0"><ele>22</ele><time>2026-12-26T01:02:03Z</time><hdop>0.8</hdop><name>Fixture waypoint</name></wpt>
<trk><trkseg><trkpt lat="-27.4" lon="153.0"><time>2026-12-26T01:02:04Z</time></trkpt></trkseg></trk></gpx>
GPX

python3 - "$tmp/fixtures/sample.sqlite3" <<'PY'
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
db.executescript("""
CREATE TABLE network(bssid TEXT PRIMARY KEY, ssid TEXT, frequency INTEGER, capabilities TEXT, rcois TEXT, mfgrid INTEGER, type TEXT);
CREATE TABLE location(_id INTEGER PRIMARY KEY, bssid TEXT, level INTEGER, lat REAL, lon REAL, altitude REAL, accuracy REAL, time INTEGER, external INTEGER, mfgrid INTEGER);
CREATE TABLE route(_id INTEGER PRIMARY KEY, run_id INTEGER, wifi_visible INTEGER, cell_visible INTEGER, bt_visible INTEGER, lat REAL, lon REAL, altitude REAL, accuracy REAL, time INTEGER);
INSERT INTO network VALUES('aa:bb:cc:dd:ee:ff','Fixture SQLite AP',2437,'[WPA2-PSK]','',0,'WIFI');
INSERT INTO location VALUES(1,'aa:bb:cc:dd:ee:ff',-63,-27.4,153.0,22.0,4.5,1798333323000,0,0);
INSERT INTO route VALUES(1,7,2,0,0,-27.4,153.0,22.0,4.5,1798333323000);
""")
db.commit()
db.close()
PY

python3 - "$tmp/fixtures" > "$tmp/original-hashes.json" <<'PY'
import hashlib, json, pathlib, sys
root = pathlib.Path(sys.argv[1])
print(json.dumps({p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(root.iterdir())}))
PY

for file in "$tmp"/fixtures/*; do
    "$bin" "$file" --vault "$tmp/vault" --db "$tmp/derived.sqlite3" >/dev/null
done

# Snapshot content-table counts before the repeat import. import_runs is intentionally
# excluded because each invocation creates a new audit event.
python3 - "$tmp/derived.sqlite3" > "$tmp/counts-before.json" <<'PY'
import json, sqlite3, sys
db = sqlite3.connect(sys.argv[1])
tables = ["source_files", "source_tables", "source_rows", "observations", "routes"]
print(json.dumps({t: db.execute(f"SELECT COUNT(*) FROM {t}").fetchone()[0] for t in tables}))
db.close()
PY

# Repeat one import to prove content-level idempotency.
"$bin" "$tmp/fixtures/sample.csv" --vault "$tmp/vault" --db "$tmp/derived.sqlite3" >/dev/null

python3 - "$tmp" <<'PY'
import hashlib, json, pathlib, sqlite3, sys
root = pathlib.Path(sys.argv[1])
expected = json.loads((root / "original-hashes.json").read_text())
fixtures = root / "fixtures"
vault = root / "vault"
for name, digest in expected.items():
    assert hashlib.sha256((fixtures / name).read_bytes()).hexdigest() == digest, f"source changed: {name}"
    matches = list(vault.glob(digest + ".*"))
    assert len(matches) == 1, f"vault object missing or ambiguous: {name}"
    assert hashlib.sha256(matches[0].read_bytes()).hexdigest() == digest, f"vault hash mismatch: {name}"

db = sqlite3.connect(root / "derived.sqlite3")
assert db.execute("PRAGMA integrity_check").fetchone()[0] == "ok"
assert db.execute("SELECT COUNT(*) FROM source_files").fetchone()[0] == 4
assert db.execute("SELECT COUNT(*) FROM routes").fetchone()[0] == 1
joined = db.execute("SELECT ssid, rssi_dbm FROM observations WHERE source_table='location'").fetchone()
assert joined == ("Fixture SQLite AP", -63.0), joined
csv_hash = expected["sample.csv"]
csv_rows = db.execute("SELECT COUNT(*) FROM source_rows WHERE source_sha256=? AND source_table='csv'", (csv_hash,)).fetchone()[0]
assert csv_rows == 1, csv_rows
assert db.execute("SELECT COUNT(*) FROM observations WHERE source_sha256=? AND source_table='csv'", (csv_hash,)).fetchone()[0] == 1
assert db.execute("SELECT COUNT(*) FROM source_rows WHERE source_sha256=? AND source_table='csv_metadata'", (csv_hash,)).fetchone()[0] == 1

# CSV: raw timestamp remains timezone-naive; accuracy is explicit metres.
csv_fields = db.execute("SELECT bssid, bssid_normalized, rssi_dbm, latitude, longitude, accuracy_m, first_seen_raw, first_seen_utc FROM observations WHERE source_sha256=? AND source_table='csv'", (csv_hash,)).fetchone()
assert csv_fields == ("aa:bb:cc:dd:ee:ff", "aa:bb:cc:dd:ee:ff", -61.0, -27.4, 153.0, 4.5, "2026-12-26 01:02:03", None), csv_fields

# KML: verify extracted MAC, signal, coordinates and placemark name.
kml_hash = expected["sample.kml"]
kml_fields = db.execute("SELECT bssid_normalized, rssi_dbm, latitude, longitude, raw_json FROM observations WHERE source_sha256=? AND source_table='kml_placemark'", (kml_hash,)).fetchone()
assert kml_fields[:4] == ("aa:bb:cc:dd:ee:ff", -62.0, -27.4, 153.0), kml_fields
assert json.loads(kml_fields[4])["name"] == "Fixture AP", kml_fields

# GPX: verify waypoint coordinates, altitude, explicit UTC time and HDOP separation.
gpx_hash = expected["sample.gpx"]
gpx_fields = db.execute("SELECT latitude, longitude, altitude_m, first_seen_utc, hdop, accuracy_m FROM observations WHERE source_sha256=? AND source_table='wpt'", (gpx_hash,)).fetchone()
assert gpx_fields == (-27.4, 153.0, 22.0, "2026-12-26T01:02:03Z", 0.8, None), gpx_fields

# Repeat import must not add content records or alter source manifest/table data.
before = json.loads((root / "counts-before.json").read_text())
after = {t: db.execute(f"SELECT COUNT(*) FROM {t}").fetchone()[0] for t in before}
assert after == before, (before, after)
import os, platform
print(json.dumps({
    "status": "PASS",
    "architecture": platform.machine(),
    "validation_mode": os.environ["WIGLE_TEST_MODE"],
    "formats": ["SQLite", "CSV", "KML", "GPX"],
    "source_files": 4,
    "sqlite_integrity": "ok",
    "network_location_join": "PASS",
    "route_import": "PASS",
    "idempotency": "PASS",
    "field_assertions": {"SQLite": "PASS", "CSV": "PASS", "KML": "PASS", "GPX": "PASS"},
    "repeat_import_content_counts": "PASS",
    "original_and_vault_hashes": "PASS"
}, indent=2))
db.close()
PY
