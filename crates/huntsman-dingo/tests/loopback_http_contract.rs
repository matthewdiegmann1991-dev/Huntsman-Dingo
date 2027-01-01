#![forbid(unsafe_code)]
//! Host and Android-compatible smoke test for the shipped loopback HTTP server.
use std::{
    error::Error,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

fn request(addr: SocketAddr, path: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500))?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    )?;
    let mut response = Vec::new();
    stream.take(256 * 1024 + 1).read_to_end(&mut response)?;
    if response.len() > 256 * 1024 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "HTTP response exceeds 256 KiB",
        ));
    }
    String::from_utf8(response).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

#[test]
fn loopback_status_service_identity_and_ui() -> Result<(), Box<dyn Error>> {
    // Reserve an ephemeral port, then release it immediately before launch.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let addr = listener.local_addr()?;
    drop(listener);

    let child = Command::new(env!("CARGO_BIN_EXE_huntsman-dingo"))
        .args(["serve", &addr.port().to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut server = Server(child);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(response) = request(addr, "/api/status") {
            if response.starts_with("HTTP/1.1 200 OK\r\n") {
                assert!(response.contains("\"name\":\"huntsman-dingo\""));
                break;
            }
        }
        if let Some(status) = server.0.try_wait()? {
            return Err(format!("server exited before readiness: {status}").into());
        }
        if Instant::now() >= deadline {
            return Err("loopback server did not become ready within 10 seconds".into());
        }
        thread::sleep(Duration::from_millis(50));
    }

    audit_wire(addr)?;
    let service = request(addr, "/api/service")?;
    assert!(service.starts_with("HTTP/1.1 200 OK\r\n"));
    let body = service
        .split_once("\r\n\r\n")
        .ok_or("missing response header terminator")?
        .1;
    assert_eq!(body, server.0.id().to_string());

    let ui = request(addr, "/")?;
    assert!(ui.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(ui.contains("Content-Type: text/html"));
    assert!(ui.contains("id=\"case-create\""));
    assert!(ui.contains("id=\"graph-load\""));
    assert!(ui.contains("fetch('/api/graph?"));
    assert!(ui.contains("id=\"ip-intelligence\""));

    let missing = request(addr, "/nonexistent-contract-path")?;
    assert!(missing.starts_with("HTTP/1.1 404 Not Found\r\n"));
    Ok(())
}

#[cfg(unix)]
#[test]
fn local_case_cli_http_and_restart_persistence() -> Result<(), Box<dyn Error>> {
    use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf, time::SystemTime};

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let nonce = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "dingo-case-contract-{}-{nonce}",
        std::process::id()
    ));
    fs::DirBuilder::new().mode(0o700).create(&directory)?;
    let fixture = Fixture(directory);
    let db = fixture.0.join("cases.sqlite3");
    let binary = env!("CARGO_BIN_EXE_huntsman-dingo");

    let start = || -> Result<(Server, SocketAddr), Box<dyn Error>> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        drop(listener);
        let mut server = Server(
            Command::new(binary)
                .args(["serve", &addr.port().to_string()])
                .env("HUNTSMAN_STATE_DIR", &fixture.0)
                .env("HUNTSMAN_INVESTIGATIONS_DB", &db)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?,
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if request(addr, "/api/service").is_ok_and(|response| {
                response.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                    head.starts_with("HTTP/1.1 200 OK") && body == server.0.id().to_string()
                })
            }) {
                return Ok((server, addr));
            }
            if let Some(status) = server.0.try_wait()? {
                return Err(format!("fixture server exited: {status}").into());
            }
            if Instant::now() >= deadline {
                return Err("fixture server did not become ready".into());
            }
            thread::sleep(Duration::from_millis(50));
        }
    };

    let case_request = |addr: SocketAddr| -> std::io::Result<String> {
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500))?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        write!(
            stream,
            "GET /api/investigations HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
        )?;
        let mut response = Vec::new();
        stream.take(64 * 1024 + 1).read_to_end(&mut response)?;
        if response.len() > 64 * 1024 {
            return Err(std::io::Error::other("case response exceeds bound"));
        }
        String::from_utf8(response).map_err(std::io::Error::other)
    };

    let (server, addr) = start()?;
    let empty = case_request(addr)?;
    assert!(empty.starts_with("HTTP/1.1 200 OK\r\n"));
    let body = empty
        .split_once("\r\n\r\n")
        .ok_or("missing empty investigation response body")?
        .1;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(body)?,
        serde_json::json!([])
    );
    assert!(!db.exists(), "read-only request created a database");
    let create = |title: &str| -> Result<i64, Box<dyn Error>> {
        let result = Command::new(binary)
            .args(["investigation-create", title])
            .env("HUNTSMAN_STATE_DIR", &fixture.0)
            .env("HUNTSMAN_INVESTIGATIONS_DB", &db)
            .output()?;
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        Ok(String::from_utf8(result.stdout)?.trim().parse()?)
    };
    let first = create("Synthetic fixture A")?;
    let second = create("Synthetic fixture B")?;
    assert!(second > first);
    let expected = serde_json::json!([
        {"id": second, "title": "Synthetic fixture B"},
        {"id": first, "title": "Synthetic fixture A"}
    ]);
    let verify = |addr| -> Result<(), Box<dyn Error>> {
        let response = case_request(addr)?;
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        let (head, body) = response
            .split_once("\r\n\r\n")
            .ok_or("missing HTTP headers")?;
        assert!(head.contains("Content-Type: application/json"));
        assert_eq!(serde_json::from_str::<serde_json::Value>(body)?, expected);
        Ok(())
    };
    verify(addr)?;
    drop(server);
    let (_restarted, next_addr) = start()?;
    verify(next_addr)?;

    // An invalid legacy row must not cause a partial success or a silent rewrite.
    let invalid_title = "Synthetic\ninvalid";
    {
        let connection = rusqlite::Connection::open(&db)?;
        connection.execute(
            "UPDATE investigations SET title = ?1 WHERE id = ?2",
            rusqlite::params![invalid_title, second],
        )?;
    }
    let before = fs::read(&db)?;
    let response = case_request(next_addr)?;
    let (head, body) = response
        .split_once("\r\n\r\n")
        .ok_or("missing invalid-store HTTP headers")?;
    assert!(head.starts_with("HTTP/1.1 503 Service Unavailable\r\n"));
    assert!(head.contains("Content-Type: application/json"));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(body)?,
        serde_json::json!({"error": "Local store unavailable"})
    );
    assert_eq!(fs::read(&db)?, before, "read request rewrote the database");
    assert!(request(next_addr, "/api/status")?.starts_with("HTTP/1.1 200 OK\r\n"));

    // Restore only our fixture row and confirm the same server can read it.
    {
        let connection = rusqlite::Connection::open(&db)?;
        connection.execute(
            "UPDATE investigations SET title = ?1 WHERE id = ?2",
            rusqlite::params!["Synthetic fixture B", second],
        )?;
    }
    verify(next_addr)?;
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "android"))]
mod endurance {
    use super::*;
    use huntsman_dingo::core::runtime::{RSS_CEILING_KB, parse_proc_status_kb};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::os::unix::process::ExitStatusExt;
    use std::{fs, path::PathBuf, time::SystemTime};

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn body(response: &str) -> Result<&str, Box<dyn Error>> {
        let (headers, payload) = response.split_once("\r\n\r\n").ok_or("HTTP framing")?;
        if !headers.starts_with("HTTP/1.1 200 OK\r\n") {
            return Err("HTTP status not 200".into());
        }
        let size = headers
            .lines()
            .find_map(|line| line.strip_prefix("Content-Length: "))
            .ok_or("missing Content-Length")?
            .parse::<usize>()?;
        if size != payload.len() {
            return Err("incorrect Content-Length".into());
        }
        Ok(payload)
    }

    fn identity(meta: &fs::Metadata) -> String {
        format!("{}:{}", meta.dev(), meta.ino())
    }

    fn verify_child(pid: u32, expected: &str) -> Result<(), Box<dyn Error>> {
        let meta = fs::metadata(format!("/proc/{pid}/exe"))
            .map_err(|e| format!("BLOCKED: cannot inspect owned executable: {e}"))?;
        if !meta.is_file() || identity(&meta) != expected {
            return Err(format!("executable mismatch for pid={pid}").into());
        }
        Ok(())
    }

    fn require_refusal(result: std::io::Result<TcpStream>) -> Result<(), Box<dyn Error>> {
        match result {
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => Ok(()),
            Err(e) => Err(format!("BLOCKED: inconclusive listener probe: {e}").into()),
            Ok(_) => Err("owned listener still accepting connections".into()),
        }
    }

    #[test]
    fn executable_must_match_the_running_process() -> Result<(), Box<dyn Error>> {
        let pid = std::process::id();
        let meta = fs::metadata(std::env::current_exe()?)?;
        verify_child(pid, &identity(&meta))?;
        assert!(verify_child(pid, "0:0").is_err());
        Ok(())
    }

    #[test]
    fn listener_timeout_or_denial_cannot_prove_shutdown() -> Result<(), Box<dyn Error>> {
        use std::io::ErrorKind;
        require_refusal(Err(ErrorKind::ConnectionRefused.into()))?;
        for kind in [ErrorKind::TimedOut, ErrorKind::PermissionDenied] {
            assert!(require_refusal(Err(kind.into())).is_err());
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let stream = TcpStream::connect(listener.local_addr()?)?;
        assert!(require_refusal(Ok(stream)).is_err());
        Ok(())
    }

    fn memory(pid: u32) -> Result<(u64, u64), Box<dyn Error>> {
        let text = fs::read_to_string(format!("/proc/{pid}/status"))
            .map_err(|e| format!("BLOCKED: owned child memory unavailable: {e}"))?;
        let rss = parse_proc_status_kb(&text, "VmRSS:").ok_or("BLOCKED: VmRSS unavailable")?;
        let hwm = parse_proc_status_kb(&text, "VmHWM:").ok_or("BLOCKED: VmHWM unavailable")?;
        if rss == 0 || hwm < rss || hwm > RSS_CEILING_KB {
            return Err(format!("invalid or excessive memory rss={rss} hwm={hwm}").into());
        }
        Ok((rss, hwm))
    }

    fn run(slots: u32) -> Result<(), Box<dyn Error>> {
        let nonce = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("dingo-endurance-{}-{nonce}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&directory)?;
        let scratch = Scratch(directory);
        let binary = env!("CARGO_BIN_EXE_huntsman-dingo");
        let meta = fs::symlink_metadata(binary)?;
        if !meta.is_file() {
            return Err("candidate must be a regular executable".into());
        }
        let executable = identity(&meta);
        let pin = std::env::var_os("HUNTSMAN_EXPECTED_EXECUTABLE");
        if pin.is_some_and(|value| value.to_str() != Some(executable.as_str())) {
            return Err("candidate differs from the preflight executable".into());
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        drop(listener);
        let command = |args: &[&str]| {
            let mut cmd = Command::new(binary);
            cmd.args(args)
                .env("HUNTSMAN_STATE_DIR", &scratch.0)
                .env_remove("HUNTSMAN_INVESTIGATIONS_DB")
                .stdin(Stdio::null());
            cmd
        };
        let cli = command(&["status"]).output()?;
        if !cli.status.success() {
            return Err("candidate CLI status failed".into());
        }
        let expected: serde_json::Value = serde_json::from_slice(&cli.stdout)?;
        let port = addr.port().to_string();
        let mut server = Server(
            command(&["serve", &port])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?,
        );
        let pid = server.0.id();
        let owner = pid.to_string();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if request(addr, "/api/service")
                .is_ok_and(|reply| body(&reply).is_ok_and(|value| value == owner))
            {
                break;
            }
            if server.0.try_wait()?.is_some() || Instant::now() >= deadline {
                return Err("owned endurance server did not start".into());
            }
            thread::sleep(Duration::from_millis(50));
        }
        verify_child(pid, &executable)?;
        println!("CHILD_BOUND pid={pid} executable={executable}");
        let start = Instant::now();
        let mut peak = 0;
        let mut requests = 0;
        for slot in 0..slots {
            let due = start + Duration::from_secs(u64::from(slot));
            let expires = due + Duration::from_secs(1);
            thread::sleep(due.saturating_duration_since(Instant::now()));
            if Instant::now() >= expires {
                return Err(format!("MISSED_SLOT={slot} requests={requests}").into());
            }
            if server.0.try_wait()?.is_some() {
                return Err(format!("child exited at slot={slot}").into());
            }
            verify_child(pid, &executable)?;
            let identity = request(addr, "/api/service")?;
            requests += 1;
            if body(&identity)? != owner {
                return Err(format!("identity changed at slot={slot}").into());
            }
            let status = request(addr, "/api/status")?;
            requests += 1;
            if serde_json::from_str::<serde_json::Value>(body(&status)?)? != expected {
                return Err(format!("status mismatch at slot={slot}").into());
            }
            let (rss, hwm) = memory(pid)?;
            peak = peak.max(hwm);
            let completed = Instant::now();
            if completed >= expires {
                return Err(format!("MISSED_SLOT={slot} requests={requests}").into());
            }
            let completed_us = completed.duration_since(start).as_micros();
            println!(
                "slot={slot} requests={requests} rss_kib={rss} hwm_kib={hwm} completed_us={completed_us}"
            );
        }
        let end = start + Duration::from_secs(u64::from(slots));
        thread::sleep(end.saturating_duration_since(Instant::now()));
        if start.elapsed() < Duration::from_secs(u64::from(slots)) || server.0.try_wait()?.is_some()
        {
            return Err("endurance duration or final process check failed".into());
        }
        verify_child(pid, &executable)?;
        peak = peak.max(memory(pid)?.1);
        let elapsed = start.elapsed().as_millis();
        server.0.kill()?;
        if server.0.wait()?.signal() != Some(9) {
            return Err("child termination did not match the requested kill".into());
        }
        require_refusal(TcpStream::connect_timeout(
            &addr,
            Duration::from_millis(500),
        ))?;
        println!("CHILD_REAPED pid={pid} signal=9 listener=refused");
        println!(
            "CANDIDATE_LOOPBACK_PASS slots={slots} requests={requests} failures=0 missed_slots=0 elapsed_ms={elapsed} peak_hwm_kib={peak}"
        );
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn owned_loopback_endurance_short_contract() -> Result<(), Box<dyn Error>> {
        run(2)
    }

    #[test]
    #[ignore = "operator-only 600-second physical Android candidate gate"]
    fn native_candidate_endurance_600s() -> Result<(), Box<dyn Error>> {
        if !cfg!(all(target_os = "android", target_arch = "aarch64"))
            || std::env::var("PREFIX").as_deref() != Ok("/data/data/com.termux/files/usr")
        {
            return Err("BLOCKED: native Android AArch64 Termux required".into());
        }
        let uid = Command::new("id").arg("-u").output()?;
        let android = Command::new("getprop")
            .arg("ro.build.version.release")
            .output()?;
        if !uid.status.success()
            || String::from_utf8(uid.stdout)?.trim().parse::<u32>()? == 0
            || !android.status.success()
            || String::from_utf8(android.stdout)?.trim().is_empty()
        {
            return Err("BLOCKED: unrooted Android runtime required".into());
        }
        run(600)
    }
}

fn audit_wire(addr: SocketAddr) -> Result<(), Box<dyn Error>> {
    let page = include_str!("../web/profile-audit.html");
    let sample = page
        .split_once("autocomplete=\"off\">")
        .ok_or("sample")?
        .1
        .split_once("</textarea>")
        .ok_or("end")?
        .0;
    let expected = huntsman_dingo::profile_evidence::audit(sample.as_bytes())?;
    assert!(expected.contains("\"signal\":\"profile\""));
    assert!(!expected.contains("Member page"));
    let mut cli = Command::new(env!("CARGO_BIN_EXE_huntsman-dingo"))
        .arg("profile-audit")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    cli.stdin
        .take()
        .ok_or("stdin")?
        .write_all(sample.as_bytes())?;
    let output = cli.wait_with_output()?;
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout)?, format!("{expected}\n"));
    let exchange = |head: &str, body: &str| -> std::io::Result<String> {
        let mut socket = TcpStream::connect(addr)?;
        socket.set_read_timeout(Some(Duration::from_secs(5)))?;
        write!(socket, "{head}\r\n\r\n{body}")?;
        socket.shutdown(std::net::Shutdown::Write)?;
        let mut response = String::new();
        socket.read_to_string(&mut response)?;
        Ok(response)
    };
    assert!(exchange(&format!("GET /profile-audit HTTP/1.1\r\nHost: {addr}"), "")?.ends_with(page));
    let n = sample.len();
    let head = format!(
        "POST /api/profile-audit HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{addr}\r\nContent-Type: application/json\r\nContent-Length: {n}"
    );
    let response = exchange(&head, sample)?;
    assert!(response.starts_with("HTTP/1.1 200 OK"));
    assert_eq!(
        response.split_once("\r\n\r\n").ok_or("response")?.1,
        expected
    );
    for invalid in [
        head.replace("http://", "https://"),
        head.replace("application/json", "text/plain"),
        format!("{head}\r\nContent-Length: {n}"),
        format!("{head}\r\nTransfer-Encoding: chunked"),
        format!("{head}\r\nHost: {addr}"),
        head.replace(&format!("Length: {n}"), "Length: 262145"),
    ] {
        assert!(exchange(&invalid, "")?.starts_with("HTTP/1.1 400"));
    }
    assert!(exchange(&head, "{}")?.starts_with("HTTP/1.1 400"));
    Ok(())
}
