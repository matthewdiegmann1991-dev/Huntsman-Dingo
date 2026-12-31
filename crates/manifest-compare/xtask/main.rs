#![forbid(unsafe_code)]
use std::fs;
use std::io::{self, Write};
use std::path::Path;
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

fn validate_root(root: &Path) -> io::Result<()> {
    if !root.join("Cargo.toml").is_file()
        || !root.join("Cargo.lock").is_file()
        || !root
            .join("crates/manifest-compare/xtask/Cargo.toml")
            .is_file()
    {
        return Err(io::Error::other("run from the canonical workspace root"));
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let fixtures_only = std::env::args_os().skip(1).eq(["gate", "fixtures"]);
    if !fixtures_only && !std::env::args_os().skip(1).eq(["gate", "full"]) {
        return Err(io::Error::other(
            "usage: cargo run --locked -p xtask -- gate full | <release>/xtask gate fixtures",
        ));
    }
    let root = std::env::current_dir()?;
    validate_root(&root)?;
    let target = root.join("target").join("verification");
    eprintln!("Workspace {root:?} target {target:?}");
    if fixtures_only {
        let executable = std::env::current_exe()?;
        let directory = executable
            .parent()
            .ok_or_else(|| io::Error::other("missing executable directory"))?;
        release_fixtures(&root, directory)?;
        println!("RELEASE_FIXTURES_PASS");
        return Ok(());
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
    release_fixtures(&root, &target.join("release"))?;
    println!("PASS workspace build gates and release fixtures. Runtime acceptance is separate.");
    Ok(())
}

fn release_fixtures(root: &Path, directory: &Path) -> io::Result<()> {
    let fixtures = root.join("crates/manifest-compare/fixtures");
    let input = fs::read(fixtures.join("case.json"))?;
    let expected_html = fs::read(fixtures.join("sample.html"))?;
    let expected_json: serde_json::Value =
        serde_json::from_slice(&fs::read(fixtures.join("expected.json"))?)?;
    if input.len() > 65536 {
        return Err(io::Error::other("fixture exceeds input limit"));
    }
    let program = directory.join(format!("manifest-compare{}", std::env::consts::EXE_SUFFIX));
    for html in [false, true] {
        let mut cmd = Command::new(&program);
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
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_root_and_fixtures() -> io::Result<()> {
        let member = Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = member.join("../../..").canonicalize()?;
        validate_root(&root)?;
        assert!(validate_root(member).is_err());
        let fixtures = root.join("crates/manifest-compare/fixtures");
        let legacy = root.join("crates/manifest-compare");
        for name in ["case.json", "expected.json", "sample.html"] {
            assert!(
                fixtures.join(name).is_file(),
                "fixture missing from canonical directory: {name}"
            );
            assert!(
                !legacy.join(name).exists(),
                "obsolete root-level fixture reintroduced: {name}"
            );
        }
        let input = fs::read(fixtures.join("case.json"))?;
        assert!(input.len() <= 65536);
        let _: serde_json::Value = serde_json::from_slice(&input)?;
        let _: serde_json::Value =
            serde_json::from_slice(&fs::read(fixtures.join("expected.json"))?)?;
        assert!(fs::read(fixtures.join("sample.html"))?.starts_with(b"<!doctype html>"));
        Ok(())
    }
}
