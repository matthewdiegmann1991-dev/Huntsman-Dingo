#!/data/data/com.termux/files/usr/bin/bash
# Read-only OPPO/Android/WiGLE package audit. Does not alter app or system settings.
set -u
set -o pipefail
umask 077

stamp="$(date -u +%Y%m%dT%H%M%SZ 2>/dev/null || printf 'unknown-time')"
out="${1:-$HOME/wigle-device-audit-$stamp}"
mkdir -p "$out" || exit 1
chmod 700 "$out" 2>/dev/null || true
report="$out/device-audit.txt"

run() {
    label="$1"
    shift
    printf '\n===== %s =====\n' "$label"
    if [ "$#" -eq 0 ]; then
        printf 'status=UNKNOWN reason=no-command\n'
        return
    fi
    "$@" 2>&1
    rc=$?
    printf 'exit_code=%s\n' "$rc"
    if [ "$rc" -eq 0 ]; then printf 'status=OBSERVED\n'; else printf 'status=UNKNOWN_OR_BLOCKED\n'; fi
}

{
    printf 'AUDIT_TYPE=READ_ONLY\n'
    printf 'AUDIT_UTC=%s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || printf unknown)"
    printf 'TERMUX_USER=%s\n' "${USER:-unknown}"
    run "DEVICE_MODEL" /system/bin/getprop ro.product.model
    run "DEVICE_MANUFACTURER" /system/bin/getprop ro.product.manufacturer
    run "ANDROID_RELEASE" /system/bin/getprop ro.build.version.release
    run "ANDROID_SDK" /system/bin/getprop ro.build.version.sdk
    run "BUILD_FINGERPRINT" /system/bin/getprop ro.build.fingerprint
    run "KERNEL_ARCHITECTURE" uname -m
    run "KERNEL" uname -a

    printf '\n===== WIGLE_PACKAGE_PATH =====\n'
    if [ -x /system/bin/pm ]; then
        /system/bin/pm path net.wigle.wigleandroid 2>&1
        printf 'exit_code=%s\n' "$?"
    else
        printf 'status=BLOCKED reason=pm_unavailable\n'
    fi

    printf '\n===== WIGLE_PACKAGE_METADATA =====\n'
    if [ -x /system/bin/dumpsys ]; then
        package_dump="$(/system/bin/dumpsys package net.wigle.wigleandroid 2>&1)"
        package_rc=$?
        printf 'dumpsys_exit_code=%s\n' "$package_rc"
        if [ "$package_rc" -eq 0 ]; then
            printf '%s\n' "$package_dump" |
                grep -E 'Package \[|versionCode=|versionName=|firstInstallTime=|lastUpdateTime=|requested permissions:|install permissions:|runtime permissions:|ACCESS_FINE_LOCATION|ACCESS_COARSE_LOCATION|ACCESS_WIFI_STATE|CHANGE_WIFI_STATE|BLUETOOTH_SCAN|BLUETOOTH_CONNECT|FOREGROUND_SERVICE|POST_NOTIFICATIONS' ||
                printf 'status=UNKNOWN reason=no_matching_package_metadata\n'
        else
            printf 'status=UNKNOWN_OR_BLOCKED\n%s\n' "$package_dump"
        fi
    else
        printf 'status=BLOCKED reason=dumpsys_unavailable\n'
    fi

    printf '\n===== WIFI_SCAN_GLOBAL_SETTINGS =====\n'
    if [ -x /system/bin/settings ]; then
        /system/bin/settings list global 2>&1 |
            grep -iE 'wifi.*scan|scan.*wifi|wifi.*thrott' ||
            printf 'status=UNKNOWN reason=no_matching_global_setting_exposed\n'
    else
        printf 'status=BLOCKED reason=settings_unavailable\n'
    fi

    printf '\n===== WIGLE_APP_OPS =====\n'
    if [ -x /system/bin/cmd ]; then
        /system/bin/cmd appops get net.wigle.wigleandroid 2>&1
        printf 'exit_code=%s\n' "$?"
    else
        printf 'status=BLOCKED reason=cmd_unavailable\n'
    fi

    printf '\n===== DEVICE_IDLE_WHITELIST =====\n'
    if [ -x /system/bin/dumpsys ]; then
        idle_dump="$(/system/bin/dumpsys deviceidle whitelist 2>&1)"
        idle_rc=$?
        printf 'dumpsys_exit_code=%s\n' "$idle_rc"
        if [ "$idle_rc" -ne 0 ]; then
            printf 'status=UNKNOWN_OR_BLOCKED\n%s\n' "$idle_dump"
        elif printf '%s\n' "$idle_dump" | grep -Fq 'net.wigle.wigleandroid'; then
            printf 'status=WHITELISTED\n'
            printf '%s\n' "$idle_dump" | grep -F 'net.wigle.wigleandroid'
        else
            printf 'status=NOT_WHITELISTED\n'
        fi
    else
        printf 'status=BLOCKED reason=dumpsys_unavailable\n'
    fi

    printf '\n===== APP_STANDBY_BUCKET =====\n'
    if [ -x /system/bin/am ]; then
        /system/bin/am get-standby-bucket net.wigle.wigleandroid 2>&1
        printf 'exit_code=%s\n' "$?"
    else
        printf 'status=BLOCKED reason=am_unavailable\n'
    fi

    printf '\n===== AUDIT_LIMITATIONS =====\n'
    printf '%s\n' \
      'This script does not read private WiGLE SharedPreferences or its private SQLite database.' \
      'Android app sandbox permissions normally prevent Termux from reading those files without root or an app-provided export.' \
      'It does not start Wi-Fi scans, collect nearby BSSIDs/SSIDs, change permissions, change scan throttling, or change battery settings.' \
      'Settings not exposed by Android package/system interfaces must be recorded from the WiGLE UI and remain UNKNOWN here.'
} > "$report" 2>&1

if command -v sha256sum >/dev/null 2>&1; then
    if (cd "$out" && sha256sum "$(basename "$report")" > "$(basename "$report").sha256"); then
        chmod 600 "$report" "$report.sha256" 2>/dev/null || true
    else
        printf 'Integrity check: FAIL (manifest creation failed)\n' >&2
        exit 1
    fi
    if (cd "$out" && sha256sum -c "$(basename "$report").sha256"); then
        printf 'Integrity check: PASS\n'
    else
        printf 'Integrity check: FAIL\n' >&2
        exit 1
    fi
else
    chmod 600 "$report" 2>/dev/null || true
    printf 'Integrity check: UNKNOWN (sha256sum unavailable)\n' >&2
fi
printf 'Audit report: %s\n' "$report"
if [ -f "$report.sha256" ]; then printf 'SHA-256 manifest: %s\n' "$report.sha256"; fi
