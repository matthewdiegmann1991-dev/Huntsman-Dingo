#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used))]
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tiny_http::{Header, Method, Response, Server, StatusCode};

const MAX_HTTP_WORKERS: usize = 32;
const MAX_CONCURRENT_SOCKETS: usize = 128;
const MAX_BODY_BYTES: usize = 32 * 1024;
const RSS_CEILING_MB: f64 = 128.0;
const CACHE_TTL_SEC: u64 = 180;
const CB_FAILURE_THRESHOLD: u32 = 3;
const CB_COOLDOWN_SEC: u64 = 30;
const MAX_AUDIT_FILE_BYTES: u64 = 2 * 1024 * 1024;

struct AtomicSlotGuard {
    counter: Arc<AtomicUsize>,
}

impl AtomicSlotGuard {
    fn try_acquire(counter: &Arc<AtomicUsize>, limit: usize) -> Option<Self> {
        let mut cur = counter.load(Ordering::Acquire);
        loop {
            if cur >= limit {
                return None;
            }
            match counter.compare_exchange_weak(
                cur,
                current_plus_one(cur),
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(Self {
                        counter: Arc::clone(counter),
                    })
                }
                Err(actual) => cur = actual,
            }
        }
    }
}

#[inline]
fn current_plus_one(v: usize) -> usize {
    v.saturating_add(1)
}

impl Drop for AtomicSlotGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::Release);
    }
}

#[derive(Clone)]
struct CacheEntry {
    expires_at: Instant,
    payload: String,
}

#[derive(Clone, Default)]
struct CircuitState {
    failures: u32,
    open_until: Option<Instant>,
}

#[derive(Clone)]
struct AppState {
    bind_addr: String,
    started: Instant,
    active_workers: Arc<AtomicUsize>,
    active_sockets: Arc<AtomicUsize>,
    total_requests: Arc<AtomicU64>,
    cache: Arc<Mutex<HashMap<String, CacheEntry>>>,
    circuits: Arc<Mutex<HashMap<String, CircuitState>>>,
    audit_path: PathBuf,
    agent: ureq::Agent,
}

#[derive(Serialize)]
struct StatusResponse {
    status: &'static str,
    version: &'static str,
    arch: &'static str,
    os: &'static str,
    bind: String,
    pid: u32,
    uptime_sec: u64,
    rss_mb: Option<f64>,
    rss_ceiling_mb: f64,
    active_workers: usize,
    worker_ceiling: usize,
    active_sockets: usize,
    socket_ceiling: usize,
    total_requests: u64,
    cache_entries: usize,
    open_circuits: usize,
}

#[derive(Deserialize)]
struct ReconRequest {
    target: String,
    mode: Option<String>,
}

#[derive(Serialize, Clone)]
struct EndpointProbe {
    ip: String,
    port_80_open: bool,
    port_443_open: bool,
}

#[derive(Serialize)]
struct ReconResult {
    timestamp_unix: u64,
    ok: bool,
    mode: String,
    target: String,
    host: String,
    cached: bool,
    latency_ms: u128,
    http_status: Option<u16>,
    security_headers: HashMap<String, String>,
    dns_a: Vec<String>,
    dns_aaaa: Vec<String>,
    dns_txt: Vec<String>,
    hop2_endpoints: Vec<EndpointProbe>,
    tcp_open: Option<bool>,
    error: Option<String>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn parse_rss_mb(status: &str) -> Option<f64> {
    let value = status.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        (name == "VmRSS").then_some(value)
    })?;
    let mut fields = value.split_whitespace();
    let kib = fields.next()?.parse::<u64>().ok()?;
    if fields.next()? != "kB" || fields.next().is_some() {
        return None;
    }
    Some(kib as f64 / 1024.0)
}

fn read_rss_mb() -> Option<f64> {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| parse_rss_mb(&status))
}

fn header_json() -> Option<Header> {
    Header::from_bytes(
        &b"Content-Type"[..],
        &b"application/json; charset=utf-8"[..],
    )
    .ok()
}

fn header_html() -> Option<Header> {
    Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..]).ok()
}

fn security_headers(html: bool) -> Vec<Header> {
    let mut headers = vec![
        Header::from_bytes(&b"Cache-Control"[..], &b"no-store"[..]).expect("static header"),
        Header::from_bytes(&b"X-Content-Type-Options"[..], &b"nosniff"[..]).expect("static header"),
    ];
    if html {
        headers.push(
            Header::from_bytes(
                &b"Content-Security-Policy"[..],
                &b"default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"[..],
            )
            .expect("static header"),
        );
    }
    headers
}

fn with_security_headers<R: Read>(mut response: Response<R>, html: bool) -> Response<R> {
    for header in security_headers(html) {
        response = response.with_header(header);
    }
    response
}

fn send_json(req: tiny_http::Request, code: u16, body: String) {
    let mut resp = Response::from_string(body).with_status_code(StatusCode(code));
    if let Some(h) = header_json() {
        resp = resp.with_header(h);
    }
    let _ = req.respond(with_security_headers(resp, false));
}

fn extract_host(raw: &str) -> String {
    let trimmed = raw.trim();
    let no_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    no_scheme
        .split('/')
        .next()
        .unwrap_or(no_scheme)
        .split(':')
        .next()
        .unwrap_or(no_scheme)
        .to_lowercase()
}

fn query_doh_type(agent: &ureq::Agent, domain: &str, rtype: &str) -> Vec<String> {
    let url = format!("https://dns.google/resolve?name={}&type={}", domain, rtype);
    let mut out = Vec::new();
    if let Ok(resp) = agent.get(&url).call() {
        if let Ok(val) = resp.into_json::<serde_json::Value>() {
            if let Some(ans) = val.get("Answer").and_then(|v| v.as_array()) {
                for item in ans {
                    if let Some(data) = item.get("data").and_then(|d| d.as_str()) {
                        out.push(data.trim_matches('"').to_string());
                    }
                }
            }
        }
    }
    out
}

fn tcp_check(ip: &str, port: u16) -> bool {
    let addr = format!("{}:{}", ip, port);
    if let Ok(mut iter) = addr.to_socket_addrs() {
        if let Some(sock) = iter.next() {
            return TcpStream::connect_timeout(&sock, Duration::from_secs(2)).is_ok();
        }
    }
    false
}

fn check_circuit_open(circuits: &Arc<Mutex<HashMap<String, CircuitState>>>, host: &str) -> bool {
    if let Ok(mut g) = circuits.lock() {
        if let Some(st) = g.get_mut(host) {
            if let Some(until) = st.open_until {
                if Instant::now() < until {
                    return true;
                }
                st.open_until = None;
                st.failures = 0;
            }
        }
    }
    false
}

fn record_circuit_outcome(
    circuits: &Arc<Mutex<HashMap<String, CircuitState>>>,
    host: &str,
    success: bool,
) {
    if let Ok(mut g) = circuits.lock() {
        let entry = g.entry(host.to_string()).or_default();
        if success {
            entry.failures = 0;
            entry.open_until = None;
        } else {
            entry.failures = entry.failures.saturating_add(1);
            if entry.failures >= CB_FAILURE_THRESHOLD {
                entry.open_until = Some(Instant::now() + Duration::from_secs(CB_COOLDOWN_SEC));
            }
        }
    }
}

fn prepare_audit_store(path: &PathBuf) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("audit path has no parent directory"))?;
    fs::create_dir_all(parent)?;
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?
        .set_permissions(fs::Permissions::from_mode(0o600))
}

fn append_audit_record(path: &PathBuf, line: &str) -> std::io::Result<()> {
    match fs::metadata(path) {
        Ok(meta) if meta.len() >= MAX_AUDIT_FILE_BYTES => {
            let mut backup = path.clone();
            backup.set_extension("ndjson.prev");
            fs::rename(path, backup)?;
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    f.set_permissions(fs::Permissions::from_mode(0o600))?;
    writeln!(f, "{}", line)
}

fn read_recent_audit(path: &PathBuf, limit: usize) -> std::io::Result<Vec<serde_json::Value>> {
    let content = fs::read_to_string(path)?;
    content
        .lines()
        .rev()
        .take(limit)
        .map(|line| {
            serde_json::from_str(line)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        })
        .collect()
}

const WEB_UI: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>HSE-NODE v0.3 // Autonomous AArch64 Engine</title>
<style>
  :root { --bg:#080c10; --card:#10161f; --bdr:#1e293b; --fg:#e2e8f0; --mut:#94a3b8; --grn:#10b981; --blu:#38bdf8; --amb:#f59e0b; --red:#ef4444; }
  * { box-sizing:border-box; margin:0; padding:0; }
  body { background:var(--bg); color:var(--fg); font-family:ui-monospace,SFMono-Regular,Menlo,monospace; padding:14px; }
  .shell { max-width:940px; margin:0 auto; display:grid; gap:12px; }
  .box { background:var(--card); border:1px solid var(--bdr); border-radius:8px; padding:14px; }
  .top { display:flex; justify-content:space-between; align-items:center; gap:8px; flex-wrap:wrap; }
  .brand { font-weight:700; color:var(--blu); font-size:1rem; letter-spacing:.03em; }
  .pill { font-size:.74rem; padding:3px 9px; border-radius:99px; border:1px solid var(--grn); color:var(--grn); background:rgba(16,185,129,.12); }
  .stats { display:grid; grid-template-columns:repeat(auto-fit,minmax(145px,1fr)); gap:8px; margin-top:12px; }
  .stat { background:var(--bg); border:1px solid var(--bdr); border-radius:6px; padding:9px; }
  .lbl { font-size:.68rem; color:var(--mut); text-transform:uppercase; }
  .val { font-size:.94rem; font-weight:700; margin-top:3px; }
  .ctrl { display:flex; gap:8px; flex-wrap:wrap; margin-top:10px; }
  select, input { background:var(--bg); border:1px solid var(--bdr); color:var(--fg); padding:9px 11px; border-radius:6px; font-family:inherit; font-size:.86rem; }
  input { flex:1; min-width:210px; }
  button { background:var(--blu); color:#080c10; border:none; padding:9px 14px; border-radius:6px; font-weight:700; cursor:pointer; font-family:inherit; }
  button.sec { background:transparent; color:var(--mut); border:1px solid var(--bdr); }
  button:disabled { opacity:.5; }
  pre { background:var(--bg); border:1px solid var(--bdr); border-radius:6px; padding:11px; margin-top:10px; overflow-x:auto; font-size:.79rem; max-height:380px; line-height:1.4; }
</style>
</head>
<body>
<div class="shell">
  <div class="box">
    <div class="top">
      <div class="brand">HSE-NODE v0.3.0 // TERMUX AARCH64 AUTONOMOUS ENGINE</div>
      <div id="status-pill" class="pill">SYNCING...</div>
    </div>
    <div class="stats">
      <div class="stat"><div class="lbl">Loopback Bind</div><div class="val" id="s-bind">-</div></div>
      <div class="stat"><div class="lbl">RSS / Ceiling</div><div class="val" id="s-rss">-</div></div>
      <div class="stat"><div class="lbl">Workers / Sockets</div><div class="val" id="s-sock">-</div></div>
      <div class="stat"><div class="lbl">Cache / Circuits</div><div class="val" id="s-cb">-</div></div>
    </div>
  </div>

  <div class="box">
    <div class="top">
      <div class="brand" style="font-size:.9rem;">RECURSIVE MULTI-HOP RECON PIPELINE</div>
      <div style="display:flex;gap:6px;">
        <button class="sec" onclick="loadHistory()">AUDIT LOG</button>
        <button class="sec" onclick="flushCache()">FLUSH CACHE</button>
      </div>
    </div>
    <div class="ctrl">
      <select id="mode">
        <option value="recursive">RECURSIVE (2-HOP DOH + HTTP + IP PORTS)</option>
        <option value="full">SINGLE-HOP (HTTP + DOH)</option>
        <option value="dns">DOH RECORDS (A / AAAA / TXT)</option>
        <option value="tcp">TCP SOCKET (host:port)</option>
      </select>
      <input id="target" type="text" value="https://example.com" placeholder="https://domain.tld or host:port">
      <button id="run-btn" onclick="executeRecon()">EXECUTE</button>
    </div>
    <pre id="output">Engine ready. Select pipeline mode and execute.</pre>
  </div>
</div>
<script>
async function pollStatus() {
  try {
    const r = await fetch('/api/status', {cache: 'no-store'});
    const d = await r.json();
    const pill = document.getElementById('status-pill');
    pill.textContent = 'ONLINE // ' + d.arch.toUpperCase() + ' (PID ' + d.pid + ' | ' + d.uptime_sec + 's)';
    pill.style.color = '#10b981';
    pill.style.borderColor = '#10b981';
    document.getElementById('s-bind').textContent = d.bind;
    const rss = typeof d.rss_mb === 'number' && Number.isFinite(d.rss_mb)
      ? d.rss_mb.toFixed(1) + ' / ' + d.rss_ceiling_mb + ' MB'
      : 'Unavailable / ' + d.rss_ceiling_mb + ' MB';
    document.getElementById('s-rss').textContent = rss;
    document.getElementById('s-sock').textContent = d.active_workers + '/' + d.worker_ceiling + 'W | ' + d.active_sockets + '/' + d.socket_ceiling + 'S';
    document.getElementById('s-cb').textContent = d.cache_entries + ' cached | ' + d.open_circuits + ' open';
  } catch (_) {
    const pill = document.getElementById('status-pill');
    pill.textContent = 'DISCONNECTED';
    pill.style.color = '#ef4444';
    pill.style.borderColor = '#ef4444';
  }
}
async function executeRecon() {
  const btn = document.getElementById('run-btn');
  const out = document.getElementById('output');
  const target = document.getElementById('target').value.trim();
  const mode = document.getElementById('mode').value;
  if (!target) return;
  btn.disabled = true;
  out.textContent = 'Executing ' + mode.toUpperCase() + ' pipeline on ' + target + '...';
  try {
    const r = await fetch('/api/recon', {
      method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify({target, mode})
    });
    const d = await r.json();
    out.textContent = JSON.stringify(d, null, 2);
  } catch (e) {
    out.textContent = 'Error: ' + e;
  } finally {
    btn.disabled = false;
    pollStatus();
  }
}
async function loadHistory() {
  const out = document.getElementById('output');
  try {
    const r = await fetch('/api/history', {cache: 'no-store'});
    if (!r.ok) throw new Error('HTTP ' + r.status);
    const d = await r.json();
    out.textContent = JSON.stringify(d, null, 2);
  } catch (e) {
    out.textContent = 'History unavailable: ' + e.message;
  }
}
async function flushCache() {
  await fetch('/api/flush', {method: 'POST'});
  pollStatus();
}
pollStatus();
setInterval(() => {
  if (document.visibilityState === 'visible') pollStatus();
}, 15000);
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible') pollStatus();
});
</script>
</body>
</html>
"#;

fn handle_request(mut req: tiny_http::Request, state: AppState, _worker_guard: AtomicSlotGuard) {
    state.total_requests.fetch_add(1, Ordering::Relaxed);
    let url = req.url().to_string();
    let method = req.method().clone();

    if read_rss_mb().is_none_or(|rss_mb| rss_mb > (RSS_CEILING_MB - 12.0)) {
        if let Ok(mut g) = state.cache.lock() {
            g.clear();
        }
    }

    match (method, url.as_str()) {
        (Method::Get, "/") | (Method::Get, "/index.html") => {
            let mut resp = Response::from_string(WEB_UI).with_status_code(StatusCode(200));
            if let Some(h) = header_html() {
                resp = resp.with_header(h);
            }
            let _ = req.respond(with_security_headers(resp, true));
        }
        (Method::Get, "/api/status") => {
            let cache_len = state.cache.lock().map(|g| g.len()).unwrap_or(0);
            let open_cb = state
                .circuits
                .lock()
                .map(|g| {
                    g.values()
                        .filter(|c| c.open_until.map(|t| Instant::now() < t).unwrap_or(false))
                        .count()
                })
                .unwrap_or(0);

            let payload = StatusResponse {
                status: "ok",
                version: "0.3.0",
                arch: env::consts::ARCH,
                os: env::consts::OS,
                bind: state.bind_addr.clone(),
                pid: std::process::id(),
                uptime_sec: state.started.elapsed().as_secs(),
                rss_mb: read_rss_mb(),
                rss_ceiling_mb: RSS_CEILING_MB,
                active_workers: state.active_workers.load(Ordering::Acquire),
                worker_ceiling: MAX_HTTP_WORKERS,
                active_sockets: state.active_sockets.load(Ordering::Acquire),
                socket_ceiling: MAX_CONCURRENT_SOCKETS,
                total_requests: state.total_requests.load(Ordering::Relaxed),
                cache_entries: cache_len,
                open_circuits: open_cb,
            };
            let body = serde_json::to_string(&payload)
                .unwrap_or_else(|_| "{\"status\":\"error\"}".to_string());
            send_json(req, 200, body);
        }
        (Method::Get, "/api/history") => match read_recent_audit(&state.audit_path, 25) {
            Ok(records) => {
                let body = serde_json::to_string(&serde_json::json!({
                    "ok": true,
                    "count": records.len(),
                    "records": records
                }))
                .unwrap_or_else(|_| "{\"ok\":false}".to_string());
                send_json(req, 200, body);
            }
            Err(e) => {
                eprintln!("[AUDIT ERROR] Could not read history: {e}");
                send_json(
                    req,
                    500,
                    "{\"ok\":false,\"error\":\"audit_unavailable\"}".to_string(),
                );
            }
        },
        (Method::Post, "/api/flush") => {
            if let Ok(mut g) = state.cache.lock() {
                g.clear();
            }
            if let Ok(mut c) = state.circuits.lock() {
                c.clear();
            }
            send_json(req, 200, "{\"ok\":true,\"flushed\":true}".to_string());
        }
        (Method::Post, "/api/recon") => {
            let mut buf = Vec::new();
            if req
                .as_reader()
                .take(MAX_BODY_BYTES as u64)
                .read_to_end(&mut buf)
                .is_err()
            {
                send_json(
                    req,
                    400,
                    "{\"ok\":false,\"error\":\"read_error\"}".to_string(),
                );
                return;
            }

            let parsed: ReconRequest = match serde_json::from_slice::<ReconRequest>(&buf) {
                Ok(p) if !p.target.trim().is_empty() => p,
                _ => {
                    send_json(
                        req,
                        400,
                        "{\"ok\":false,\"error\":\"invalid_payload\"}".to_string(),
                    );
                    return;
                }
            };

            let mode = parsed
                .mode
                .unwrap_or_else(|| "recursive".to_string())
                .to_lowercase();
            let target = parsed.target.trim().to_string();
            let host = extract_host(&target);
            let cache_key = format!("{}::{}", mode, target);

            if let Ok(mut g) = state.cache.lock() {
                if let Some(entry) = g.get(&cache_key) {
                    if Instant::now() < entry.expires_at {
                        let mut cached_val: serde_json::Value =
                            serde_json::from_str(&entry.payload).unwrap_or(serde_json::Value::Null);
                        if let Some(obj) = cached_val.as_object_mut() {
                            obj.insert("cached".to_string(), serde_json::Value::Bool(true));
                        }
                        send_json(req, 200, cached_val.to_string());
                        return;
                    }
                }
                g.remove(&cache_key);
            }

            if check_circuit_open(&state.circuits, &host) {
                send_json(
                    req,
                    503,
                    format!(
                        "{{\"ok\":false,\"host\":\"{}\",\"error\":\"circuit_breaker_open\"}}",
                        host
                    ),
                );
                return;
            }

            let _sock_guard =
                match AtomicSlotGuard::try_acquire(&state.active_sockets, MAX_CONCURRENT_SOCKETS) {
                    Some(g) => g,
                    None => {
                        send_json(
                            req,
                            429,
                            "{\"ok\":false,\"error\":\"socket_ceiling_128_reached\"}".to_string(),
                        );
                        return;
                    }
                };

            let t0 = Instant::now();
            let mut security_headers = HashMap::new();
            let mut http_status = None;
            let mut dns_a = Vec::new();
            let mut dns_aaaa = Vec::new();
            let mut dns_txt = Vec::new();
            let mut hop2_endpoints = Vec::new();
            let mut tcp_open = None;
            let mut err_msg = None;
            let mut ok = true;

            if mode == "dns" || mode == "full" || mode == "recursive" {
                dns_a = query_doh_type(&state.agent, &host, "A");
                dns_aaaa = query_doh_type(&state.agent, &host, "AAAA");
                dns_txt = query_doh_type(&state.agent, &host, "TXT");
            }

            if mode == "tcp" {
                let addr_str = if target.contains(':') {
                    target.clone()
                } else {
                    format!("{}:443", host)
                };
                match addr_str.to_socket_addrs() {
                    Ok(mut addrs) => {
                        if let Some(sock_addr) = addrs.next() {
                            tcp_open = Some(
                                TcpStream::connect_timeout(&sock_addr, Duration::from_secs(4))
                                    .is_ok(),
                            );
                        } else {
                            ok = false;
                            err_msg = Some("no_resolved_socket_addr".to_string());
                        }
                    }
                    Err(e) => {
                        ok = false;
                        err_msg = Some(e.to_string());
                    }
                }
            } else if mode == "http" || mode == "full" || mode == "recursive" {
                let norm_url = if target.starts_with("http://") || target.starts_with("https://") {
                    target.clone()
                } else {
                    format!("https://{}", target)
                };
                match state.agent.head(&norm_url).call() {
                    Ok(r) => {
                        http_status = Some(r.status());
                        for name in r.headers_names() {
                            if let Some(val) = r.header(&name) {
                                security_headers.insert(name, val.to_string());
                            }
                        }
                    }
                    Err(ureq::Error::Status(code, r)) => {
                        http_status = Some(code);
                        for name in r.headers_names() {
                            if let Some(val) = r.header(&name) {
                                security_headers.insert(name, val.to_string());
                            }
                        }
                    }
                    Err(e) => {
                        ok = false;
                        err_msg = Some(e.to_string());
                    }
                }
            }

            if mode == "recursive" {
                for ip in dns_a.iter().take(3) {
                    if ip.parse::<std::net::Ipv4Addr>().is_ok() {
                        hop2_endpoints.push(EndpointProbe {
                            ip: ip.clone(),
                            port_80_open: tcp_check(ip, 80),
                            port_443_open: tcp_check(ip, 443),
                        });
                    }
                }
            }

            record_circuit_outcome(&state.circuits, &host, ok);

            let res = ReconResult {
                timestamp_unix: unix_now(),
                ok,
                mode,
                target,
                host,
                cached: false,
                latency_ms: t0.elapsed().as_millis(),
                http_status,
                security_headers,
                dns_a,
                dns_aaaa,
                dns_txt,
                hop2_endpoints,
                tcp_open,
                error: err_msg,
            };

            let serialized =
                serde_json::to_string(&res).unwrap_or_else(|_| "{\"ok\":false}".to_string());

            if let Err(e) = append_audit_record(&state.audit_path, &serialized) {
                eprintln!("[AUDIT ERROR] Could not append record: {e}");
            }

            if ok {
                if let Ok(mut g) = state.cache.lock() {
                    if g.len() < 256 {
                        g.insert(
                            cache_key,
                            CacheEntry {
                                expires_at: Instant::now() + Duration::from_secs(CACHE_TTL_SEC),
                                payload: serialized.clone(),
                            },
                        );
                    }
                }
            }

            send_json(req, 200, serialized);
        }
        _ => {
            send_json(req, 404, "{\"error\":\"not_found\"}".to_string());
        }
    }
}

fn validate_bind_addr(addr: &str, allow_non_loopback: bool) -> Result<(), String> {
    let sock: std::net::SocketAddr = addr
        .parse()
        .map_err(|_| format!("invalid HSE_BIND socket address: {addr}"))?;
    if sock.port() < 1024 {
        return Err(format!("HSE_BIND port must be >= 1024: {}", sock.port()));
    }
    if !allow_non_loopback && !sock.ip().is_loopback() {
        return Err(format!(
            "refusing non-loopback HSE_BIND={addr} (set HSE_ALLOW_NON_LOOPBACK=1 to override)"
        ));
    }
    Ok(())
}

fn main() {
    let bind_addr = env::var("HSE_BIND").unwrap_or_else(|_| "127.0.0.1:18867".to_string());
    let home = env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let audit_path = PathBuf::from(home).join(".local/share/hse-node/audit.ndjson");
    if let Err(e) = prepare_audit_store(&audit_path) {
        eprintln!("[FATAL] Cannot prepare audit store: {e}");
        std::process::exit(1);
    }

    let allow_non_loopback = env::var("HSE_ALLOW_NON_LOOPBACK").ok().as_deref() == Some("1");
    if let Err(err) = validate_bind_addr(&bind_addr, allow_non_loopback) {
        eprintln!("{err}");
        std::process::exit(2);
    }
    let server = match Server::http(&bind_addr) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[FATAL] Cannot bind {}: {}", bind_addr, e);
            std::process::exit(1);
        }
    };

    let state = AppState {
        bind_addr: bind_addr.clone(),
        started: Instant::now(),
        active_workers: Arc::new(AtomicUsize::new(0)),
        active_sockets: Arc::new(AtomicUsize::new(0)),
        total_requests: Arc::new(AtomicU64::new(0)),
        cache: Arc::new(Mutex::new(HashMap::new())),
        circuits: Arc::new(Mutex::new(HashMap::new())),
        audit_path,
        agent: ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout_read(Duration::from_secs(8))
            .redirects(3)
            .build(),
    };

    println!("[READY] hse-node v0.3.0 listening on http://{}", bind_addr);

    for req in server.incoming_requests() {
        let worker_guard =
            match AtomicSlotGuard::try_acquire(&state.active_workers, MAX_HTTP_WORKERS) {
                Some(g) => g,
                None => {
                    send_json(
                        req,
                        503,
                        "{\"ok\":false,\"error\":\"worker_ceiling_32_reached\"}".to_string(),
                    );
                    continue;
                }
            };

        let st = state.clone();
        let _ = thread::Builder::new()
            .name("hse-worker".to_string())
            .spawn(move || handle_request(req, st, worker_guard));
    }
}

#[cfg(test)]
mod tests {
    use super::{
        append_audit_record, parse_rss_mb, prepare_audit_store, read_recent_audit,
        security_headers, WEB_UI,
    };
    use std::os::unix::fs::PermissionsExt;

    fn test_audit_path() -> std::path::PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir()
            .join(format!("hse-node-audit-{}-{nonce}", std::process::id()))
            .join("private")
            .join("audit.ndjson")
    }

    #[test]
    fn audit_store_initializes_private_directory_and_appends_records() {
        let path = test_audit_path();
        prepare_audit_store(&path).unwrap();
        append_audit_record(&path, r#"{"ok":true}"#).unwrap();

        assert_eq!(
            std::fs::metadata(path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"ok\":true}\n");
        assert_eq!(read_recent_audit(&path, 25).unwrap()[0]["ok"], true);

        std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn audit_history_read_errors_are_not_reported_as_empty_results() {
        let path = test_audit_path();
        let parent = path.parent().unwrap().parent().unwrap();
        std::fs::create_dir_all(parent).unwrap();
        let blocker = parent.join("not-a-directory");
        std::fs::write(&blocker, b"file").unwrap();
        assert!(read_recent_audit(&blocker.join("audit.ndjson"), 25).is_err());
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn parses_kernel_reported_rss_without_page_size_assumptions() {
        let status = "Name:\thse-node\nVmSize:\t2048 kB\nVmRSS:\t1536 kB\n";
        assert_eq!(parse_rss_mb(status), Some(1.5));
    }

    #[test]
    fn reports_missing_or_malformed_rss_as_unavailable() {
        assert_eq!(parse_rss_mb("Name:\thse-node\nVmSize:\t2048 kB\n"), None);
        assert_eq!(parse_rss_mb("VmRSS:\t1 MB\n"), None);
        assert_eq!(parse_rss_mb("VmRSS:\tnot-a-number kB\n"), None);
    }

    #[test]
    fn dashboard_handles_unavailable_rss() {
        assert!(WEB_UI.contains("typeof d.rss_mb === 'number'"));
        assert!(WEB_UI.contains("'Unavailable / ' + d.rss_ceiling_mb"));
    }

    #[test]
    fn dashboard_status_polling_respects_mobile_visibility() {
        assert!(WEB_UI.contains("fetch('/api/status', {cache: 'no-store'})"));
        assert!(WEB_UI.contains("}, 15000);"));
        assert!(WEB_UI.contains("document.visibilityState === 'visible'"));
        assert!(WEB_UI.contains("document.addEventListener('visibilitychange'"));
    }

    #[test]
    fn page_security_headers_allow_embedded_ui_but_restrict_network() {
        let headers = security_headers(true);
        let csp = headers
            .iter()
            .find(|header| header.field.equiv("Content-Security-Policy"))
            .unwrap()
            .value
            .as_str();
        assert!(headers.iter().any(|header| {
            header.field.equiv("Cache-Control") && header.value.as_str() == "no-store"
        }));
        assert!(headers.iter().any(|header| {
            header.field.equiv("X-Content-Type-Options") && header.value.as_str() == "nosniff"
        }));
        assert!(csp.contains("script-src 'unsafe-inline'"));
        assert!(csp.contains("connect-src 'self'"));
        assert!(csp.contains("frame-ancestors 'none'"));
    }

    #[test]
    fn bind_addr_enforces_loopback_and_unprivileged_port() {
        assert!(crate::validate_bind_addr("127.0.0.1:18867", false).is_ok());
        assert!(crate::validate_bind_addr("[::1]:18867", false).is_ok());
        assert!(crate::validate_bind_addr("0.0.0.0:18867", false).is_err());
        assert!(crate::validate_bind_addr("127.0.0.1:80", false).is_err());
        assert!(crate::validate_bind_addr("0.0.0.0:18867", true).is_ok());
    }
}
