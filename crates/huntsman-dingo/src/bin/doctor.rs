#![forbid(unsafe_code)]

use std::env;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SERVICES: [(&str, u16); 4] = [
    ("huntsman-dingo", 18865),
    ("manifest-compare", 18866),
    ("hse-node", 18867),
    ("staywatch-engine", 8765),
];

fn escape_json(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

fn json_line(check: &str, status: &str, detail: &str) -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!(
        "{{\"ts_utc\":{},\"check\":\"{}\",\"status\":\"{}\",\"detail\":\"{}\"}}",
        ts,
        escape_json(check),
        escape_json(status),
        escape_json(detail)
    )
}

fn run_capture(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

fn sha256_file(path: &Path) -> (&'static str, String) {
    let Some(s) = path.to_str() else {
        return ("UNKNOWN", "non-utf8 executable path".to_string());
    };
    match run_capture("sha256sum", &[s]) {
        Some(out) => {
            let digest = out.split_whitespace().next().unwrap_or("").to_string();
            if digest.len() == 64 {
                ("PASS", digest)
            } else {
                ("UNKNOWN", format!("unexpected sha256sum output: {out}"))
            }
        }
        None => ("UNKNOWN", "sha256sum unavailable or failed".to_string()),
    }
}

fn parse_rss_kb(status_text: &str) -> Option<u64> {
    for line in status_text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest.split_whitespace().next()?.parse::<u64>().ok();
        }
    }
    None
}

fn probe_loopback_http(port: u16) -> (&'static str, String) {
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let timeout = Duration::from_millis(400);
    let mut stream = match TcpStream::connect_timeout(&addr, timeout) {
        Ok(s) => s,
        Err(e) => return ("FAIL", format!("127.0.0.1:{port} unreachable ({e})")),
    };
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let req = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    if let Err(e) = stream.write_all(req.as_bytes()) {
        return ("FAIL", format!("127.0.0.1:{port} write failed ({e})"));
    }
    let mut buf = [0_u8; 256];
    match stream.read(&mut buf) {
        Ok(n) if n > 0 => {
            let first = String::from_utf8_lossy(&buf[..n])
                .lines()
                .next()
                .unwrap_or("")
                .to_string();
            ("PASS", format!("127.0.0.1:{port} responded: {first}"))
        }
        Ok(_) => ("FAIL", format!("127.0.0.1:{port} empty response")),
        Err(e) => ("FAIL", format!("127.0.0.1:{port} read failed ({e})")),
    }
}

fn default_bundle_path() -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let base = env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join(".local")
        .join("state")
        .join("huntsman-dingo")
        .join("doctor")
        .join(format!("doctor-{ts}.jsonl"))
}

fn write_private_file(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(content.as_bytes())?;
    file.sync_all()
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("huntsman-dingo doctor [--bundle [PATH]]");
        return ExitCode::SUCCESS;
    }

    let mut lines = Vec::new();
    lines.push(json_line("version", "PASS", env!("CARGO_PKG_VERSION")));
    lines.push(json_line("arch", "PASS", env::consts::ARCH));
    lines.push(json_line("os", "PASS", env::consts::OS));

    let prefix = env::var("PREFIX").unwrap_or_else(|_| "unset".to_string());
    let termux_status = if prefix == "/data/data/com.termux/files/usr" {
        "PASS"
    } else {
        "UNKNOWN"
    };
    lines.push(json_line("termux_prefix", termux_status, &prefix));

    for prop in [
        "ro.product.model",
        "ro.build.version.release",
        "ro.build.version.sdk",
    ] {
        match run_capture("getprop", &[prop]) {
            Some(v) => lines.push(json_line(prop, "PASS", &v)),
            None => lines.push(json_line(prop, "UNKNOWN", "getprop unavailable")),
        }
    }

    match env::current_exe() {
        Ok(exe) => {
            let (st, digest) = sha256_file(&exe);
            lines.push(json_line("binary_sha256", st, &digest));
        }
        Err(e) => lines.push(json_line("binary_sha256", "UNKNOWN", &e.to_string())),
    }

    match fs::read_to_string("/proc/self/status") {
        Ok(text) => match parse_rss_kb(&text) {
            Some(kb) => lines.push(json_line("self_rss_kb", "PASS", &kb.to_string())),
            None => lines.push(json_line("self_rss_kb", "UNKNOWN", "VmRSS not found")),
        },
        Err(e) => lines.push(json_line("self_rss_kb", "UNKNOWN", &e.to_string())),
    }

    for (name, port) in SERVICES {
        let (st, detail) = probe_loopback_http(port);
        lines.push(json_line(&format!("service:{name}"), st, &detail));
    }

    let body = format!("{}\n", lines.join("\n"));
    print!("{body}");

    if let Some(pos) = args.iter().position(|a| a == "--bundle") {
        let target = args
            .get(pos + 1)
            .map(PathBuf::from)
            .unwrap_or_else(default_bundle_path);
        match write_private_file(&target, &body) {
            Ok(()) => eprintln!("BUNDLE={}", target.display()),
            Err(e) => {
                eprintln!("FAIL: could not write bundle {}: {e}", target.display());
                return ExitCode::FAILURE;
            }
        }
    }

    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_escaping_handles_quotes_and_controls() {
        assert_eq!(escape_json("a\"b\\c\n\t"), "a\\\"b\\\\c\\n\\t");
    }

    #[test]
    fn parses_vm_rss_kb_line() {
        let sample = "Name:\tdoctor\nVmRSS:\t   4096 kB\nThreads:\t1\n";
        assert_eq!(parse_rss_kb(sample), Some(4096));
        assert_eq!(parse_rss_kb("Name:\tdoctor\n"), None);
    }

    #[test]
    fn json_line_contains_required_fields() {
        let line = json_line("arch", "PASS", "aarch64");
        assert!(line.contains("\"check\":\"arch\""));
        assert!(line.contains("\"status\":\"PASS\""));
        assert!(line.contains("\"detail\":\"aarch64\""));
    }

    #[test]
    fn loopback_probe_reports_fail_on_closed_port() {
        let (status, _) = probe_loopback_http(1);
        assert_eq!(status, "FAIL");
    }
}
