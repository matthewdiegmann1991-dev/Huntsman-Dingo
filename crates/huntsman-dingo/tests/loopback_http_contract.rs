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
    assert!(case_request(addr)?.starts_with("HTTP/1.1 503 Service Unavailable\r\n"));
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
    Ok(())
}
