#![forbid(unsafe_code)]

use huntsman_dingo::core::runtime::{
    CORE_MODULES, MIN_FREE_DISK_KB, STAYWATCH_PORT, check_self_elf, escape_json,
    inspect_keys_metadata, json_opt_u64, probe_default_loopback_ports, read_free_disk_kb,
    read_self_memory_kb, rss_within_ceiling, unix_timestamp_utc,
};
use std::env;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

const DEFAULT_PORT: u16 = 18868;
const MIN_UNPRIV_PORT: u16 = 1024;
const MAX_REQUEST_BYTES: usize = 4096;
const IO_TIMEOUT_MS: u64 = 2000;
const PROBE_TIMEOUT_MS: u64 = 150;

const INDEX_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
<title>Huntsman Dingo Termux Console</title>
<style>
  :root {
    --bg: #0b0f14;
    --card: #121821;
    --border: #243041;
    --text: #e6edf3;
    --muted: #8b9bb0;
    --ok: #2ecc71;
    --err: #e74c3c;
    --accent: #4aa3ff;
  }
  * { box-sizing: border-box; }
  body {
    margin: 0;
    padding: 14px 14px 28px;
    background: var(--bg);
    color: var(--text);
    font-family: system-ui, -apple-system, sans-serif;
    font-size: 14px;
    line-height: 1.45;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 10px;
    margin-bottom: 12px;
  }
  h1 { margin: 0; font-size: 17px; font-weight: 600; }
  .badge {
    display: inline-block;
    padding: 3px 8px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 600;
    background: #1d2633;
    color: var(--muted);
    border: 1px solid var(--border);
  }
  .badge.ok { color: var(--ok); border-color: var(--ok); }
  .badge.err { color: var(--err); border-color: var(--err); }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
    gap: 10px;
    margin-bottom: 12px;
  }
  .card {
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 12px;
    margin-bottom: 10px;
  }
  .label {
    color: var(--muted);
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.5px;
  }
  .value { font-size: 16px; font-weight: 600; margin-top: 3px; word-break: break-word; }
  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 6px 0;
    border-bottom: 1px solid #1b2430;
  }
  .row:last-child { border-bottom: none; }
  button {
    width: 100%;
    padding: 10px 14px;
    border-radius: 8px;
    border: 1px solid var(--accent);
    background: #132840;
    color: var(--text);
    font-size: 14px;
    font-weight: 600;
    cursor: pointer;
  }
  .muted { color: var(--muted); font-size: 12px; }
</style>
</head>
<body>
  <header>
    <h1>Huntsman Dingo</h1>
    <span id="overall" class="badge">Checking</span>
  </header>
  <div class="grid">
    <div class="card"><div class="label">Runtime</div><div id="runtime" class="value">-</div></div>
    <div class="card"><div class="label">Memory (RSS / HWM)</div><div id="memory" class="value">-</div></div>
    <div class="card"><div class="label">Free Storage</div><div id="disk" class="value">-</div></div>
    <div class="card"><div class="label">Keys Metadata</div><div id="keys" class="value">-</div></div>
  </div>
  <div class="card">
    <div class="label" style="margin-bottom:6px">Loopback Services</div>
    <div id="ports"></div>
  </div>
  <div class="card">
    <div class="label" style="margin-bottom:6px">Compiled Core Modules</div>
    <div id="modules"></div>
  </div>
  <button id="refresh" type="button">Refresh Status</button>
  <p id="updated" class="muted" style="text-align:center;margin-top:8px">Waiting for data</p>
<script>
(function () {
  var overallEl = document.getElementById("overall");
  var runtimeEl = document.getElementById("runtime");
  var memoryEl = document.getElementById("memory");
  var diskEl = document.getElementById("disk");
  var keysEl = document.getElementById("keys");
  var portsEl = document.getElementById("ports");
  var modulesEl = document.getElementById("modules");
  var updatedEl = document.getElementById("updated");
  var refreshBtn = document.getElementById("refresh");

  function clearNode(node) {
    while (node.firstChild) { node.removeChild(node.firstChild); }
  }
  function addRow(parent, left, right, okState) {
    var row = document.createElement("div");
    row.className = "row";
    var l = document.createElement("span");
    l.textContent = left;
    var r = document.createElement("span");
    r.className = "badge" + (okState === true ? " ok" : (okState === false ? " err" : ""));
    r.textContent = right;
    row.appendChild(l);
    row.appendChild(r);
    parent.appendChild(row);
  }
  function fmtMb(kb) { return kb === null || kb === undefined ? "n/a" : (kb / 1024).toFixed(1) + " MiB"; }
  function fmtGb(kb) { return kb === null || kb === undefined ? "n/a" : (kb / 1048576).toFixed(1) + " GiB"; }

  function loadStatus() {
    fetch("/api/status", { cache: "no-store" })
      .then(function (res) { return res.json(); })
      .then(function (d) {
        overallEl.textContent = d.overall_ok ? "Healthy" : "Attention";
        overallEl.className = "badge " + (d.overall_ok ? "ok" : "err");
        runtimeEl.textContent = d.arch + " / " + d.os;
        memoryEl.textContent = fmtMb(d.vm_rss_kb) + " / " + fmtMb(d.vm_hwm_kb);
        diskEl.textContent = fmtGb(d.disk_free_kb);
        keysEl.textContent = d.keys_status + " (" + d.keys_mode + ")";
        clearNode(portsEl);
        for (var i = 0; i < d.ports.length; i++) {
          var p = d.ports[i];
          addRow(portsEl, "127.0.0.1:" + p.port, p.open ? "OPEN" : "CLOSED", p.open);
        }
        updatedEl.textContent = "Updated " + new Date(d.timestamp_utc * 1000).toLocaleTimeString();
      })
      .catch(function () {
        overallEl.textContent = "Offline";
        overallEl.className = "badge err";
        updatedEl.textContent = "Failed to fetch /api/status";
      });
  }

  function loadModules() {
    fetch("/api/modules", { cache: "no-store" })
      .then(function (res) { return res.json(); })
      .then(function (d) {
        clearNode(modulesEl);
        for (var i = 0; i < d.modules.length; i++) {
          addRow(modulesEl, d.modules[i], "compiled", null);
        }
      })
      .catch(function () {});
  }

  refreshBtn.addEventListener("click", loadStatus);
  loadModules();
  loadStatus();
  setInterval(function () {
    if (document.visibilityState === "visible") { loadStatus(); }
  }, 5000);
})();
</script>
</body>
</html>
"##;

fn validate_port(port: u16) -> Result<u16, &'static str> {
    if port < MIN_UNPRIV_PORT {
        return Err("port must be unprivileged (>= 1024)");
    }
    if port == STAYWATCH_PORT {
        return Err("staywatch port 8765 is permanently disabled");
    }
    Ok(port)
}

fn parse_port_arg<I>(args: I) -> Result<u16, String>
where
    I: IntoIterator<Item = String>,
{
    let mut port = DEFAULT_PORT;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--port" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "--port requires a numeric value".to_string())?;
                port = raw
                    .parse::<u16>()
                    .map_err(|_| "invalid port number".to_string())?;
            }
            "--help" | "-h" => {
                println!("usage: dingo_ui [--port <1024..65535>]");
                return Err("help".to_string());
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    validate_port(port).map_err(str::to_string)?;
    Ok(port)
}

fn strip_query(path: &str) -> &str {
    path.split_once('?').map_or(path, |(p, _)| p)
}

fn build_status_json() -> String {
    let now = unix_timestamp_utc();
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let (vm_rss_kb, vm_hwm_kb) = read_self_memory_kb();
    let rss_ok = vm_rss_kb.is_some_and(rss_within_ceiling);
    let disk_free_kb = read_free_disk_kb(&home);
    let disk_ok = disk_free_kb.is_some_and(|v| v >= MIN_FREE_DISK_KB);
    let elf_ok = check_self_elf();
    let keys = inspect_keys_metadata(&home.join(".huntsman").join("keys.json"));
    let ports_json: Vec<String> = probe_default_loopback_ports(PROBE_TIMEOUT_MS)
        .iter()
        .map(|p| format!("{{\"port\":{},\"open\":{}}}", p.port, p.open))
        .collect();
    let overall_ok = elf_ok && rss_ok && disk_ok && keys.ok;

    format!(
        "{{\"timestamp_utc\":{now},\"arch\":\"{}\",\"os\":\"{}\",\"elf_ok\":{elf_ok},\"vm_rss_kb\":{},\"vm_hwm_kb\":{},\"rss_ok\":{rss_ok},\"disk_free_kb\":{},\"disk_ok\":{disk_ok},\"keys_status\":\"{}\",\"keys_mode\":\"{}\",\"keys_ok\":{},\"ports\":[{}],\"overall_ok\":{overall_ok}}}",
        escape_json(env::consts::ARCH),
        escape_json(env::consts::OS),
        json_opt_u64(vm_rss_kb),
        json_opt_u64(vm_hwm_kb),
        json_opt_u64(disk_free_kb),
        escape_json(&keys.status),
        escape_json(&keys.mode_octal),
        keys.ok,
        ports_json.join(","),
    )
}

fn build_modules_json() -> String {
    let items: Vec<String> = CORE_MODULES.iter().map(|m| format!("\"{m}\"")).collect();
    format!("{{\"modules\":[{}]}}", items.join(","))
}

fn read_request_header(
    mut read: impl FnMut(&mut [u8]) -> io::Result<usize>,
) -> io::Result<Vec<u8>> {
    let mut buf = [0u8; MAX_REQUEST_BYTES];
    let mut used = 0;
    while used < buf.len() {
        let n = read(&mut buf[used..])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "incomplete HTTP request header",
            ));
        }
        used += n;
        if let Some(end) = buf[..used].windows(4).position(|w| w == b"\r\n\r\n") {
            return Ok(buf[..end + 4].to_vec());
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "HTTP request header exceeds limit",
    ))
}

fn parse_request_line(raw: &str) -> Option<(&str, &str)> {
    let (first, _) = raw.split_once("\r\n")?;
    let mut parts = first.split(' ');
    let (method, path, version) = (parts.next()?, parts.next()?, parts.next()?);
    if method.is_empty()
        || !path.starts_with('/')
        || !path.bytes().all(|b| b.is_ascii_graphic())
        || !matches!(version, "HTTP/1.0" | "HTTP/1.1")
        || parts.next().is_some()
    {
        return None;
    }
    Some((method, path))
}

// Accept only local authorities and body-free requests. HTTP/1.1 requires
// one Host header; HTTP/1.0 may omit it. The read-only console does not
// consume request bodies, so only one explicitly zero length is permitted.
fn valid_request_headers(raw: &str, port: u16) -> bool {
    let Some((request_line, headers)) = raw.split_once("\r\n") else {
        return false;
    };
    let mut host = None;
    let mut has_content_length = false;
    for line in headers.split("\r\n").take_while(|line| !line.is_empty()) {
        let Some((name, value)) = line.split_once(':') else {
            return false;
        };
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
            || value.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f)
        {
            return false;
        }
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return false;
        }
        if name.eq_ignore_ascii_case("content-length") {
            let length = value.trim_matches([' ', '\t']);
            if has_content_length || length.is_empty() || !length.bytes().all(|b| b == b'0') {
                return false;
            }
            has_content_length = true;
        }
        if name.eq_ignore_ascii_case("host")
            && host.replace(value.trim_matches([' ', '\t'])).is_some()
        {
            return false;
        }
    }
    match host {
        Some(value) => {
            value == "127.0.0.1"
                || value.eq_ignore_ascii_case("localhost")
                || value == format!("127.0.0.1:{port}")
                || value.eq_ignore_ascii_case(&format!("localhost:{port}"))
        }
        None => request_line.ends_with(" HTTP/1.0"),
    }
}

fn route_request(method: &str, raw_path: &str) -> (u16, &'static str, &'static str, String, bool) {
    let is_head = method == "HEAD";
    if method != "GET" && !is_head {
        return (
            405,
            "Method Not Allowed",
            "application/json",
            "{\"error\":\"method_not_allowed\"}".to_string(),
            false,
        );
    }
    let path = strip_query(raw_path);
    let (code, reason, ctype, body) = match path {
        "/" | "/index.html" => (
            200,
            "OK",
            "text/html; charset=utf-8",
            INDEX_HTML.to_string(),
        ),
        "/health" => (200, "OK", "application/json", "{\"ok\":true}".to_string()),
        "/api/status" => (200, "OK", "application/json", build_status_json()),
        "/api/modules" => (200, "OK", "application/json", build_modules_json()),
        _ => (
            404,
            "Not Found",
            "application/json",
            "{\"error\":\"not_found\"}".to_string(),
        ),
    };
    (code, reason, ctype, body, is_head)
}

fn write_response(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    content_type: &str,
    body: &str,
    is_head: bool,
) {
    let header = format!(
        "HTTP/1.1 {code} {reason}\r\n\
Content-Type: {content_type}\r\n\
Content-Length: {}\r\n\
Cache-Control: no-store\r\n\
X-Content-Type-Options: nosniff\r\n\
X-Frame-Options: DENY\r\n\
Referrer-Policy: no-referrer\r\n\
Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self'\r\n\
Connection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    if !is_head {
        let _ = stream.write_all(body.as_bytes());
    }
    let _ = stream.flush();
}

fn handle_client(mut stream: TcpStream) {
    let timeout = Duration::from_millis(IO_TIMEOUT_MS);
    if stream.set_write_timeout(Some(timeout)).is_err() {
        return;
    }
    let start = Instant::now();
    let header = read_request_header(|buf| {
        let remaining = timeout
            .checked_sub(start.elapsed())
            .filter(|duration| !duration.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "request deadline"))?;
        stream.set_read_timeout(Some(remaining))?;
        stream.read(buf)
    });
    let header = match header {
        Ok(header) => header,
        Err(error) => {
            let (code, reason, body) = match error.kind() {
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => {
                    (408, "Request Timeout", "{\"error\":\"request_timeout\"}")
                }
                _ => (400, "Bad Request", "{\"error\":\"bad_request\"}"),
            };
            write_response(&mut stream, code, reason, "application/json", body, false);
            return;
        }
    };
    let req = String::from_utf8_lossy(&header);
    match parse_request_line(&req) {
        Some((method, path))
            if stream
                .local_addr()
                .is_ok_and(|addr| valid_request_headers(&req, addr.port())) =>
        {
            let (code, reason, ctype, body, is_head) = route_request(method, path);
            write_response(&mut stream, code, reason, ctype, &body, is_head);
        }
        _ => write_response(
            &mut stream,
            400,
            "Bad Request",
            "application/json",
            "{\"error\":\"bad_request\"}",
            false,
        ),
    }
}

fn main() -> ExitCode {
    let port = match parse_port_arg(env::args().skip(1)) {
        Ok(p) => p,
        Err(msg) if msg == "help" => return ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("dingo_ui error: {msg}");
            return ExitCode::from(2);
        }
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = match TcpListener::bind(addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("dingo_ui bind failed on {addr}: {e}");
            return ExitCode::from(1);
        }
    };
    println!("dingo_ui listening on http://{addr}");
    for stream in listener.incoming().flatten() {
        handle_client(stream);
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_unprivileged_port_and_blocks_legacy_port() {
        assert!(validate_port(80).is_err());
        assert!(validate_port(8765).is_err());
        assert_eq!(validate_port(18868), Ok(18868));
    }

    #[test]
    fn strips_query_strings_and_supports_head() {
        let (code, _, _, body, is_head) = route_request("GET", "/health?t=123");
        assert_eq!(code, 200);
        assert!(!is_head);
        assert_eq!(body, "{\"ok\":true}");

        let (code, _, _, _, is_head) = route_request("HEAD", "/health");
        assert_eq!(code, 200);
        assert!(is_head);

        let (code, _, _, _, _) = route_request("POST", "/api/status");
        assert_eq!(code, 405);
    }

    #[test]
    fn modules_and_html_stay_honest_and_legacy_free() {
        let mods = build_modules_json();
        assert!(mods.contains("\"runtime\""));
        assert!(!INDEX_HTML.contains("innerHTML"));
        assert!(!INDEX_HTML.contains("forbid(unsafe)"));
        assert!(!INDEX_HTML.contains("8765"));
        assert!(INDEX_HTML.contains("textContent"));
        assert!(INDEX_HTML.contains("visibilityState"));
    }

    #[test]
    fn reads_fragmented_header_before_routing() -> io::Result<()> {
        let first = io::Cursor::new(b"GET /hea");
        let second = io::Cursor::new(b"lth HTTP/1.1\r\nHost: localhost\r\n\r\nextra");
        let mut chunks = first.chain(second);
        let header = read_request_header(|buf| chunks.read(buf))?;
        let text = String::from_utf8(header).map_err(io::Error::other)?;
        assert_eq!(parse_request_line(&text), Some(("GET", "/health")));
        assert!(text.ends_with("\r\n\r\n"));
        Ok(())
    }

    #[test]
    fn rejects_incomplete_oversize_and_malformed_headers() {
        let mut incomplete = io::Cursor::new(b"GET /health HTTP/1.1\r\n");
        assert!(read_request_header(|buf| incomplete.read(buf)).is_err());
        let mut oversized = io::Cursor::new(vec![b'x'; MAX_REQUEST_BYTES]);
        assert!(read_request_header(|buf| oversized.read(buf)).is_err());
        for line in [
            "GET /health\r\n",
            "GET /health HTTP/2.0\r\n",
            "GET /health HTTP/1.1 extra\r\n",
            "GET health HTTP/1.1\r\n",
        ] {
            assert!(parse_request_line(line).is_none());
        }
        assert_eq!(
            parse_request_line("HEAD /health HTTP/1.0\r\n"),
            Some(("HEAD", "/health"))
        );
    }

    #[test]
    fn console_accepts_only_unambiguous_loopback_authority() -> io::Result<()> {
        for (version, headers, expected) in [
            ("HTTP/1.1", "Host: {addr}\r\n", 200),
            ("HTTP/1.1", "Host: LOCALHOST:{port}\r\n", 200),
            ("HTTP/1.1", "Host: localhost\r\n", 200),
            ("HTTP/1.0", "", 200),
            ("HTTP/1.1", "Host: example.invalid\r\n", 400),
            ("HTTP/1.1", "", 400),
            ("HTTP/1.1", "Host: {addr}\r\nHost: {addr}\r\n", 400),
            ("HTTP/1.1", "Host: 127.0.0.1:0\r\n", 400),
            ("HTTP/1.0", "Host: example.invalid\r\n", 400),
            ("HTTP/1.1", "Host : {addr}\r\n", 400),
        ] {
            let listener = TcpListener::bind(("127.0.0.1", 0))?;
            let addr = listener.local_addr()?;
            let mut client = TcpStream::connect(addr)?;
            client.set_read_timeout(Some(Duration::from_secs(3)))?;
            let headers = headers
                .replace("{addr}", &addr.to_string())
                .replace("{port}", &addr.port().to_string());
            write!(client, "GET /health {version}\r\n{headers}\r\n")?;
            handle_client(listener.accept()?.0);
            let mut response = String::new();
            client.read_to_string(&mut response)?;
            assert!(
                response.starts_with(&format!("HTTP/1.1 {expected} ")),
                "{version} {headers:?}: {response}"
            );
        }
        Ok(())
    }

    #[test]
    fn console_rejects_unsupported_request_body_framing() -> io::Result<()> {
        for (headers, expected) in [
            ("", 200),
            ("Content-Length: 0\r\n", 200),
            ("content-length: 00\r\n", 200),
            ("Content-Length: 1\r\n", 400),
            ("Content-Length: +0\r\n", 400),
            ("Content-Length: invalid\r\n", 400),
            ("Content-Length: \r\n", 400),
            ("Content-Length: 0\r\nContent-Length: 0\r\n", 400),
            ("Transfer-Encoding: chunked\r\n", 400),
            ("Transfer-Encoding: chunked\r\nContent-Length: 0\r\n", 400),
        ] {
            let listener = TcpListener::bind(("127.0.0.1", 0))?;
            let addr = listener.local_addr()?;
            let mut client = TcpStream::connect(addr)?;
            client.set_read_timeout(Some(Duration::from_secs(3)))?;
            write!(
                client,
                "GET /health HTTP/1.1\r\nHost: {addr}\r\n{headers}\r\n"
            )?;
            handle_client(listener.accept()?.0);
            let mut response = String::new();
            client.read_to_string(&mut response)?;
            assert!(
                response.starts_with(&format!("HTTP/1.1 {expected} ")),
                "{headers:?}: {response}"
            );
        }
        Ok(())
    }

    #[test]
    fn parses_cli_port_argument() {
        assert_eq!(
            parse_port_arg(vec!["--port".to_string(), "18870".to_string()]),
            Ok(18870)
        );
        assert!(parse_port_arg(vec!["--port".to_string(), "8765".to_string()]).is_err());
        assert!(parse_port_arg(vec!["--port".to_string()]).is_err());
    }
}
