# WiGLE 2.112 source and device audit

## Evidence scope

The upstream source revision audited here is c8fb064b475cb8679e9da055b467f416835cf79a. Its release metadata identifies version 2.112, versionCode 312. This verifies the source/release artifact, not the version installed on a particular handset.

The uploaded OPPO settings screenshot is direct evidence for the visible current settings only. Preferences not visible in that screenshot are UNKNOWN on the handset, even where upstream defaults are known.

## Upstream defaults and screenshot comparison

| Preference | Upstream default | Screenshot observation |
|---|---:|---|
| Anonymous upload | OFF | ON |
| Commercial donation | OFF | OFF |
| Show current networks | ON | ON |
| Inline RSSI histograms | OFF | OFF |
| Metric units | OFF | ON |
| Network Location Provider | OFF | ON |
| Network-found sound | ON | ON |
| New-network sound | ON | ON |
| Disable toast pop-ups | OFF | OFF |
| Launch at boot | OFF | OFF |
| Battery shutdown threshold | 2% | 2% |
| Display theme | Dark | Dark |
| Battery optimisation exemption | OS-managed | Exempted |
| Circle map sizing | OFF | OFF |
| Hide individual map networks | OFF | OFF |
| Follow map bearing | OFF | UNKNOWN |
| Bluetooth scanning | ON | UNKNOWN |
| Route display | OFF | UNKNOWN |
| Route logging | OFF | UNKNOWN |
| GPS Kalman filter | ON | UNKNOWN |
| Full GNSS tracking | OFF | UNKNOWN |
| GPS timeout | 15 seconds | UNKNOWN |
| Network location timeout | 60 seconds | UNKNOWN |
| Wi-Fi scan, stationary | 3 seconds | UNKNOWN |
| Wi-Fi scan, below 8 km/h | 2 seconds | UNKNOWN |
| Wi-Fi scan, above 8 km/h | 1 second | UNKNOWN |
| GPS update interval | 1 second | UNKNOWN |
| Bluetooth scan intervals | 5 seconds per speed profile | UNKNOWN |
| Wi-Fi reset/jam interval | 90 seconds | UNKNOWN |
| Route quick-pause action | Unset | UNKNOWN |
| Display/logging MAC/OUI exclusions | Empty unless configured | UNKNOWN |

The screenshot shows empty WiGLE username/password fields. It does not establish whether account credentials are stored elsewhere or whether an authenticated session exists.

## Exact scan choices in upstream source

The scan spinner choices are 0 ms (labelled nonstop), 50, 250, 500, 750, 1,000, 1,500, 2,000, 3,000, 4,000, 5,000, 10,000, 30,000 and 60,000 ms.

The three Wi-Fi defaults are 3,000 / 2,000 / 1,000 ms for stationary / slower-than-8-km/h / faster-than-8-km/h respectively. GPS defaults to 1,000 ms; zero ties GPS updates to the current Wi-Fi scan period.

Bluetooth scanning is enabled by default. The three Bluetooth scan interval constants are each 5,000 ms.

GPS timeout choices are 15, 30, 60, 300, 1,800 and 3,600 seconds. GPS default is 15 seconds; network-location default is 60 seconds.

The 2.112 source defaults enable the GPS Kalman filter and disable full GNSS tracking. The filter modifies the location coordinates supplied to later processing; therefore retain raw exports and treat smoothed positions as transformed observations.

## Device audit procedure

Run the read-only Termux script with: bash scripts/wigle-device-audit.sh

It records Android build/device metadata, package version/permissions where Android exposes them, Wi-Fi scan-related global settings, app-ops and battery-idle whitelist status. It writes a private report and SHA-256 sidecar under the Termux home directory.

It intentionally does not read WiGLE's private SharedPreferences or application database. Those require the app's own export/UI or privileged access. Do not root the device for this audit.

## Interpretation constraints

- Android 10+ documents foreground scan request throttling of four scans per two minutes and background aggregate throttling of one scan per 30 minutes, unless the Developer Options local-testing override is enabled.
- WiGLE 2.112 registers SCAN_RESULTS_AVAILABLE_ACTION and actively calls WifiManager.startScan() on its timer using a dedicated executor.
- Its receiver checks EXTRA_RESULTS_UPDATED and skips getScanResults() when Android reports that results were not updated; this avoids treating stale scan results as fresh observations.
- The WiGLE source documents a retry/backoff path for rejected scans and explicitly notes that Deep Doze can block startScan even when battery optimisation is exempted.
- The 1/2/3-second intervals are requested scan cadences, not guaranteed hardware scan rates. Android's platform limits and OEM behaviour still apply.
- ColorOS may impose additional background restrictions.
- A scan interval is a requested cadence, not a guarantee of a fresh hardware scan or new observation.
- Never infer physical occupancy, device ownership or a person's identity from a BSSID observation.
- No preference should be changed automatically based only on upstream defaults.

## Additional Android diagnostics

The read-only device audit also queries the package's Android AppOps and Doze whitelist membership, plus the app standby bucket where the platform exposes it. A successful query that does not list the package is reported separately from a failed or blocked system query. This remains a snapshot: it does not prove that scans are fresh, that background work will be scheduled, or that ColorOS will not impose additional restrictions. No permission, AppOps, battery, or scan setting is changed by the script.
