use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::{ffi::OsStrExt, fs::DirBuilderExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_OBJECTS: usize = 10_000;
const MAX_GRAPH_BYTES: u64 = 64 * 1024 * 1024;
// 10,000 legacy inventory rows of at most roughly 2.2 KiB each.
const MAX_SQL_OUTPUT: usize = 24 * 1024 * 1024;
const HEX: &[u8; 16] = b"0123456789abcdef";

fn valid_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 15) as usize] as char);
    }
    out
}

fn unhex(s: &str) -> Result<Vec<u8>> {
    if s.len() % 2 != 0 || s.len() > MAX_BYTES * 2 {
        return Err("invalid or oversized hex data".into());
    }
    fn digit(b: u8) -> Result<u8> {
        match b {
            b'0'..=b'9' => Ok(b - b'0'),
            b'a'..=b'f' => Ok(b - b'a' + 10),
            b'A'..=b'F' => Ok(b - b'A' + 10),
            _ => Err("malformed hex digit".into()),
        }
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    for pair in s.as_bytes().chunks_exact(2) {
        out.push((digit(pair[0])? << 4) | digit(pair[1])?);
    }
    Ok(out)
}

fn sha256(data: &[u8]) -> Result<String> {
    let mut child = Command::new("sha256sum")
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    child.stdin.take().ok_or("missing hash stdin")?.write_all(data)?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        return Err("sha256sum failed".into());
    }
    let stdout = String::from_utf8(out.stdout)?;
    let digest = stdout.split_whitespace().next().ok_or("empty hash output")?;
    if !valid_digest(digest) {
        return Err("invalid hash output".into());
    }
    Ok(digest.to_owned())
}

fn read_bounded(input: impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err("SQLite output budget exceeded".into());
    }
    Ok(bytes)
}

fn sql(db: &Path, statement: &str, readonly: bool) -> Result<String> {
    let mut cmd = Command::new("sqlite3");
    cmd.args(["-init", "/dev/null", "-batch", "-bail", "-noheader", "-separator", "\t"]);
    if readonly {
        cmd.arg("-readonly");
    }
    let mut child = cmd
        .arg(db)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    let mut stdin = child.stdin.take().ok_or("missing SQLite stdin")?;
    let input = format!(".timeout 5000\nPRAGMA foreign_keys=ON;\nPRAGMA trusted_schema=OFF;\nPRAGMA cache_size=-2048;\n{statement}\n");
    // Statements with large BLOBs only return at most one short result.
    if let Err(error) = stdin.write_all(input.as_bytes()) {
        drop(stdin);
        let _ = child.kill();
        let _ = child.wait();
        return Err(error.into());
    }
    drop(stdin);
    let output = match child.stdout.take().ok_or("missing SQLite stdout").and_then(|out| {
        read_bounded(out, MAX_SQL_OUTPUT).map_err(|_| "SQLite output read failed or budget exceeded")
    }) {
        Ok(output) => output,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error.into());
        }
    };
    if !child.wait()?.success() {
        return Err("SQLite command failed".into());
    }
    Ok(String::from_utf8(output)?)
}

fn one(db: &Path, query: &str) -> Result<String> {
    Ok(sql(db, query, true)?.trim_end_matches(&['\n', '\r'][..]).to_owned())
}

fn count(db: &Path, table: &str) -> Result<usize> {
    // The table argument comes exclusively from the fixed call sites below.
    let n = one(db, &format!("SELECT count(*) FROM {table};"))?.parse::<usize>()?;
    if n > MAX_OBJECTS {
        return Err("object-count audit budget exceeded".into());
    }
    Ok(n)
}

fn check_object(db: &Path, table: &str, predicate: &str, digest: &str, size: usize) -> Result<()> {
    if size > MAX_BYTES || !valid_digest(digest) {
        return Err("invalid evidence receipt or object over audit limit".into());
    }
    let q = format!(
        "SELECT CASE WHEN typeof(content)='blob' AND length(content)<={MAX_BYTES} THEN hex(content) ELSE 'INVALID' END FROM {table} WHERE {predicate};"
    );
    let encoded = one(db, &q)?;
    let data = unhex(&encoded)?;
    if data.len() != size || sha256(&data)? != digest {
        return Err("stored object checksum or length mismatch".into());
    }
    Ok(())
}

fn audit(db: &Path) -> Result<()> {
    if one(db, "SELECT count(*) FROM sqlite_master WHERE type='trigger' OR (type='table' AND upper(sql) LIKE 'CREATE VIRTUAL TABLE%');")? != "0" {
        return Err("unexpected trigger or virtual table".into());
    }
    if one(db, "PRAGMA integrity_check;")? != "ok" {
        return Err("SQLite integrity check failed".into());
    }
    if !one(db, "PRAGMA foreign_key_check;")?.is_empty() {
        return Err("foreign-key check failed".into());
    }
    let legacy = count(db, "evidence")?;
    let local = count(db, "local_artifact")?;
    let receipts = count(db, "preservation_receipt")?;
    if one(db, "SELECT count(*) FROM preservation_checkpoint WHERE iteration=6 AND assurance='LOCAL_INTEGRITY_ONLY';")? != "1" {
        return Err("missing iteration-006 checkpoint".into());
    }
    if one(db, "SELECT count(*) FROM evidence e WHERE NOT EXISTS(SELECT 1 FROM preservation_receipt r WHERE r.evidence_name=e.name AND r.checkpoint_iteration=6);")? != "0" {
        return Err("missing iteration-006 evidence receipt".into());
    }
    let legacy_rows = one(db, "SELECT CASE WHEN length(CAST(name AS BLOB)) BETWEEN 1 AND 1024 THEN hex(CAST(name AS BLOB)) ELSE 'INVALID' END,CASE WHEN length(sha256)=64 THEN sha256 ELSE 'INVALID' END,bytes FROM evidence ORDER BY name;")?;
    if legacy_rows.lines().count() != legacy {
        return Err("legacy inventory count mismatch".into());
    }
    for row in legacy_rows.lines() {
        let parts: Vec<_> = row.split('\t').collect();
        if parts.len() != 3 || parts[0].len() > 2048 {
            return Err("malformed legacy inventory".into());
        }
        let name = hex(&unhex(parts[0])?);
        check_object(db, "evidence", &format!("name=CAST(X'{name}' AS TEXT)"), parts[1], parts[2].parse()?)?;
    }
    let local_rows = one(db, "SELECT CASE WHEN length(sha256)=64 THEN sha256 ELSE 'INVALID' END,byte_count FROM local_artifact ORDER BY sha256;")?;
    if local_rows.lines().count() != local {
        return Err("local inventory count mismatch".into());
    }
    for row in local_rows.lines() {
        let (digest, size) = row.split_once('\t').ok_or("malformed local inventory")?;
        if !valid_digest(digest) {
            return Err("invalid local digest".into());
        }
        check_object(db, "local_artifact", &format!("sha256='{digest}'"), digest, size.parse()?)?;
    }
    let bad = one(db, "SELECT count(*) FROM preservation_receipt r JOIN evidence e ON e.name=r.evidence_name WHERE r.sha256<>e.sha256 OR r.byte_count<>e.bytes OR r.blob_match<>1 OR r.manifest_match<>1 OR r.authenticity<>'UNKNOWN';")?;
    if bad != "0" {
        return Err("checkpoint receipt inconsistent with evidence".into());
    }
    if one(db, "SELECT count(*) FROM local_artifact WHERE authenticity<>'UNKNOWN';")? != "0" {
        return Err("unsupported authenticity elevation".into());
    }
    if one(db, "SELECT count(*) FROM graph_generation WHERE generation=7 AND length(parent_sha256)=64 AND parent_sha256 NOT GLOB '*[^0-9a-f]*' AND assurance='LOCAL_INTEGRITY_ONLY';")? != "1" {
        return Err("missing generation-007 receipt".into());
    }
    let imports = count(db, "snapshot_import_receipt")?;
    if one(db, "SELECT count(*) FROM snapshot_import_receipt WHERE typeof(sequence)<>'integer' OR typeof(parent_sha256)<>'text' OR length(parent_sha256)<>64 OR parent_sha256 GLOB '*[^0-9a-f]*' OR typeof(artifact_sha256)<>'text' OR length(artifact_sha256)<>64 OR artifact_sha256 GLOB '*[^0-9a-f]*' OR typeof(assurance)<>'text' OR assurance<>'LOCAL_INTEGRITY_ONLY' OR typeof(inserted)<>'integer' OR inserted NOT IN (0,1);")? != "0" {
        return Err("invalid snapshot import receipt".into());
    }
    if one(db, "SELECT count(*) FROM (SELECT artifact_sha256 FROM snapshot_import_receipt WHERE inserted=1 GROUP BY artifact_sha256 HAVING count(*)>1);")? != "0" {
        return Err("contradictory insertion history".into());
    }
    // A valid append-only sequence begins at 1, with no gaps or negative IDs.
    if one(db, "SELECT CASE WHEN count(*)=0 THEN 0 WHEN min(sequence)=1 AND max(sequence)=count(*) AND count(DISTINCT sequence)=count(*) THEN 0 ELSE 1 END FROM snapshot_import_receipt;")? != "0" {
        return Err("non-contiguous import receipt sequence".into());
    }
    // Every local object requires exactly one first-insertion receipt. Merely
    // having a matching content hash or a later duplicate event is insufficient.
    if one(db, "WITH history AS (SELECT artifact_sha256, sum(inserted) AS inserts, min(sequence) AS first_event, min(CASE WHEN inserted=1 THEN sequence END) AS first_insert FROM snapshot_import_receipt GROUP BY artifact_sha256) SELECT count(*) FROM local_artifact a LEFT JOIN history h ON h.artifact_sha256=a.sha256 WHERE h.first_event IS NULL OR h.inserts IS NULL OR h.inserts<>1 OR h.first_insert IS NULL OR h.first_insert<>h.first_event;")? != "0" {
        return Err("missing or out-of-order first insertion receipt".into());
    }
    if one(db, "SELECT count(*) FROM snapshot_import_receipt r LEFT JOIN local_artifact a ON a.sha256=r.artifact_sha256 WHERE a.sha256 IS NULL;")? != "0" {
        return Err("receipt has no local artifact".into());
    }
    println!("AUDIT=PASS snapshot_receipts={imports} legacy_objects={legacy} local_objects={local} preservation_receipts={receipts} source_authenticity=UNKNOWN");
    Ok(())
}

// All audits run on private copies. The original input is never opened by SQLite.
struct Stage(PathBuf);
impl Stage {
    fn new(parent: &Path) -> Result<Self> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        for n in 0..100u32 {
            let p = parent.join(format!(".enrich-stage-{}-{now}-{n}", std::process::id()));
            let mut builder = fs::DirBuilder::new();
            builder.mode(0o700);
            match builder.create(&p) {
                Ok(()) => return Ok(Self(p)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err("unable to create private staging directory".into())
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sha_file(path: &Path) -> Result<String> {
    let f = fs::File::open(path)?;
    if !f.metadata()?.is_file() || f.metadata()?.len() > MAX_GRAPH_BYTES {
        return Err("graph must be a regular file within the 64 MiB limit".into());
    }
    let out = Command::new("sha256sum")
        .arg("-")
        .stdin(Stdio::from(f))
        .output()?;
    if !out.status.success() {
        return Err("graph hash failed".into());
    }
    let stdout = String::from_utf8(out.stdout)?;
    let digest = stdout.split_whitespace().next().ok_or("empty graph hash")?;
    if !valid_digest(digest) {
        return Err("invalid graph digest".into());
    }
    Ok(digest.to_owned())
}

fn require_sealed(path: &Path) -> Result<()> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut name = path.as_os_str().to_os_string();
        name.push(suffix);
        match fs::symlink_metadata(PathBuf::from(name)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
            Ok(_) => return Err("SQLite sidecar exists; close/checkpoint the writer first".into()),
        }
    }
    Ok(())
}

fn copy_pinned(source: &Path, dest: &Path, expected: &str) -> Result<()> {
    if !valid_digest(expected) {
        return Err("expected graph SHA-256 must be lowercase hexadecimal".into());
    }
    require_sealed(source)?;
    let input = fs::File::open(source)?;
    if !input.metadata()?.is_file() {
        return Err("parent must be a regular file".into());
    }
    let mut output = fs::OpenOptions::new().write(true).create_new(true).open(dest)?;
    let bytes = io::copy(&mut input.take(MAX_GRAPH_BYTES + 1), &mut output)?;
    output.sync_all()?;
    drop(output);
    if bytes == 0 || bytes > MAX_GRAPH_BYTES {
        return Err("parent graph outside 1..64 MiB".into());
    }
    if sha_file(dest)? != expected {
        return Err("parent SHA-256 mismatch; no successor published".into());
    }
    // Recheck the source to detect ordinary changes or an active journal.
    require_sealed(source)?;
    if sha_file(source)? != expected {
        return Err("parent changed during snapshot".into());
    }
    require_sealed(source)?;
    Ok(())
}

fn read_artifact(file: &Path, expected: &str) -> Result<Vec<u8>> {
    if !valid_digest(expected) {
        return Err("expected artifact SHA-256 must be lowercase hexadecimal".into());
    }
    if !fs::metadata(file)?.is_file() {
        return Err("artifact must be a regular file".into());
    }
    let input = fs::File::open(file)?;
    if !input.metadata()?.is_file() {
        return Err("artifact must be a regular file".into());
    }
    let mut data = Vec::new();
    input.take((MAX_BYTES + 1) as u64).read_to_end(&mut data)?;
    if data.is_empty() || data.len() > MAX_BYTES {
        return Err("artifact outside 1..2097152 bytes".into());
    }
    if sha256(&data)? != expected {
        return Err("artifact SHA-256 mismatch; no successor published".into());
    }
    Ok(data)
}

fn audit_pinned(parent: &Path, digest: &str) -> Result<()> {
    let stage = Stage::new(&env::temp_dir())?;
    let copy = stage.0.join("snapshot.sqlite");
    copy_pinned(parent, &copy, digest)?;
    audit(&copy)?;
    if sha_file(&copy)? != digest {
        return Err("read-only audit changed snapshot".into());
    }
    println!("PINNED_AUDIT=PASS sha256={digest}");
    Ok(())
}

// Compare typed logical values and row multiplicities, not SQLite page layout.
fn attached_one(parent: &Path, successor: &Path, query: &str) -> Result<String> {
    let path = hex(successor.as_os_str().as_bytes());
    one(parent, &format!("ATTACH DATABASE CAST(X'{path}' AS TEXT) AS next;\nPRAGMA next.cache_size=-2048;\nPRAGMA temp_store=FILE;\nPRAGMA query_only=ON;\n{query}"))
}

fn quoted_identifier(encoded: &str) -> Result<String> {
    if encoded.is_empty() || encoded.len() > 2048 {
        return Err("transition identifier outside audit budget".into());
    }
    let name = String::from_utf8(unhex(encoded)?)?;
    if name.as_bytes().contains(&0) {
        return Err("invalid transition identifier".into());
    }
    Ok(format!("\"{}\"", name.replace('"', "\"\"")))
}

fn transition_rows(parent: &Path, successor: &Path, table_hex: &str, next_filter: &str) -> Result<()> {
    let table = quoted_identifier(table_hex)?;
    let fields = one(parent, &format!("SELECT hex(CAST(name AS BLOB)) FROM pragma_table_xinfo(CAST(X'{table_hex}' AS TEXT),'main') ORDER BY cid;"))?;
    let mut expressions = Vec::new();
    for field in fields.lines() {
        let column = quoted_identifier(field)?;
        // Compare TEXT as bytes, independently of declared text collations.
        expressions.push(format!("typeof({column})"));
        expressions.push(format!("CASE WHEN typeof({column})='text' THEN CAST({column} AS BLOB) ELSE {column} END COLLATE BINARY"));
    }
    if expressions.is_empty() || expressions.len() > 256 {
        return Err("transition column-count audit budget exceeded".into());
    }
    let positions = (1..=expressions.len()).map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    let values = expressions.join(",");
    let counts = attached_one(parent, successor, &format!("SELECT (SELECT count(*) FROM main.{table}), (SELECT count(*) FROM next.{table});"))?;
    let (left_count, right_count) = counts.split_once('\t').ok_or("malformed transition counts")?;
    if left_count.parse::<usize>()? > 100_000 || right_count.parse::<usize>()? > 100_000 {
        return Err("transition row-count audit budget exceeded".into());
    }
    let left = format!("SELECT {values},count(*) FROM main.{table} GROUP BY {positions}");
    let right = format!("SELECT {values},count(*) FROM next.{table} {next_filter} GROUP BY {positions}");
    let different = attached_one(parent, successor, &format!("SELECT EXISTS({left} EXCEPT {right}) OR EXISTS({right} EXCEPT {left});"))?;
    if different != "0" {
        return Err("transition changed previously preserved rows".into());
    }
    Ok(())
}

fn verify_transition(parent: &Path, parent_digest: &str, child: &Path, child_digest: &str) -> Result<()> {
    if parent_digest == child_digest {
        return Err("transition requires distinct snapshot digests".into());
    }
    let stage = Stage::new(&env::temp_dir())?;
    let before = stage.0.join("before.sqlite");
    let after = stage.0.join("after.sqlite");
    copy_pinned(parent, &before, parent_digest)?;
    copy_pinned(child, &after, child_digest)?;
    audit(&before)?;
    audit(&after)?;

    let schema = "SELECT type,name,tbl_name,sql FROM";
    if attached_one(&before, &after, &format!("SELECT EXISTS({schema} main.sqlite_schema EXCEPT {schema} next.sqlite_schema) OR EXISTS({schema} next.sqlite_schema EXCEPT {schema} main.sqlite_schema);"))? != "0" {
        return Err("transition changed database schema".into());
    }
    for pragma in ["user_version", "application_id", "encoding"] {
        let query = format!("PRAGMA {pragma};");
        if one(&before, &query)? != one(&after, &query)? {
            return Err("transition changed database metadata".into());
        }
    }

    let previous = count(&before, "snapshot_import_receipt")?;
    if count(&after, "snapshot_import_receipt")? != previous + 1 {
        return Err("transition requires exactly one appended import receipt".into());
    }
    let latest = one(&after, "SELECT parent_sha256,artifact_sha256,inserted FROM snapshot_import_receipt ORDER BY sequence DESC LIMIT 1;")?;
    let fields: Vec<_> = latest.split('\t').collect();
    if fields.len() != 3 || fields[0] != parent_digest || !valid_digest(fields[1]) {
        return Err("transition receipt does not bind the pinned predecessor".into());
    }
    let artifact = fields[1];
    let inserted = match fields[2] {
        "0" => 0usize,
        "1" => 1usize,
        _ => return Err("invalid transition insertion flag".into()),
    };
    let prior_artifact = one(&before, &format!("SELECT count(*) FROM local_artifact WHERE sha256='{artifact}';"))?;
    let next_artifact = one(&after, &format!("SELECT count(*) FROM local_artifact WHERE sha256='{artifact}';"))?;
    if prior_artifact != (1 - inserted).to_string() || next_artifact != "1" ||
       count(&after, "local_artifact")? != count(&before, "local_artifact")? + inserted {
        return Err("transition artifact cardinality mismatch".into());
    }

    let table_count: usize = one(&before, "SELECT count(*) FROM sqlite_schema WHERE type='table';")?.parse()?;
    if table_count == 0 || table_count > 256 {
        return Err("transition table-count audit budget exceeded".into());
    }
    let tables = one(&before, "SELECT CASE WHEN length(CAST(name AS BLOB)) BETWEEN 1 AND 1024 THEN hex(CAST(name AS BLOB)) ELSE 'INVALID' END FROM sqlite_schema WHERE type='table' ORDER BY name;")?;
    if tables.lines().count() != table_count {
        return Err("transition table inventory mismatch".into());
    }
    for table in tables.lines() {
        let name = String::from_utf8(unhex(table)?)?;
        let filter = match name.as_str() {
            "snapshot_import_receipt" => format!("WHERE sequence<={previous}"),
            "local_artifact" if inserted == 1 => format!("WHERE sha256<>'{artifact}'"),
            _ => String::new(),
        };
        transition_rows(&before, &after, table, &filter)?;
    }
    for (path, digest) in [(before.as_path(), parent_digest), (after.as_path(), child_digest), (parent, parent_digest), (child, child_digest)] {
        require_sealed(path)?;
        if sha_file(path)? != digest {
            return Err("transition input changed during verification".into());
        }
    }
    println!("TRANSITION=PASS tables={table_count} inserted={inserted} artifact_sha256={artifact} parent_sha256={parent_digest} successor_sha256={child_digest} assurance=LOCAL_INTEGRITY_ONLY");
    Ok(())
}



// Atomic publication without overwriting any existing filesystem entry.
// Android app sandboxes may deny link(2) even for app-owned files. Bionic
// exposes renameat2 on API 30+; the supported Termux device is API 35.
// Never fall back to ordinary rename, which could overwrite an existing file.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn publish_no_clobber(source: &Path, destination: &Path) -> io::Result<()> {
    use std::ffi::{c_char, c_int, c_uint, CString};
    const AT_FDCWD: c_int = -100;
    const RENAME_NOREPLACE: c_uint = 1;
    unsafe extern "C" {
        fn renameat2(
            olddirfd: c_int,
            oldpath: *const c_char,
            newdirfd: c_int,
            newpath: *const c_char,
            flags: c_uint,
        ) -> c_int;
    }
    let source_c = CString::new(source.as_os_str().as_bytes())?;
    let destination_c = CString::new(destination.as_os_str().as_bytes())?;
    // SAFETY: both pointers refer to live, NUL-terminated C strings for the
    // duration of the call; the flag requests kernel-enforced no replacement.
    let result = unsafe {
        renameat2(
            AT_FDCWD,
            source_c.as_ptr(),
            AT_FDCWD,
            destination_c.as_ptr(),
            RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    // A hard link is also atomic and no-clobber. Use it only if Linux does
    // not support the requested operation; never mask permission failures.
    #[cfg(target_os = "linux")]
    if matches!(error.raw_os_error(), Some(22 | 38 | 95)) {
        return fs::hard_link(source, destination);
    }
    Err(error)
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn publish_no_clobber(source: &Path, destination: &Path) -> io::Result<()> {
    fs::hard_link(source, destination)
}

fn ingest(parent: &Path, parent_digest: &str, file: &Path, expected: &str, output: &Path) -> Result<()> {
    let data = read_artifact(file, expected)?;
    let output_parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).canonicalize()?;
    let name = output.file_name().ok_or("successor requires a filename")?;
    let output = output_parent.join(name);
    match fs::symlink_metadata(&output) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
        Ok(_) => return Err("successor already exists; refusing overwrite".into()),
    }
    let stage = Stage::new(&output_parent)?;
    let staged = stage.0.join("successor.sqlite");
    copy_pinned(parent, &staged, parent_digest)?;
    audit(&staged)?;
    let size = data.len();
    let body = hex(&data);
    // The exact digest of the pinned predecessor becomes part of the same
    // transaction as the object and its import event.
    let statement = format!(
        "PRAGMA journal_mode=DELETE;\nBEGIN IMMEDIATE;\nINSERT INTO local_artifact(sha256,byte_count,content,ingested_utc,authenticity) VALUES('{expected}',{size},X'{body}',strftime('%Y-%m-%dT%H:%M:%fZ','now'),'UNKNOWN') ON CONFLICT(sha256) DO NOTHING;\nINSERT INTO snapshot_import_receipt(parent_sha256,artifact_sha256,inserted,recorded_utc,assurance) VALUES('{parent_digest}','{expected}',changes(),strftime('%Y-%m-%dT%H:%M:%fZ','now'),'LOCAL_INTEGRITY_ONLY');\nCOMMIT;"
    );
    sql(&staged, &statement, false)?;
    audit(&staged)?;
    let latest = one(&staged, "SELECT parent_sha256,artifact_sha256,inserted FROM snapshot_import_receipt ORDER BY sequence DESC LIMIT 1;")?;
    let prefix = format!("{parent_digest}\t{expected}\t");
    let flag = latest.strip_prefix(prefix.as_str()).ok_or("successor receipt mismatch")?;
    if flag != "0" && flag != "1" {
        return Err("invalid insertion result".into());
    }
    require_sealed(&staged)?;
    let successor_digest = sha_file(&staged)?;
    fs::File::open(&staged)?.sync_all()?;
    // Both paths share the output filesystem. No ordinary overwrite-capable
    // rename is used, even if the filesystem or sandbox denies publication.
    publish_no_clobber(&staged, &output)?;
    if let Err(e) = fs::File::open(&output_parent).and_then(|f| f.sync_all()) {
        return Err(format!("verified successor published, but directory durability UNKNOWN: {e}").into());
    }
    println!("INGEST=PASS inserted={flag} artifact_sha256={expected} bytes={size} parent_sha256={parent_digest} successor_sha256={successor_digest} authenticity=UNKNOWN");
    Ok(())
}

fn self_test(parent: &Path, parent_digest: &str) -> Result<()> {
    let stage = Stage::new(&env::temp_dir())?;
    let artifact = stage.0.join("synthetic.bin");
    let first = stage.0.join("first.sqlite");
    let second = stage.0.join("second.sqlite");
    let wrong = stage.0.join("must-not-exist.sqlite");
    let fixture = b"Huntsman-Dingo synthetic acceptance fixture v3";
    fs::write(&artifact, fixture)?;
    let digest = sha256(fixture)?;
    ingest(parent, parent_digest, &artifact, &digest, &first)?;
    let first_digest = sha_file(&first)?;
    ingest(&first, &first_digest, &artifact, &digest, &second)?;
    let second_digest = sha_file(&second)?;
    if one(&second, "SELECT inserted FROM snapshot_import_receipt ORDER BY sequence DESC LIMIT 1;")? != "0" {
        return Err("duplicate acceptance test failed".into());
    }
    if one(&second, &format!("SELECT count(*) FROM local_artifact WHERE sha256='{digest}';"))? != "1" {
        return Err("content deduplication acceptance test failed".into());
    }
    if ingest(parent, parent_digest, &artifact, &"0".repeat(64), &wrong).is_ok() || wrong.exists() {
        return Err("bad artifact hash acceptance test failed".into());
    }
    if ingest(parent, &"0".repeat(64), &artifact, &digest, &wrong).is_ok() || wrong.exists() {
        return Err("bad parent hash acceptance test failed".into());
    }
    if ingest(parent, parent_digest, &artifact, &digest, &first).is_ok() {
        return Err("no-clobber acceptance test failed".into());
    }
    if sha_file(parent)? != parent_digest || sha_file(&first)? != first_digest || sha_file(&second)? != second_digest {
        return Err("checkpoint preservation acceptance test failed".into());
    }
    audit_pinned(&second, &second_digest)?;
    verify_transition(parent, parent_digest, &first, &first_digest)?;
    verify_transition(&first, &first_digest, &second, &second_digest)?;
    println!("SELF_TEST=PASS duplicate=PASS bad_artifact_hash=PASS bad_parent_hash=PASS no_clobber=PASS checkpoint_preservation=PASS");
    Ok(())
}

fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let mode = args.next().ok_or("usage: audit DB DB_SHA256 | self-test DB DB_SHA256 | ingest DB DB_SHA256 FILE FILE_SHA256 NEW_DB | verify-transition DB DB_SHA256 SUCCESSOR SUCCESSOR_SHA256")?;
    let parent = PathBuf::from(args.next().ok_or("missing database path")?).canonicalize()?;
    if !parent.is_file() {
        return Err("database must be a regular file".into());
    }
    let parent_digest = args.next().ok_or("missing expected graph SHA-256")?;
    let parent_digest = parent_digest.to_str().ok_or("invalid graph digest")?;
    match mode.to_str() {
        Some("audit") if args.next().is_none() => audit_pinned(&parent, parent_digest),
        Some("self-test") if args.next().is_none() => self_test(&parent, parent_digest),
        Some("verify-transition") => {
            let child = PathBuf::from(args.next().ok_or("missing successor")?).canonicalize()?;
            let digest = args.next().ok_or("missing successor digest")?;
            if args.next().is_some() {
                return Err("too many arguments".into());
            }
            verify_transition(&parent, parent_digest, &child, digest.to_str().ok_or("invalid successor digest")?)
        }
        Some("ingest") => {
            let file = PathBuf::from(args.next().ok_or("missing local artifact")?);
            let digest = args.next().ok_or("missing expected artifact SHA-256")?;
            let output = PathBuf::from(args.next().ok_or("missing successor path")?);
            if args.next().is_some() {
                return Err("too many arguments".into());
            }
            ingest(&parent, parent_digest, &file, digest.to_str().ok_or("invalid artifact digest")?, &output)
        }
        _ => Err("usage: audit DB DB_SHA256 | self-test DB DB_SHA256 | ingest DB DB_SHA256 FILE FILE_SHA256 NEW_DB | verify-transition DB DB_SHA256 SUCCESSOR SUCCESSOR_SHA256".into()),
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("FAIL: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hex_round_trip() {
        let v: Vec<u8> = (0..=255).collect();
        assert_eq!(unhex(&hex(&v)).unwrap(), v);
        assert!(unhex("z9").is_err());
        assert!(unhex("0").is_err());
    }
    #[test]
    fn strict_digest() {
        assert!(valid_digest(&"a1".repeat(32)));
        assert!(!valid_digest(&"A1".repeat(32)));
        assert!(!valid_digest(&"g".repeat(64)));
        assert!(!valid_digest("a1"));
    }
    #[test]
    fn pinned_copy_and_no_clobber() {
        let stage = Stage::new(&env::temp_dir()).unwrap();
        let source = stage.0.join("source");
        let copy = stage.0.join("copy");
        let output = stage.0.join("output");
        fs::write(&source, b"abc").unwrap();
        let digest = sha256(b"abc").unwrap();
        copy_pinned(&source, &copy, &digest).unwrap();
        assert_eq!(fs::read(&copy).unwrap(), b"abc");
        publish_no_clobber(&copy, &output).unwrap();
        let rejected = publish_no_clobber(&source, &output).unwrap_err();
        assert_eq!(rejected.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&output).unwrap(), b"abc");
        assert_eq!(fs::read(&source).unwrap(), b"abc");
        assert!(copy_pinned(&source, &stage.0.join("wrong"), &"0".repeat(64)).is_err());
        fs::write(stage.0.join("source-wal"), b"test").unwrap();
        assert!(require_sealed(&source).is_err());
    }
    #[test]
    fn concurrent_publication_has_one_winner() {
        let stage = Stage::new(&env::temp_dir()).unwrap();
        let first = stage.0.join("first");
        let second = stage.0.join("second");
        let destination = stage.0.join("winner");
        fs::write(&first, b"first").unwrap();
        fs::write(&second, b"second").unwrap();
        let barrier = std::sync::Barrier::new(2);
        let (left, right) = std::thread::scope(|scope| {
            let a = scope.spawn(|| {
                barrier.wait();
                publish_no_clobber(&first, &destination)
            });
            let b = scope.spawn(|| {
                barrier.wait();
                publish_no_clobber(&second, &destination)
            });
            (a.join().unwrap(), b.join().unwrap())
        });
        match (left, right) {
            (Ok(()), Err(error)) => {
                assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
                assert_eq!(fs::read(&destination).unwrap(), b"first");
                assert_eq!(fs::read(&second).unwrap(), b"second");
            }
            (Err(error), Ok(())) => {
                assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
                assert_eq!(fs::read(&destination).unwrap(), b"second");
                assert_eq!(fs::read(&first).unwrap(), b"first");
            }
            other => panic!("expected exactly one atomic publication, got {other:?}"),
        }
    }
    #[test]
    fn bounded_output() {
        assert_eq!(read_bounded(io::Cursor::new(b"abc"), 3).unwrap(), b"abc");
        assert!(read_bounded(io::Cursor::new(b"abcd"), 3).is_err());
        assert!(read_bounded(io::Cursor::new(b""), 0).unwrap().is_empty());
    }
    #[test]
    fn known_sha256() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
