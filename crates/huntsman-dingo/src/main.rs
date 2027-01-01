#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used))]
use huntsman_dingo::profile_evidence;
mod graph_api;
mod incident;
mod investigations;
mod ip_intelligence;
mod local_evidence;
mod metrics;
mod organisation;
mod service_identity;
mod sitemap;
mod snapshot;

use std::{
    env,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    process::ExitCode,
    time::{Duration, Instant},
};
const STATUS: &str =
    r#"{"name":"huntsman-dingo","version":"0.1.0","status":"ready","mode":"local-only"}"#;
const UI: &str = include_str!("../web/index.html");
const DEFAULT_PORT: u16 = 18865;
const PROBE_TIMEOUT: Duration = Duration::from_millis(350);

// Read-only, bounded process diagnostics; no shell commands, credentials or file paths.
static STARTED: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

fn diagnostic_memory_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find_map(|line| {
        let value = line.strip_prefix("VmRSS:")?;
        let mut parts = value.split_ascii_whitespace();
        let kib = parts.next()?.parse::<u64>().ok()?;
        (parts.next() == Some("kB") && parts.next().is_none()).then_some(kib)
    })
}

fn runtime_diagnostics() -> String {
    let uptime = STARTED.get_or_init(Instant::now).elapsed().as_secs();
    let memory =
        diagnostic_memory_kib().map_or_else(|| "null".to_owned(), |value| value.to_string());
    format!(
        r#"{{"schema":"huntsman-runtime-v1","uptime_seconds":{uptime},"rss_kib":{memory},"rss_limit_kib":131072,"architecture":"{}","root_required":false}}"#,
        std::env::consts::ARCH
    )
}

struct LocalTool {
    name: &'static str,
    port: u16,
    path: &'static str,
}

const LOCAL_TOOLS: [LocalTool; 3] = [
    LocalTool {
        name: "Manifest Compare",
        port: 18866,
        path: "/",
    },
    LocalTool {
        name: "Staywatch",
        port: 8765,
        path: "/api/status",
    },
    LocalTool {
        name: "HSE Node",
        port: 18867,
        path: "/api/status",
    },
];

fn send(s: &mut TcpStream, code: &str, typ: &str, body: &str) -> std::io::Result<()> {
    metrics::record_status(code);
    write!(
        s,
        "HTTP/1.1 {code}\r\nContent-Type: {typ}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n\r\n",
        body.len()
    )?;
    s.write_all(body.as_bytes())
}

fn http_status(response: &[u8]) -> Option<u16> {
    let line = response.split_inclusive(|byte| *byte == b'\n').next()?;
    let line = std::str::from_utf8(line.strip_suffix(b"\r\n")?).ok()?;
    let (version, rest) = line.split_once(' ')?;
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return None;
    }
    let code = rest.split(' ').next()?;
    if code.len() != 3 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    code.parse::<u16>()
        .ok()
        .filter(|code| (100..=599).contains(code))
}

fn probe_status(tool: &LocalTool) -> Option<u16> {
    let deadline = Instant::now() + PROBE_TIMEOUT;
    let remaining = || deadline.checked_duration_since(Instant::now());
    let address = SocketAddr::from(([127, 0, 0, 1], tool.port));
    let mut stream = TcpStream::connect_timeout(&address, remaining()?).ok()?;
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
        tool.path, tool.port
    );
    let mut bytes = request.as_bytes();
    while !bytes.is_empty() {
        stream.set_write_timeout(Some(remaining()?)).ok()?;
        let written = stream.write(bytes).ok()?;
        if written == 0 {
            return None;
        }
        bytes = &bytes[written..];
    }
    let mut response = [0u8; 256];
    let mut used = 0;
    while used < response.len() {
        stream.set_read_timeout(Some(remaining()?)).ok()?;
        let read = stream.read(&mut response[used..]).ok()?;
        if read == 0 || Instant::now() >= deadline {
            return None;
        }
        let start = used.saturating_sub(1);
        used += read;
        if response[start..used].windows(2).any(|pair| pair == b"\r\n") {
            return http_status(&response[..used]);
        }
    }
    None
}

fn loopback_health(tool: &LocalTool) -> String {
    let status = match probe_status(tool) {
        Some(200..=299) => "online",
        Some(_) => "unhealthy",
        None => "offline",
    };
    tool_status(tool, status)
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
    tools.extend(LOCAL_TOOLS.iter().map(loopback_health));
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

fn json_headers(head: &str, port: u16, limit: usize) -> Option<usize> {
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
    let len = fields.get("content-length")?.parse::<usize>().ok()?;
    (1..=limit).contains(&len).then_some(len)
}

enum JsonRoute {
    Investigation,
    ProfileAudit,
}
fn json_http(
    route: JsonRoute,
    s: &mut TcpStream,
    port: u16,
    initial: &[u8],
    deadline: Instant,
) -> std::io::Result<()> {
    let (limit, error) = match route {
        JsonRoute::Investigation => (512, r#"{"error":"Invalid investigation request"}"#),
        JsonRoute::ProfileAudit => (
            profile_evidence::LIMIT,
            r#"{"error":"Invalid profile audit request"}"#,
        ),
    };
    let bad = |s: &mut TcpStream| send(s, "400 Bad Request", "application/json", error);
    let Some(end) = initial.windows(4).position(|w| w == b"\r\n\r\n") else {
        return bad(s);
    };
    let Some(len) = std::str::from_utf8(&initial[..end])
        .ok()
        .and_then(|head| json_headers(head, port, limit))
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
        let count = match s.read(&mut bytes[offset..]) {
            Ok(count) => count,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                return bad(s);
            }
            Err(error) => return Err(error),
        };
        if count == 0 {
            return bad(s);
        }
        offset += count;
    }
    if matches!(route, JsonRoute::ProfileAudit) {
        return match profile_evidence::audit(&bytes) {
            Ok(report) => send(s, "200 OK", "application/json", &report),
            Err(_) => bad(s),
        };
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Input {
        title: String,
    }
    let Ok(input) = serde_json::from_slice::<Input>(&bytes) else {
        return bad(s);
    };
    if !investigations::title_is_valid(input.title.trim()) {
        return bad(s);
    }
    match investigations::create(&input.title) {
        Ok(id) => send(
            s,
            "201 Created",
            "application/json",
            &format!(r#"{{"id":{id}}}"#),
        ),
        Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => bad(s),
        Err(error) => {
            eprintln!("investigation create: {error}");
            send(
                s,
                "503 Service Unavailable",
                "application/json",
                r#"{"error":"Local store unavailable"}"#,
            )
        }
    }
}

#[cfg(test)]
#[test]
fn investigation_create_headers_reject_smuggling() {
    let head = "POST /api/investigations HTTP/1.1\r\nHost: 127.0.0.1:18865\r\nOrigin: http://127.0.0.1:18865\r\nContent-Type: application/json\r\nContent-Length: 20";
    assert_eq!(json_headers(head, 18865, 512), Some(20));
    for invalid in [
        format!("{head}\r\nContent-Length: 20"),
        format!("{head}\r\nTransfer-Encoding: chunked"),
        head.replace("20", "513"),
        head.replace("127.0.0.1", "localhost"),
    ] {
        assert_eq!(json_headers(&invalid, 18865, 512), None);
    }
}

#[cfg(test)]
#[test]
fn investigation_http_rejects_truncated_and_malformed_bodies() -> std::io::Result<()> {
    use std::io::Write;
    use std::net::{Shutdown, TcpListener};

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let requests = [
        format!(
            "POST /api/investigations HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: 32\r\n\r\n{{}}"
        ),
        format!(
            "POST /api/investigations HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"
        ),
    ];
    for request in requests {
        let mut socket = TcpStream::connect(("127.0.0.1", port))?;
        socket.set_read_timeout(Some(Duration::from_secs(5)))?;
        socket.write_all(request.as_bytes())?;
        socket.shutdown(Shutdown::Write)?;
        let (stream, _) = listener.accept()?;
        handle(stream, port)?;
        let mut response = String::new();
        socket.read_to_string(&mut response)?;
        assert!(
            response.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "unexpected HTTP response: {response}"
        );
    }
    Ok(())
}

fn upload_page(
    s: &mut TcpStream,
    port: u16,
    initial: &[u8],
    deadline: Instant,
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
    let started = Instant::now();
    let result = incident::upload(case, &bytes, mode);
    metrics::record_module(result.is_ok(), started.elapsed());
    match result {
        Ok(body) => send(s, "200 OK", "application/json", &body),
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

fn query_case(line: &str, prefix: &str) -> Option<i64> {
    let value = line.strip_prefix(prefix)?.strip_suffix(" HTTP/1.1")?;
    positive_id(value)
}

fn positive_id(value: &str) -> Option<i64> {
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse::<i64>().ok().filter(|id| *id > 0)
}

fn incident_page(line: &str) -> Option<(Option<i64>, Option<i64>)> {
    let path = line.strip_suffix(" HTTP/1.1")?;
    let path = path.strip_prefix("GET /api/incidents")?;
    if path.is_empty() {
        return Some((None, None));
    }
    let query = path.strip_prefix('?')?;
    if let Some(value) = query.strip_prefix("before=") {
        return Some((None, Some(positive_id(value)?)));
    }
    let scope = query.strip_prefix("case_id=")?;
    match scope.split_once("&before=") {
        Some((id, seq)) => Some((Some(positive_id(id)?), Some(positive_id(seq)?))),
        None => Some((Some(positive_id(scope)?), None)),
    }
}

fn handle(mut s: TcpStream, port: u16) -> std::io::Result<()> {
    let _metrics_guard = metrics::Guard::begin();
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
        | "POST /api/incidents/import HTTP/1.1" => upload_page(&mut s, port, &b[..n], deadline),
        "GET /profile-audit HTTP/1.1" if case_request_allowed(&req, port) => send(
            &mut s,
            "200 OK",
            "text/html; charset=utf-8",
            include_str!("../web/profile-audit.html"),
        ),
        "POST /api/profile-audit HTTP/1.1" => {
            json_http(JsonRoute::ProfileAudit, &mut s, port, &b[..n], deadline)
        }
        "POST /api/investigations HTTP/1.1" => {
            json_http(JsonRoute::Investigation, &mut s, port, &b[..n], deadline)
        }
        "GET /metrics HTTP/1.1" | "GET /metrics HTTP/1.0"
            if metrics::enabled() && case_request_allowed(&req, port) =>
        {
            send(
                &mut s,
                "200 OK",
                "text/plain; version=0.0.4; charset=utf-8",
                &metrics::render(),
            )
        }
        "GET / HTTP/1.1" | "GET / HTTP/1.0" => {
            send(&mut s, "200 OK", "text/html; charset=utf-8", UI)
        }
        "GET /api/status HTTP/1.1" | "GET /api/status HTTP/1.0" => {
            send(&mut s, "200 OK", "application/json", STATUS)
        }
        "GET /api/lab-policy HTTP/1.1" if case_request_allowed(&req, port) => {
            send(&mut s, "200 OK", "application/json", &lab_policy_json())
        }
        "GET /api/diagnostics HTTP/1.1" if case_request_allowed(&req, port) => {
            send(&mut s, "200 OK", "application/json", &runtime_diagnostics())
        }
        "GET /api/service HTTP/1.1" | "GET /api/service HTTP/1.0" => {
            let pid = std::process::id().to_string();
            send(&mut s, "200 OK", "text/plain; charset=utf-8", &pid)
        }
        line if (line == "GET /api/incidents HTTP/1.1"
            || line.starts_with("GET /api/incidents?"))
            && case_request_allowed(&req, port) =>
        {
            let Some((case, before)) = incident_page(line) else {
                return send(&mut s, "400 Bad Request", "text/plain", "Invalid page");
            };
            match incident::recent(case, before) {
                Ok(body) => send(&mut s, "200 OK", "application/json", &body),
                Err(_) => send(
                    &mut s,
                    "503 Service Unavailable",
                    "application/json",
                    r#"{"error":"Incident store unavailable"}"#,
                ),
            }
        }
        line if line.starts_with("GET /api/organisation-audits?")
            && case_request_allowed(&req, port) =>
        {
            let case = query_case(line, "GET /api/organisation-audits?case_id=");
            let Some(id) = case else {
                return send(&mut s, "400 Bad Request", "text/plain", "Invalid case");
            };
            match organisation::recent(Some(id)) {
                Ok(body) => send(&mut s, "200 OK", "application/json", &body),
                Err(_) => send(
                    &mut s,
                    "503 Service Unavailable",
                    "text/plain",
                    "Unavailable",
                ),
            }
        }
        "GET /api/investigations HTTP/1.1" if case_request_allowed(&req, port) => {
            let started = Instant::now();
            let result = investigations::list_json();
            metrics::record_module(matches!(result, Ok(Some(_))), started.elapsed());
            match result {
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
            let started = Instant::now();
            let (code, typ, body) = graph_api::serve_persisted_graph_response(raw);
            metrics::record_module(code == 200, started.elapsed());
            let status = match code {
                200 => "200 OK",
                400 => "400 Bad Request",
                403 => "403 Forbidden",
                503 => "503 Service Unavailable",
                _ => "404 Not Found",
            };
            send(&mut s, status, typ, &body)
        }
        line if line.starts_with("GET /api/ip-intel?") && case_request_allowed(&req, port) => {
            let target = line.split_ascii_whitespace().nth(1).unwrap_or("");
            let query = target.strip_prefix("/api/ip-intel?").unwrap_or("");
            let mut fields = query.split('&');
            let first = fields.next().unwrap_or("");
            let value = first.strip_prefix("ip=");
            if fields.next().is_some() || value.is_none() || first.len() > 60 {
                send(
                    &mut s,
                    "400 Bad Request",
                    "application/json",
                    r#"{"error":"Invalid IP query"}"#,
                )
            } else {
                let started = Instant::now();
                // The mobile UI encodes colons. Decode only those, once.
                let raw = value.unwrap_or("");
                let address = raw.replace("%3A", ":").replace("%3a", ":");
                let result = ip_intelligence::inspect(&address);
                metrics::record_module(result.is_ok(), started.elapsed());
                match result {
                    Ok(body) => send(&mut s, "200 OK", "application/json", &body),
                    Err(_) => send(
                        &mut s,
                        "400 Bad Request",
                        "application/json",
                        r#"{"error":"Invalid IP address"}"#,
                    ),
                }
            }
        }
        "GET /api/tools HTTP/1.1" | "GET /api/tools HTTP/1.0" => {
            send(&mut s, "200 OK", "application/json", &local_tools(port))
        }
        _ => send(&mut s, "404 Not Found", "text/plain", "Not found"),
    }
}
fn serve(port: u16) -> std::io::Result<()> {
    let l = TcpListener::bind(("127.0.0.1", port))?;
    println!("http://127.0.0.1:{port}");
    for c in l.incoming() {
        match c {
            Ok(s) => {
                if let Err(e) = handle(s, port) {
                    eprintln!("{e}")
                }
            }
            Err(e) => eprintln!("{e}"),
        }
    }
    Ok(())
}
fn resolve(h: &str) -> Result<Vec<String>, String> {
    if h.is_empty()
        || h.len() > 253
        || !h
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return Err("invalid hostname".into());
    }
    let mut v: Vec<_> = (h, 0)
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .map(|a| a.ip().to_string())
        .collect();
    v.sort();
    v.dedup();
    Ok(v)
}
const LAB_PROFILES: [(&str, &str); 3] = [("fixture", "none"), ("lab", "127.0.0.1"), ("lab", "::1")];

fn lab_policy_json() -> String {
    serde_json::json!({
        "schema": "huntsman-lab-policy-v1",
        "profiles": LAB_PROFILES.iter().map(|(mode, target)| {
            serde_json::json!({"mode": mode, "target": target})
        }).collect::<Vec<_>>(),
        "required_budget": "0",
        "network_action": false,
        "enforces_network_isolation": false,
        "grants_authorisation": false
    })
    .to_string()
}

/// Offline policy preflight only. Does not grant authorisation or enforce network isolation.
fn lab_preflight(args: &[String]) -> Result<(), String> {
    let [mode, target, budget] = args else {
        return Err(
            "usage: huntsman-dingo lab-preflight {fixture|lab} {none|127.0.0.1|::1} 0".into(),
        );
    };
    if budget != "0" {
        return Err("BLOCKED: budget must be zero.".into());
    }
    if LAB_PROFILES.contains(&(mode.as_str(), target.as_str())) {
        Ok(())
    } else {
        Err("BLOCKED: profile or literal target not allowed.".into())
    }
}

fn run(a: &[String]) -> Result<(), String> {
    match a {
        [c] if c == "profile-audit" => {
let mut input=Vec::new();
std::io::stdin().lock().take(profile_evidence::LIMIT as u64+1).read_to_end(&mut input).map_err(|e|e.to_string())?;
println!("{}",profile_evidence::audit(&input)?);
Ok(())
}
[c] if c == "lab-policy" => {
            println!("{}", lab_policy_json());
            Ok(())
        }
        [c, args @ ..] if c == "lab-preflight" => {
            lab_preflight(args)?;
            println!("PASS: offline profile check only; no network action taken.");
            Ok(())
        }
        [c] if c == "organisation-audit" => organisation::run(None),
        [c, id] if c == "organisation-audit" => organisation::run(Some(id)),
        [c, id] if c == "organisation-history" => {
            let case = id.parse::<i64>().map_err(|_| "invalid case")?;
            let body = organisation::recent(Some(case)).map_err(|e| e.to_string())?;
            println!("{body}");
            Ok(())
        }
        [c, id, rev] if c == "organisation-export" => organisation::export(id, rev),
        [c, args @ ..] if c == "sitemap-audit" => sitemap::command(args),
        [c, args @ ..] if c == "snapshot-audit" => snapshot::command(args),
        [c] if c == "status" => {
            println!("{STATUS}");
            Ok(())
        }
        [c, pid, binary] if c == "service-identity" => service_identity::command(pid, binary),
        [c, path] if c == "service-lock-status" => {
            service_identity::lock_status(path);
            Ok(())
        }
        [c] if c == "serve" => serve(DEFAULT_PORT).map_err(|e| e.to_string()),
        [c, p] if c == "serve" => {
            let p: u16 = p.parse().map_err(|_| "invalid port")?;
            if p == 0 {
                return Err("invalid port".into());
            }
            serve(p).map_err(|e| e.to_string())
        }
        [c, id] if matches!(c.as_str(), "incident-import-hibp" | "incident-import-owned" | "incident-import-catalogue" | "incident-import-stix" | "incident-import-page" | "incident-import-ecs" | "incident-import-cef" | "incident-import-ocsf") => incident::import(id, c),
        [c, title] if c == "investigation-create" => {
            let id = investigations::create(title).map_err(|e| e.to_string())?;
            println!("{id}");
            Ok(())
        }
        [c, ip] if c == "ip-inspect" => {
            println!("{}", ip_intelligence::inspect(ip)?);
            Ok(())
        }
        [c, h] if c == "resolve" => {
            for ip in resolve(h)? {
                println!("{ip}")
            }
            Ok(())
        }
        _ => Err("usage: huntsman-dingo profile-audit < batch.json | status | lab-policy | lab-preflight <profile> <target> 0 | organisation-audit [case-id] | organisation-history <case-id> | organisation-export <case-id> <revision> | sitemap-audit <file.xml> [later.xml] --as-of <day> [--prior-sha256 <digest>] | snapshot-audit <prior.csv> <later.csv> --cutoff <day> [--id-column <name>] [--financial] [--summary] [--prior-sha256 <digest>] | serve [port] | service-identity <pid> <binary> | service-lock-status <lock-dir> | resolve <hostname> | ip-inspect <ip-address> | investigation-create <title> | incident-import-hibp <case-id> | incident-import-owned <case-id> | incident-import-catalogue <case-id> | incident-import-stix <case-id> | incident-import-page <case-id> | incident-import-ecs <case-id> | incident-import-cef <case-id> | incident-import-ocsf <case-id>".into()),
    }
}
fn main() -> ExitCode {
    match run(&env::args().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lab_policy_reports_actual_profiles_and_limitations() {
        let policy: serde_json::Value =
            serde_json::from_str(&lab_policy_json()).expect("valid policy JSON");
        assert_eq!(policy["schema"], "huntsman-lab-policy-v1");
        assert_eq!(policy["required_budget"], "0");
        assert_eq!(policy["network_action"], false);
        assert_eq!(policy["enforces_network_isolation"], false);
        assert_eq!(policy["grants_authorisation"], false);
        let profiles = policy["profiles"].as_array().expect("profile list");
        assert_eq!(profiles.len(), LAB_PROFILES.len());
        for (profile, (mode, target)) in profiles.iter().zip(LAB_PROFILES) {
            assert_eq!(profile["mode"], mode);
            assert_eq!(profile["target"], target);
            assert!(lab_preflight(&[mode.into(), target.into(), "0".into()]).is_ok());
        }
    }

    #[test]
    fn lab_policy_http_requires_literal_loopback_host() -> Result<(), Box<dyn std::error::Error>> {
        for host_ok in [true, false] {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let address = listener.local_addr()?;
            let host = if host_ok {
                format!("127.0.0.1:{}", address.port())
            } else {
                "example.com".to_owned()
            };
            let client = std::thread::spawn(move || -> std::io::Result<Vec<u8>> {
                let mut stream = TcpStream::connect(address)?;
                stream.set_read_timeout(Some(Duration::from_secs(5)))?;
                stream.write_all(
                    format!("GET /api/lab-policy HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes(),
                )?;
                stream.shutdown(std::net::Shutdown::Write)?;
                let mut response = Vec::new();
                stream.read_to_end(&mut response)?;
                Ok(response)
            });
            let (stream, _) = listener.accept()?;
            handle(stream, address.port())?;
            let response =
                String::from_utf8(client.join().map_err(|_| "client thread panicked")??)?;
            if host_ok {
                assert!(response.starts_with("HTTP/1.1 200 OK"));
                assert!(response.ends_with(&lab_policy_json()));
            } else {
                assert!(response.starts_with("HTTP/1.1 404 Not Found"));
            }
        }
        Ok(())
    }

    #[test]
    fn lab_preflight_accepts_only_zero_budget_local_profiles() {
        for (input, expected) in [
            (vec!["fixture", "none", "0"], true),
            (vec!["lab", "127.0.0.1", "0"], true),
            (vec!["lab", "::1", "0"], true),
            (vec!["lab", "127.0.0.1"], false),
            (vec!["lab", "127.0.0.1", "1"], false),
            (vec!["lab", "example.com", "0"], false),
            (vec!["lab", "localhost", "0"], false),
            (vec!["lab", "127.0.0.1.example.com", "0"], false),
            (vec!["external", "127.0.0.1", "0"], false),
            (vec!["lab", "127.0.0.1", "0", "extra"], false),
            (vec!["fixture", "127.0.0.1", "0"], false),
            (vec!["lab", "none", "0"], false),
            (vec!["lab", "127.0.0.1", "00"], false),
            (vec!["lab", "127.0.0.1:8080", "0"], false),
            (vec!["lab", "::ffff:127.0.0.1", "0"], false),
        ] {
            let args: Vec<String> = input.iter().map(|value| (*value).to_owned()).collect();
            assert_eq!(lab_preflight(&args).is_ok(), expected, "{input:?}");
            let mut cli = vec!["lab-preflight".to_owned()];
            cli.extend(args);
            assert_eq!(run(&cli).is_ok(), expected, "{input:?}");
        }
    }
    #[test]
    fn diagnostics_are_bounded_and_structured() {
        let output = runtime_diagnostics();
        let parsed: serde_json::Value = serde_json::from_str(&output).expect("valid JSON");
        assert_eq!(parsed["schema"], "huntsman-runtime-v1");
        assert_eq!(parsed["rss_limit_kib"], 131072);
        assert_eq!(parsed["root_required"], false);
        assert!(parsed["uptime_seconds"].as_u64().is_some());
        assert!(parsed["rss_kib"].is_null() || parsed["rss_kib"].as_u64().is_some());
        assert!(!output.contains("/data/data/"));
        assert!(output.len() < 512);
    }
    #[test]
    fn status() {
        assert!(STATUS.contains("local-only"))
    }
    #[test]
    fn hostname() {
        assert!(resolve("bad/name").is_err())
    }
    #[test]
    fn args() {
        assert!(run(&["serve".into(), "0".into()]).is_err())
    }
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
        assert!(!UI.contains("window.setInterval"));
        assert!(UI.contains("refreshTimer = setTimeout("));
        assert!(UI.contains("clearTimeout(refreshTimer)"));
        assert!(UI.contains("visibilitychange"));
        assert!(UI.contains("Manual only"));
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
        assert!(tools.contains("Staywatch"));
        assert!(tools.contains("127.0.0.1:8765"));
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
        let request = "GET /api/investigations HTTP/1.1\r\nHost: 127.0.0.1:18865\r\n\r\n";
        assert!(case_request_allowed(request, 18865));
        assert!(!case_request_allowed(request, 8080));
        assert!(!case_request_allowed(request.trim_end(), 18865));
    }

    #[test]
    fn ip_http_contract_and_host_isolation() -> Result<(), Box<dyn std::error::Error>> {
        fn exchange(query: &str, host_ok: bool) -> Result<String, Box<dyn std::error::Error>> {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let address = listener.local_addr()?;
            let host = if host_ok {
                format!("127.0.0.1:{}", address.port())
            } else {
                "example.com".to_string()
            };
            let request = format!("GET /api/ip-intel?{query} HTTP/1.1\r\nHost: {host}\r\n\r\n");
            let client = std::thread::spawn(move || -> std::io::Result<Vec<u8>> {
                let mut stream = TcpStream::connect(address)?;
                stream.write_all(request.as_bytes())?;
                stream.shutdown(std::net::Shutdown::Write)?;
                let mut response = Vec::new();
                stream.read_to_end(&mut response)?;
                Ok(response)
            });
            let (stream, _) = listener.accept()?;
            handle(stream, address.port())?;
            let response = client.join().map_err(|_| "client thread panicked")??;
            Ok(String::from_utf8(response)?)
        }

        for (query, expected) in [
            ("ip=192.0.2.1", "200 OK"),
            ("ip=::1", "200 OK"),
            ("ip=%3A%3a1", "200 OK"),
            ("ip=%3A%3Affff%3A192.0.2.1", "200 OK"),
            (
                "ip=ffff%3Affff%3Affff%3Affff%3Affff%3Affff%3A255.255.255.255",
                "200 OK",
            ),
            ("ip=%253A%253A1", "400 Bad Request"),
            ("ip=%3A%3A1%26extra=1", "400 Bad Request"),
            ("ip=%3A%3", "400 Bad Request"),
            ("ip=example.com", "400 Bad Request"),
            ("ip=127.0.0.1&extra=1", "400 Bad Request"),
            ("ip=", "400 Bad Request"),
        ] {
            let response = exchange(query, true)?;
            assert!(
                response.starts_with(&format!("HTTP/1.1 {expected}")),
                "{query}"
            );
        }
        assert!(exchange("ip=127.0.0.1", false)?.starts_with("HTTP/1.1 404 Not Found"));
        Ok(())
    }

    #[test]
    fn fragmented_probe_shares_one_deadline() -> std::io::Result<()> {
        for slow in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let tool = LocalTool {
                name: "fixture",
                port: listener.local_addr()?.port(),
                path: "/",
            };
            let server = std::thread::spawn(move || -> std::io::Result<()> {
                let (mut socket, _) = listener.accept()?;
                socket.set_read_timeout(Some(Duration::from_secs(2)))?;
                let mut request = [0; 256];
                let _ = socket.read(&mut request)?;
                for part in [b"HTTP/1.1 ".as_slice(), b"204 OK\r", b"\n"] {
                    if socket.write_all(part).is_err() {
                        break;
                    }
                    if slow && part != b"\n" {
                        std::thread::sleep(Duration::from_millis(220));
                    }
                }
                Ok(())
            });
            let result = probe_status(&tool);
            server.join().unwrap()?;
            assert_eq!(result, if slow { None } else { Some(204) });
        }
        Ok(())
    }

    #[test]
    fn health_check_rejects_incomplete_and_malformed_status_lines() {
        for response in [
            b"HTTP/1.1 200".as_slice(),
            b"HTTP/1.1 200 OK",
            b"HTTP/1.1 200 OK\n",
            b"HTTP/1.1 +200 OK\r\n",
            b"HTTP/1.1 0200 OK\r\n",
            b"HTTP/1.1 20 OK\r\n",
            b"HTTP/1.1 600 Unknown\r\n",
            b"HTTP/1.1\t200 OK\r\n",
        ] {
            assert_eq!(http_status(response), None, "{response:?}");
        }
        assert_eq!(http_status(b"HTTP/1.1 204 No Content\r\n"), Some(204));
        assert_eq!(http_status(b"HTTP/1.0 503 Unavailable\r\n"), Some(503));
    }

    #[test]
    fn metrics_http_host_isolation_and_opt_in_contract() -> Result<(), Box<dyn std::error::Error>> {
        fn exchange(host_ok: bool) -> Result<String, Box<dyn std::error::Error>> {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let address = listener.local_addr()?;
            let host = if host_ok {
                format!("127.0.0.1:{}", address.port())
            } else {
                "example.com".to_string()
            };
            let request = format!("GET /metrics HTTP/1.1\r\nHost: {host}\r\n\r\n");
            let client = std::thread::spawn(move || -> std::io::Result<Vec<u8>> {
                let mut stream = TcpStream::connect(address)?;
                stream.write_all(request.as_bytes())?;
                stream.shutdown(std::net::Shutdown::Write)?;
                let mut response = Vec::new();
                stream.read_to_end(&mut response)?;
                Ok(response)
            });
            let (stream, _) = listener.accept()?;
            handle(stream, address.port())?;
            Ok(String::from_utf8(
                client.join().map_err(|_| "client thread panicked")??,
            )?)
        }

        let before = metrics::render();
        let rejected = exchange(false)?;
        assert!(rejected.starts_with("HTTP/1.1 404 Not Found"));
        let after = metrics::render();
        if metrics::enabled() {
            fn counter(output: &str, name: &str) -> Option<u64> {
                output
                    .lines()
                    .find_map(|line| line.strip_prefix(name))
                    .and_then(|value| value.parse::<u64>().ok())
            }
            let metric = "huntsman_http_client_errors_total ";
            let previous = counter(&before, metric).ok_or("missing 4xx counter")?;
            let current = counter(&after, metric).ok_or("missing 4xx counter")?;
            assert!(current > previous);
        }
        let accepted = exchange(true)?;
        if metrics::enabled() {
            assert!(accepted.starts_with("HTTP/1.1 200 OK"));
            assert!(accepted.contains("text/plain; version=0.0.4"));
            assert!(accepted.contains("# TYPE huntsman_http_request_duration_seconds histogram"));
        } else {
            assert!(accepted.starts_with("HTTP/1.1 404 Not Found"));
        }
        Ok(())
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
