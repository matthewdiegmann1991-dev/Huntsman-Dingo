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
const HEADER_LIMIT: Duration = Duration::from_secs(5);
const REQUEST_LIMIT: Duration = Duration::from_secs(8);
const IDLE_LIMIT: Duration = Duration::from_secs(3);

fn remaining_read_budget(elapsed: Duration, limit: Duration) -> Result<Duration, u16> {
    limit
        .checked_sub(elapsed)
        .filter(|remaining| !remaining.is_zero())
        .map(|remaining| remaining.min(IDLE_LIMIT))
        .ok_or(408)
}

fn read_budget(s: &TcpStream, start: Instant, limit: Duration) -> Result<(), u16> {
    let timeout = remaining_read_budget(start.elapsed(), limit)?;
    s.set_read_timeout(Some(timeout)).map_err(|_| 400u16)
}

fn read_error(e: io::Error) -> u16 {
    match e.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => 408,
        _ => 400,
    }
}

// RFC 9110 field-name is a nonempty HTTP token.
fn valid_field_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

fn valid_field_value(value: &str) -> bool {
    !value.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f)
}

fn request(s: &TcpStream, host: &str) -> Result<Reply, u16> {
    let mut reader = BufReader::new(s);
    let mut header = Vec::new();
    let start = Instant::now();
    while !header.ends_with(b"\r\n\r\n") {
        if header.len() >= 8192 {
            return Err(431);
        }
        read_budget(s, start, HEADER_LIMIT)?;
        let buf = reader.fill_buf().map_err(read_error)?;
        remaining_read_budget(start.elapsed(), HEADER_LIMIT)?;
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
        if !valid_field_name(key)
            || !valid_field_value(val)
            || fields
                .insert(key.to_ascii_lowercase(), val.trim_matches([' ', '\t']))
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
    // Read-only routes do not consume request bodies. Accept only absent or
    // nonempty decimal zero Content-Length; duplicate fields and TE were rejected above.
    if matches!(route, "GET / HTTP/1.1" | "GET /example HTTP/1.1")
        && fields
            .get("content-length")
            .is_some_and(|length| length.is_empty() || !length.bytes().all(|b| b == b'0'))
    {
        return Err(400);
    }
    let form = match route {
        "GET / HTTP/1.1" => return Ok((200, HTML, PAGE.into())),
        "GET /example HTTP/1.1" => {
            return Ok((200, JSON, include_str!("fixtures/case.json").into()));
        }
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
    // RFC 9110 Content-Length uses decimal digits, not a signed integer.
    let length = fields.get("content-length").copied().ok_or(411u16)?;
    if length.is_empty() || !length.bytes().all(|b| b.is_ascii_digit()) {
        return Err(400);
    }
    let n = length.parse::<usize>().map_err(|_| 413u16)?;
    if n > 65536 + if form { 7 } else { 0 } {
        return Err(413);
    }
    let mut body = vec![0; n];
    let mut pos = 0;
    while pos < n {
        read_budget(s, start, REQUEST_LIMIT)?;
        let count = reader.read(&mut body[pos..]).map_err(read_error)?;
        remaining_read_budget(start.elapsed(), REQUEST_LIMIT)?;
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
        let r = exchange("/compare", "", JSON, include_str!("fixtures/case.json"));
        assert!(
            r.ends_with(
                &crate::compare(include_bytes!("fixtures/case.json"))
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
            &format!("data={}\r\n", include_str!("fixtures/case.json")),
        );
        assert!(r.ends_with(&crate::report::render(
            &crate::compare(include_bytes!("fixtures/case.json")).expect("valid report fixture")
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
    // Exercise only the local parser on a disposable loopback socket.
    fn raw_post(fields: &str, body: &str) -> Result<String, Box<dyn std::error::Error>> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let mut client = TcpStream::connect(addr)?;
        write!(
            client,
            "POST /compare HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n{fields}\r\n{body}"
        )?;
        client.shutdown(std::net::Shutdown::Write)?;
        handle(listener.accept()?.0, &addr.to_string())?;
        let mut out = String::new();
        client.read_to_string(&mut out)?;
        Ok(out)
    }

    #[test]
    fn rejects_malformed_header_names_and_lengths() -> Result<(), Box<dyn std::error::Error>> {
        for (fields, status) in [
            ("Content-Length: +2\r\n", 400),
            ("Content-Length: -2\r\n", 400),
            ("Content-Length: \r\n", 400),
            ("Content-Length: 2x\r\n", 400),
            ("Content-Length: 2\r\nBad Name: x\r\n", 400),
            ("Content-Length: 2\r\n: x\r\n", 400),
            ("Content-Length: 99999999999999999999999999\r\n", 413),
            ("Content-Length: 65537\r\n", 413),
            ("", 411),
            ("Content-Length: 0002\r\nX-Test: a\tb\r\n", 422),
        ] {
            let response = raw_post(fields, "[]")?;
            assert!(
                response.starts_with(&format!("HTTP/1.1 {status} ")),
                "{status}: {response}"
            );
        }
        Ok(())
    }

    #[test]
    fn read_only_routes_reject_invalid_body_framing() -> Result<(), Box<dyn std::error::Error>> {
        for path in ["/", "/example"] {
            for (fields, status) in [
                ("", 200),
                ("Content-Length: 0\r\n", 200),
                ("Content-Length: 000\r\n", 200),
                ("Content-Length: 1\r\n", 400),
                ("Content-Length: +0\r\n", 400),
                ("Content-Length: \r\n", 400),
                ("Content-Length: 0x0\r\n", 400),
                ("Content-Length: 0\r\nContent-Length: 0\r\n", 400),
                ("Transfer-Encoding: chunked\r\n", 400),
            ] {
                let listener = TcpListener::bind("127.0.0.1:0")?;
                let addr = listener.local_addr()?;
                let mut client = TcpStream::connect(addr)?;
                client.set_read_timeout(Some(Duration::from_secs(3)))?;
                write!(
                    client,
                    "GET {path} HTTP/1.1\r\nHost: {addr}\r\n{fields}\r\n"
                )?;
                client.shutdown(std::net::Shutdown::Write)?;
                handle(listener.accept()?.0, &addr.to_string())?;
                let mut response = String::new();
                client.read_to_string(&mut response)?;
                assert!(
                    response.starts_with(&format!("HTTP/1.1 {status} ")),
                    "{path} {fields:?}: expected {status}, got {response}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn request_budget_cannot_exceed_deadline_or_idle_limit() {
        assert_eq!(
            remaining_read_budget(Duration::ZERO, HEADER_LIMIT),
            Ok(IDLE_LIMIT)
        );
        assert_eq!(
            remaining_read_budget(Duration::from_millis(4900), HEADER_LIMIT),
            Ok(Duration::from_millis(100))
        );
        assert_eq!(remaining_read_budget(HEADER_LIMIT, HEADER_LIMIT), Err(408));
        assert_eq!(
            remaining_read_budget(Duration::from_secs(9), REQUEST_LIMIT),
            Err(408)
        );
    }

    #[test]
    fn fixed_fixture_parity_across_cli_api_and_browser_form()
    -> Result<(), Box<dyn std::error::Error>> {
        fn body<'a>(response: &'a str, mime: &str) -> Result<&'a str, Box<dyn std::error::Error>> {
            let (header, content) = response
                .split_once("\r\n\r\n")
                .ok_or("missing HTTP header terminator")?;
            assert!(header.starts_with("HTTP/1.1 200 OK\r\n"));
            assert!(header.contains(&format!("Content-Type: {mime}; charset=utf-8")));
            assert!(header.contains("Cache-Control: no-store"));
            assert!(header.contains("X-Content-Type-Options: nosniff"));
            let length = header
                .lines()
                .find_map(|line| line.strip_prefix("Content-Length: "))
                .ok_or("missing Content-Length")?
                .parse::<usize>()?;
            assert_eq!(content.len(), length);
            Ok(content)
        }

        fn get(path: &str) -> Result<String, Box<dyn std::error::Error>> {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let addr = listener.local_addr()?;
            let mut client = TcpStream::connect(addr)?;
            client.set_read_timeout(Some(Duration::from_secs(3)))?;
            write!(client, "GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n")?;
            handle(listener.accept()?.0, &addr.to_string())?;
            let mut response = String::new();
            client.read_to_string(&mut response)?;
            Ok(response)
        }

        let page = get("/")?;
        let markup = body(&page, HTML)?;
        assert!(markup.contains("action=\"/report\""));
        assert!(markup.contains("enctype=\"text/plain\""));
        let example = get("/example")?;
        let input = body(&example, JSON)?;
        assert_eq!(input, include_str!("fixtures/case.json"));
        let expected: serde_json::Value =
            serde_json::from_str(include_str!("fixtures/expected.json"))?;

        let mut cli_json = Vec::new();
        crate::cli::run(std::iter::empty(), input.as_bytes(), &mut cli_json)?;
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&cli_json)?,
            expected
        );
        let api = exchange("/compare", "", JSON, input);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(body(&api, JSON)?)?,
            expected
        );

        let mut cli_html = Vec::new();
        crate::cli::run(
            ["--html".into()].into_iter(),
            input.as_bytes(),
            &mut cli_html,
        )?;
        assert_eq!(cli_html.as_slice(), include_bytes!("fixtures/sample.html"));
        // The browser converts newlines in text/plain form values to CRLF.
        let form = format!("data={}\r\n", input.replace('\n', "\r\n"));
        let report = exchange("/report", "", "text/plain", &form);
        assert_eq!(body(&report, HTML)?.as_bytes(), cli_html.as_slice());
        assert_eq!(body(&report, HTML)?, include_str!("fixtures/sample.html"));

        let mut rejected = Vec::new();
        assert!(crate::cli::run(std::iter::empty(), b"[]".as_slice(), &mut rejected).is_err());
        assert!(rejected.is_empty());
        assert!(exchange("/compare", "", JSON, "[]").starts_with("HTTP/1.1 422 "));
        assert!(exchange("/report", "", "text/plain", "data=[]\r\n").starts_with("HTTP/1.1 422 "));
        Ok(())
    }
}
