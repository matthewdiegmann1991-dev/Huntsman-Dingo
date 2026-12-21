#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;
use std::process::Command;

#[test]
fn private_install_and_recovery() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!("hd-install-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let source = Path::new(env!("CARGO_BIN_EXE_huntsman-dingo"));
    let target = root.join("bin/huntsman-dingo");
    let dir = root.join("var/lib/huntsman-dingo");
    let command = |exe: &Path, args: &[&str]| {
        Command::new(exe)
            .args(args)
            .env("PREFIX", &root)
            .env("HOME", &root)
            .env_remove("HUNTSMAN_INVESTIGATIONS_DB")
            .output()
    };
    let run = |args: &[&str]| -> std::io::Result<String> {
        let result = command(&target, args)?;
        assert!(result.status.success(), "{args:?}: {result:?}");
        Ok(String::from_utf8_lossy(&result.stdout).trim().to_owned())
    };
    assert!(command(source, &["install"])?.status.success());
    let config = dir.join("credentials.env");
    assert_eq!(config.metadata()?.permissions().mode() & 0o777, 0o600);
    fs::write(&config, "LOCAL_TEST=1\n")?;
    assert_eq!(run(&["investigation-create", "Initial"])?, "1");
    let boot = root.join(".termux/boot/90-huntsman-dingo");
    assert!(!boot.exists());
    let previous = root.join("bin/.huntsman-dingo.previous");
    fs::write(&previous, b"previous")?;
    run(&["install"])?;
    assert_eq!(fs::read(&previous)?, b"previous");
    assert!(!boot.exists());
    run(&["install", "--boot"])?;
    run(&["install", "--boot"])?;
    assert_eq!(boot.metadata()?.permissions().mode() & 0o777, 0o700);
    fs::write(&boot, b"custom")?;
    let conflict = command(&target, &["install", "--boot"])?;
    assert!(!conflict.status.success());
    assert_eq!(fs::read(&boot)?, b"custom");
    assert_eq!(fs::read_to_string(config)?, "LOCAL_TEST=1\n");
    let snapshot = run(&["backup"])?;
    let name = Path::new(&snapshot)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("missing backup")?;
    assert_eq!(run(&["investigation-create", "Later"])?, "2");
    run(&["restore", name])?;
    assert_eq!(run(&["investigation-create", "Restored"])?, "2");
    let bad = command(&target, &["update", &snapshot])?;
    assert!(!bad.status.success());
    run(&["doctor"])?;
    run(&["start"])?;
    run(&["start"])?;
    run(&["stop"])?;
    fs::remove_dir_all(root)?;
    Ok(())
}
