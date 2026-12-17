#![forbid(unsafe_code)]
use std::fs;
use std::io::{self, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

fn check(command: &mut Command) -> io::Result<()> {
    eprintln!("Running {command:?}");
    let start = Instant::now();
    let status = command.status()?;
    eprintln!("{status} elapsed_ms={}", start.elapsed().as_millis());
    if !status.success() {
        return Err(io::Error::other(format!("failed {command:?}")));
    }
    Ok(())
}

fn main() -> io::Result<()> {
    if !std::env::args_os().skip(1).eq(["gate", "full"]) {
        return Err(io::Error::other(
            "usage: cargo run --locked -p xtask -- gate full",
        ));
    }
    let root = std::env::current_dir()?;
    if !root.join("xtask/Cargo.toml").is_file() || !root.join("Cargo.lock").is_file() {
        return Err(io::Error::other("run from the extracted workspace root"));
    }
    let target = root.join("target").join("verification");
    eprintln!("Workspace {root:?} target {target:?}");
    let input = fs::read("case.json")?;
    let expected_html = fs::read("sample.html")?;
    let expected_json: serde_json::Value = serde_json::from_slice(&fs::read("expected.json")?)?;
    if input.len() > 65536 {
        return Err(io::Error::other("fixture exceeds input limit"));
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    for args in [
        "fmt --all --check",
        "metadata --locked --no-deps --format-version 1",
        "check --workspace --all-targets --locked -j 1",
        "clippy --workspace --all-targets --locked -j 1 -- -D warnings",
        "test --workspace --locked -j 1",
        "build --workspace --release --locked -j 1",
    ] {
        let mut cmd = Command::new(&cargo);
        cmd.env("CARGO_TARGET_DIR", &target);
        cmd.args(args.split_ascii_whitespace());
        if args.starts_with("metadata") {
            cmd.stdout(Stdio::null());
        }
        check(&mut cmd)?;
    }
    for html in [false, true] {
        let mut cmd = Command::new(&cargo);
        cmd.env("CARGO_TARGET_DIR", &target);
        cmd.args([
            "run",
            "--locked",
            "--release",
            "-p",
            "manifest-compare",
            "--",
        ]);
        if html {
            cmd.arg("--html");
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("stdin unavailable"))?
            .write_all(&input)?;
        let out = child.wait_with_output()?;
        eprintln!("{cmd:?} {}", out.status);
        if !out.status.success() {
            return Err(io::Error::other("release run failed"));
        }
        if html {
            if out.stdout != expected_html {
                return Err(io::Error::other("HTML mismatch"));
            }
        } else {
            let actual: serde_json::Value = serde_json::from_slice(&out.stdout)?;
            if actual != expected_json {
                return Err(io::Error::other("JSON mismatch"));
            }
        }
    }
    println!("PASS host workspace and release fixtures. Physical device checks are separate.");
    Ok(())
}
