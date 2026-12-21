#![forbid(unsafe_code)]

use db::investigations;
use http::{DEFAULT_PORT, STATUS, serve};
use importers::incident;
use std::env;
use std::io::{self, Error, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

const ADDRESS: &str = "127.0.0.1:18865";

fn owner() -> Option<u32> {
    let mut conn =
        TcpStream::connect_timeout(&ADDRESS.parse().ok()?, Duration::from_millis(300)).ok()?;
    conn.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    conn.write_all(b"GET /api/service HTTP/1.1\r\nHost: 127.0.0.1:18865\r\n\r\n")
        .ok()?;
    let mut text = String::new();
    conn.take(4096).read_to_string(&mut text).ok()?;
    text.split_once("\r\n\r\n")?.1.trim().parse().ok()
}

fn service(action: &str) -> io::Result<()> {
    let dir = install::root()?;
    let pid = dir.join("service.pid");
    let stop = dir.join("stop");
    let current = owner();
    let recorded = std::fs::read_to_string(&pid)
        .ok()
        .and_then(|s| s.parse::<u32>().ok());
    match action {
        "start" => {
            if let Some(id) = current {
                if Some(id) == recorded {
                    return Ok(());
                }
                return Err(Error::other("port 18865 already occupied"));
            }
            if stop.try_exists()? {
                std::fs::remove_file(&stop)?;
            }
            let mut child = Command::new(env::current_exe()?)
                .arg("managed-serve")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            for _ in 0..60 {
                if child.try_wait()?.is_some() {
                    return Err(Error::other("service exited during startup"));
                }
                if owner() == Some(child.id()) {
                    std::fs::write(pid, child.id().to_string())?;
                    println!("http://{ADDRESS}");
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
            Err(Error::other("service startup timed out"))
        }
        "stop" => {
            if current.is_none() || current != recorded {
                return Err(Error::other("no matching managed service"));
            }
            std::fs::write(&stop, b"stop")?;
            for _ in 0..50 {
                let _ = TcpStream::connect(ADDRESS);
                std::thread::sleep(Duration::from_millis(50));
                if TcpStream::connect(ADDRESS).is_err() {
                    std::fs::remove_file(pid)?;
                    return Ok(());
                }
            }
            Err(Error::other("shutdown not confirmed"))
        }
        "managed-serve" => {
            #[cfg(target_os = "android")]
            let _ = Command::new("termux-wake-lock").status();
            let result = http::serve_until(18865, || stop.exists());
            #[cfg(target_os = "android")]
            let _ = Command::new("termux-wake-unlock").status();
            result
        }
        _ => Err(Error::other("invalid service operation")),
    }
}

fn export(id: &str, format: &str) -> Result<(), String> {
    let case = id.parse::<u64>().map_err(|_| "invalid case")?;
    let graph = investigations::with_db(false, |db| {
        graph::api::persisted_incident_graph(db, case, Some(256), Some(512))
    })
    .map_err(|e| e.to_string())?
    .ok_or("unknown investigation")?;
    let (body, hash) = graph::export::render(&graph, format)?;
    io::stdout()
        .write_all(body.as_bytes())
        .map_err(|e| e.to_string())?;
    eprintln!("{hash}  case-{case}.{format}");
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
pub fn run(a: &[String]) -> Result<(), String> {
    let local = match a {
        [c, flag] if c == "status" && flag == "--service" => {
            let pid = owner().ok_or("service unavailable on 18865")?;
            println!("http://{ADDRESS} pid={pid}");
            Ok(())
        }
        [c] if c == "doctor" => install::doctor(),
        [c, flag] if c == "install" && flag == "--boot" => env::current_exe()
            .and_then(|p| install::install(&p))
            .and_then(|_| install::enable_boot()),
        [c] if c == "install" => env::current_exe().and_then(|p| install::install(&p)),
        [c, file] if c == "update" => install::install(Path::new(file)),
        [c] if c == "backup" => install::backup().map(|p| println!("{}", p.display())),
        [c, file] if c == "restore" => install::restore(file),
        [c] if matches!(c.as_str(), "start" | "stop" | "managed-serve") => service(c),
        [c, id, format] if c == "export" => return export(id, format),
        _ => return legacy(a),
    };
    local.map_err(|e| e.to_string())
}

fn legacy(a: &[String]) -> Result<(), String> {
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
        [c, id] if matches!(c.as_str(), "incident-import-hibp" | "incident-import-owned" | "incident-import-catalogue" | "incident-import-stix" | "incident-import-page" | "incident-import-ecs" | "incident-import-cef" | "incident-import-ocsf") => incident::import(id, c),
        [c, title] if c == "investigation-create" => {
            let id = investigations::create(title).map_err(|e| e.to_string())?;
            println!("{id}");
            Ok(())
        }
        [c, h] if c == "resolve" => {
            for ip in resolve(h)? {
                println!("{ip}")
            }
            Ok(())
        }
        _ => Err("usage: huntsman-dingo start | stop | status [--service] | doctor | install [--boot] | backup | restore <filename> | update <trusted-local-binary> | export <case> <json|csv|dot|graphml> | serve [port] | resolve <hostname> | investigation-create <title> | incident-import-hibp <case-id> | incident-import-owned <case-id> | incident-import-catalogue <case-id> | incident-import-stix <case-id> | incident-import-page <case-id> | incident-import-ecs <case-id> | incident-import-cef <case-id> | incident-import-ocsf <case-id>".into()),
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
}
