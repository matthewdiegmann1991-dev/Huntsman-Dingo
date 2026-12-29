//! Loopback service discovery and bounded HTTP health probing.
use std::{io::{Read, Write}, net::{SocketAddr, TcpStream}, time::Duration};
const PROBE_TIMEOUT: Duration = Duration::from_millis(350);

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

pub(super) fn http_status(response: &[u8]) -> Option<u16> {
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

fn loopback_health(tool: &LocalTool) -> String {
    let address = SocketAddr::from(([127, 0, 0, 1], tool.port));
    let status = match TcpStream::connect_timeout(&address, PROBE_TIMEOUT) {
        Ok(mut stream) => {
            let _ = stream.set_read_timeout(Some(PROBE_TIMEOUT));
            let request = format!(
                "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
                tool.path, tool.port
            );
            if stream.write_all(request.as_bytes()).is_ok() {
                let mut response = [0u8; 256];
                let mut n = 0;
                while n < response.len() && !response[..n].windows(2).any(|pair| pair == b"\r\n") {
                    match stream.read(&mut response[n..]) {
                        Ok(0) => break,
                        Ok(read) => n += read,
                        Err(_) => return tool_status(tool, "offline"),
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
    };
    tool_status(tool, status)
}

fn tool_status(tool: &LocalTool, status: &str) -> String {
    format!(
        "{{\"name\":\"{}\",\"status\":\"{status}\",\"url\":\"http://127.0.0.1:{}/\"}}",
        tool.name, tool.port
    )
}

pub(super) fn local_tools(core_port: u16) -> String {
    let mut tools = Vec::with_capacity(LOCAL_TOOLS.len() + 1);
    tools.push(format!(
        "{{\"name\":\"HUNTSMAN-Dingo\",\"status\":\"ready\",\"url\":\"http://127.0.0.1:{core_port}/\"}}"
    ));
    tools.extend(LOCAL_TOOLS.iter().map(loopback_health));
    format!("{{\"tools\":[{}]}}", tools.join(","))
}
