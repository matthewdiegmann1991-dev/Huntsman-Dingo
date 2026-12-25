#!/data/data/com.termux/files/usr/bin/bash
# Regression for relative-path audit manifests and tamper detection.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/wigle-audit-manifest.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT INT TERM
OUT="$TMP/audit"

bash "$ROOT/scripts/wigle-device-audit.sh" "$OUT" >"$TMP/audit.log" 2>&1

test -s "$OUT/device-audit.txt"
test -s "$OUT/device-audit.txt.sha256"
grep -Fq 'Integrity check: PASS' "$TMP/audit.log"
(
    cd "$OUT"
    sha256sum -c device-audit.txt.sha256
)

# A modified report must fail verification against the preserved sidecar.
printf '\nTAMPER-TEST\n' >> "$OUT/device-audit.txt"
if (cd "$OUT" && sha256sum -c device-audit.txt.sha256 >/dev/null 2>&1); then
    echo "FAIL: tampered report passed manifest verification" >&2
    exit 1
fi

echo "WIGLE_AUDIT_MANIFEST_REGRESSION=PASS"
