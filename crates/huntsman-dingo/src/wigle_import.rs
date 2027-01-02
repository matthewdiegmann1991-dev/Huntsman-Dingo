#![forbid(unsafe_code)]

use ring::digest::{digest, SHA256};
use rusqlite::{Connection, OpenFlags, params, types::ValueRef};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const MAX_INPUT: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind { Sqlite, Csv, Kml, Gpx }
impl Kind {
    fn label(self) -> &'static str {
        match self { Self::Sqlite => "sqlite", Self::Csv => "csv", Self::Kml => "kml", Self::Gpx => "gpx" }
    }
}
#[derive(Default)]
struct Stats { rows: u64, inserted: u64, tables: u64, routes: u64 }
pub fn run(args: impl Iterator<Item = OsString>) -> Result<()> {
    let args: Vec<OsString> = args.collect();
    if args.len() < 5 { return Err("usage: wigle-import INPUT --vault PRIVATE_DIR --db DERIVED.sqlite3".into()); }
    let input = PathBuf::from(&args[0]);
    let mut vault = None; let mut db = None; let mut i = 1;
    while i < args.len() {
        let key = args[i].to_string_lossy();
        let value = args.get(i + 1).ok_or("missing option value")?;
        match key.as_ref() { "--vault" => vault = Some(PathBuf::from(value)), "--db" => db = Some(PathBuf::from(value)), _ => return Err(format!("unknown option: {key}").into()) }
        i += 2;
    }
    let report = import_path(&input, &vault.ok_or("missing --vault")?, &db.ok_or("missing --db")?)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn sha256(bytes: &[u8]) -> String {
    digest_hex(digest(&SHA256, bytes))
}

fn digest_hex(value: ring::digest::Digest) -> String {
    value.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}
fn open_derived(path: &Path, input: &Path, vault_object: &Path) -> Result<Connection> {
    #[cfg(unix)]
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};

    let source = input.canonicalize()?;
    let saved = vault_object.canonicalize()?;
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        let entry = PathBuf::from(name);
        let metadata = match fs::symlink_metadata(&entry) {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        if !metadata.is_file() {
            return Err("derived database and sidecars must be regular files".into());
        }
        #[cfg(unix)]
        if metadata.nlink() != 1 {
            return Err("derived database or sidecar has multiple links".into());
        }
        let resolved = entry.canonicalize()?;
        if resolved == source || resolved == saved {
            return Err("derived database or sidecar overlaps evidence".into());
        }
    }

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let handle = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            OpenOptions::new().read(true).write(true).open(path)?
        }
        Err(e) => return Err(e.into()),
    };
    #[cfg(unix)]
    {
        check_destination_handle(path, &handle, false)?;
        handle.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    // Use a literal filename and require the checked file to still exist.
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let db = Connection::open_with_flags(path, flags)?;
    #[cfg(unix)]
    check_destination_handle(path, &handle, false)?;
    drop(handle);
    Ok(db)
}

fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}
fn detect(path: &Path, bytes: &[u8]) -> Result<Kind> {
    if bytes.starts_with(b"SQLite format 3\0") { return Ok(Kind::Sqlite); }
    match path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "csv" => Ok(Kind::Csv), "kml" => Ok(Kind::Kml), "gpx" => Ok(Kind::Gpx),
        "sqlite" | "sqlite3" | "db" => Err("SQLite extension present but file signature is invalid".into()),
        _ => Err("unsupported input: expected SQLite signature or .csv/.kml/.gpx extension".into()),
    }
}
#[cfg(unix)]
fn check_destination_handle(path: &Path, file: &File, directory: bool) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let entry = fs::symlink_metadata(path)?;
    let opened = file.metadata()?;
    if (entry.dev(), entry.ino()) != (opened.dev(), opened.ino())
        || (directory && !opened.is_dir())
        || (!directory && (!opened.is_file() || opened.nlink() != 1))
    {
        return Err("destination is linked, replaced or has an invalid type".into());
    }
    Ok(())
}

fn same_source_identity(left: &fs::Metadata, right: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        left.dev() == right.dev() && left.ino() == right.ino()
    }
    #[cfg(not(unix))]
    {
        left.len() == right.len() && left.modified().ok() == right.modified().ok()
    }
}

#[cfg(unix)]
fn source_metadata_changed(before: &fs::Metadata, after: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    !same_source_identity(before, after)
        || before.len() != after.len()
        || before.mtime() != after.mtime()
        || before.mtime_nsec() != after.mtime_nsec()
        || before.ctime() != after.ctime()
        || before.ctime_nsec() != after.ctime_nsec()
}

fn stream_hash(reader: impl Read, length: u64) -> Result<String> {
    let mut context = ring::digest::Context::new(&SHA256);
    let mut buffer = [0; 16 * 1024];
    let mut limited = reader.take(length + 1);
    loop {
        let count = limited.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        context.update(&buffer[..count]);
    }
    if limited.limit() != 1 {
        return Err("unexpected evidence length".into());
    }
    Ok(digest_hex(context.finish()))
}

#[cfg(test)]
fn preserve_original(input: &Path, vault: &Path, bytes: &[u8], hash: &str) -> Result<PathBuf> {
    preserve_reader(input, vault, bytes, bytes.len() as u64, hash).map(|(path, _)| path)
}

fn preserve_reader(input: &Path, vault: &Path, reader: impl Read, length: u64, hash: &str) -> Result<(PathBuf, File)> {
    #[cfg(unix)]
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    fs::create_dir_all(vault)?;
    if !fs::symlink_metadata(vault)?.is_dir() {
        return Err("vault must be a directory, not a symbolic link".into());
    }
    #[cfg(unix)]
    let directory = File::open(vault)?;
    #[cfg(unix)]
    {
        check_destination_handle(vault, &directory, true)?;
        directory.set_permissions(fs::Permissions::from_mode(0o700))?;
    }
    let ext = input.extension().and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && s.len() <= 12 && s.bytes().all(|b| b.is_ascii_alphanumeric())).unwrap_or("bin");
    let target = vault.join(format!("{hash}.{ext}"));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    match options.open(&target) {
        Ok(mut file) => {
            let copied = std::io::copy(&mut reader.take(length + 1), &mut file);
            let synced = copied.as_ref().ok().filter(|&&n| n == length).map(|_| file.sync_all());
            if !matches!(synced, Some(Ok(()))) {
                drop(file);
                let _ = fs::remove_file(&target);
                let copied = copied?;
                if copied != length {
                    return Err("unexpected evidence length".into());
                }
                return Err("failed to sync vault evidence".into());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    let entry = fs::symlink_metadata(&target)?;
    if !entry.is_file() || entry.len() != length {
        return Err("invalid vault object type or size".into());
    }
    let mut file = File::open(&target)?;
    #[cfg(unix)]
    check_destination_handle(&target, &file, false)?;
    if stream_hash(&mut file, length)? != hash {
        return Err("vault collision or modified original".into());
    }
    #[cfg(unix)]
    {
        check_destination_handle(vault, &directory, true)?;
        check_destination_handle(&target, &file, false)?;
        file.set_permissions(fs::Permissions::from_mode(0o400))?;
    }
    std::io::Seek::rewind(&mut file)?;
    Ok((target, file))
}
fn init_db(db: &Connection) -> Result<()> {
    db.pragma_update(None, "foreign_keys", "ON")?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS source_files(
           source_sha256 TEXT PRIMARY KEY, original_path TEXT NOT NULL, original_name TEXT NOT NULL,
           media_type TEXT NOT NULL, byte_length INTEGER NOT NULL, imported_unix INTEGER NOT NULL,
           vault_path TEXT NOT NULL, source_record_count INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS source_tables(
           source_sha256 TEXT NOT NULL, table_name TEXT NOT NULL, columns_json TEXT NOT NULL,
           row_count INTEGER NOT NULL, PRIMARY KEY(source_sha256,table_name)
         );
         CREATE TABLE IF NOT EXISTS source_rows(
           source_sha256 TEXT NOT NULL, source_table TEXT NOT NULL, source_record INTEGER NOT NULL,
           raw_json TEXT NOT NULL, PRIMARY KEY(source_sha256,source_table,source_record)
         );
         CREATE TABLE IF NOT EXISTS observations(
           source_sha256 TEXT NOT NULL, record_key TEXT NOT NULL, source_table TEXT NOT NULL,
           source_record INTEGER NOT NULL, network_id TEXT, bssid TEXT, bssid_normalized TEXT, ssid TEXT, auth_mode TEXT,
           first_seen_raw TEXT, first_seen_utc TEXT, channel TEXT, frequency_mhz REAL, rssi_dbm REAL,
           address_kind TEXT, mac_address_scope TEXT,
           latitude REAL, longitude REAL, altitude_m REAL, accuracy_m REAL, hdop REAL, rcois TEXT, mfgr_id TEXT,
           record_type TEXT, raw_json TEXT NOT NULL,
           PRIMARY KEY(source_sha256,record_key)
         );
         CREATE TABLE IF NOT EXISTS routes(
           source_sha256 TEXT NOT NULL, source_record INTEGER NOT NULL, run_id TEXT,
           latitude REAL, longitude REAL, altitude_m REAL, accuracy_m REAL, time_raw TEXT,
           wifi_visible TEXT, cell_visible TEXT, bt_visible TEXT, raw_json TEXT NOT NULL,
           PRIMARY KEY(source_sha256,source_record)
         );
         CREATE INDEX IF NOT EXISTS observations_bssid ON observations(bssid);
         CREATE INDEX IF NOT EXISTS observations_time ON observations(first_seen_utc);
         CREATE INDEX IF NOT EXISTS observations_location ON observations(latitude,longitude);
         CREATE TABLE IF NOT EXISTS observation_fingerprints(
           fingerprint_sha256 TEXT NOT NULL, source_sha256 TEXT NOT NULL, record_key TEXT NOT NULL,
           PRIMARY KEY(fingerprint_sha256,source_sha256,record_key)
         );
         CREATE INDEX IF NOT EXISTS observation_fingerprints_lookup ON observation_fingerprints(fingerprint_sha256);
         CREATE TABLE IF NOT EXISTS ble_observations(
           source_sha256 TEXT NOT NULL, record_key TEXT NOT NULL, address_raw TEXT, address_normalized TEXT,
           address_scope TEXT, observed_raw TEXT, observed_utc TEXT, rssi_dbm REAL,
           tx_power_dbm REAL, service_uuids TEXT, manufacturer_data TEXT, local_name TEXT,
           raw_json TEXT NOT NULL, PRIMARY KEY(source_sha256,record_key)
         );
         CREATE INDEX IF NOT EXISTS ble_address_time ON ble_observations(address_normalized,observed_utc);
         CREATE TABLE IF NOT EXISTS observation_matches(
           left_source_sha256 TEXT NOT NULL, left_record_key TEXT NOT NULL,
           right_source_sha256 TEXT NOT NULL, right_record_key TEXT NOT NULL,
           match_status TEXT NOT NULL CHECK(match_status IN ('confirmed','candidate')),
           time_delta_seconds INTEGER NOT NULL, reason TEXT NOT NULL,
           PRIMARY KEY(left_source_sha256,left_record_key,right_source_sha256,right_record_key)
         );
         CREATE INDEX IF NOT EXISTS observation_matches_status ON observation_matches(match_status);
         CREATE TABLE IF NOT EXISTS import_runs(
           source_sha256 TEXT NOT NULL, run_unix INTEGER NOT NULL, rows_seen INTEGER NOT NULL,
           rows_inserted INTEGER NOT NULL, status TEXT NOT NULL
         );"
    )?;
    let mut columns_stmt = db.prepare("PRAGMA table_info(observations)")?;
    let columns = columns_stmt.query_map([], |row| row.get::<_, String>(1))?
        .collect::<std::result::Result<BTreeSet<_>, _>>()?;
    drop(columns_stmt);
    if !columns.contains("bssid_normalized") {
        db.execute("ALTER TABLE observations ADD COLUMN bssid_normalized TEXT", [])?;
    }
    if !columns.contains("hdop") {
        db.execute("ALTER TABLE observations ADD COLUMN hdop REAL", [])?;
    }
    if !columns.contains("address_kind") {
        db.execute("ALTER TABLE observations ADD COLUMN address_kind TEXT", [])?;
    }
    if !columns.contains("mac_address_scope") {
        db.execute("ALTER TABLE observations ADD COLUMN mac_address_scope TEXT", [])?;
    }
    db.execute_batch("CREATE INDEX IF NOT EXISTS observations_bssid_normalized ON observations(bssid_normalized);")?;
    Ok(())
}

fn field<'a>(row: &'a BTreeMap<String,String>, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|n| row.get(&n.to_ascii_lowercase()).map(String::as_str)).filter(|s| !s.is_empty())
}
fn coordinate_pair(lat: Option<f64>, lon: Option<f64>) -> (Option<f64>, Option<f64>) {
    match (lat, lon) {
        (Some(y), Some(x)) if (-90.0..=90.0).contains(&y) && (-180.0..=180.0).contains(&x) => {
            (Some(y), Some(x))
        }
        _ => (None, None),
    }
}

fn number(row: &BTreeMap<String,String>, names: &[&str]) -> Option<f64> {
    field(row,names)?.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}
fn utc_candidate(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty() { None }
    else if s.ends_with('Z') || s.ends_with('z') { Some(s.to_string()) }
    // A timezone-naive timestamp is retained in first_seen_raw only.
    // Never append Z or claim UTC without an explicit UTC designator.
    else { None }
}
fn insert_raw(db: &Connection, hash: &str, table: &str, index: u64, raw: &str) -> Result<bool> {
    Ok(db.prepare_cached("INSERT OR IGNORE INTO source_rows(source_sha256,source_table,source_record,raw_json) VALUES(?1,?2,?3,?4)")?.execute(
        params![hash,table,index as i64,raw])? > 0)
}
fn normalize_bssid(raw: &str) -> Option<String> {
    let hex: String = raw.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 12 || !raw.chars().all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '-' | '.' | ' ')) {
        return None;
    }
    Some((0..6).map(|i| hex[i * 2..i * 2 + 2].to_ascii_lowercase()).collect::<Vec<_>>().join(":"))
}

fn address_kind(table: &str, row: &BTreeMap<String,String>) -> Option<&'static str> {
    // Prefer explicit record metadata. Tokenise rather than substring-match: "cable"
    // must never be mistaken for BLE, and generic CSV containers carry no radio type.
    let explicit = field(row, &["type", "recordtype", "radio", "technology", "networktype"])
        .unwrap_or("").to_ascii_lowercase();
    let tokens: BTreeSet<&str> = explicit
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|token| !token.is_empty())
        .collect();
    if tokens.iter().any(|t| matches!(*t, "ble" | "bluetooth" | "bt" | "ibeacon" | "eddystone")) {
        return Some("bluetooth");
    }
    if tokens.iter().any(|t| matches!(*t, "wifi" | "wlan" | "80211" | "wi")) {
        return Some("wifi");
    }
    // Known WiGLE SQLite tables provide reliable context; CSV/KML/GPX filenames do not.
    match table.to_ascii_lowercase().as_str() {
        "network" | "location" => Some("wifi"),
        name if name.contains("bluetooth") || name == "ble" || name.starts_with("bt_") => Some("bluetooth"),
        _ => None,
    }
}

fn mac_address_scope(raw: &str) -> Option<&'static str> {
    let normalized = normalize_bssid(raw)?;
    let first = u8::from_str_radix(&normalized[0..2], 16).ok()?;
    if first & 1 != 0 { Some("multicast_or_group") }
    else if first & 2 != 0 { Some("locally_administered_unicast") }
    else { Some("universally_administered_unicast_candidate") }
}

fn observation_fingerprint(row: &BTreeMap<String,String>, table: &str) -> Option<String> {
    let address = field(row, &["mac","bssid","address","macaddress"]).and_then(normalize_bssid)?;
    let observed = field(row, &["firstseen","first_seen","timestamp","time","datetime","observed_at","lasttime"])?;
    let canonical = json!({
        "address": address,
        "kind": address_kind(table, row).unwrap_or("unknown"),
        "ssid": field(row, &["ssid","networkname"]),
        "frequency": number(row, &["frequency","frequency_mhz","freq"]),
        "rssi": number(row, &["rssi","level","signal","signalstrength"]),
        "latitude": number(row, &["currentlatitude","latitude","lat"]),
        "longitude": number(row, &["currentlongitude","longitude","lon","lng"]),
        "observed_raw": observed,
    });
    Some(sha256(canonical.to_string().as_bytes()))
}

fn insert_observation(db: &Connection, hash: &str, table: &str, index: u64, row: &BTreeMap<String,String>) -> Result<bool> {
    let raw = serde_json::to_string(row)?;
    let inserted = insert_raw(db,hash,table,index,&raw)?;
    let lat = number(row,&["currentlatitude","latitude","lat"]);
    let lon = number(row,&["currentlongitude","longitude","lon","lng"]);
    let (lat, lon) = coordinate_pair(lat, lon);
    let first = field(row,&["firstseen","first_seen","timestamp","time","datetime","observed_at","lasttime"]);
    let accuracy_m = number(row,&["accuracymeters","accuracy_m"]).or_else(|| if table == "location" { number(row,&["accuracy"]) } else { None });
    let key = format!("{table}:{index}");
    let raw_address = field(row,&["mac","bssid","address","macaddress"]);
    let kind = address_kind(table, row);
    let scope = raw_address.and_then(mac_address_scope);
    db.prepare_cached(
        "INSERT OR IGNORE INTO observations(source_sha256,record_key,source_table,source_record,network_id,bssid,bssid_normalized,ssid,auth_mode,first_seen_raw,first_seen_utc,channel,frequency_mhz,rssi_dbm,address_kind,mac_address_scope,latitude,longitude,altitude_m,accuracy_m,hdop,rcois,mfgr_id,record_type,raw_json)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25)")?.execute(
        params![hash,key,table,index as i64,
            field(row,&["networkid","network_id","netid"]),field(row,&["mac","bssid","address","macaddress"]),
            raw_address.and_then(normalize_bssid),
            field(row,&["ssid","networkname"]),field(row,&["authmode","auth_mode","capabilities","security"]),
            first,utc_candidate(first),field(row,&["channel"]),number(row,&["frequency","frequency_mhz","freq"]),
            number(row,&["rssi","level","signal","signalstrength"]),kind,scope,lat,
            lon,number(row,&["altitudemeters","altitude","ele"]),
            accuracy_m,number(row,&["hdop"]),field(row,&["rcois"]),
            field(row,&["mfgrid","manufacturerid","manufacturer_id"]),field(row,&["type","recordtype"]),raw])?;
    if let Some(fingerprint) = observation_fingerprint(row, table) {
        db.execute("INSERT OR IGNORE INTO observation_fingerprints(fingerprint_sha256,source_sha256,record_key) VALUES(?1,?2,?3)", params![fingerprint,hash,key])?;
    }
    if kind == Some("bluetooth") {
        db.execute("INSERT OR IGNORE INTO ble_observations(source_sha256,record_key,address_raw,address_normalized,address_scope,observed_raw,observed_utc,rssi_dbm,tx_power_dbm,service_uuids,manufacturer_data,local_name,raw_json)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![hash,key,raw_address,raw_address.and_then(normalize_bssid),scope,first,utc_candidate(first),
                number(row,&["rssi","level","signal"]),number(row,&["txpower","tx_power","txpowerdbm"]),
                field(row,&["serviceuuids","service_uuids","services"]),field(row,&["manufacturerdata","manufacturer_data","mfgdata"]),
                field(row,&["localname","local_name","devicename"]),raw])?;
    }
    Ok(inserted)
}
// Match only observations with explicit UTC timestamps accepted by SQLite's ISO-8601 parser.
 // Exact fingerprints are confirmed; same-radio/address observations within 120 seconds
 // with differing fields remain candidates. Original observations are never merged.
fn refresh_observation_matches(db: &Connection) -> Result<()> {
    db.execute_batch("DELETE FROM observation_matches;
      INSERT OR IGNORE INTO observation_matches(
        left_source_sha256,left_record_key,right_source_sha256,right_record_key,
        match_status,time_delta_seconds,reason)
      SELECT a.source_sha256,a.record_key,b.source_sha256,b.record_key,
        CASE WHEN fa.fingerprint_sha256=fb.fingerprint_sha256 THEN 'confirmed' ELSE 'candidate' END,
        CAST(ABS(strftime('%s',a.first_seen_utc)-strftime('%s',b.first_seen_utc)) AS INTEGER),
        CASE WHEN fa.fingerprint_sha256=fb.fingerprint_sha256 THEN 'exact canonical fingerprint'
             ELSE 'same normalized address and radio type within 120 seconds; review required' END
      FROM observations a JOIN observations b
        ON a.source_sha256 < b.source_sha256
       AND a.bssid_normalized=b.bssid_normalized
       AND a.address_kind=b.address_kind
       AND a.address_kind IS NOT NULL
       AND a.first_seen_utc IS NOT NULL AND b.first_seen_utc IS NOT NULL
       AND ABS(strftime('%s',a.first_seen_utc)-strftime('%s',b.first_seen_utc)) <= 120
      LEFT JOIN observation_fingerprints fa
        ON fa.source_sha256=a.source_sha256 AND fa.record_key=a.record_key
      LEFT JOIN observation_fingerprints fb
        ON fb.source_sha256=b.source_sha256 AND fb.record_key=b.record_key
      WHERE a.bssid_normalized IS NOT NULL
        AND strftime('%s',a.first_seen_utc) IS NOT NULL
        AND strftime('%s',b.first_seen_utc) IS NOT NULL;")?;
    Ok(())
}

fn insert_route(db: &Connection, hash: &str, index: u64, row: &BTreeMap<String,String>) -> Result<bool> {
    let raw = serde_json::to_string(row)?;
    // Preserve the original record while refusing invalid normalized coordinates.
    let latitude = number(row, &["lat", "latitude"]);
    let longitude = number(row, &["lon", "longitude"]);
    let (latitude, longitude) = coordinate_pair(latitude, longitude);
    let inserted = db.execute("INSERT OR IGNORE INTO routes(source_sha256,source_record,run_id,latitude,longitude,altitude_m,accuracy_m,time_raw,wifi_visible,cell_visible,bt_visible,raw_json)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![hash,index as i64,field(row,&["run_id","runid"]),latitude,
            longitude,number(row,&["altitude","altitudemeters"]),
            number(row,&["accuracy","accuracymeters"]),field(row,&["time","timestamp"]),
            field(row,&["wifi_visible","wifivisible"]),field(row,&["cell_visible","cellvisible"]),
            field(row,&["bt_visible","btvisible"]),raw])? > 0;
    Ok(inserted)
}

const MAX_CSV_RECORD: usize = 4 * 1024 * 1024;
const MAX_CSV_FIELDS: usize = 4096;

fn csv_reader(mut input: impl Read) -> Result<impl Iterator<Item = std::io::Result<u8>>> {
    let mut prefix = Vec::new();
    input.by_ref().take(3).read_to_end(&mut prefix)?;
    if prefix == [0xef, 0xbb, 0xbf] {
        prefix.clear();
    }
    Ok(std::io::BufReader::new(std::io::Cursor::new(prefix).chain(input)).bytes())
}

fn next_csv_record(
    input: &mut std::iter::Peekable<impl Iterator<Item = std::io::Result<u8>>>,
) -> Result<Option<Vec<String>>> {
    let mut row = Vec::new();
    let mut cell = Vec::new();
    let mut quoted = false;
    let mut closed = false;
    let mut size = 0;
    while let Some(byte) = input.next() {
        let byte = byte?;
        size += 1;
        if size > MAX_CSV_RECORD {
            return Err("CSV record exceeds 4 MiB".into());
        }
        if quoted {
            if byte != b'"' {
                cell.push(byte);
            } else if matches!(input.peek(), Some(Ok(b'"'))) {
                input.next().transpose()?;
                size += 1;
                if size > MAX_CSV_RECORD {
                    return Err("CSV record exceeds 4 MiB".into());
                }
                cell.push(b'"');
            } else {
                quoted = false;
                closed = true;
            }
            continue;
        }
        match byte {
            b',' | b'\r' | b'\n' => {
                row.push(String::from_utf8(std::mem::take(&mut cell))?);
                if byte != b',' {
                    if byte == b'\r' && matches!(input.peek(), Some(Ok(b'\n'))) {
                        input.next().transpose()?;
                    }
                    return Ok(Some(row));
                }
                if row.len() >= MAX_CSV_FIELDS {
                    return Err("CSV record exceeds 4096 fields".into());
                }
                closed = false;
            }
            b' ' | b'\t' if closed => {}
            _ if closed => return Err("invalid character after closing CSV quote".into()),
            b'"' if cell.is_empty() => quoted = true,
            b'"' => return Err("quote inside unquoted CSV field".into()),
            _ => cell.push(byte),
        }
    }
    if quoted {
        return Err("unterminated CSV quote".into());
    }
    if size == 0 {
        return Ok(None);
    }
    row.push(String::from_utf8(cell)?);
    Ok(Some(row))
}

fn import_csv(db: &Connection, hash: &str, reader: impl Read) -> Result<Stats> {
    let mut input = csv_reader(reader)?.peekable();
    let mut headers = next_csv_record(&mut input)?.ok_or("CSV has no records")?;
    if headers.first().is_some_and(|s| s.starts_with("WigleWifi-")) {
        let mut meta = BTreeMap::new();
        meta.insert("format".to_owned(), headers[0].clone());
        for item in headers.iter().skip(1) {
            if let Some((key, value)) = item.split_once('=') {
                meta.insert(key.to_ascii_lowercase(), value.to_owned());
            }
        }
        insert_raw(db, hash, "csv_metadata", 0, &serde_json::to_string(&meta)?)?;
        headers = next_csv_record(&mut input)?.ok_or("CSV has no column header")?;
    }
    for header in &mut headers {
        *header = header.trim().to_ascii_lowercase();
    }
    if headers.iter().collect::<BTreeSet<_>>().len() != headers.len() {
        return Err("CSV contains duplicate column names".into());
    }
    let mut stats = Stats::default();
    let mut index = 0;
    while let Some(cells) = next_csv_record(&mut input)? {
        index += 1;
        if cells.iter().all(String::is_empty) {
            continue;
        }
        let mut row = SourceRow::new();
        let mut values = cells.into_iter();
        for name in &headers {
            row.insert(name.clone(), values.next().unwrap_or_default());
        }
        for (n, value) in values.enumerate() {
            if row.insert(format!("_extra_{}", n + 1), value).is_some() {
                return Err("CSV extra field conflicts with named column".into());
            }
        }
        stats.rows += 1;
        if insert_observation(db, hash, "csv", index, &row)? {
            stats.inserted += 1;
        }
    }
    Ok(stats)
}

fn val(v:ValueRef<'_>)->String{
    match v{ValueRef::Null=>String::new(),ValueRef::Integer(x)=>x.to_string(),ValueRef::Real(x)=>x.to_string(),
        ValueRef::Text(x)=>String::from_utf8_lossy(x).into_owned(),ValueRef::Blob(x)=>format!("hex:{}",x.iter().map(|b|format!("{b:02x}")).collect::<String>())}
}
type SourceRow = BTreeMap<String, String>;

fn scan_table(
    source: &Connection,
    table: &str,
    mut visit: impl FnMut(u64, SourceRow) -> Result<()>,
) -> Result<(Vec<String>, u64)> {
    let escaped = table.replace('"', "\"\"");
    let mut stmt = source.prepare(&format!("SELECT * FROM \"{escaped}\""))?;
    let columns: Vec<_> = stmt.column_names().iter().map(|s| s.to_ascii_lowercase()).collect();
    let mut cursor = stmt.query([])?;
    let mut count = 0;
    while let Some(row) = cursor.next()? {
        let mut fields = SourceRow::new();
        for (index, name) in columns.iter().enumerate() {
            fields.insert(name.clone(), val(row.get_ref(index)?));
        }
        count += 1;
        visit(count, fields)?;
    }
    Ok((columns, count))
}

fn network_key(address: &str) -> String {
    normalize_bssid(address).unwrap_or_else(|| address.to_ascii_lowercase())
}

// Only the preserved main file is covered by the evidence digest. SQLite
// read-only mode alone can still consult a WAL or create shared memory.
fn open_snapshot(path: &Path) -> Result<Connection> {
    require_standalone_sqlite(path)?;
    let mut uri = url::Url::from_file_path(std::path::absolute(path)?)
        .map_err(|_| "cannot encode SQLite snapshot path")?;
    uri.set_query(Some("immutable=1"));
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_URI;
    Ok(Connection::open_with_flags(uri.as_str(), flags)?)
}

// Check the actual SQLite open interval as well as the later publication
// checkpoint. Moving a directory need not change its children's metadata.
fn checked_snapshot(path: &Path, verified: &File) -> Result<Connection> {
    let absolute = std::path::absolute(path)?;
    #[cfg(unix)]
    let parent = absolute.parent().ok_or("missing snapshot directory")?;
    #[cfg(unix)]
    let directory = fs::symlink_metadata(parent)?;
    let pinned = verified.metadata()?;
    let check = || -> Result<()> {
        let entry = fs::symlink_metadata(&absolute)?;
        if !entry.is_file() || !same_source_identity(&pinned, &entry) {
            return Err("SQLite vault object replaced at open".into());
        }
        #[cfg(unix)]
        if source_metadata_changed(&pinned, &entry)
            || source_metadata_changed(&directory, &fs::symlink_metadata(parent)?)
        {
            return Err("SQLite vault changed at open".into());
        }
        Ok(())
    };
    check()?;
    let db = open_snapshot(&absolute)?;
    check()?;
    Ok(db)
}

fn import_sqlite(db:&Connection,hash:&str,path:&Path,verified:&File)->Result<Stats>{
    let source = checked_snapshot(path, verified)?;
    source.pragma_update(None,"query_only","ON")?;
    let check:String=source.query_row("PRAGMA quick_check",[],|r|r.get(0))?;
    if check!="ok"{return Err(format!("source SQLite quick_check failed: {check}").into());}
    let mut s=source.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?;
    let names=s.query_map([],|r|r.get::<_,String>(0))?.collect::<std::result::Result<Vec<_>,_>>()?;drop(s);
    // A private temporary SQLite database keeps the lookup out of the evidence schema.
    let mut index = Connection::open("")?;
    index.execute_batch("PRAGMA cache_size=-1024; CREATE TABLE networks(id TEXT PRIMARY KEY, data TEXT NOT NULL) WITHOUT ROWID;")?;
    if names.iter().any(|name| name == "network") {
        let tx = index.transaction()?;
        {
            let mut put = tx.prepare("INSERT OR REPLACE INTO networks VALUES(?1,?2)")?;
            scan_table(&source, "network", |_, row| {
                if let Some(address) = field(&row, &["bssid", "mac"]) {
                    put.execute(params![network_key(address), serde_json::to_string(&row)?])?;
                }
                Ok(())
            })?;
        }
        tx.commit()?;
    }
    let mut lookup = index.prepare("SELECT data FROM networks WHERE id=?1")?;
    let mut stats = Stats::default();
    for table in names {
        let (columns, count) = scan_table(&source, &table, |n, mut row| {
            stats.rows += 1;
            if insert_raw(db, hash, &table, n, &serde_json::to_string(&row)?)? {
                stats.inserted += 1;
            }
            if table == "route" {
                if insert_route(db, hash, n, &row)? {
                    stats.routes += 1;
                }
                return Ok(());
            }
            if table == "location" {
                if let Some(address) = field(&row, &["bssid"]) {
                    let mut matches = lookup.query([network_key(address)])?;
                    if let Some(found) = matches.next()? {
                        let data: String = found.get(0)?;
                        for (key, value) in serde_json::from_str::<SourceRow>(&data)? {
                            if !value.is_empty() {
                                row.entry(key).or_insert(value);
                            }
                        }
                    }
                }
            }
            insert_observation(db, hash, &table, n, &row)?;
            Ok(())
        })?;
        db.execute("INSERT OR REPLACE INTO source_tables(source_sha256,table_name,columns_json,row_count) VALUES(?1,?2,?3,?4)",
            params![hash, table, serde_json::to_string(&columns)?, count])?;
        stats.tables += 1;
    }
    Ok(stats)
}

const XML_LIMIT: usize = 4 * 1024 * 1024;

fn xml_group(kind: Kind, name: &str) -> Option<usize> {
    match (kind, name) {
        (Kind::Kml, "Placemark") | (Kind::Gpx, "wpt") => Some(0),
        (Kind::Gpx, "trkpt") => Some(1),
        (Kind::Gpx, "rtept") => Some(2),
        _ => None,
    }
}

#[derive(Default)]
struct XmlRecord {
    fields: SourceRow,
    depth: usize,
    size: usize,
    data_key: Option<String>,
    text: String,
}

impl XmlRecord {
    fn account(&mut self, bytes: usize) -> Result<()> {
        self.size += bytes;
        if self.size > XML_LIMIT {
            return Err("XML record exceeds 4 MiB of decoded data".into());
        }
        Ok(())
    }

    fn finish_field(&mut self, kind: Kind, name: &str) {
        let value = self.text.trim();
        if !value.is_empty() {
            match (kind, name) {
                (_, "name") | (Kind::Gpx, "time" | "hdop") | (Kind::Kml, "description") => {
                    self.fields.insert(name.to_owned(), value.to_owned());
                }
                (Kind::Gpx, "ele") => {
                    self.fields.insert("altitude".into(), value.to_owned());
                }
                (Kind::Kml, "coordinates") if !self.fields.contains_key("longitude") => {
                    if let Some(first) = value.split_whitespace().next() {
                        let mut parts = first.split(',');
                        if let (Some(lon), Some(lat)) = (parts.next(), parts.next()) {
                            self.fields.insert("longitude".into(), lon.into());
                            self.fields.insert("latitude".into(), lat.into());
                            if let Some(alt) = parts.next() {
                                self.fields.insert("altitude".into(), alt.into());
                            }
                        }
                    }
                }
                (Kind::Kml, "value" | "SimpleData") => {
                    if let Some(key) = self.data_key.take() {
                        self.fields.insert(key, value.into());
                    }
                }
                _ => {}
            }
        }
        if matches!(name, "Data" | "SimpleData") {
            self.data_key = None;
        }
        self.text.clear();
    }
}

fn scan_xml(
    input: impl Read,
    kind: Kind,
    mut visit: impl FnMut(usize, SourceRow) -> Result<()>,
) -> Result<()> {
    use xml::reader::{ParserConfig2, XmlEvent};
    let config = ParserConfig2::new()
        .allow_multiple_root_elements(false)
        .max_entity_expansion_depth(0)
        .max_name_length(1024)
        .max_attributes(128)
        .max_attribute_length(32768)
        .max_data_length(XML_LIMIT);
    let mut parser = config.create_reader(std::io::BufReader::new(input));
    let mut depth = 0;
    let mut current: Option<XmlRecord> = None;
    loop {
        let event = parser.next()?;
        if parser.doctype().is_some() {
            return Err("DTD declarations are rejected".into());
        }
        match event {
            XmlEvent::StartElement { name, attributes, .. } => {
                depth += 1;
                if depth > 64 {
                    return Err("XML nesting exceeds 64 elements".into());
                }
                let tag = name.local_name.as_str();
                if depth == 1 && tag != kind.label() {
                    return Err("XML root does not match file type".into());
                }
                if xml_group(kind, tag).is_some() {
                    if current.is_some() {
                        return Err("nested XML observations".into());
                    }
                    current = Some(XmlRecord { depth, ..XmlRecord::default() });
                }
                if let Some(record) = &mut current {
                    record.account(tag.len())?;
                    for attr in attributes {
                        let key = attr.name.local_name.to_ascii_lowercase();
                        record.account(key.len() + attr.value.len())?;
                        if depth == record.depth {
                            record.fields.insert(key, attr.value);
                        } else if matches!(tag, "Data" | "SimpleData") && key == "name" {
                            record.data_key = Some(attr.value.to_ascii_lowercase());
                        }
                    }
                    record.text.clear();
                }
            }
            XmlEvent::Characters(value) | XmlEvent::CData(value) | XmlEvent::Whitespace(value) => {
                if let Some(record) = &mut current {
                    record.account(value.len())?;
                    record.text.push_str(&value);
                }
            }
            XmlEvent::EndElement { name } => {
                let tag = name.local_name.as_str();
                if let Some(group) = xml_group(kind, tag) {
                    let mut row = current.take().ok_or("missing XML observation")?.fields;
                    if kind == Kind::Gpx {
                        for (short, long) in [("lat", "latitude"), ("lon", "longitude")] {
                            if let Some(value) = row.get(short).cloned() {
                                row.insert(long.into(), value);
                            }
                        }
                    }
                    visit(group, row)?;
                } else if let Some(record) = &mut current {
                    record.finish_field(kind, tag);
                }
                depth -= 1;
            }
            XmlEvent::EndDocument => return Ok(()),
            _ => {}
        }
    }
}

fn import_xml(
    tx: &mut rusqlite::Transaction<'_>,
    hash: &str,
    mut input: impl Read + std::io::Seek,
    kind: Kind,
) -> Result<Stats> {
    let mut stats = Stats::default();
    if kind == Kind::Kml {
        scan_xml(input, kind, |_, row| {
            stats.rows += 1;
            if insert_observation(tx, hash, "kml_placemark", stats.rows, &row)? {
                stats.inserted += 1;
            }
            Ok(())
        })?;
        return Ok(stats);
    }

    // Historical GPX keys group waypoints, track points, then route points.
    // Source order is already correct unless a lower group appears later.
    let tags = ["wpt", "trkpt", "rtept"];
    let mut counts = [0_u64; 3];
    let mut previous = 0;
    let mut replay = false;
    let mut pending = tx.savepoint()?;
    scan_xml(&mut input, kind, |group, row| {
        counts[group] += 1;
        stats.rows += 1;
        replay |= group < previous;
        previous = group;
        if !replay && insert_observation(&pending, hash, tags[group], stats.rows, &row)? {
            stats.inserted += 1;
        }
        Ok(())
    })?;
    if replay {
        pending.rollback()?;
        input.rewind()?;
        stats.inserted = 0;
        let mut offsets = [0, counts[0], counts[0] + counts[1]];
        scan_xml(input, kind, |group, row| {
            offsets[group] += 1;
            if insert_observation(&pending, hash, tags[group], offsets[group], &row)? {
                stats.inserted += 1;
            }
            Ok(())
        })?;
    }
    pending.commit()?;
    Ok(stats)
}

// A main file alone can pass quick_check while omitting committed WAL rows.
// Never recover or checkpoint the original evidence on the user's behalf.
fn require_standalone_sqlite(input: &Path) -> Result<()> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut path = input.as_os_str().to_owned();
        path.push(suffix);
        match fs::symlink_metadata(PathBuf::from(path)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
            Ok(_) => return Err(format!(
                "SQLite source has a {suffix} sidecar. Supply a standalone SQLite backup without deleting original files."
            ).into()),
        }
    }
    Ok(())
}

fn import_path(input: &Path, vault: &Path, db_path: &Path) -> Result<Value> {
    import_with_checkpoint(input, vault, db_path, |_| Ok(()))
}

fn import_with_checkpoint(
    input: &Path, vault: &Path, db_path: &Path,
    before_commit: impl FnOnce(&Path) -> Result<()>,
) -> Result<Value> {
    let before=fs::symlink_metadata(input)?;
    if !before.is_file(){return Err("input must be an unlinked regular file".into());}
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if before.nlink() != 1 { return Err("source must have exactly one hard link".into()); }
    }
    if before.len()>MAX_INPUT{return Err("input exceeds 512 MiB safety limit".into());}
    if input.canonicalize().ok()==db_path.canonicalize().ok()&&db_path.exists(){return Err("derived database must not be the source file".into());}
    use std::io::Seek;
    let mut file = File::open(input)?;
    let opened = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if opened.nlink() != 1 { return Err("opened source has multiple hard links".into()); }
        if source_metadata_changed(&before, &opened) {
            return Err("source identity changed before acquisition".into());
        }
    }
    if !opened.is_file() || opened.len() != before.len() {
        return Err("source changed before acquisition".into());
    }
    if !same_source_identity(&before, &opened) {
        return Err("source path changed before acquisition".into());
    }
    let length = opened.len();
    let mut header = [0; 16];
    let prefix = &mut header[..length.min(16) as usize];
    file.read_exact(prefix)?;
    let kind = detect(input, prefix)?;
    if kind == Kind::Sqlite {
        require_standalone_sqlite(input)?;
    }
    file.rewind()?;
    let hash = stream_hash(&mut file, length)?;
    file.rewind()?;
    let (vault_path, mut verified) = preserve_reader(input, vault, file, length, &hash)?;
    let pinned = verified.metadata()?;
    #[cfg(unix)]
    let vault_directory_pinned = fs::symlink_metadata(vault)?;
    let after = fs::symlink_metadata(input)?;
    if kind == Kind::Sqlite {
        require_standalone_sqlite(input)?;
    }
    if !after.is_file() { return Err("source path is no longer a regular file".into()); }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if after.nlink() != 1 || source_metadata_changed(&opened, &after) {
            return Err("source identity or metadata changed during acquisition".into());
        }
    }
    if after.len() != length || after.modified().ok() != opened.modified().ok() {
        return Err("input changed during acquisition".into());
    }
    if !same_source_identity(&opened, &after) {
        return Err("source path replaced during acquisition".into());
    }
    if let Some(parent)=db_path.parent().filter(|p|!p.as_os_str().is_empty()){fs::create_dir_all(parent)?;}
    let db = open_derived(db_path, input, &vault_path)?;
    init_db(&db)?;
    let mut tx=db.unchecked_transaction()?;
    tx.execute("INSERT OR IGNORE INTO source_files(source_sha256,original_path,original_name,media_type,byte_length,imported_unix,vault_path) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![hash,input.to_string_lossy().to_string(),input.file_name().and_then(|name| name.to_str()).unwrap_or("unknown").to_string(),kind.label(),length as i64,now_unix(),vault_path.to_string_lossy().to_string()])?;
    let stats = match kind {
        Kind::Csv => import_csv(&tx, &hash, &mut verified)?,
        Kind::Sqlite => import_sqlite(&tx, &hash, &vault_path, &verified)?,
        Kind::Kml | Kind::Gpx => import_xml(&mut tx, &hash, &mut verified, kind)?,
    };
    // Publish matches once, in the same transaction as all source rows.
    refresh_observation_matches(&tx)?;
    tx.execute("UPDATE source_files SET source_record_count=?2 WHERE source_sha256=?1",params![hash,stats.rows as i64])?;
    tx.execute("INSERT INTO import_runs(source_sha256,run_unix,rows_seen,rows_inserted,status) VALUES(?1,?2,?3,?4,'complete')",
        params![hash,now_unix(),stats.rows as i64,stats.inserted as i64])?;
    before_commit(&vault_path)?;
    // Revalidate the acquired source after parsing and before publication.
    // The initial acquisition check alone cannot detect later changes.
    let source_now = fs::symlink_metadata(input)?;
    if !source_now.is_file() || !same_source_identity(&opened, &source_now) {
        return Err("source replaced before import commit".into());
    }
    #[cfg(unix)]
    if source_metadata_changed(&opened, &source_now) {
        return Err("source changed before import commit".into());
    }
    let current = fs::symlink_metadata(&vault_path)?;
    if !current.is_file() || !same_source_identity(&pinned, &current) {
        return Err("vault object replaced during import".into());
    }
    #[cfg(unix)]
    {
        if source_metadata_changed(&pinned, &verified.metadata()?) {
            return Err("vault object changed during import".into());
        }
        if source_metadata_changed(&vault_directory_pinned, &fs::symlink_metadata(vault)?) {
            return Err("vault directory changed during import".into());
        }
    }
    tx.commit()?;
    Ok(json!({"status":"complete","source_sha256":hash,"media_type":kind.label(),"byte_length":length,
        "original_path":input.to_string_lossy(),"write_protected_vault_path":vault_path.to_string_lossy(),
        "rows_seen":stats.rows,"new_raw_rows":stats.inserted,"sqlite_tables_discovered":stats.tables,"route_points":stats.routes,
        "original_modified":false,"idempotency":"source digest + table + record number",
        "timestamps":"original values retained; unambiguous WiGLE CSV FirstSeen gains a separate UTC candidate",
        "normalisation":"best effort; originals and raw source rows remain authoritative"}))
}

#[cfg(test)]
mod tests{
    use super::*;

    #[test]
    #[cfg(unix)]
    fn replaced_vault_rolls_back_staged_csv() -> Result<()> {
        let root = std::env::temp_dir().join(format!("hd-swap-{}-{}", std::process::id(), now_unix()));
        fs::create_dir(&root)?;
        let input = root.join("source.csv");
        let output = root.join("derived.db");
        let vault = root.join("vault");
        let original = b"WigleWifi-1.6,model=test\nSSID\nvalid\n";
        fs::write(&input, original)?;
        let err = import_with_checkpoint(&input, &vault, &output, |path| {
            let replacement = root.join("replacement");
            fs::write(&replacement, b"WigleWifi-1.6,model=test\nSSID\nother\n")?;
            fs::rename(replacement, path)?;
            Ok(())
        }).expect_err("vault replacement must prevent publication");
        assert!(err.to_string().contains("vault object replaced"));
        assert_eq!(fs::read(&input)?, original);
        let db = Connection::open(&output)?;
        for table in ["source_files", "source_rows", "observations", "routes", "import_runs"] {
            let count: i64 = db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
            assert_eq!(count, 0, "{table}");
        }
        drop(db);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn late_same_size_source_mutation_rolls_back_csv_import() -> Result<()> {
        let root = std::env::temp_dir().join(format!("hd-late-source-{}-{}", std::process::id(), now_unix()));
        fs::create_dir(&root)?;
        let input = root.join("source.csv");
        let output = root.join("derived.db");
        let vault = root.join("vault");
        let original = b"WigleWifi-1.6,model=test\nSSID\nvalid\n";
        let changed = b"WigleWifi-1.6,model=test\nSSID\nother\n";
        assert_eq!(original.len(), changed.len());
        fs::write(&input, original)?;
        let attempted = import_with_checkpoint(&input, &vault, &output, |_| {
            fs::write(&input, changed)?;
            Ok(())
        });
        assert!(matches!(attempted, Err(ref e) if e.to_string().contains("source changed before import commit")));
        let db = Connection::open(&output)?;
        for table in ["source_files", "source_rows", "observations", "routes", "import_runs"] {
            let count: i64 = db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
            assert_eq!(count, 0, "{table}");
        }
        drop(db);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn temporary_vault_directory_swap_rolls_back_csv_import() -> Result<()> {
        let root = std::env::temp_dir().join(format!("hd-vault-dir-rollback-{}-{}", std::process::id(), now_unix()));
        fs::create_dir(&root)?;
        let input = root.join("source.csv");
        let output = root.join("derived.db");
        let vault = root.join("vault");
        let other = root.join("other");
        let parked = root.join("parked");
        fs::write(&input, b"WigleWifi-1.6,model=test\nSSID\nvalid\n")?;
        fs::create_dir(&other)?;
        let attempted = import_with_checkpoint(&input, &vault, &output, |_| {
            fs::rename(&vault, &parked)?;
            fs::rename(&other, &vault)?;
            fs::rename(&vault, &other)?;
            fs::rename(&parked, &vault)?;
            Ok(())
        });
        assert!(matches!(attempted, Err(ref e) if e.to_string().contains("vault directory changed")));
        let db = Connection::open(&output)?;
        for table in ["source_files", "source_rows", "observations", "routes", "import_runs"] {
            let count: i64 = db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
            assert_eq!(count, 0, "{table}");
        }
        drop(db);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn sqlite_rejects_temporary_vault_directory_swap() -> Result<()> {
        let root = std::env::temp_dir().join(format!("hd-dir-swap-{}-{}", std::process::id(), now_unix()));
        fs::create_dir(&root)?;
        let vault = root.join("vault");
        let other = root.join("other");
        let saved = root.join("saved");
        for (dir, value) in [(&vault, 1), (&other, 2)] {
            fs::create_dir(dir)?;
            Connection::open(dir.join("snapshot.db"))?
                .execute("CREATE TABLE fixture AS SELECT ?1 AS value", [value])?;
        }
        let path = vault.join("snapshot.db");
        let verified = File::open(&path)?;
        let original = verified.metadata()?;
        fs::rename(&vault, &saved)?;
        fs::rename(&other, &vault)?;
        let read = |db: Connection| db.query_row("SELECT value FROM fixture", [], |r| r.get::<_, i64>(0));
        assert_eq!(read(open_snapshot(&path)?)?, 2);
        let attempted = checked_snapshot(&path, &verified);
        fs::rename(&vault, &other)?;
        fs::rename(&saved, &vault)?;
        assert!(same_source_identity(&original, &fs::metadata(&path)?));
        assert!(matches!(attempted, Err(e) if e.to_string().contains("replaced at open")));
        assert_eq!(read(checked_snapshot(&path, &verified)?)?, 1);
        drop(verified);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn vault_snapshot_ignores_late_wal_and_creates_no_sidecars() -> Result<()> {
        let root = std::env::temp_dir().join(format!("hd-snapshot-{}-{}", std::process::id(), now_unix()));
        fs::create_dir(&root)?;
        let original = root.join("original.db");
        let writer = Connection::open(&original)?;
        writer.execute_batch("CREATE TABLE route(lat REAL,lon REAL);
            INSERT INTO route VALUES(1,2);
            PRAGMA journal_mode=WAL;
            PRAGMA wal_autocheckpoint=0;
            INSERT INTO route VALUES(3,4);")?;
        let path = root.join("copy # %3F.db");
        fs::copy(&original, &path)?;
        let bytes = fs::read(&path)?;
        let snapshot = open_snapshot(&path)?;
        let wal = root.join("copy # %3F.db-wal");
        fs::copy(root.join("original.db-wal"), &wal)?;
        assert!(open_snapshot(&path).is_err());
        let count: i64 = snapshot.query_row("SELECT count(*) FROM route", [], |r| r.get(0))?;
        assert_eq!(count, 1);
        drop(snapshot);
        assert!(!root.join("copy # %3F.db-shm").exists());
        assert_eq!(fs::read(&path)?, bytes);
        fs::remove_file(wal)?;
        let clean = open_snapshot(&path)?;
        let count: i64 = clean.query_row("SELECT count(*) FROM route", [], |r| r.get(0))?;
        assert_eq!(count, 1);
        require_standalone_sqlite(&path)?;
        drop(clean);
        drop(writer);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn standalone_sqlite_rejects_live_wal_and_sidecars() -> Result<()> {
        let root = std::env::temp_dir().join(format!("hd-wal-{}-{}", std::process::id(), now_unix()));
        fs::create_dir(&root)?;
        let input = root.join("source.db");
        let vault = root.join("vault");
        let output = root.join("derived.db");
        let db = Connection::open(&input)?;
        db.execute_batch("CREATE TABLE route(lat REAL, lon REAL);
            PRAGMA journal_mode=WAL;
            PRAGMA wal_autocheckpoint=0;
            INSERT INTO route VALUES(1,2);")?;
        let wal = root.join("source.db-wal");
        let original = fs::read(&input)?;
        let committed = fs::read(&wal)?;
        assert!(!committed.is_empty());
        let err = import_path(&input, &vault, &output).expect_err("live WAL must be rejected");
        assert!(err.to_string().contains("-wal sidecar"));
        assert_eq!(original, fs::read(&input)?);
        assert_eq!(committed, fs::read(&wal)?);
        assert!(!vault.exists() && !output.exists());
        drop(db);
        require_standalone_sqlite(&input)?;
        for suffix in ["-wal", "-shm", "-journal"] {
            let companion = root.join(format!("source.db{suffix}"));
            fs::write(&companion, b"fixture")?;
            assert!(import_path(&input, &vault, &output).is_err());
            assert_eq!(fs::read(&companion)?, b"fixture");
            fs::remove_file(companion)?;
        }
        assert!(!vault.exists() && !output.exists());
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn failed_new_vault_stream_does_not_leave_content_addressed_object() -> Result<()> {
        let root = std::env::temp_dir().join(format!(
            "wigle-vault-length-{}-{}", std::process::id(), now_unix()
        ));
        fs::create_dir(&root)?;
        let vault = root.join("vault");
        let input = root.join("evidence.csv");
        let bytes = b"verified evidence";
        let hash = sha256(bytes);
        let target = vault.join(format!("{hash}.csv"));
        assert!(preserve_reader(&input, &vault, &bytes[..bytes.len() - 1], bytes.len() as u64, &hash).is_err());
        assert!(!target.exists(), "short stream must not leave a vault object");
        assert!(preserve_reader(&input, &vault, b"verified evidence extra".as_slice(), bytes.len() as u64, &hash).is_err());
        assert!(!target.exists(), "growing stream must not leave a vault object");
        let (saved, _) = preserve_reader(&input, &vault, bytes.as_slice(), bytes.len() as u64, &hash)?;
        assert_eq!(saved, target);
        assert_eq!(fs::read(saved)?, bytes);
        fs::remove_dir_all(root)?;
        Ok(())
    }
    #[cfg(unix)]
    #[test]
    fn linked_sources_are_rejected_before_vault_or_db_creation() -> Result<()> {
        check_sources(false)
    }

    #[cfg(unix)]
    #[test]
    #[cfg_attr(target_os = "android", ignore = "requires permission to create hard links")]
    fn hardlinked_sources() -> Result<()> {
        check_sources(true)
    }

    #[cfg(unix)]
    fn check_sources(hard: bool) -> Result<()> {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("wigle-source-links-{hard}-{}-{}", std::process::id(), now_unix()));
        fs::create_dir(&root)?;
        let original = root.join("source.csv");
        fs::write(&original, b"MAC,SSID\n")?;
        let symlink_path = root.join("linked.csv");
        let hardlink_path = root.join("hardlinked.csv");
        let paths = if hard {
            fs::hard_link(&original, &hardlink_path)?;
            vec![&hardlink_path, &original]
        } else {
            symlink(&original, &symlink_path)?;
            vec![&symlink_path]
        };
        let vault = root.join("vault");
        let db = root.join("derived.sqlite3");
        for path in paths {
            assert!(import_path(path, &vault, &db).is_err());
            assert!(!vault.exists());
            assert!(!db.exists());
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn source_identity_rejects_same_size_replacement() -> Result<()> {
        let root = std::env::temp_dir().join(format!("wigle-identity-{}-{}", std::process::id(), now_unix()));
        fs::create_dir(&root)?;
        let source = root.join("source.csv");
        let replacement = root.join("replacement.csv");
        fs::write(&source, b"first")?;
        fs::write(&replacement, b"other")?;
        let opened = File::open(&source)?;
        let original = opened.metadata()?;
        fs::rename(&replacement, &source)?;
        let current = fs::metadata(&source)?;
        assert_eq!(original.len(), current.len());
        assert!(!same_source_identity(&original, &current));
        assert!(same_source_identity(&original, &opened.metadata()?));
        drop(opened);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]fn csv_quotes_crlf_and_metadata(){
        let b=b"WigleWifi-1.6,model=fixture,release=15\r\nMAC,SSID,FirstSeen,RSSI,CurrentLatitude,CurrentLongitude\r\nAA:BB:CC:DD:EE:FF,\"Cafe, \"\"North\"\"\",2026-12-26 01:02:03,-61,-27.4,153.0\r\n";
        let db = Connection::open_in_memory().expect("db");
        init_db(&db).expect("schema");
        import_csv(&db, "fixture", &b[..]).expect("csv");
        let raw = |table: &str| -> Result<SourceRow> {
            let text: String = db.query_row("SELECT raw_json FROM source_rows WHERE source_table=?1", [table], |r| r.get(0))?;
            Ok(serde_json::from_str(&text)?)
        };
        let row = raw("csv").expect("row");
        assert_eq!(row["ssid"], "Cafe, \"North\"");
        assert_eq!(raw("csv_metadata").expect("metadata")["model"], "fixture");
        assert!(utc_candidate(Some(&row["firstseen"])).is_none());
    }

    #[test]
    fn malformed_csv_rejected() -> Result<()> {
        let db = Connection::open_in_memory()?;
        init_db(&db)?;
        for input in ["a,b\n\"open,x", "a,b\nx\"y,z", "a,b\n\"x\"y,z", "A,a", "_extra_1\nx,y"] {
            assert!(import_csv(&db, "bad", input.as_bytes()).is_err());
        }
        Ok(())
    }
    #[test]
    fn routes_and_observations_preserve_raw_rows_and_validate_pairs() {
        let db = Connection::open_in_memory().expect("in-memory database");
        init_db(&db).expect("schema");
        for (index, lat, lon, expected) in [
            (1, "91", "153", (None, None)),
            (2, "-27", "181", (None, None)),
            (3, "-27.4", "153.0", (Some(-27.4), Some(153.0))),
            (4, "-90", "-180", (Some(-90.0), Some(-180.0))),
            (5, "90", "180", (Some(90.0), Some(180.0))),
            (6, "-90.001", "0", (None, None)),
            (7, "0", "-180.001", (None, None)),
            (8, "NaN", "1", (None, None)),
            (9, "1", "inf", (None, None)),
            (10, "", "1", (None, None)),
            (11, "0", "0", (Some(0.0), Some(0.0))),
        ] {
            let mut row = BTreeMap::new();
            row.insert("lat".into(), lat.into());
            row.insert("lon".into(), lon.into());
            assert!(insert_route(&db, "fixture", index, &row).expect("insert route"));
            insert_observation(&db, "fixture", "csv", index, &row).expect("insert observation");
            for table in ["routes", "observations"] {
                let sql = format!("SELECT latitude, longitude, raw_json FROM {table} WHERE source_record=?1");
                let (lat, lon, raw): (Option<f64>, Option<f64>, String) = db
                    .query_row(&sql, [index as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .expect("stored row");
                assert_eq!((lat, lon), expected, "{table} row {index}");
                let original: BTreeMap<String, String> = serde_json::from_str(&raw).expect("raw row");
                assert_eq!(original, row);
            }
        }
    }
    #[test]fn invalid_coordinates_not_normalised(){let mut m=BTreeMap::new();m.insert("latitude".into(),"91".into());assert!(!number(&m,&["latitude"]).is_some_and(|v|(-90.0..=90.0).contains(&v)));}
    #[test]
    fn sqlite_import_discovers_tables_joins_network_metadata_and_routes() {
        // Snapshot verification also pins the parent. Other tests mutate the shared temp directory.
        let root = std::env::temp_dir().join(format!("wigle-fixture-{}-{}", std::process::id(), now_unix()));
        fs::create_dir(&root).expect("create isolated fixture directory");
        let path = root.join("source.sqlite3");
        let source = Connection::open(&path).expect("create source fixture");
        source.execute_batch(
            "CREATE TABLE network(bssid TEXT PRIMARY KEY, ssid TEXT, frequency INTEGER, capabilities TEXT, rcois TEXT, mfgrid INTEGER, type TEXT);
             CREATE TABLE location(_id INTEGER PRIMARY KEY, bssid TEXT, level INTEGER, lat REAL, lon REAL, altitude REAL, accuracy REAL, time INTEGER, external INTEGER, mfgrid INTEGER);
             CREATE TABLE route(_id INTEGER PRIMARY KEY, run_id INTEGER, wifi_visible INTEGER, cell_visible INTEGER, bt_visible INTEGER, lat REAL, lon REAL, altitude REAL, accuracy REAL, time INTEGER);
             INSERT INTO network VALUES('AA-BB-CC-DD-EE-FF','Fixture AP',2437,'[WPA2-PSK]','',0,'WIFI');
             INSERT INTO location VALUES(1,'aa:bb:cc:dd:ee:ff',-63,-27.4,153.0,22.0,4.5,1798333323,0,0);
             INSERT INTO route VALUES(1,7,2,0,0,-27.4,153.0,22.0,4.5,1798333323);"
        ).expect("populate source fixture");
        drop(source);
        let derived = Connection::open_in_memory().expect("create derived database");
        init_db(&derived).expect("initialise derived schema");
        let stats = import_sqlite(&derived, "fixture-sha", &path, &File::open(&path).expect("pin fixture")).expect("read-only SQLite import");
        assert_eq!(stats.tables, 3);
        assert_eq!(stats.rows, 3);
        assert_eq!(stats.routes, 1);
        let observation: (String, f64, f64, String, f64) = derived.query_row(
            "SELECT ssid, rssi_dbm, latitude, bssid_normalized, accuracy_m FROM observations WHERE source_table='location'",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
        ).expect("joined location observation");
        assert_eq!(observation.0, "Fixture AP");
        assert!((observation.1 + 63.0).abs() < 0.000001);
        assert!((observation.2 + 27.4).abs() < 0.000001);
        assert_eq!(observation.3, "aa:bb:cc:dd:ee:ff");
        assert!((observation.4 - 4.5).abs() < 0.000001);
        let route_count: i64 = derived.query_row("SELECT COUNT(*) FROM routes", [], |row| row.get(0)).expect("route count");
        assert_eq!(route_count, 1);
        drop(derived);
        fs::remove_file(path).expect("remove source fixture");
        fs::remove_dir(root).expect("remove isolated fixture directory");
    }

    #[test]
    fn vault_copy_is_owner_only_read_only_and_hash_verified() {
        let root = std::env::temp_dir().join(format!("wigle-vault-{}-{}", std::process::id(), now_unix()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        let input = PathBuf::from("fixture.csv");
        let bytes = b"synthetic fixture bytes";
        let hash = sha256(bytes);
        let saved = preserve_original(&input, &vault, bytes, &hash).expect("preserve original");
        assert_eq!(sha256(&fs::read(&saved).expect("read vault object")), hash);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&saved).expect("metadata").permissions().mode() & 0o777, 0o400);
            assert_eq!(fs::metadata(&vault).expect("vault metadata").permissions().mode() & 0o777, 0o700);
        }
        fs::remove_dir_all(root).expect("remove fixture vault");
    }

    #[test]
    fn bssid_normalization_preserves_supported_formats() {
        assert_eq!(normalize_bssid("AA-BB-CC-DD-EE-FF").as_deref(), Some("aa:bb:cc:dd:ee:ff"));
        assert_eq!(normalize_bssid("aabb.ccdd.eeff").as_deref(), Some("aa:bb:cc:dd:ee:ff"));
        assert!(normalize_bssid("not-a-bssid").is_none());
    }

    #[test]
    fn offset_timestamp_is_not_mislabeled_utc() {
        assert!(utc_candidate(Some("2026-12-26T01:02:03+10:00")).is_none());
        assert!(utc_candidate(Some("2026-12-26 01:02:03")).is_none());
        assert_eq!(utc_candidate(Some("2026-12-26T01:02:03Z")).as_deref(), Some("2026-12-26T01:02:03Z"));
    }

    #[test]
    fn gpx_hdop_is_not_misreported_as_meters() {
        let db = Connection::open_in_memory().expect("derived db");
        init_db(&db).expect("schema");
        let xml = br#"<gpx><wpt lat="-27.4" lon="153.0"><hdop>0.8</hdop><time>2026-12-26T01:02:03Z</time></wpt></gpx>"#;
        let mut tx = db.unchecked_transaction().expect("transaction");
        import_xml(&mut tx, "gpx-fixture", std::io::Cursor::new(xml), Kind::Gpx).expect("GPX import");
        tx.commit().expect("commit");
        let values: (Option<f64>, Option<f64>) = db.query_row(
            "SELECT hdop, accuracy_m FROM observations WHERE source_table='wpt'",
            [], |row| Ok((row.get(0)?, row.get(1)?))
        ).expect("GPX accuracy fields");
        assert_eq!(values.0, Some(0.8));
        assert_eq!(values.1, None);
    }

    #[test]
    fn init_db_migrates_previous_observation_schema() {
        let db = Connection::open_in_memory().expect("derived db");
        db.execute_batch(
            "CREATE TABLE observations(
               source_sha256 TEXT NOT NULL, record_key TEXT NOT NULL, source_table TEXT NOT NULL,
               source_record INTEGER NOT NULL, network_id TEXT, bssid TEXT, ssid TEXT, auth_mode TEXT,
               first_seen_raw TEXT, first_seen_utc TEXT, channel TEXT, frequency_mhz REAL, rssi_dbm REAL,
               latitude REAL, longitude REAL, altitude_m REAL, accuracy_m REAL, rcois TEXT, mfgr_id TEXT,
               record_type TEXT, raw_json TEXT NOT NULL, PRIMARY KEY(source_sha256,record_key)
             );"
        ).expect("create previous schema");
        init_db(&db).expect("migrate derived schema");
        let mut stmt = db.prepare("PRAGMA table_info(observations)").expect("schema query");
        let columns = stmt.query_map([], |row| row.get::<_, String>(1))
            .expect("schema rows")
            .collect::<std::result::Result<BTreeSet<_>, _>>()
            .expect("schema columns");
        assert!(columns.contains("bssid_normalized"));
        assert!(columns.contains("hdop"));
        assert!(columns.contains("address_kind"));
        assert!(columns.contains("mac_address_scope"));
        let ble_table: i64 = db.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='ble_observations'", [], |r| r.get(0)).expect("BLE migration table");
        let match_table: i64 = db.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='observation_matches'", [], |r| r.get(0)).expect("match migration table");
        assert_eq!(ble_table, 1);
        assert_eq!(match_table, 1);
    }

    #[test]
    fn dedicated_ble_ingestion_and_timestamp_candidate_matching_preserve_sources() {
        let db = Connection::open_in_memory().expect("db");
        init_db(&db).expect("schema");
        let make = |rssi: &str, timestamp: &str| {
            let mut row = BTreeMap::new();
            row.insert("type".into(), "BLE".into());
            row.insert("address".into(), "AA:BB:CC:DD:EE:FF".into());
            row.insert("timestamp".into(), timestamp.into());
            row.insert("rssi".into(), rssi.into());
            row.insert("local_name".into(), "sensor".into());
            row
        };
        insert_observation(&db, "ble-source-a", "bluetooth_devices", 1, &make("-60", "2026-12-26T01:02:03Z")).expect("BLE A");
        insert_observation(&db, "ble-source-b", "bluetooth_devices", 1, &make("-62", "2026-12-26T01:03:03Z")).expect("BLE B");
        let ble_count: i64 = db.query_row("SELECT COUNT(*) FROM ble_observations", [], |r| r.get(0)).expect("BLE count");
        assert_eq!(ble_count, 2);
        refresh_observation_matches(&db).expect("refresh matches");
        let candidate_count: i64 = db.query_row("SELECT COUNT(*) FROM observation_matches WHERE match_status='candidate'", [], |r| r.get(0)).expect("candidate count");
        assert_eq!(candidate_count, 1, "RSSI variation is a candidate, not a confirmed duplicate");
        let original_count: i64 = db.query_row("SELECT COUNT(*) FROM observations", [], |r| r.get(0)).expect("original count");
        assert_eq!(original_count, 2);
        assert_eq!(utc_candidate(Some("2026-12-26 01:02:03")), None);
        insert_observation(&db, "ble-source-c", "bluetooth_devices", 1, &make("-60", "2026-12-26T01:02:03Z")).expect("BLE exact");
        insert_observation(&db, "ble-source-d", "bluetooth_devices", 1, &make("-60", "2026-12-26T01:10:03Z")).expect("BLE outside time window");
        refresh_observation_matches(&db).expect("refresh matches");
        let candidate_total: i64 = db.query_row("SELECT COUNT(*) FROM observation_matches WHERE match_status='candidate'", [], |r| r.get(0)).expect("candidate total");
        assert_eq!(candidate_total, 2, "only pairs within 120 seconds become candidates");
        let confirmed: i64 = db.query_row("SELECT COUNT(*) FROM observation_matches WHERE match_status='confirmed'", [], |r| r.get(0)).expect("confirmed");
        assert_eq!(confirmed, 1);
    }

    #[test]
    fn malformed_ble_address_is_retained_but_not_correlated() {
        let db = Connection::open_in_memory().expect("db");
        init_db(&db).expect("schema");
        let mut row = BTreeMap::new();
        row.insert("type".into(), "BLE".into());
        row.insert("address".into(), "not-a-mac".into());
        row.insert("timestamp".into(), "2026-12-26T01:02:03Z".into());
        insert_observation(&db, "bad-ble", "bluetooth_devices", 1, &row).expect("raw BLE retained");
        let count: i64 = db.query_row("SELECT COUNT(*) FROM ble_observations", [], |r| r.get(0)).expect("BLE row");
        assert_eq!(count, 1);
        let normalized: Option<String> = db.query_row("SELECT address_normalized FROM ble_observations", [], |r| r.get(0)).expect("normalized");
        assert_eq!(normalized, None);
        refresh_observation_matches(&db).expect("refresh matches");
        let matches: i64 = db.query_row("SELECT COUNT(*) FROM observation_matches", [], |r| r.get(0)).expect("matches");
        assert_eq!(matches, 0);
    }

    #[test]
    fn radio_classification_avoids_substring_false_positives_and_generic_csv_assumptions() {
        let mut row = BTreeMap::new();
        row.insert("type".into(), "BLE".into());
        assert_eq!(address_kind("csv", &row), Some("bluetooth"));
        row.insert("type".into(), "WIFI".into());
        assert_eq!(address_kind("csv", &row), Some("wifi"));
        row.insert("type".into(), "Cable modem".into());
        assert_eq!(address_kind("csv", &row), None);
        row.remove("type");
        assert_eq!(address_kind("csv", &row), None);
        assert_eq!(address_kind("network", &row), Some("wifi"));
        assert_eq!(address_kind("bluetooth_devices", &row), Some("bluetooth"));
    }

    #[test]
    fn address_classification_and_cross_export_fingerprints_are_non_destructive() {
        assert_eq!(mac_address_scope("82:92:5e:af:76:c2"), Some("locally_administered_unicast"));
        assert_eq!(mac_address_scope("d6:92:5e:af:76:c9"), Some("locally_administered_unicast"));
        assert_eq!(mac_address_scope("00:11:22:33:44:55"), Some("universally_administered_unicast_candidate"));
        assert_eq!(mac_address_scope("01:00:5e:00:00:01"), Some("multicast_or_group"));
        assert_eq!(mac_address_scope("invalid"), None);

        let mut wifi = BTreeMap::new();
        wifi.insert("type".into(), "WIFI".into());
        wifi.insert("mac".into(), "AA:BB:CC:DD:EE:FF".into());
        wifi.insert("firstseen".into(), "2026-12-26 01:02:03".into());
        wifi.insert("ssid".into(), "Fixture".into());
        wifi.insert("rssi".into(), "-61".into());
        assert_eq!(address_kind("csv", &wifi), Some("wifi"));
        assert_eq!(observation_fingerprint(&wifi, "csv"), observation_fingerprint(&wifi, "csv"));

        let mut ble = BTreeMap::new();
        ble.insert("type".into(), "BLE".into());
        ble.insert("address".into(), "AA:BB:CC:DD:EE:FF".into());
        ble.insert("timestamp".into(), "2026-12-26T01:02:03Z".into());
        assert_eq!(address_kind("bluetooth_devices", &ble), Some("bluetooth"));
        assert_ne!(observation_fingerprint(&wifi, "csv"), observation_fingerprint(&ble, "bluetooth_devices"));

        let db = Connection::open_in_memory().expect("db");
        init_db(&db).expect("schema");
        insert_observation(&db, "source-a", "csv", 1, &wifi).expect("first import");
        insert_observation(&db, "source-b", "csv", 1, &wifi).expect("second source import");
        let links: i64 = db.query_row("SELECT COUNT(*) FROM observation_fingerprints", [], |r| r.get(0)).expect("fingerprint links");
        assert_eq!(links, 2, "matching observations remain separately attributable to both source files");
        let observations: i64 = db.query_row("SELECT COUNT(*) FROM observations", [], |r| r.get(0)).expect("observations");
        assert_eq!(observations, 2, "cross-source matching never deletes or merges original observations");
    }

}

#[cfg(all(test, unix))]
mod vault_tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn reject_linked_vault_destinations_without_changing_external_permissions() -> Result<()> {
        check_vault(false)
    }

    #[test]
    #[cfg_attr(target_os = "android", ignore = "requires permission to create hard links")]
    fn hardlinked_vault() -> Result<()> {
        check_vault(true)
    }

    fn check_vault(hard: bool) -> Result<()> {
        let root = std::env::temp_dir().join(format!("hd-links-{hard}-{}", std::process::id()));
        fs::create_dir(&root)?;
        let external = root.join("external");
        fs::create_dir(&external)?;
        let redirected = root.join("redirected");
        symlink(&external, &redirected)?;
        let bytes = b"synthetic";
        let hash = sha256(bytes);
        let input = Path::new("fixture.csv");
        let dir_rejected = preserve_original(input, &redirected, bytes, &hash).is_err();
        let vault = root.join("vault");
        fs::create_dir(&vault)?;
        let original = external.join("original");
        fs::write(&original, bytes)?;
        fs::set_permissions(&original, fs::Permissions::from_mode(0o600))?;
        let target = vault.join(format!("{hash}.csv"));
        symlink(&original, &target)?;
        let link_rejected = preserve_original(input, &vault, bytes, &hash).is_err();
        fs::remove_file(&target)?;
        if hard {
            fs::hard_link(&original, &target)?;
            assert!(preserve_original(input, &vault, bytes, &hash).is_err());
        }
        let mode = original.metadata()?.permissions().mode() & 0o777;
        fs::remove_dir_all(root)?;
        assert_eq!((dir_rejected, link_rejected, mode), (true, true, 0o600));
        Ok(())
    }

    #[test]
    fn repeat_preservation_verifies_existing_bytes() -> Result<()> {
        let vault = std::env::temp_dir().join(format!("hd-repeat-{}", std::process::id()));
        fs::create_dir(&vault)?;
        let input = Path::new("fixture.csv");
        let bytes = vec![42; 131_073];
        let hash = sha256(&bytes);
        let path = preserve_original(input, &vault, &bytes, &hash)?;
        assert_eq!(path, preserve_original(input, &vault, &bytes, &hash)?);
        fs::remove_file(&path)?;
        fs::write(&path, vec![43; bytes.len()])?;
        assert!(preserve_original(input, &vault, &bytes, &hash).is_err());
        fs::remove_dir_all(vault)?;
        Ok(())
    }
}

#[cfg(test)]
mod streaming_tests {
    use super::*;

    #[test]
    fn hash_rejects_short_and_growing_inputs() -> Result<()> {
        let bytes = vec![7; 32_769];
        assert_eq!(stream_hash(bytes.as_slice(), 32_769)?, sha256(&bytes));
        assert!(stream_hash(bytes.as_slice(), 32_768).is_err());
        assert!(stream_hash(bytes.as_slice(), 32_770).is_err());
        Ok(())
    }

    #[test]
    fn interrupted_import_rolls_back_then_retries_with_last_network_match() -> Result<()> {
        let root = std::env::temp_dir().join(format!("hd-stream-{}", std::process::id()));
        fs::create_dir(&root)?;
        let input = root.join("fixture.db");
        let vault = root.join("vault");
        let output = root.join("derived.db");
        Connection::open(&input)?.execute_batch(
            "CREATE TABLE location(bssid TEXT);
             INSERT INTO location VALUES('02:00:00:00:00:01');
             CREATE TABLE network(bssid TEXT,ssid TEXT);
             INSERT INTO network VALUES('02:00:00:00:00:01','old'),('02:00:00:00:00:01','new');
             CREATE TABLE route(lat REAL,lon REAL);
             INSERT INTO route VALUES(1,2),(3,4);",
        )?;
        let db = Connection::open(&output)?;
        init_db(&db)?;
        db.execute_batch(
            "CREATE TRIGGER stop_import BEFORE INSERT ON routes WHEN NEW.source_record=2
             BEGIN SELECT RAISE(ABORT,'fixture failure'); END;",
        )?;
        let result = import_path(&input, &vault, &output);
        assert!(matches!(result, Err(e) if e.to_string().contains("fixture failure")));
        for table in ["source_files", "source_tables", "source_rows", "observations", "routes", "import_runs"] {
            let count: i64 = db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
            assert_eq!(count, 0, "{table}");
        }
        db.execute_batch("DROP TRIGGER stop_import")?;
        assert_eq!(import_path(&input, &vault, &output)?["new_raw_rows"], 5);
        assert_eq!(import_path(&input, &vault, &output)?["new_raw_rows"], 0);
        let ssid: String = db.query_row(
            "SELECT ssid FROM observations WHERE source_table='location'", [], |r| r.get(0),
        )?;
        assert_eq!(ssid, "new");
        drop(db);
        fs::remove_dir_all(root)?;
        Ok(())
    }
}

#[cfg(test)]
mod csv_stream_tests {
    use super::*;

    #[test]
    fn csv_handles_bom_buffer_splits_multiline_and_eof() -> Result<()> {
        let text = format!("\u{feff}\"{}\"\"é\r\n雪\",tail\r\nlast,", "a".repeat(8187));
        let mut input = csv_reader(text.as_bytes())?.peekable();
        let row = next_csv_record(&mut input)?.ok_or("missing row")?;
        assert_eq!(row[0], format!("{}\"é\r\n雪", "a".repeat(8187)));
        assert_eq!(row[1], "tail");
        assert_eq!(next_csv_record(&mut input)?.ok_or("missing tail")?, ["last", ""]);
        assert!(next_csv_record(&mut input)?.is_none());
        Ok(())
    }

    #[test]
    fn csv_limits_and_invalid_utf8_roll_back_prior_rows() -> Result<()> {
        let root = std::env::temp_dir().join(format!("hd-csv-{}", std::process::id()));
        fs::create_dir(&root)?;
        let path = root.join("input.csv");
        let output = root.join("derived.db");
        let vault = root.join("vault");
        for (tail, message) in [
            (vec![b'x'; MAX_CSV_RECORD + 1], "4 MiB"),
            (vec![b','; MAX_CSV_FIELDS], "4096 fields"),
            (vec![0xff], "utf-8"),
            (vec![b'"'], "unterminated"),
        ] {
            let mut bytes = b"WigleWifi-1.6,model=test\nSSID\nvalid\n".to_vec();
            bytes.extend(tail);
            fs::write(&path, bytes)?;
            let result = import_path(&path, &vault, &output);
            assert!(matches!(result, Err(e) if e.to_string().contains(message)));
            let db = Connection::open(&output)?;
            for table in ["source_files", "source_rows", "observations", "import_runs"] {
                let count: i64 = db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?;
                assert_eq!(count, 0);
            }
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn csv_matches_committed_across_sources_once() -> Result<()> {
        let root = std::env::temp_dir().join(format!("hd-csv-match-{}", std::process::id()));
        fs::create_dir(&root)?;
        let output = root.join("derived.db");
        let vault = root.join("vault");
        for name in ["one", "two", "two"] {
            let path = root.join(format!("{name}.csv"));
            let data = format!("WigleWifi-1.6,model={name}\nMAC,Type,FirstSeen,RSSI\n02:00:00:00:00:01,WIFI,2026-12-26T01:02:03Z,-60\n");
            fs::write(&path, data)?;
            import_path(&path, &vault, &output)?;
        }
        let count: i64 = Connection::open(&output)?.query_row(
            "SELECT COUNT(*) FROM observation_matches WHERE match_status='confirmed'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(count, 1);
        fs::remove_dir_all(root)?;
        Ok(())
    }
}

#[cfg(test)]
mod xml_tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn kml_namespace_entities_cdata_and_extended_data() -> Result<()> {
        let xml = br#"<k:kml xmlns:k="http://www.opengis.net/kml/2.2">
            <!-- <Placemark/> -->
            <k:Placemark id="a&amp;b"><k:name>A&amp;B &#x3c;x&gt;</k:name>
            <k:description><![CDATA[a < b]]></k:description>
            <k:ExtendedData><k:Data name="SSID"><k:value>Test</k:value></k:Data>
            <k:SimpleData name="RSSI">-60</k:SimpleData></k:ExtendedData>
            <k:Point><k:coordinates>153,-27,5</k:coordinates></k:Point>
            </k:Placemark></k:kml>"#;
        let mut rows = Vec::new();
        scan_xml(&xml[..], Kind::Kml, |_, row| { rows.push(row); Ok(()) })?;
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        for (key, expected) in [("id", "a&b"), ("name", "A&B <x>"), ("description", "a < b"),
            ("ssid", "Test"), ("rssi", "-60"), ("longitude", "153"), ("latitude", "-27"), ("altitude", "5")] {
            assert_eq!(row[key], expected);
        }
        Ok(())
    }

    #[test]
    fn gpx_preserves_legacy_group_numbering() -> Result<()> {
        let db = Connection::open_in_memory()?;
        init_db(&db)?;
        let xml = b"<gpx><rtept/><trkpt lat='1' lon='2'/><wpt/><trkpt/></gpx>";
        for expected in [4, 0] {
            let mut tx = db.unchecked_transaction()?;
            let stats = import_xml(&mut tx, "mixed", Cursor::new(xml), Kind::Gpx)?;
            tx.commit()?;
            assert_eq!(stats.inserted, expected);
        }
        let mut stmt = db.prepare("SELECT source_table FROM source_rows ORDER BY source_record")?;
        let tags = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(tags, ["wpt", "trkpt", "trkpt", "rtept"]);
        Ok(())
    }

    #[test]
    fn malformed_xml_rolls_back_all_observations() -> Result<()> {
        let root = std::env::temp_dir().join(format!("hd-xml-{}", std::process::id()));
        fs::create_dir(&root)?;
        let path = root.join("bad.kml");
        let output = root.join("db");
        for data in ["<kml><Placemark/><Placemark>", "<kml><Placemark/></gpx>",
            "<!DOCTYPE kml><kml/>", "<gpx/>", "<kml/><kml/>",
            "<kml><Placemark><name>&missing;</name></Placemark></kml>"] {
            fs::write(&path, data)?;
            assert!(import_path(&path, &root.join("vault"), &output).is_err(), "{data}");
            let db = Connection::open(&output)?;
            for table in ["source_files", "source_rows", "observations", "import_runs"] {
                let count: i64 = db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
                assert_eq!(count, 0);
            }
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn gpx_replays_only_when_legacy_order_requires_it() -> Result<()> {
        struct Counted {
            input: Cursor<Vec<u8>>,
            seeks: usize,
        }
        impl Read for Counted {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.input.read(buf)
            }
        }
        impl std::io::Seek for Counted {
            fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
                self.seeks += 1;
                self.input.seek(pos)
            }
        }

        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let db = Connection::open_in_memory()?;
            init_db(&db)?;
            let tags = ["wpt", "trkpt", "rtept"];
            let mut data = String::from("<gpx>");
            for group in order {
                let tag = tags[group];
                data.push_str(&format!("<{tag} lat='1' lon='3'/><{tag} lat='2' lon='3'/>"));
            }
            data.push_str("</gpx>");
            let mut input = Counted { input: Cursor::new(data.into_bytes()), seeks: 0 };
            let mut tx = db.unchecked_transaction()?;
            let stats = import_xml(&mut tx, "fixture", &mut input, Kind::Gpx)?;
            tx.commit()?;
            assert_eq!(input.seeks, usize::from(order != [0, 1, 2]));
            assert_eq!((stats.rows, stats.inserted), (6, 6));
            let mut stmt = db.prepare("SELECT source_table,source_record,latitude FROM observations ORDER BY source_record")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, usize>(1)?, r.get::<_, f64>(2)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            assert_eq!(rows.len(), 6);
            for (i, (table, index, lat)) in rows.iter().enumerate() {
                assert_eq!(table, tags[i / 2]);
                assert_eq!(*index, i + 1);
                assert_eq!(*lat, if i % 2 == 0 { 1.0 } else { 2.0 });
            }
        }
        Ok(())
    }

    #[test]
    fn malformed_gpx_discards_provisional_rows() -> Result<()> {
        let db = Connection::open_in_memory()?;
        init_db(&db)?;
        let mut tx = db.unchecked_transaction()?;
        let data = Cursor::new(b"<gpx><trkpt/><trkpt>");
        assert!(import_xml(&mut tx, "broken", data, Kind::Gpx).is_err());
        tx.commit()?;
        for table in ["source_rows", "observations"] {
            let n: i64 = db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?;
            assert_eq!(n, 0);
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod derived_tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn reject_linked_outputs_without_mutating_evidence() -> Result<()> {
        check_outputs(false)
    }

    #[test]
    #[cfg_attr(target_os = "android", ignore = "requires permission to create hard links")]
    fn hardlinked_outputs() -> Result<()> {
        check_outputs(true)
    }

    fn check_outputs(hard: bool) -> Result<()> {
        let root = std::env::temp_dir().join(format!("hd-output-{hard}-{}", std::process::id()));
        fs::create_dir(&root)?;
        let source = root.join("source.db");
        Connection::open(&source)?.execute_batch("CREATE TABLE route(lat REAL, lon REAL)")?;
        fs::set_permissions(&source, fs::Permissions::from_mode(0o640))?;
        let original = fs::read(&source)?;
        let vault = root.join("vault");
        let output = root.join("out.db");
        if hard {
            fs::hard_link(&source, &output)?;
            assert!(import_path(&source, &vault, &output).is_err());
            assert_eq!(fs::read(&source)?, original);
            assert_eq!(source.metadata()?.permissions().mode() & 0o777, 0o640);
            fs::remove_file(&output)?;
            fs::remove_dir_all(root)?;
            return Ok(());
        }
        let outside = root.join("outside");
        for suffix in ["", "-journal", "-wal", "-shm"] {
            let path = root.join(format!("out.db{suffix}"));
            symlink(&outside, &path)?;
            assert!(import_path(&source, &vault, &output).is_err(), "{suffix}");
            assert!(!outside.exists());
            assert!(!output.is_file());
            fs::remove_file(path)?;
        }
        let saved = vault.join(format!("{}.db", sha256(&original)));
        assert!(import_path(&source, &vault, &saved).is_err());
        assert_eq!(saved.metadata()?.permissions().mode() & 0o777, 0o400);
        assert_eq!(fs::read(saved)?, original);
        import_path(&source, &vault, &output)?;
        assert_eq!(output.metadata()?.permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::read(source)?, original);
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
