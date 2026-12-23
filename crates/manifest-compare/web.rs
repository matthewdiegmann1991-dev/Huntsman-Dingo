use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    time::{Duration, Instant},
};
const PAGE: &str = r#"<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Compare manifests</title>
<style>body{max-width:44rem;margin:6vh auto;padding:0 5%;background:#f4f5ef;color:#153d35;font:1rem/1.5 system-ui}small{letter-spacing:.12em;font-weight:bold}textarea,button{box-sizing:border-box;width:100%;padding:14px;border-radius:12px;font-size:1rem}textarea{height:36vh;margin:10px 0;border:1px solid #58756d}button{background:#153d35;color:white;font-weight:bold;border:0}code{overflow-wrap:anywhere}</style>
<small>HUNTSMAN / OFFLINE</small><h1>Compare manifests</h1><p>Check declared SHA-256 values for duplicates and conflicts. No files are opened.</p>
<form method="post" action="/report" enctype="text/plain" autocomplete="off"><label for="data">Paste a JSON array of 1–256 records</label><textarea id="data" name="data" required spellcheck="false" autocapitalize="off" aria-describedby="hint"></textarea><button>Compare records</button></form><p id="hint">Each record needs <code>artifact</code>, <code>source</code> and <code>sha256</code>. Maximum 65,536 bytes after browser newline conversion.</p><a href="/example">View example JSON</a></html>"#;
type Reply = (u16, &'static str, String);
const JSON: &str = "application/json";
const HTML: &str = "text/html";

fn request(s: &TcpStream, host: &str) -> Result<Reply, u16> {
    let mut reader = BufReader::new(s);
    let mut header = Vec::new();
    let start = Instant::now();
    while !header.ends_with(b"\r\n\r\n") {
        if header.len() >= 8192 || start.elapsed() > Duration::from_secs(5) {
            return Err(431);
        }
        let buf = reader.fill_buf().map_err(|_| 400u16)?;
        if buf.is_empty() {
            return Err(400);
        }
        let mut used = 0;
        for b in buf {
            header.push(*b);
            used += 1;
            if header.len() == 8192 || header.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        reader.consume(used);
    }
    let mut lines = std::str::from_utf8(&header)
        .map_err(|_| 400u16)?
        .split("\r\n");
    let route = lines.next().ok_or(400u16)?;
    let mut fields = std::collections::BTreeMap::new();
    for line in lines.filter(|l| !l.is_empty()) {
        let (key, val) = line.split_once(':').ok_or(400u16)?;
        if key.trim() != key
            || fields
                .insert(key.to_ascii_lowercase(), val.trim())
                .is_some()
        {
            return Err(400);
        }
    }
    let get = |k: &str| fields.get(k).copied().unwrap_or("");
    if get("host") != host || fields.contains_key("transfer-encoding") {
        return Err(400);
    }
    let origin = format!("http://{host}");
    if fields.contains_key("origin") && get("origin") != origin {
        return Err(403);
    }
    let form = match route {
        "GET / HTTP/1.1" => return Ok((200, HTML, PAGE.into())),
        "GET /example HTTP/1.1" => return Ok((200, JSON, include_str!("case.json").into())),
        "POST /report HTTP/1.1" => true,
        "POST /compare HTTP/1.1" => false,
        _ => return Err(404),
    };
    if form && get("origin") != origin {
        return Err(403);
    }
    if get("content-type").split(';').next() != Some(if form { "text/plain" } else { JSON }) {
        return Err(415);
    }
    let n = get("content-length").parse::<usize>().map_err(|_| 411u16)?;
    if n > 65536 + if form { 7 } else { 0 } {
        return Err(413);
    }
    let mut body = vec![0; n];
    let mut pos = 0;
    while pos < n {
        if start.elapsed() > Duration::from_secs(8) {
            return Err(408);
        }
        let count = reader.read(&mut body[pos..]).map_err(|_| 400u16)?;
        if count == 0 {
            return Err(400);
        }
        pos += count;
    }
    let data = if form {
        body.strip_prefix(b"data=")
            .and_then(|x| x.strip_suffix(b"\r\n"))
            .ok_or(400u16)?
    } else {
        &body
    };
    match super::compare(data) {
        Ok(v) if form => Ok((200, HTML, super::report::render(&v))),
        Ok(v) => Ok((200, JSON, v.to_string())),
        Err(e) => Ok((422, JSON, serde_json::json!({"error":e}).to_string())),
    }
}
fn handle(mut s: TcpStream, host: &str) -> io::Result<()> {
    let timeout = Some(Duration::from_secs(3));
    s.set_read_timeout(timeout)?;
    s.set_write_timeout(timeout)?;
    let (code, mime, body) =
        request(&s, host).unwrap_or_else(|c| (c, JSON, format!("{{\"status\":{c}}}")));
    let reason = if code == 200 { "OK" } else { "Error" };
    write!(
        s,
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {mime}; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'\r\n\r\n{body}",
        body.len()
    )
}
pub fn serve() -> io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 18866))?;
    let host = listener.local_addr()?.to_string();
    println!("http://{host}/");
    for stream in listener.incoming() {
        let _ = handle(stream?, &host);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn exchange(path: &str, origin: &str, mime: &str, body: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral loopback listener");
        let addr = listener.local_addr().expect("listener has local address");
        let mut client = TcpStream::connect(addr).expect("connect loopback test client");
        write!(client,"POST {path} HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\r\n{body}",if origin.is_empty(){addr.to_string()}else{origin.into()},body.len()).expect("write test HTTP request");
        handle(
            listener.accept().expect("accept loopback test client").0,
            &addr.to_string(),
        )
        .expect("handle test HTTP request");
        let mut out = String::new();
        client
            .read_to_string(&mut out)
            .expect("read test HTTP response");
        out
    }
    #[test]
    fn api() {
        let r = exchange("/compare", "", JSON, include_str!("case.json"));
        assert!(
            r.ends_with(
                &crate::compare(include_bytes!("case.json"))
                    .expect("valid API fixture")
                    .to_string()
            )
        );
    }
    #[test]
    fn form() {
        let r = exchange(
            "/report",
            "",
            "text/plain",
            &format!("data={}\r\n", include_str!("case.json")),
        );
        assert!(r.ends_with(&crate::report::render(
            &crate::compare(include_bytes!("case.json")).expect("valid report fixture")
        )));
    }
    #[test]
    fn reject() {
        for (origin, mime, code) in [
            ("example.invalid", JSON, 403),
            ("", "text/plain", 415),
            ("", JSON, 422),
        ] {
            assert!(
                exchange("/compare", origin, mime, "[]").starts_with(&format!("HTTP/1.1 {code} "))
            );
        }
    }
}
