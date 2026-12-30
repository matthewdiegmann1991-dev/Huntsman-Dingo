#!/data/data/com.termux/files/usr/bin/bash
# Offline adversarial WiGLE v3.4 BLE/Wi-Fi correlation test.
# Uses synthetic exports only; never scans or accesses the WiGLE app sandbox.
set -Eeuo pipefail
umask 077

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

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
command -v cargo >/dev/null 2>&1 || { echo 'BLOCKED: cargo unavailable' >&2; exit 2; }
command -v python3 >/dev/null 2>&1 || { echo 'BLOCKED: python3 unavailable' >&2; exit 2; }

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

python3 - "$bin" <<'PY'
import csv
import hashlib
import json
import pathlib
import sqlite3
import subprocess
import sys
import tempfile

binary = pathlib.Path(sys.argv[1])
with tempfile.TemporaryDirectory(prefix="wigle-v34-adversarial-") as td:
    root = pathlib.Path(td)
    exports = root / "exports"
    vault = root / "vault"
    exports.mkdir(mode=0o700)
    vault.mkdir(mode=0o700)
    db_path = root / "derived.sqlite3"

    records = {
        "ble-a.csv": ("BLE", "02:11:22:33:44:55", "2026-12-26T01:00:00Z", "-60", "sensor"),
        "ble-b.csv": ("BLE", "02:11:22:33:44:55", "2026-12-26T01:01:00Z", "-63", "sensor"),
        "ble-rotated.csv": ("BLE", "06:11:22:33:44:99", "2026-12-26T01:00:30Z", "-60", "sensor"),
        "ble-malformed.csv": ("BLE", "not-a-mac", "2026-12-26T01:00:30Z", "-60", "sensor"),
        "ble-naive-time.csv": ("BLE", "02:11:22:33:44:55", "2026-12-26 01:00:30", "-60", "sensor"),
        "wifi-same-address.csv": ("WIFI", "02:11:22:33:44:55", "2026-12-26T01:00:30Z", "-60", "sensor"),
    }

    originals = {}
    for name, row in records.items():
        path = exports / name
        with path.open("w", newline="", encoding="utf-8") as f:
            f.write("WigleWifi-1.6,model=synthetic-v34-fixture,release=Android15\n")
            writer = csv.writer(f)
            writer.writerow(["Type", "Address", "Timestamp", "RSSI", "LocalName"])
            writer.writerow(row)
        originals[name] = hashlib.sha256(path.read_bytes()).hexdigest()
        subprocess.run(
            [str(binary), str(path), "--vault", str(vault), "--db", str(db_path)],
            check=True, stdout=subprocess.DEVNULL,
        )

    db = sqlite3.connect(db_path)
    assert db.execute("PRAGMA integrity_check").fetchone()[0] == "ok"
    ble_count = db.execute("SELECT COUNT(*) FROM ble_observations").fetchone()[0]
    assert ble_count == 5, f"all BLE source rows retained, got {ble_count}"
    observation_count = db.execute("SELECT COUNT(*) FROM observations").fetchone()[0]
    assert observation_count == 6, f"all source observations retained, got {observation_count}"

    candidates = db.execute(
        "SELECT COUNT(*) FROM observation_matches WHERE match_status='candidate'"
    ).fetchone()[0]
    confirmed = db.execute(
        "SELECT COUNT(*) FROM observation_matches WHERE match_status='confirmed'"
    ).fetchone()[0]
    assert candidates == 1, f"only same-address BLE pair within 120s should be candidate; got {candidates}"
    assert confirmed == 0, f"different timestamps/RSSI must not be confirmed; got {confirmed}"

    # Rotating address, malformed address, naive timestamp, and cross-radio address
    # must not create additional candidate/confirmed matches.
    rows = db.execute(
        "SELECT address_raw, address_normalized, observed_raw, observed_utc FROM ble_observations"
    ).fetchall()
    assert len(rows) == 5
    malformed = db.execute(
        "SELECT COUNT(*) FROM ble_observations WHERE address_raw='not-a-mac' AND address_normalized IS NULL"
    ).fetchone()[0]
    assert malformed == 1, "malformed BLE address must remain preserved but uncorrelated"
    naive = db.execute(
        "SELECT COUNT(*) FROM ble_observations WHERE observed_raw='2026-12-26 01:00:30' AND observed_utc IS NULL"
    ).fetchone()[0]
    assert naive == 1, "timezone-naive timestamp must not be promoted to UTC"

    # Every original export and content-addressed vault object must remain byte-identical.
    for name, digest in originals.items():
        source = exports / name
        assert hashlib.sha256(source.read_bytes()).hexdigest() == digest, f"source changed: {name}"
        objects = list(vault.glob(digest + ".*"))
        assert len(objects) == 1, f"vault object missing/ambiguous: {name}"
        assert hashlib.sha256(objects[0].read_bytes()).hexdigest() == digest, f"vault hash mismatch: {name}"

    import os, platform
    print(json.dumps({
        "status": "PASS",
        "architecture": platform.machine(),
        "validation_mode": os.environ["WIGLE_TEST_MODE"],
        "synthetic_exports": len(records),
        "ble_records_preserved": ble_count,
        "all_observations_preserved": observation_count,
        "candidate_matches": candidates,
        "confirmed_matches": confirmed,
        "rotating_address_false_positive": "NONE",
        "malformed_address_retained": "PASS",
        "timezone_naive_timestamp_not_UTC": "PASS",
        "wifi_ble_cross_radio_false_positive": "NONE",
        "source_and_vault_sha256": "PASS",
        "sqlite_integrity": "ok"
    }, indent=2))
    db.close()
PY
