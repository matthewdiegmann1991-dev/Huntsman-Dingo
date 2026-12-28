#![forbid(unsafe_code)]

#[cfg(unix)]
#[test]
fn live_http_import_and_graph_survive_server_restart() -> Result<(), Box<dyn std::error::Error>> {
    use std::{
        fs,
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        os::unix::fs::DirBuilderExt,
        path::Path,
        process::{Child, Command, Stdio},
        thread,
        time::{Duration, Instant, SystemTime},
    };

    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn start(
        binary: &str,
        database: &Path,
        port: u16,
    ) -> Result<Server, Box<dyn std::error::Error>> {
        let child = Command::new(binary)
            .args(["serve", &port.to_string()])
            .env("HUNTSMAN_INVESTIGATIONS_DB", database)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let mut server = Server(child);
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            if let Some(status) = server.0.try_wait()? {
                return Err(format!("server exited early: {status}").into());
            }
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return Ok(server);
            }
            thread::sleep(Duration::from_millis(30));
        }
        Err("server startup timed out".into())
    }

    fn request(
        port: u16,
        method: &str,
        path: &str,
        body: &[u8],
        case: Option<i64>,
    ) -> Result<(u16, String), Box<dyn std::error::Error>> {
        let mut stream = TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        let mut headers =
            format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
        if method == "POST" {
            headers.push_str(&format!(
                "Origin: http://127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            ));
        }
        if let Some(id) = case {
            headers.push_str(&format!("X-Huntsman-Case: {id}\r\n"));
        }
        headers.push_str("\r\n");
        stream.write_all(headers.as_bytes())?;
        stream.write_all(body)?;
        stream.shutdown(std::net::Shutdown::Write)?;
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes)?;
        let response = String::from_utf8(bytes)?;
        let (head, payload) = response
            .split_once("\r\n\r\n")
            .ok_or("missing HTTP headers")?;
        let code = head
            .split_whitespace()
            .nth(1)
            .ok_or("missing HTTP status")?
            .parse()?;
        Ok((code, payload.to_owned()))
    }

    let nonce = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("dingo-http-{}-{nonce}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let database = dir.join("fixture.sqlite3");
    let binary = env!("CARGO_BIN_EXE_huntsman-dingo");
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    drop(listener);

    let id;
    let receipt_hash;
    {
        let _server = start(binary, &database, port)?;
        let (status, body) = request(
            port,
            "POST",
            "/api/investigations",
            br#"{"title":"   "}"#,
            None,
        )?;
        assert_eq!(
            status, 400,
            "invalid title should be a client error: {body}"
        );
        assert!(
            !database.exists(),
            "invalid title must not create the database"
        );
        let (status, body) = request(
            port,
            "POST",
            "/api/investigations",
            br#"{"title":"Synthetic HTTP fixture"}"#,
            None,
        )?;
        assert_eq!(status, 201, "{body}");
        let created: serde_json::Value = serde_json::from_str(&body)?;
        id = created["id"].as_i64().ok_or("missing case id")?;
        let incident = br#"{"Name":"Example","BreachDate":"2024-02-29","IsVerified":true,"DataClasses":["Names"]}"#;
        let (status, body) = request(port, "POST", "/api/incidents/hibp", incident, Some(id))?;
        assert_eq!(status, 200, "{body}");
        let receipt: serde_json::Value = serde_json::from_str(&body)?;
        assert_eq!(receipt["inserted"], 1);
        receipt_hash = ring::digest::digest(&ring::digest::SHA256, incident)
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        assert_eq!(receipt["source_receipt"]["sha256"], receipt_hash);
        assert_eq!(receipt["source_receipt"]["bytes"], incident.len());
        let (status, graph) = request(
            port,
            "GET",
            &format!("/api/graph?investigation_id={id}"),
            b"",
            None,
        )?;
        assert_eq!(status, 200, "{graph}");
        assert!(graph.contains("Example"), "{graph}");
        for invalid in [
            "investigation_id",
            "investigation_id=",
            "investigation_id=invalid",
            "investigation_id=0",
            "investigation_id=9223372036854775808",
            "investigation_id=1&investigation_id=2",
        ] {
            let path = format!("/api/graph?{invalid}");
            let (status, body) = request(port, "GET", &path, b"", None)?;
            assert_eq!(status, 400, "{path}: {body}");
            assert_eq!(body, r#"{"error":"invalid_investigation_id"}"#);
        }
    }
    {
        let _server = start(binary, &database, port)?;
        let (status, cases) = request(port, "GET", "/api/investigations", b"", None)?;
        assert_eq!(status, 200, "{cases}");
        assert!(cases.contains("Synthetic HTTP fixture"), "{cases}");
        let (status, incidents) = request(port, "GET", "/api/incidents", b"", None)?;
        assert_eq!(status, 200, "{incidents}");
        assert!(incidents.contains("Example"), "{incidents}");
        let incidents: serde_json::Value = serde_json::from_str(&incidents)?;
        let rows = incidents.as_array().ok_or("expected incident history")?;
        let row = rows
            .iter()
            .find(|row| row["investigation"] == id)
            .ok_or("missing persisted receipt case")?;
        assert_eq!(row["sources"][0]["sha256"], receipt_hash);
        let (status, graph) = request(
            port,
            "GET",
            &format!("/api/graph?investigation_id={id}"),
            b"",
            None,
        )?;
        assert_eq!(status, 200, "{graph}");
        assert!(graph.contains("Example"), "{graph}");
    }
    fs::remove_dir_all(dir)?;
    Ok(())
}
