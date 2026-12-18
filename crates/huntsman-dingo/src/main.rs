#![forbid(unsafe_code)]
use std::{
    env,
    io::{Read, Write},
    net::{TcpListener, TcpStream, ToSocketAddrs},
    process::ExitCode,
    time::Duration,
};
const STATUS: &str =
    r#"{"name":"huntsman-dingo","version":"0.1.0","status":"ready","mode":"local-only"}"#;
const UI: &str = include_str!("../web/index.html");
const DEFAULT_PORT: u16 = 18865;
fn send(s: &mut TcpStream, code: &str, typ: &str, body: &str) -> std::io::Result<()> {
    write!(
        s,
        "HTTP/1.1 {code}\r\nContent-Type: {typ}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n",
        body.len()
    )?;
    s.write_all(body.as_bytes())
}
fn handle(mut s: TcpStream) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut b = [0u8; 8192];
    let n = s.read(&mut b)?;
    let req = String::from_utf8_lossy(&b[..n]);
    match req.lines().next().unwrap_or("") {
        "GET / HTTP/1.1" | "GET / HTTP/1.0" => {
            send(&mut s, "200 OK", "text/html; charset=utf-8", UI)
        }
        "GET /api/status HTTP/1.1" | "GET /api/status HTTP/1.0" => {
            send(&mut s, "200 OK", "application/json", STATUS)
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
                if let Err(e) = handle(s) {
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
fn run(a: &[String]) -> Result<(), String> {
    match a {
        [c] if c == "status" => {
            println!("{STATUS}");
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
        [c, h] if c == "resolve" => {
            for ip in resolve(h)? {
                println!("{ip}")
            }
            Ok(())
        }
        _ => Err("usage: huntsman-dingo status | serve [port] | resolve <hostname>".into()),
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
        assert!(UI.contains("Investigation workspace"));
        assert!(UI.contains("Entities &amp; graph"));
        assert!(UI.contains("name=\"viewport\""));
        assert!(UI.contains("aria-label=\"Investigation navigation\""));
        assert!(UI.contains("aria-live=\"polite\""));
        assert!(UI.contains("aria-label=\"Refresh local API status\""));
        assert!(UI.contains("cache: 'no-store'"));
    }
}
