#![forbid(unsafe_code)]
#![cfg(any(target_os = "linux", target_os = "android"))]

use std::fs::{self, DirBuilder};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_huntsman-dingo");
const HOST: &str = "127.0.0.1:18865";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn request(route: &str, payload: &str) -> Result<String> {
    let mut socket = TcpStream::connect_timeout(&HOST.parse()?, Duration::from_secs(2))?;
    socket.set_read_timeout(Some(Duration::from_secs(15)))?;
    socket.set_write_timeout(Some(Duration::from_secs(5)))?;
    write!(
        socket,
        "{route} HTTP/1.1\r\nHost: {HOST}\r\nOrigin: http://{HOST}\r\n\
         Content-Type: application/json\r\nX-Huntsman-Case: 1\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    )?;
    let mut reply = String::new();
    socket.take(524288).read_to_string(&mut reply)?;
    let (header, body) = reply.split_once("\r\n\r\n").ok_or("missing HTTP headers")?;
    assert!(header.starts_with("HTTP/1.1 200 "), "{header}");
    Ok(body.to_owned())
}

fn wait_for_review(intact: u64, mismatch: u64) -> Result<()> {
    for _ in 0..200 {
        if let Ok(text) = request("GET /api/review", "") {
            let report: serde_json::Value = serde_json::from_str(&text)?;
            let complete = report["pending"] == 0 && report["intact"] == intact;
            if complete && report["mismatch"] == mismatch {
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err("review did not reach expected counts".into())
}

#[test]
fn loopback_owned_import_peak() -> Result<()> {
    let root = if cfg!(target_os = "android") {
        PathBuf::from(std::env::var("PREFIX")?).join("var/lib/huntsman-dingo")
    } else {
        std::env::temp_dir()
    };
    fs::create_dir_all(&root)?;
    let dir = root.join(format!("hd-rss-{}", std::process::id()));
    DirBuilder::new().mode(0o700).create(&dir)?;
    let scratch = Scratch(dir);
    let db = scratch.0.join("synthetic.sqlite");
    let command = || {
        let mut cmd = Command::new(BIN);
        cmd.env("HUNTSMAN_INVESTIGATIONS_DB", &db);
        cmd
    };
    let case = command()
        .args(["investigation-create", "Synthetic"])
        .output()?;
    assert!(case.status.success(), "{case:?}");
    assert_eq!(std::str::from_utf8(&case.stdout)?.trim(), "1");
    let mut server = Server(command().args(["serve", "18865"]).spawn()?);
    let pid = server.0.id();
    for _ in 0..100 {
        assert!(server.0.try_wait()?.is_none());
        if let Ok(owner) = request("GET /api/service", "") {
            assert_eq!(owner.trim(), pid.to_string());
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    assert_eq!(request("GET /api/service", "")?.trim(), pid.to_string());
    let health: serde_json::Value = serde_json::from_str(&request("GET /api/status", "")?)?;
    assert_eq!(health["status"], "ready");
    for batch in 0..32 {
        let mut page = String::new();
        for row in 0..64 {
            let n = batch * 64 + row;
            page.push_str(&format!(
                "owned-v1,I{n},2024-01-01,Org,Mail,exposed,unknown,open,R{n},1\n"
            ));
        }
        let reply = request("POST /api/incidents/owned", &page)?;
        let counts: serde_json::Value = serde_json::from_str(&reply)?;
        assert_eq!(counts["inserted"], 64, "{reply}");
        assert_eq!(counts["rejected"], 0);
    }
    assert_eq!(request("GET /api/service", "")?.trim(), pid.to_string());
    wait_for_review(2048, 0)?;
    let status = fs::read_to_string(format!("/proc/{pid}/status"))?;
    let mut fields = status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .ok_or("missing kernel high-water mark")?
        .split_whitespace();
    let peak: u64 = fields.next().ok_or("missing RSS")?.parse()?;
    assert_eq!(fields.next(), Some("kB"));
    writeln!(
        std::io::stderr(),
        "OWNED_ROWS=2048 PEAK_KIB={peak} OS={}",
        std::env::consts::OS
    )?;
    assert!((1..=131072).contains(&peak));
    let exported = request("GET /api/incidents/export", "")?;
    let bundle: serde_json::Value = serde_json::from_str(&exported)?;
    assert_eq!(bundle["schema"], "hd.incidents.v1");
    let expected = graph::export::sha(&bundle["rows"].to_string());
    assert_eq!(bundle["rows_sha256"], expected);
    assert_eq!(bundle["rows"].as_array().ok_or("missing rows")?.len(), 50);
    drop(server);
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let reader = rusqlite::Connection::open_with_flags(&db, flags)?;
    let mode: String = reader.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
    assert_eq!(mode, "wal");
    for seq in 1..=2048 {
        assert!(db::verify(&reader, seq)?);
    }
    drop(reader);
    let writer = rusqlite::Connection::open(&db)?;
    let change = "UPDATE hd_incident_v1 SET provider='altered' WHERE seq=42";
    assert_eq!(writer.execute(change, [])?, 1);
    assert_eq!(db::review::counts(&writer)?, [1, 2047, 0]);
    drop(writer);
    let resumed = Server(command().args(["serve", "18865"]).spawn()?);
    wait_for_review(2047, 1)?;
    let owner = request("GET /api/service", "")?;
    assert_eq!(owner.trim(), resumed.0.id().to_string());
    writeln!(std::io::stderr(), "RESUME_OK intact=2047 mismatch=1")?;
    Ok(())
}
