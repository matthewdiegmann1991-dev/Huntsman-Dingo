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
