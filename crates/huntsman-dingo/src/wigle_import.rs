#![forbid(unsafe_code)]

use ring::digest::{digest, SHA256};
use rusqlite::{Connection, OpenFlags, params, types::ValueRef};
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
    if args.len() != 5 {
        return Err("usage: wigle-import INPUT --vault PRIVATE_DIR --db DERIVED.sqlite3".into());
    }

    let input = PathBuf::from(&args[0]);
    let mut vault = None;
    let mut db = None;
    for pair in args[1..].chunks_exact(2) {
        let key = pair[0].to_str().ok_or("option name must be valid UTF-8")?;
        let value = PathBuf::from(&pair[1]);
        match key {
            "--vault" if vault.is_none() => vault = Some(value),
            "--db" if db.is_none() => db = Some(value),
            "--vault" => return Err("duplicate --vault option".into()),
            "--db" => return Err("duplicate --db option".into()),
            _ => return Err(format!("unknown option: {key}").into()),
        }
    }

    let vault = vault.ok_or("missing --vault")?;
    let db = db.ok_or("missing --db")?;
    let report = import_path(&input, &vault, &db)?;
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
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

// Create new derived databases with restrictive permissions from their first byte.
// Existing databases are checked before SQLite opens them, then tightened to 0600.
fn prepare_derived_db(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if !metadata.file_type().is_file() {
                return Err("derived database must be a regular file, not a symlink or special file".into());
            }
            set_mode(path, 0o600)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            options.open(path)?;
        }
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
fn detect(path: &Path, bytes: &[u8]) -> Result<Kind> {
    if bytes.starts_with(b"SQLite format 3\0") { return Ok(Kind::Sqlite); }
    match path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "csv" => Ok(Kind::Csv), "kml" => Ok(Kind::Kml), "gpx" => Ok(Kind::Gpx),
        "sqlite" | "sqlite3" | "db" => Err("SQLite extension present but file signature is invalid".into()),
        _ => Err("unsupported input: expected SQLite signature or .csv/.kml/.gpx extension".into()),
    }
}
fn preserve_original(input: &Path, vault: &Path, bytes: &[u8], hash: &str) -> Result<PathBuf> {
    fs::create_dir_all(vault)?;
    set_mode(vault, 0o700)?;
    let ext = input.extension().and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && s.len() <= 12 && s.bytes().all(|b| b.is_ascii_alphanumeric())).unwrap_or("bin");
    let target = vault.join(format!("{hash}.{ext}"));
    match OpenOptions::new().write(true).create_new(true).open(&target) {
        Ok(mut file) => { file.write_all(bytes)?; file.sync_all()?; }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if sha256(&fs::read(&target)?) != hash { return Err("vault collision or modified original".into()); }
        }
        Err(e) => return Err(e.into()),
    }
    set_mode(&target, 0o400)?;
    if sha256(&fs::read(&target)?) != hash { return Err("vault copy failed SHA-256 verification".into()); }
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
    let raw = serde_json::to_string(row)?;
    let latitude = number(row, &["lat", "latitude"]);
    let longitude = number(row, &["lon", "longitude"]);
    let valid_geo = latitude.is_some_and(|value| (-90.0..=90.0).contains(&value))
        && longitude.is_some_and(|value| (-180.0..=180.0).contains(&value));
    let inserted = db.execute(
        "INSERT OR IGNORE INTO routes(source_sha256,source_record,run_id,latitude,longitude,altitude_m,accuracy_m,time_raw,wifi_visible,cell_visible,bt_visible,raw_json)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![
            hash,
            index as i64,
            field(row, &["run_id", "runid"]),
            if valid_geo { latitude } else { None },
            if valid_geo { longitude } else { None },
            number(row, &["altitude", "altitudemeters"]),
            number(row, &["accuracy", "accuracymeters"]),
            field(row, &["time", "timestamp"]),
            field(row, &["wifi_visible", "wifivisible"]),
            field(row, &["cell_visible", "cellvisible"]),
            field(row, &["bt_visible", "btvisible"]),
            raw
        ]
    )? > 0;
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
fn read_table_columns(source: &Connection, table: &str) -> Result<Vec<String>> {
    let escaped = table.replace('"', "\"\"");
    let statement = source.prepare(&format!("SELECT * FROM \"{escaped}\""))?;
    Ok(statement.column_names().iter().map(|name| name.to_ascii_lowercase()).collect())
}

fn for_each_table_row<F>(
    source: &Connection,
    table: &str,
    columns: &[String],
    mut visit: F,
) -> Result<u64>
where
    F: FnMut(u64, &BTreeMap<String, String>) -> Result<()>,
{
    let escaped = table.replace('"', "\"\"");
    let mut statement = source.prepare(&format!("SELECT * FROM \"{escaped}\""))?;
    let mut cursor = statement.query([])?;
    let mut record_number = 0_u64;
    while let Some(record) = cursor.next()? {
        record_number += 1;
        let mut values = BTreeMap::new();
        for (index, column) in columns.iter().enumerate() {
            values.insert(column.clone(), val(record.get_ref(index)?));
        }
        visit(record_number, &values)?;
    }
    Ok(record_number)
}

fn import_sqlite(db:&Connection,hash:&str,path:&Path)->Result<Stats>{
    let source=Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_ONLY|OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    source.busy_timeout(std::time::Duration::from_secs(5))?;
    source.pragma_update(None, "query_only", "ON")?;
    // Source exports are untrusted input. Keep the connection read-only and
    // disable trusted-schema execution before inspecting any source objects.
    source.pragma_update(None, "trusted_schema", "OFF")?;
    // Keep schema discovery and row extraction on one read snapshot if another
    // process updates the export while it is being analysed.
    source.execute_batch("BEGIN DEFERRED TRANSACTION")?;
    let check:String=source.query_row("PRAGMA quick_check",[],|r|r.get(0))?;
    if check!="ok"{return Err(format!("source SQLite quick_check failed: {check}").into());}
    let mut s=source.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?;
    let names=s.query_map([],|r|r.get::<_,String>(0))?.collect::<std::result::Result<Vec<_>,_>>()?;drop(s);
    let mut network = BTreeMap::new();
    if names.iter().any(|name| name == "network") {
        let network_columns = read_table_columns(&source, "network")?;
        for_each_table_row(&source, "network", &network_columns, |_record_number, row| {
            if let Some(raw_bssid) = field(row, &["bssid", "mac"]) {
                let key = normalize_bssid(raw_bssid)
                    .unwrap_or_else(|| raw_bssid.to_ascii_lowercase());
                network.insert(key, row.clone());
            }
            Ok(())
        })?;
    }
    let mut st=Stats::default();
    for table in names {
        let columns = read_table_columns(&source, &table)?;
        db.execute(
            "INSERT OR REPLACE INTO source_tables(source_sha256,table_name,columns_json,row_count) VALUES(?1,?2,?3,0)",
            params![hash, table, serde_json::to_string(&columns)?],
        )?;
        st.tables += 1;

        let table_rows = for_each_table_row(&source, &table, &columns, |record_number, rawrow| {
            st.rows += 1;
            let raw = serde_json::to_string(rawrow)?;
            if insert_raw(db, hash, &table, record_number, &raw)? {
                st.inserted += 1;
            }
            if table == "route" {
                if insert_route(db, hash, record_number, rawrow)? {
                    st.routes += 1;
                }
                return Ok(());
            }

            let mut merged = rawrow.clone();
            if table == "location" {
                if let Some(raw_bssid) = field(rawrow, &["bssid"]) {
                    let key = normalize_bssid(raw_bssid)
                        .unwrap_or_else(|| raw_bssid.to_ascii_lowercase());
                    if let Some(network_row) = network.get(&key) {
                        for (name, value) in network_row {
                            if !value.is_empty() {
                                merged.entry(name.clone()).or_insert_with(|| value.clone());
                            }
                        }
                    }
                }
            }
            let _ = insert_observation(db, hash, &table, record_number, &merged)?;
            Ok(())
        })?;

        db.execute(
            "UPDATE source_tables SET row_count=?3 WHERE source_sha256=?1 AND table_name=?2",
            params![hash, table, table_rows as i64],
        )?;
    }
    Ok(st)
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
fn decode_xml(s:&str)->String{s.replace("&amp;","&").replace("&lt;","<").replace("&gt;",">").replace("&quot;","\"").replace("&apos;","'")}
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

fn import_path(input:&Path,vault:&Path,db_path:&Path)->Result<Value>{
    // Inspect the opened file handle, not a separately resolved path. This avoids
    // trusting metadata from a path that could be swapped between stat and open.
    let mut file = File::open(input)?;
    let before = file.metadata()?;
    if !before.is_file() {
        return Err("input must resolve to a regular file".into());
    }
    if before.len() > MAX_INPUT {
        return Err("input exceeds 512 MiB safety limit".into());
    }
    if db_path.exists() {
        let source_identity = file.metadata()?;
        let db_identity = fs::metadata(db_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if source_identity.dev() == db_identity.dev() && source_identity.ino() == db_identity.ino() {
                return Err("derived database must not alias the source file".into());
            }
        }
        #[cfg(not(unix))]
        if input.canonicalize()? == db_path.canonicalize()? {
            return Err("derived database must not alias the source file".into());
        }
    }

    let capacity = usize::try_from(before.len())
        .map_err(|_| "input is too large for this platform's address space")?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(capacity)?;
    (&mut file).take(MAX_INPUT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != before.len() {
        return Err("input size changed while reading".into());
    }
    let after = file.metadata()?;
    if after.len() != before.len() || after.modified().ok() != before.modified().ok() {
        return Err("input changed during acquisition".into());
    }

    let hash = sha256(&bytes);
    let kind = detect(input, &bytes)?;
    let vault_path = preserve_original(input, vault, &bytes, &hash)?;
    if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    prepare_derived_db(db_path)?;
    let db = Connection::open(db_path)?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    init_db(&db)?;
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
        "timestamps":"original values retained; only explicit Z-designated values are copied into the UTC field",
        "normalisation":"best effort; originals and raw source rows remain authoritative"}))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn csv_quotes_crlf_and_metadata(){
        let b=b"WigleWifi-1.6,model=fixture,release=15\r\nMAC,SSID,FirstSeen,RSSI,CurrentLatitude,CurrentLongitude\r\nAA:BB:CC:DD:EE:FF,\"Cafe, \"\"North\"\"\",2026-12-26 01:02:03,-61,-27.4,153.0\r\n";
        let doc=csv_records(b).expect("csv");assert_eq!(doc.headers[1],"ssid");assert_eq!(doc.rows[0][1],"Cafe, \"North\"");
        assert_eq!(doc.metadata.get("model").map(String::as_str),Some("fixture"));
        assert!(utc_candidate(Some(&doc.rows[0][2])).is_none());
    }
    #[test]fn malformed_csv_rejected(){assert!(csv_records(b"a,b\n\"open,x").is_err());assert!(csv_records(b"a,b\nx\"y,z").is_err());}
    #[test]fn invalid_coordinates_not_normalised(){let mut m=BTreeMap::new();m.insert("latitude".into(),"91".into());assert!(!number(&m,&["latitude"]).is_some_and(|v|(-90.0..=90.0).contains(&v)));}
    #[test]fn xml_attrs_and_entities(){assert_eq!(decode_xml("A&amp;B &lt;x&gt;"),"A&B <x>");let a=attrs("<trkpt lat=\"-27.4\" lon='153.0'>");assert_eq!(a.get("lat").map(String::as_str),Some("-27.4"));}
    #[test]
    fn invalid_route_coordinates_are_retained_raw_but_not_normalised() {
        let db = Connection::open_in_memory().expect("derived database");
        init_db(&db).expect("schema");
        let mut row = BTreeMap::new();
        row.insert("lat".into(), "91".into());
        row.insert("lon".into(), "153".into());
        assert!(insert_route(&db, "route-fixture", 1, &row).expect("route insert"));
        let coordinates: (Option<f64>, Option<f64>, String) = db.query_row(
            "SELECT latitude, longitude, raw_json FROM routes WHERE source_sha256='route-fixture'",
            [],
            |record| Ok((record.get(0)?, record.get(1)?, record.get(2)?))
        ).expect("route record");
        assert_eq!(coordinates.0, None);
        assert_eq!(coordinates.1, None);
        assert_eq!(serde_json::from_str::<BTreeMap<String, String>>(&coordinates.2).expect("raw route")["lat"], "91");
    }

    #[test]
    fn xml_doctype_and_entity_declarations_are_rejected() {
        let db = Connection::open_in_memory().expect("derived database");
        init_db(&db).expect("schema");
        let xml = br#"<!DOCTYPE gpx [<!ENTITY x "expanded">]><gpx><wpt lat="1" lon="2"><name>&x;</name></wpt></gpx>"#;
        assert!(import_xml(&db, "xml-hostile-fixture", xml, Kind::Gpx).is_err());
        let count: i64 = db.query_row("SELECT COUNT(*) FROM observations", [], |row| row.get(0))
            .expect("observation count");
        assert_eq!(count, 0);
    }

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
        let source_hash_before = sha256(&fs::read(&path).expect("read source before import"));
        let derived = Connection::open_in_memory().expect("create derived database");
        init_db(&derived).expect("initialise derived schema");
        let stats = import_sqlite(&derived, "fixture-sha", &path).expect("read-only SQLite import");
        assert_eq!(stats.tables, 3);
        assert_eq!(stats.rows, 3);
        assert_eq!(stats.routes, 1);
        let location_rows: i64 = derived.query_row(
            "SELECT row_count FROM source_tables WHERE source_sha256='fixture-sha' AND table_name='location'",
            [],
            |row| row.get(0)
        ).expect("streamed source table count");
        assert_eq!(location_rows, 1);
        assert_eq!(sha256(&fs::read(&path).expect("read source after import")), source_hash_before);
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

    #[test]
    fn failed_import_rolls_back_derived_rows_but_preserves_original_bytes() {
        let root = std::env::temp_dir().join(format!("wigle-rollback-{}-{}", std::process::id(), now_unix()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create test directory");
        let input = root.join("invalid.csv");
        let vault = root.join("vault");
        let database = root.join("derived.sqlite3");
        let original = b"MAC,mac\naa,bb\n";
        fs::write(&input, original).expect("write invalid CSV fixture");

        assert!(import_path(&input, &vault, &database).is_err());
        assert_eq!(fs::read(&input).expect("source remains intact"), original);

        let hash = sha256(original);
        let preserved = vault.join(format!("{hash}.csv"));
        assert_eq!(fs::read(&preserved).expect("preserved source"), original);

        let db = Connection::open(&database).expect("open derived database");
        let source_count: i64 = db.query_row("SELECT COUNT(*) FROM source_files", [], |row| row.get(0))
            .expect("source manifest count");
        let raw_count: i64 = db.query_row("SELECT COUNT(*) FROM source_rows", [], |row| row.get(0))
            .expect("raw source count");
        assert_eq!(source_count, 0);
        assert_eq!(raw_count, 0);
        drop(db);
        fs::remove_dir_all(root).expect("remove test directory");
    }

    #[cfg(unix)]
    #[test]
    fn derived_database_hardlink_to_source_is_rejected() {
        let root = std::env::temp_dir().join(format!("wigle-hardlink-{}-{}", std::process::id(), now_unix()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create test directory");
        let input = root.join("source.csv");
        let alias = root.join("derived.sqlite3");
        fs::write(&input, b"MAC,SSID\n").expect("write source");
        fs::hard_link(&input, &alias).expect("create hardlink");
        assert!(import_path(&input, &root.join("vault"), &alias).is_err());
        assert_eq!(fs::read(&input).expect("source unchanged"), b"MAC,SSID\n");
        fs::remove_dir_all(root).expect("remove test directory");
    }

    #[test]
    fn derived_database_is_created_private_and_symlinks_are_rejected() {
        let root = std::env::temp_dir().join(format!("wigle-db-{}-{}", std::process::id(), now_unix()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create test directory");
        let db_path = root.join("derived.sqlite3");
        prepare_derived_db(&db_path).expect("create private derived database");
        assert!(fs::metadata(&db_path).expect("database metadata").is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&db_path).expect("database permissions").permissions().mode() & 0o777, 0o600);
            let target = root.join("external.sqlite3");
            fs::write(&target, b"external").expect("create external target");
            let link = root.join("linked.sqlite3");
            std::os::unix::fs::symlink(&target, &link).expect("create symlink fixture");
            assert!(prepare_derived_db(&link).is_err());
            assert_eq!(fs::read(&target).expect("target remains unchanged"), b"external");
        }
        fs::remove_dir_all(root).expect("remove test directory");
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
