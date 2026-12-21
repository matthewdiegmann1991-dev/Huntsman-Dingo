#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used))]
use db::investigations;
use engine::review::Reviewer;
use graph::api as graph_api;
use importers::incident;

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    time::{Duration, Instant},
};
pub const STATUS: &str =
    r#"{"name":"huntsman-dingo","version":"0.1.0","status":"ready","mode":"local-only"}"#;
const UI: &str = mobile::INDEX;
pub const DEFAULT_PORT: u16 = 8080;
const PROBE_TIMEOUT: Duration = Duration::from_millis(350);

struct LocalTool {
    name: &'static str,
    port: u16,
    path: &'static str,
}

const LOCAL_TOOLS: [LocalTool; 2] = [
    LocalTool {
        name: "Manifest Compare",
        port: 18866,
        path: "/",
    },
    LocalTool {
        name: "HSE Node",
        port: 18867,
        path: "/api/status",
    },
];

fn send(s: &mut TcpStream, code: &str, typ: &str, body: &str) -> std::io::Result<()> {
    write!(
        s,
        "HTTP/1.1 {code}\r\nContent-Type: {typ}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n\r\n",
        body.len()
    )?;
    s.write_all(body.as_bytes())
}

fn http_status(response: &[u8]) -> Option<u16> {
    let line = response.split(|byte| *byte == b'\n').next()?;
    let line = std::str::from_utf8(line).ok()?.trim_end_matches('\r');
    let mut fields = line.split_ascii_whitespace();
    let version = fields.next()?;
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return None;
    }
    fields.next()?.parse().ok()
}

fn check_local(tool: &LocalTool) -> &'static str {
    let address = SocketAddr::from(([127, 0, 0, 1], tool.port));
    match TcpStream::connect_timeout(&address, PROBE_TIMEOUT) {
        Ok(mut stream) => {
            let deadline = Instant::now() + PROBE_TIMEOUT;
            if stream.set_write_timeout(Some(PROBE_TIMEOUT)).is_err() {
                return "offline";
            }
            let request = format!(
                "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
                tool.path, tool.port
            );
            if stream.write_all(request.as_bytes()).is_ok() {
                let mut response = [0u8; 256];
                let mut n = 0;
                while n < response.len() && !response[..n].windows(2).any(|pair| pair == b"\r\n") {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() || stream.set_read_timeout(Some(remaining)).is_err() {
                        return "offline";
                    }
                    match stream.read(&mut response[n..]) {
                        Ok(0) => break,
                        Ok(read) => n += read,
                        Err(_) => return "offline",
                    }
                }
                match http_status(&response[..n]) {
                    Some(200..=299) => "online",
                    Some(_) => "unhealthy",
                    None => "offline",
                }
            } else {
                "offline"
            }
        }
        Err(_) => "offline",
    }
}

fn tool_status(tool: &LocalTool, status: &str) -> String {
    format!(
        "{{\"name\":\"{}\",\"status\":\"{status}\",\"url\":\"http://127.0.0.1:{}/\"}}",
        tool.name, tool.port
    )
}

fn local_tools(core_port: u16) -> String {
    let mut tools = Vec::with_capacity(LOCAL_TOOLS.len() + 1);
    tools.push(format!(
        "{{\"name\":\"HUNTSMAN-Dingo\",\"status\":\"ready\",\"url\":\"http://127.0.0.1:{core_port}/\"}}"
    ));
    thread_local! {
        static HEALTH: std::cell::RefCell<[engine::health::Health; 2]> = Default::default();
    }
    HEALTH.with(|cache| {
        let mut entries = cache.borrow_mut();
        for (tool, entry) in LOCAL_TOOLS.iter().zip(entries.iter_mut()) {
            let status = entry.read(Instant::now(), || check_local(tool));
            tools.push(tool_status(tool, status));
        }
    });
    format!("{{\"tools\":[{}]}}", tools.join(","))
}
fn case_request_allowed(request: &str, port: u16) -> bool {
    let Some((head, _)) = request.split_once("\r\n\r\n") else {
        return false;
    };
    let mut hosts = head.lines().skip(1).filter_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("host").then_some(value.trim())
    });
    let expected = format!("127.0.0.1:{port}");
    hosts.next() == Some(expected.as_str()) && hosts.next().is_none()
}

fn upload_headers(head: &str, port: u16) -> Option<(i64, usize)> {
    let mut fields = std::collections::HashMap::new();
    for line in head.split("\r\n").skip(1) {
        let (key, value) = line.split_once(':')?;
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return None;
        }
        if fields
            .insert(key.to_ascii_lowercase(), value.trim())
            .is_some()
        {
            return None;
        }
    }
    let host = format!("127.0.0.1:{port}");
    if *fields.get("host")? != host
        || *fields.get("origin")? != format!("http://{host}")
        || *fields.get("content-type")? != "application/json"
        || fields.contains_key("transfer-encoding")
        || fields.contains_key("content-encoding")
    {
        return None;
    }
    let case = fields.get("x-huntsman-case")?.parse::<i64>().ok()?;
    let len = fields.get("content-length")?.parse::<usize>().ok()?;
    (case > 0 && (1..=incident::PAGE_LIMIT).contains(&len)).then_some((case, len))
}

fn upload_page(
    s: &mut TcpStream,
    port: u16,
    initial: &[u8],
    deadline: Instant,
    reviewer: Option<&Reviewer>,
) -> std::io::Result<()> {
    let bad = |s: &mut TcpStream| {
        send(
            s,
            "400 Bad Request",
            "application/json",
            r#"{"error":"Invalid import request or page"}"#,
        )
    };
    let Some(end) = initial.windows(4).position(|w| w == b"\r\n\r\n") else {
        return bad(s);
    };
    let Some((case, len)) = std::str::from_utf8(&initial[..end])
        .ok()
        .and_then(|h| upload_headers(h, port))
    else {
        return bad(s);
    };
    let first = &initial[end + 4..];
    if first.len() > len {
        return bad(s);
    }
    let mut bytes = vec![0; len];
    bytes[..first.len()].copy_from_slice(first);
    let mut offset = first.len();
    while offset < len {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return bad(s);
        }
        s.set_read_timeout(Some(remaining))?;
        let count = s.read(&mut bytes[offset..])?;
        if count == 0 {
            return bad(s);
        }
        offset += count;
    }
    let mode = match initial.split(|b| *b == b' ').nth(1) {
        Some(b"/api/incidents/import") => "import",
        Some(b"/api/incidents/cef") => "cef",
        Some(b"/api/incidents/ocsf") => "ocsf",
        Some(b"/api/incidents/ecs") => "ecs",
        Some(b"/api/incidents/owned") => "owned",
        Some(b"/api/incidents/hibp") => "hibp",
        Some(b"/api/incidents/catalogue") => "catalogue",
        Some(b"/api/incidents/stix") => "stix",
        _ => return bad(s),
    };
    match incident::upload(case, &bytes, mode) {
        Ok(body) => {
            if let Some(worker) = reviewer {
                worker.notify();
            }
            send(s, "200 OK", "application/json", &body)
        }
        Err(_) => bad(s),
    }
}

#[cfg(test)]
#[test]
fn import_requires_same_origin_and_bounded_length() {
    let head = "POST /api/incidents/import HTTP/1.1\r\nHost: 127.0.0.1:8080\r\nOrigin: http://127.0.0.1:8080\r\nContent-Type: application/json\r\nX-Huntsman-Case: 7\r\nContent-Length: 24";
    assert_eq!(upload_headers(head, 8080), Some((7, 24)));
    for bad in [
        head.replace("http://127.0.0.1", "http://other"),
        head.replace("24", "262145"),
        format!("{head}\r\nTransfer-Encoding: chunked"),
        format!("{head}\r\nContent-Length: 24"),
    ] {
        assert!(upload_headers(&bad, 8080).is_none());
    }
}

#[cfg(test)]
fn handle(s: TcpStream, port: u16) -> std::io::Result<()> {
    dispatch(s, port, None)
}

fn dispatch(mut s: TcpStream, port: u16, reviewer: Option<&Reviewer>) -> std::io::Result<()> {
    let timeout = Duration::from_secs(3);
    s.set_write_timeout(Some(timeout))?;
    let deadline = Instant::now() + timeout;
    let mut b = [0u8; 8192];
    let mut n = 0;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(std::io::Error::from(std::io::ErrorKind::TimedOut));
        }
        s.set_read_timeout(Some(remaining))?;
        let read = s.read(&mut b[n..])?;
        if read == 0 {
            return Ok(());
        }
        let start = n.saturating_sub(3);
        n += read;
        if b[start..n].windows(4).any(|part| part == b"\r\n\r\n") {
            break;
        }
        if n == b.len() {
            return send(
                &mut s,
                "431 Request Header Fields Too Large",
                "text/plain",
                "Request headers exceed limit",
            );
        }
    }
    let req = String::from_utf8_lossy(&b[..n]);
    match req.lines().next().unwrap_or("") {
        "POST /api/incidents/cef HTTP/1.1"
        | "POST /api/incidents/ocsf HTTP/1.1"
        | "POST /api/incidents/ecs HTTP/1.1"
        | "POST /api/incidents/owned HTTP/1.1"
        | "POST /api/incidents/hibp HTTP/1.1"
        | "POST /api/incidents/catalogue HTTP/1.1"
        | "POST /api/incidents/stix HTTP/1.1"
        | "POST /api/incidents/import HTTP/1.1" => {
            upload_page(&mut s, port, &b[..n], deadline, reviewer)
        }
        "GET / HTTP/1.1" | "GET / HTTP/1.0" => {
            send(&mut s, "200 OK", "text/html; charset=utf-8", UI)
        }
        "GET /api/status HTTP/1.1" | "GET /api/status HTTP/1.0" => {
            send(&mut s, "200 OK", "application/json", STATUS)
        }
        "GET /api/service HTTP/1.1" | "GET /api/service HTTP/1.0" => {
            let pid = std::process::id().to_string();
            send(&mut s, "200 OK", "text/plain; charset=utf-8", &pid)
        }
        "GET /api/review HTTP/1.1" if case_request_allowed(&req, port) => {
            match investigations::with_db(false, db::review::counts) {
                Ok([pending, intact, mismatch]) => {
                    let body = format!(
                        r#"{{"pending":{pending},"intact":{intact},"mismatch":{mismatch}}}"#
                    );
                    send(&mut s, "200 OK", "application/json", &body)
                }
                Err(_) => send(&mut s, "503 Service Unavailable", "application/json", "{}"),
            }
        }
        "GET /api/incidents/export HTTP/1.1" if case_request_allowed(&req, port) => {
            match incident::recent() {
                Ok(rows) => {
                    let hash = graph::export::sha(&rows);
                    let body = format!(
                        r#"{{"schema":"hd.incidents.v1","rows_sha256":"{hash}","rows":{rows}}}"#
                    );
                    send(&mut s, "200 OK", "application/json", &body)
                }
                Err(_) => send(&mut s, "503 Service Unavailable", "application/json", "{}"),
            }
        }
        "GET /api/incidents HTTP/1.1" if case_request_allowed(&req, port) => {
            match incident::recent() {
                Ok(body) => send(&mut s, "200 OK", "application/json", &body),
                Err(_) => send(
                    &mut s,
                    "503 Service Unavailable",
                    "application/json",
                    r#"{"error":"Incident store unavailable"}"#,
                ),
            }
        }
        "GET /api/investigations HTTP/1.1" if case_request_allowed(&req, port) => {
            match investigations::list_json() {
                Ok(Some(body)) => send(&mut s, "200 OK", "application/json", &body),
                Ok(None) => send(
                    &mut s,
                    "503 Service Unavailable",
                    "application/json",
                    r#"{"error":"Local store not configured"}"#,
                ),
                Err(error) => {
                    eprintln!("investigation store: {error}");
                    send(
                        &mut s,
                        "503 Service Unavailable",
                        "application/json",
                        r#"{"error":"Local store unavailable"}"#,
                    )
                }
            }
        }
        line if (line.starts_with("GET /api/graph?")
            || line == "GET /api/graph HTTP/1.1"
            || line == "GET /api/graph HTTP/1.0")
            && case_request_allowed(&req, port) =>
        {
            let query = line.split_ascii_whitespace().nth(1).unwrap_or("/api/graph");
            let raw = query.split_once('?').map_or("", |(_, q)| q);
            let (code, typ, body) = graph_api::serve_persisted_graph_response(raw);
            let status = match code {
                200 => "200 OK",
                403 => "403 Forbidden",
                503 => "503 Service Unavailable",
                _ => "404 Not Found",
            };
            send(&mut s, status, typ, &body)
        }
        "GET /api/tools HTTP/1.1" | "GET /api/tools HTTP/1.0" => {
            send(&mut s, "200 OK", "application/json", &local_tools(port))
        }
        _ => send(&mut s, "404 Not Found", "text/plain", "Not found"),
    }
}
pub fn serve(port: u16) -> std::io::Result<()> {
    serve_until(port, || false)
}

pub fn serve_until(port: u16, stop: impl Fn() -> bool) -> std::io::Result<()> {
    let l = TcpListener::bind(("127.0.0.1", port))?;
    println!("http://127.0.0.1:{port}");
    let reviewer = Reviewer::start()?;
    for c in l.incoming() {
        if stop() {
            break;
        }
        match c {
            Ok(s) => {
                if let Err(e) = dispatch(s, port, Some(&reviewer)) {
                    eprintln!("{e}")
                }
            }
            Err(e) => eprintln!("{e}"),
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ui() {
        assert!(UI.contains("/api/status"));
        assert!(UI.contains("/api/tools"));
        assert!(UI.contains("Investigation workspace"));
        assert!(UI.contains("Entities &amp; graph"));
        assert!(UI.contains("name=\"viewport\""));
        assert!(UI.contains("aria-label=\"Investigation navigation\""));
        assert!(UI.contains("aria-live=\"polite\""));
        assert!(UI.contains("aria-label=\"Refresh local API status\""));
        assert!(UI.contains("cache: 'no-store'"));
        assert!(UI.contains("['online', 'ready'].includes(tool.status)"));
        assert!(UI.contains("window.setInterval"));
        assert!(UI.contains("document.visibilityState === 'visible'"));
        assert!(UI.contains("id=\"tool-list\" aria-live=\"polite\""));
    }
    #[test]
    fn responses_disable_caching_and_restrict_content() -> Result<(), Box<dyn std::error::Error>> {
        let server = TcpListener::bind("127.0.0.1:0")?;
        let address = server.local_addr()?;
        let client = std::thread::spawn(move || -> std::io::Result<Vec<u8>> {
            let mut socket = TcpStream::connect(address)?;
            socket.write_all(b"GET /api/status HTTP/1.1\r\nHost: localhost\r\n\r\n")?;
            socket.shutdown(std::net::Shutdown::Write)?;
            let mut response = Vec::new();
            socket.read_to_end(&mut response)?;
            Ok(response)
        });
        let (stream, _) = server.accept()?;
        handle(stream, DEFAULT_PORT)?;
        let response = client.join().map_err(|_| "client thread panicked")??;
        let headers = String::from_utf8_lossy(&response);
        assert!(headers.contains("Cache-Control: no-store"));
        assert!(headers.contains("X-Content-Type-Options: nosniff"));
        assert!(headers.contains("connect-src 'self'"));
        assert!(headers.contains("frame-ancestors 'none'"));
        Ok(())
    }
    #[test]
    fn tool_discovery_lists_consolidated_loopback_services() {
        let tools = local_tools(DEFAULT_PORT);
        assert!(tools.contains("HUNTSMAN-Dingo"));
        assert!(tools.contains("Manifest Compare"));
        assert!(tools.contains("127.0.0.1:18866"));
        assert!(tools.contains("127.0.0.1:18867"));
    }
    #[test]
    fn tool_discovery_uses_the_active_dashboard_port() {
        let tools = local_tools(19000);
        assert!(tools.contains("\"url\":\"http://127.0.0.1:19000/\""));
        assert!(!tools.contains("\"url\":\"http://127.0.0.1:18865/\""));
    }
    #[test]
    fn investigation_reader_requires_the_expected_loopback_host() {
        let request = "GET /api/investigations HTTP/1.1\r\nHost: 127.0.0.1:8080\r\n\r\n";
        assert!(case_request_allowed(request, 8080));
        assert!(!case_request_allowed(request, 18865));
        assert!(!case_request_allowed(request.trim_end(), 8080));
    }

    #[test]
    fn health_check_requires_successful_http_response() {
        assert_eq!(http_status(b"HTTP/1.1 200 OK\r\n"), Some(200));
        assert_eq!(http_status(b"HTTP/1.0 503 Unavailable\r\n"), Some(503));
        assert_eq!(http_status(b"not an HTTP response\r\n"), None);
        assert_eq!(
            http_status(b"HTTP/2 200\r\n"),
            None,
            "unknown protocol versions are not considered healthy"
        );
    }
}
