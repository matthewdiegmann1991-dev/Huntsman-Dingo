#![forbid(unsafe_code)]

use ring::digest::{digest, Context, SHA256};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params, types::ValueRef};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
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
struct CsvDocument { headers: Vec<String>, rows: Vec<Vec<String>>, metadata: BTreeMap<String,String> }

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
    digest(&SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}
#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    Ok(())
}
#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> Result<()> { Ok(()) }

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
// Reject existing symlinks in destination paths before modifying filesystem state.
// This is a fail-closed preflight, not a substitute for descriptor-relative openat.
fn reject_symlink_components(path: &Path) -> Result<()> {
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(format!("symlinked destination component: {}", ancestor.display()).into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
// Open the final vault component without following a symlink on Linux/Android.
// Parent-directory replacement still requires descriptor-relative traversal.
fn hash_vault_object(path: &Path) -> Result<String> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Linux/Android O_NOFOLLOW: reject a symlink at the final component.
        const O_NOFOLLOW: i32 = 0o400000;
        options.custom_flags(O_NOFOLLOW);
    }
    let mut file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err("vault object is not a regular file".into());
    }
    let mut context = Context::new(&SHA256);
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 { break; }
        context.update(&buffer[..count]);
    }
    Ok(context.finish().as_ref().iter().map(|byte| format!("{byte:02x}")).collect())
}
fn preserve_original(input: &Path, vault: &Path, bytes: &[u8], hash: &str) -> Result<PathBuf> {
    reject_symlink_components(vault)?;
    fs::create_dir_all(vault)?;
    reject_symlink_components(vault)?;
    set_mode(vault, 0o700)?;
    let ext = input.extension().and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && s.len() <= 12 && s.bytes().all(|b| b.is_ascii_alphanumeric())).unwrap_or("bin");
    let target = vault.join(format!("{hash}.{ext}"));
    reject_symlink_components(&target)?;
    match OpenOptions::new().write(true).create_new(true).open(&target) {
        Ok(mut file) => {
            // Remove an incomplete object if writing, syncing or permission-setting fails.
            // Do not leave a truncated hash-named object that blocks future imports.
            let write_result = (|| -> Result<()> {
                file.write_all(bytes)?;
                file.sync_all()?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    file.set_permissions(fs::Permissions::from_mode(0o400))?;
                }
                Ok(())
            })();
            if let Err(error) = write_result {
                // Remove by path only if it still refers to the inode we created.
                // An attacker able to replace vault entries still requires
                // descriptor-relative operations for race-free protection.
                let created = file.metadata();
                let current = fs::symlink_metadata(&target);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if let (Ok(created), Ok(current)) = (&created, &current) {
                        if created.dev() == current.dev() && created.ino() == current.ino() {
                            let _ = fs::remove_file(&target);
                        }
                    }
                }
                #[cfg(not(unix))]
                {
                    let _ = (created, current);
                }
                return Err(error);
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            // Existing objects must not be chmodded or followed through symlinks.
            reject_symlink_components(&target)?;
            if !fs::symlink_metadata(&target)?.file_type().is_file() {
                return Err("vault object is not a regular file".into());
            }
            if hash_vault_object(&target)? != hash { return Err("vault collision or modified original".into()); }
        }
        Err(e) => return Err(e.into()),
    }
    reject_symlink_components(&target)?;
    if hash_vault_object(&target)? != hash { return Err("vault copy failed SHA-256 verification".into()); }
    Ok(target)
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
    db.execute_batch("CREATE INDEX IF NOT EXISTS observations_bssid_normalized ON observations(bssid_normalized);")?;
    Ok(())
}

fn field<'a>(row: &'a BTreeMap<String,String>, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|n| row.get(&n.to_ascii_lowercase()).map(String::as_str)).filter(|s| !s.is_empty())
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
    Ok(db.execute("INSERT OR IGNORE INTO source_rows(source_sha256,source_table,source_record,raw_json) VALUES(?1,?2,?3,?4)",
        params![hash,table,index as i64,raw])? > 0)
}
fn normalize_bssid(raw: &str) -> Option<String> {
    let hex: String = raw.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 12 || !raw.chars().all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '-' | '.' | ' ')) {
        return None;
    }
    Some((0..6).map(|i| hex[i * 2..i * 2 + 2].to_ascii_lowercase()).collect::<Vec<_>>().join(":"))
}

fn insert_observation(db: &Connection, hash: &str, table: &str, index: u64, row: &BTreeMap<String,String>) -> Result<bool> {
    let raw = serde_json::to_string(row)?;
    let inserted = insert_raw(db,hash,table,index,&raw)?;
    let lat = number(row,&["currentlatitude","latitude","lat"]);
    let lon = number(row,&["currentlongitude","longitude","lon","lng"]);
    let valid_geo = lat.is_some_and(|v| (-90.0..=90.0).contains(&v)) && lon.is_some_and(|v| (-180.0..=180.0).contains(&v));
    let first = field(row,&["firstseen","first_seen","timestamp","time","datetime","observed_at","lasttime"]);
    let accuracy_m = number(row,&["accuracymeters","accuracy_m"]).or_else(|| if table == "location" { number(row,&["accuracy"]) } else { None });
    let key = format!("{table}:{index}");
    db.execute(
        "INSERT OR IGNORE INTO observations(source_sha256,record_key,source_table,source_record,network_id,bssid,bssid_normalized,ssid,auth_mode,first_seen_raw,first_seen_utc,channel,frequency_mhz,rssi_dbm,latitude,longitude,altitude_m,accuracy_m,hdop,rcois,mfgr_id,record_type,raw_json)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)",
        params![hash,key,table,index as i64,
            field(row,&["networkid","network_id","netid"]),field(row,&["mac","bssid","address","macaddress"]),
            field(row,&["mac","bssid","address","macaddress"]).and_then(normalize_bssid),
            field(row,&["ssid","networkname"]),field(row,&["authmode","auth_mode","capabilities","security"]),
            first,utc_candidate(first),field(row,&["channel"]),number(row,&["frequency","frequency_mhz","freq"]),
            number(row,&["rssi","level","signal","signalstrength"]),if valid_geo {lat} else {None},
            if valid_geo {lon} else {None},number(row,&["altitudemeters","altitude","ele"]),
            accuracy_m,number(row,&["hdop"]),field(row,&["rcois"]),
            field(row,&["mfgrid","manufacturerid","manufacturer_id"]),field(row,&["type","recordtype"]),raw])?;
    Ok(inserted)
}
fn insert_route(db: &Connection, hash: &str, index: u64, row: &BTreeMap<String,String>) -> Result<bool> {
    let latitude = number(row, &["lat", "latitude"]);
    let longitude = number(row, &["lon", "longitude"]);
    let valid_geo = latitude.is_some_and(|v| (-90.0..=90.0).contains(&v))
        && longitude.is_some_and(|v| (-180.0..=180.0).contains(&v));
    let (latitude, longitude) = if valid_geo {
        (latitude, longitude)
    } else {
        (None, None)
    };
    let raw = serde_json::to_string(row)?;
    let inserted = db.execute("INSERT OR IGNORE INTO routes(source_sha256,source_record,run_id,latitude,longitude,altitude_m,accuracy_m,time_raw,wifi_visible,cell_visible,bt_visible,raw_json)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![hash,index as i64,field(row,&["run_id","runid"]),latitude,
            longitude,number(row,&["altitude","altitudemeters"]),
            number(row,&["accuracy","accuracymeters"]),field(row,&["time","timestamp"]),
            field(row,&["wifi_visible","wifivisible"]),field(row,&["cell_visible","cellvisible"]),
            field(row,&["bt_visible","btvisible"]),raw])? > 0;
    Ok(inserted)
}

fn csv_records(bytes: &[u8]) -> Result<CsvDocument> {
    let data = bytes.strip_prefix(&[0xef,0xbb,0xbf]).unwrap_or(bytes);
    let input = std::str::from_utf8(data)?;
    let mut records=Vec::new(); let mut row=Vec::new(); let mut cell=String::new();
    let mut quoted=false; let mut after=false; let mut chars=input.chars().peekable();
    while let Some(ch)=chars.next() {
        if quoted {
            match ch { '"' if chars.peek()==Some(&'"') => { chars.next(); cell.push('"'); }, '"' => {quoted=false;after=true;}, _=>cell.push(ch) }
        } else if after {
            match ch {
                ','=>{row.push(std::mem::take(&mut cell));after=false;}
                '\n'|'\r'=>{row.push(std::mem::take(&mut cell));records.push(std::mem::take(&mut row));after=false;if ch=='\r'&&chars.peek()==Some(&'\n'){chars.next();}}
                ' '|'\t'=>{}
                _=>return Err("invalid character after closing CSV quote".into())
            }
        } else {
            match ch {
                '"' if cell.is_empty()=>quoted=true,
                '"'=>return Err("quote inside unquoted CSV field".into()),
                ','=>row.push(std::mem::take(&mut cell)),
                '\n'|'\r'=>{row.push(std::mem::take(&mut cell));records.push(std::mem::take(&mut row));if ch=='\r'&&chars.peek()==Some(&'\n'){chars.next();}}
                _=>cell.push(ch)
            }
        }
    }
    if quoted{return Err("unterminated CSV quote".into());}
    if !cell.is_empty()||!row.is_empty()||after{row.push(cell);records.push(row);}
    if records.is_empty(){return Err("CSV has no records".into());}
    let meta_idx=usize::from(records[0].first().is_some_and(|s|s.starts_with("WigleWifi-")));
    let mut meta=BTreeMap::new();
    if meta_idx==1 {
        meta.insert("format".into(),records[0][0].clone());
        for item in records[0].iter().skip(1){if let Some((k,v))=item.split_once('='){meta.insert(k.to_ascii_lowercase(),v.to_string());}}
    }
    if records.len()<=meta_idx{return Err("CSV has no column header".into());}
    let headers:Vec<String>=records[meta_idx].iter().map(|s|s.trim().to_ascii_lowercase()).collect();
    let unique:BTreeSet<_>=headers.iter().collect();
    if unique.len()!=headers.len(){return Err("CSV contains duplicate column names".into());}
    Ok(CsvDocument { headers, rows: records.into_iter().skip(meta_idx+1).collect(), metadata: meta })
}
fn import_csv(db:&Connection,hash:&str,bytes:&[u8])->Result<Stats>{
    let doc=csv_records(bytes)?;let headers=doc.headers;let rows=doc.rows;let meta=doc.metadata;let mut st=Stats::default();
    if !meta.is_empty(){insert_raw(db,hash,"csv_metadata",0,&serde_json::to_string(&meta)?)?;}
    for(i,cells)in rows.iter().enumerate(){
        if cells.iter().all(String::is_empty){continue;}
        let mut map=BTreeMap::new();
        for(n,h)in headers.iter().enumerate(){map.insert(h.clone(),cells.get(n).cloned().unwrap_or_default());}
        for(n,v)in cells.iter().skip(headers.len()).enumerate(){map.insert(format!("_extra_{}",n+1),v.clone());}
        st.rows+=1;if insert_observation(db,hash,"csv",(i+1)as u64,&map)?{st.inserted+=1;}
    }Ok(st)
}

fn val(v:ValueRef<'_>)->String{
    match v{ValueRef::Null=>String::new(),ValueRef::Integer(x)=>x.to_string(),ValueRef::Real(x)=>x.to_string(),
        ValueRef::Text(x)=>String::from_utf8_lossy(x).into_owned(),ValueRef::Blob(x)=>format!("hex:{}",x.iter().map(|b|format!("{b:02x}")).collect::<String>())}
}
fn import_sqlite(db:&Connection,hash:&str,path:&Path)->Result<Stats>{
    let source=Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_ONLY|OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    source.pragma_update(None,"query_only","ON")?;
    let check:String=source.query_row("PRAGMA quick_check",[],|r|r.get(0))?;
    if check!="ok"{return Err(format!("source SQLite quick_check failed: {check}").into());}
    let mut s=source.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?;
    let names=s.query_map([],|r|r.get::<_,String>(0))?.collect::<std::result::Result<Vec<_>,_>>()?;drop(s);
    db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS wigle_network_enrichment (bssid TEXT PRIMARY KEY, row_json TEXT NOT NULL); DELETE FROM wigle_network_enrichment;")?;
    if names.iter().any(|name| name == "network") {
        let mut network_stmt = source.prepare("SELECT * FROM network")?;
        let columns: Vec<String> = network_stmt.column_names().iter().map(|name| name.to_ascii_lowercase()).collect();
        let mut network_rows = network_stmt.query([])?;
        while let Some(record) = network_rows.next()? {
            let mut network_row = BTreeMap::new();
            for (index, name) in columns.iter().enumerate() {
                network_row.insert(name.clone(), val(record.get_ref(index)?));
            }
            if let Some(raw_bssid) = field(&network_row, &["bssid", "mac"]) {
                let key = normalize_bssid(raw_bssid).unwrap_or_else(|| raw_bssid.to_ascii_lowercase());
                db.execute(
                    "INSERT OR REPLACE INTO wigle_network_enrichment(bssid,row_json) VALUES(?1,?2)",
                    params![key, serde_json::to_string(&network_row)?],
                )?;
            }
        }
    }
    let mut st=Stats::default();
    for table in names {
        let escaped = table.replace('"', "\"\"");
        let mut stmt = source.prepare(&format!("SELECT * FROM \"{escaped}\""))?;
        let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_ascii_lowercase()).collect();
        let mut cursor = stmt.query([])?;
        let mut count: u64 = 0;
        while let Some(record) = cursor.next()? {
            count += 1;
            st.rows += 1;
            let mut rawrow = BTreeMap::new();
            for (index, name) in cols.iter().enumerate() {
                rawrow.insert(name.clone(), val(record.get_ref(index)?));
            }
            let raw = serde_json::to_string(&rawrow)?;
            if insert_raw(db, hash, &table, count, &raw)? { st.inserted += 1; }
            if table == "route" {
                if insert_route(db, hash, count, &rawrow)? { st.routes += 1; }
                continue;
            }
            let mut merged = rawrow.clone();
            if table == "location" {
                if let Some(raw_bssid) = field(&rawrow, &["bssid"]) {
                    let b = normalize_bssid(raw_bssid).unwrap_or_else(|| raw_bssid.to_ascii_lowercase());
                    let network_json = db.query_row(
                        "SELECT row_json FROM wigle_network_enrichment WHERE bssid = ?1",
                        [&b],
                        |record| record.get::<_, String>(0),
                    ).optional()?;
                    if let Some(network_json) = network_json {
                        let net: BTreeMap<String, String> = serde_json::from_str(&network_json)?;
                        for (key, value) in net {
                            if !value.is_empty() {
                                merged.entry(key).or_insert(value);
                            }
                        }
                    }
                }
            }
            let _ = insert_observation(db, hash, &table, count, &merged)?;
        }
        drop(cursor);
        db.execute(
            "INSERT OR REPLACE INTO source_tables(source_sha256,table_name,columns_json,row_count) VALUES(?1,?2,?3,?4)",
            params![hash, table, serde_json::to_string(&cols)?, count as i64],
        )?;
        st.tables += 1;
    }Ok(st)
}

fn attrs(open:&str)->BTreeMap<String,String>{
    let mut out=BTreeMap::new();let b=open.as_bytes();let mut i=open.find(char::is_whitespace).unwrap_or(open.len());
    while i<b.len(){
        while i<b.len()&&(b[i].is_ascii_whitespace()||b[i]==b'/'||b[i]==b'>'){i+=1;}
        let start=i;while i<b.len()&&(b[i].is_ascii_alphanumeric()||b"_-:".contains(&b[i])){i+=1;}
        if start==i{i+=1;continue;}
        let key=open[start..i].rsplit(':').next().unwrap_or("").to_ascii_lowercase();
        while i<b.len()&&b[i].is_ascii_whitespace(){i+=1;}
        if b.get(i)!=Some(&b'='){continue;}i+=1;
        while i<b.len()&&b[i].is_ascii_whitespace(){i+=1;}
        let Some(&q)=b.get(i)else{break;};if q!=b'\''&&q!=b'"'{continue;}i+=1;let v=i;
        while i<b.len()&&b[i]!=q{i+=1;}if i<=b.len(){out.insert(key,decode_xml(&open[v..i]));}i=i.saturating_add(1);
    }out
}
fn decode_xml(s: &str) -> String {
    // Decode each predefined entity once, not recursively.
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}
fn tag_text(body:&str,tag:&str)->Option<String>{
    let open=format!("<{tag}");let p=body.find(&open)?;let gt=body[p..].find('>')?+p+1;let close=format!("</{tag}>");let end=body[gt..].find(&close)?+gt;
    let v=body[gt..end].trim();if v.is_empty(){None}else{Some(decode_xml(v))}
}
fn blocks<'a>(input:&'a str,tag:&str)->Vec<(BTreeMap<String,String>,&'a str)>{
    let mut out=Vec::new();let open=format!("<{tag}");let close=format!("</{tag}>");let mut p=0;
    while let Some(rel)=input[p..].find(&open){
        let start=p+rel;let boundary=input.as_bytes().get(start+open.len()).copied();
        if boundary.is_some_and(|b|b.is_ascii_alphanumeric()||b==b'_'||b==b'-'){p=start+open.len();continue;}
        let Some(g)=input[start..].find('>')else{break;};let gt=start+g;let opening=&input[start..=gt];let a=attrs(opening);
        if opening.trim_end().ends_with("/>"){out.push((a,""));p=gt+1;continue;}
        let Some(e)=input[gt+1..].find(&close)else{break;};let end=gt+1+e;out.push((a,&input[gt+1..end]));p=end+close.len();
    }out
}
fn import_xml(db:&Connection,hash:&str,bytes:&[u8],kind:Kind)->Result<Stats>{
    let xml=std::str::from_utf8(bytes)?;let upper=xml.to_ascii_uppercase();
    if upper.contains("<!DOCTYPE")||upper.contains("<!ENTITY"){return Err("DTD/entity declarations are rejected".into());}
    let mut st=Stats::default();
    if kind==Kind::Kml{
        for(n,(mut map,body))in blocks(xml,"Placemark").into_iter().enumerate(){
            if let Some(v)=tag_text(body,"name"){map.insert("name".into(),v);}
            if let Some(v)=tag_text(body,"description"){map.insert("description".into(),v);}
            if let Some(c)=tag_text(body,"coordinates"){if let Some(t)=c.split_whitespace().next(){let p:Vec<_>=t.split(',').collect();if p.len()>=2{map.insert("longitude".into(),p[0].into());map.insert("latitude".into(),p[1].into());if let Some(a)=p.get(2){map.insert("altitude".into(),(*a).into());}}}}
            for(a,b)in blocks(body,"Data"){if let(Some(k),Some(v))=(a.get("name"),tag_text(b,"value")){map.insert(k.to_ascii_lowercase(),v);}}
            for(a,b)in blocks(body,"SimpleData"){if let Some(k)=a.get("name"){map.insert(k.to_ascii_lowercase(),decode_xml(b.trim()));}}
            st.rows+=1;if insert_observation(db,hash,"kml_placemark",(n+1)as u64,&map)?{st.inserted+=1;}
        }
    }else{
        let mut n=0_u64;
        for tag in ["wpt","trkpt","rtept"]{for(mut map,body)in blocks(xml,tag){
            if let Some(v)=tag_text(body,"name"){map.insert("name".into(),v);}
            if let Some(v)=tag_text(body,"time"){map.insert("time".into(),v);}
            if let Some(v)=tag_text(body,"ele"){map.insert("altitude".into(),v);}
            if let Some(v)=tag_text(body,"hdop"){map.insert("hdop".into(),v);}
            if let Some(v)=map.get("lat").cloned(){map.insert("latitude".into(),v);}
            if let Some(v)=map.get("lon").cloned(){map.insert("longitude".into(),v);}
            n+=1;st.rows+=1;if insert_observation(db,hash,tag,n,&map)?{st.inserted+=1;}
        }}
    }Ok(st)
}

// Path equality is insufficient: distinct hard links may name the same inode.
// This is a preflight check, not protection against concurrent path replacement.
fn reject_database_alias(source: &Path, destination: &Path) -> Result<()> {
    let destination_meta = match fs::symlink_metadata(destination) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    if !destination_meta.is_file() {
        return Err("derived database is not a regular file".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let source_meta = fs::metadata(source)?;
        if source_meta.dev() == destination_meta.dev()
            && source_meta.ino() == destination_meta.ino()
        {
            return Err("derived database must not alias source or vault object".into());
        }
    }
    if source.canonicalize()? == destination.canonicalize()? {
        return Err("derived database must not alias source or vault object".into());
    }
    Ok(())
}

fn import_path(input:&Path,vault:&Path,db_path:&Path)->Result<Value>{
    let before=fs::metadata(input)?;if !before.is_file(){return Err("input must be a regular file".into());}
    if before.len()>MAX_INPUT{return Err("input exceeds 512 MiB safety limit".into());}
    reject_symlink_components(db_path)?;
    reject_database_alias(input, db_path)?;
    let file=File::open(input)?;let mut bytes=Vec::with_capacity(before.len()as usize);file.take(MAX_INPUT+1).read_to_end(&mut bytes)?;
    if bytes.len()as u64!=before.len(){return Err("input size changed while reading".into());}
    let after=fs::metadata(input)?;if after.len()!=before.len()||after.modified().ok()!=before.modified().ok(){return Err("input changed during acquisition".into());}
    let hash=sha256(&bytes);let kind=detect(input,&bytes)?;let vault_path=preserve_original(input,vault,&bytes,&hash)?;
    reject_symlink_components(db_path)?;
    if let Some(parent)=db_path.parent().filter(|p|!p.as_os_str().is_empty()){fs::create_dir_all(parent)?;}
    reject_symlink_components(db_path)?;
    reject_database_alias(input, db_path)?;
    reject_database_alias(&vault_path, db_path)?;
    // Never change permissions on a pre-existing database or special file.
    // An existing database may have permissions managed by its owner.
    let db_existed = match fs::symlink_metadata(db_path) {
        Ok(metadata) if metadata.file_type().is_file() => true,
        Ok(_) => return Err("derived database is not a regular file".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };
    let db=Connection::open(db_path)?;
    if !db_existed { set_mode(db_path,0o600)?; }
    init_db(&db)?;
    // Configure file-backed temporary storage before opening the transaction.
    // Changing temp_store inside an active transaction can invalidate temp objects.
    db.pragma_update(None, "temp_store", "FILE")?;
    let tx=db.unchecked_transaction()?;
    tx.execute("INSERT OR IGNORE INTO source_files(source_sha256,original_path,original_name,media_type,byte_length,imported_unix,vault_path) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![hash,input.to_string_lossy().to_string(),input.file_name().and_then(|name| name.to_str()).unwrap_or("unknown").to_string(),kind.label(),bytes.len()as i64,now_unix(),vault_path.to_string_lossy().to_string()])?;
    let stats=match kind{Kind::Csv=>import_csv(&tx,&hash,&bytes)?,Kind::Sqlite=>import_sqlite(&tx,&hash,&vault_path)?,Kind::Kml|Kind::Gpx=>import_xml(&tx,&hash,&bytes,kind)?};
    tx.execute("UPDATE source_files SET source_record_count=?2 WHERE source_sha256=?1",params![hash,stats.rows as i64])?;
    tx.execute("INSERT INTO import_runs(source_sha256,run_unix,rows_seen,rows_inserted,status) VALUES(?1,?2,?3,?4,'complete')",
        params![hash,now_unix(),stats.rows as i64,stats.inserted as i64])?;
    tx.commit()?;
    Ok(json!({"status":"complete","source_sha256":hash,"media_type":kind.label(),"byte_length":bytes.len(),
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
    fn xml_entities_are_not_recursively_decoded() {
        assert_eq!(decode_xml("&amp;lt;"), "&lt;");
        assert_eq!(decode_xml("&amp;amp;"), "&amp;");
        assert_eq!(decode_xml("&lt;&gt;&amp;"), "<>&");
    }
    #[test]fn csv_quotes_crlf_and_metadata(){
        let b=b"WigleWifi-1.6,model=fixture,release=15\r\nMAC,SSID,FirstSeen,RSSI,CurrentLatitude,CurrentLongitude\r\nAA:BB:CC:DD:EE:FF,\"Cafe, \"\"North\"\"\",2026-12-26 01:02:03,-61,-27.4,153.0\r\n";
        let doc=csv_records(b).expect("csv");assert_eq!(doc.headers[1],"ssid");assert_eq!(doc.rows[0][1],"Cafe, \"North\"");
        assert_eq!(doc.metadata.get("model").map(String::as_str),Some("fixture"));
        assert!(utc_candidate(Some(&doc.rows[0][2])).is_none());
    }
    #[test]fn malformed_csv_rejected(){assert!(csv_records(b"a,b\n\"open,x").is_err());assert!(csv_records(b"a,b\nx\"y,z").is_err());}
    #[test]
    fn route_coordinates_outside_geographic_bounds_are_not_normalised() {
        let db = Connection::open_in_memory().expect("in-memory database");
        init_db(&db).expect("schema");
        for (index, latitude, longitude, expected) in [
            (1, "91", "153", (None, None)),
            (2, "-27", "181", (None, None)),
            (3, "-27.4", "153.0", (Some(-27.4), Some(153.0))),
            (4, "-90", "180", (Some(-90.0), Some(180.0))),
        ] {
            let mut row = BTreeMap::new();
            row.insert("lat".into(), latitude.into());
            row.insert("lon".into(), longitude.into());
            assert!(insert_route(&db, "fixture", index, &row).expect("insert route"));
            let (lat, lon, raw): (Option<f64>, Option<f64>, String) = db.query_row(
                "SELECT latitude, longitude, raw_json FROM routes WHERE source_sha256 = ?1 AND source_record = ?2",
                params!["fixture", index as i64],
                |record| Ok((record.get(0)?, record.get(1)?, record.get(2)?)),
            ).expect("stored coordinates");
            assert_eq!((lat, lon), expected);
            assert_eq!(serde_json::from_str::<BTreeMap<String, String>>(&raw).expect("raw row"), row);
        }
    }
    #[cfg(unix)]
    #[test]
    fn symlinked_destination_components_are_rejected() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!(
            "wigle-symlink-{}-{}", std::process::id(), now_unix()
        ));
        let actual = root.join("actual");
        let linked = root.join("linked");
        fs::create_dir_all(&actual).expect("create fixture");
        symlink(&actual, &linked).expect("create symlink");
        assert!(reject_symlink_components(&linked.join("vault")).is_err());
        assert!(reject_symlink_components(&linked.join("derived.sqlite3")).is_err());
        fs::remove_dir_all(&root).expect("cleanup fixture");
    }
    #[cfg(unix)]
    #[test]
    fn existing_vault_symlink_is_rejected_without_chmodding_target() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let root = std::env::temp_dir().join(format!(
            "wigle-vault-link-{}-{}", std::process::id(), now_unix()
        ));
        fs::create_dir_all(&root).expect("fixture");
        let input = root.join("source.csv");
        let vault = root.join("vault");
        fs::create_dir(&vault).expect("vault");
        let bytes = b"fixture";
        let hash = sha256(bytes);
        let external = root.join("external");
        fs::write(&external, bytes).expect("external");
        let before = fs::metadata(&external).expect("metadata").permissions().mode();
        symlink(&external, vault.join(format!("{hash}.csv"))).expect("symlink");
        assert!(preserve_original(&input, &vault, bytes, &hash).is_err());
        let after = fs::metadata(&external).expect("metadata").permissions().mode();
        assert_eq!(before, after);
        fs::remove_dir_all(&root).expect("cleanup");
    }
    #[test]fn invalid_coordinates_not_normalised(){let mut m=BTreeMap::new();m.insert("latitude".into(),"91".into());assert!(!number(&m,&["latitude"]).is_some_and(|v|(-90.0..=90.0).contains(&v)));}
    #[test]fn xml_attrs_and_entities(){assert_eq!(decode_xml("A&amp;B &lt;x&gt;"),"A&B <x>");let a=attrs("<trkpt lat=\"-27.4\" lon='153.0'>");assert_eq!(a.get("lat").map(String::as_str),Some("-27.4"));}
    #[test]fn xml_blocks(){assert_eq!(blocks("<kml><Placemark><name>x</name></Placemark></kml>","Placemark").len(),1);assert_eq!(blocks("<gpx><trkpt lat='1' lon='2'></trkpt></gpx>","trkpt").len(),1);}
    #[test]
    fn sqlite_import_discovers_tables_joins_network_metadata_and_routes() {
        let path = std::env::temp_dir().join(format!("wigle-fixture-{}-{}.sqlite3", std::process::id(), now_unix()));
        let _ = fs::remove_file(&path);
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
        let stats = import_sqlite(&derived, "fixture-sha", &path).expect("read-only SQLite import");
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
    }

    #[cfg(unix)]
    #[test]
    fn database_hardlinks_cannot_modify_source_or_preserved_vault_object() -> Result<()> {
        struct Scratch(PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let root = std::env::temp_dir().join(format!(
            "wigle-hardlink-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&root)?;
        let _scratch = Scratch(root.clone());
        let source = root.join("source.sqlite3");
        let database = root.join("derived.sqlite3");
        let vault = root.join("vault");
        {
            let db = Connection::open(&source)?;
            db.execute_batch("CREATE TABLE fixture(value INTEGER);")?;
        }
        let original = fs::read(&source)?;
        fs::hard_link(&source, &database)?;
        let error = import_path(&source, &vault, &database).expect_err("source alias rejected");
        assert!(error.to_string().contains("must not alias"));
        assert_eq!(fs::read(&source)?, original);
        assert!(!vault.exists(), "source alias must fail before vault creation");
        fs::remove_file(&database)?;
        let saved = preserve_original(&source, &vault, &original, &sha256(&original))?;
        fs::hard_link(&saved, &database)?;
        let error = import_path(&source, &vault, &database).expect_err("vault alias rejected");
        assert!(error.to_string().contains("must not alias"));
        assert_eq!(fs::read(&saved)?, original);
        assert_eq!(fs::read(&source)?, original);
        Ok(())
    }

    #[test]
    fn vault_hash_streaming_matches_in_memory_sha256() {
        let path = std::env::temp_dir().join(format!(
            "wigle-hash-{}-{}", std::process::id(), now_unix()
        ));
        let bytes = vec![0x5au8; 1024 * 1024 + 7];
        fs::write(&path, &bytes).expect("write fixture");
        assert_eq!(hash_vault_object(&path).expect("stream hash"), sha256(&bytes));
        fs::remove_file(path).expect("cleanup");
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
        import_xml(&db, "gpx-fixture", xml, Kind::Gpx).expect("GPX import");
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
    }

}
