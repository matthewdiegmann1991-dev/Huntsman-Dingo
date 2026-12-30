#![cfg(unix)]
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::DirBuilderExt;
use std::process::{Command, Stdio};

#[test]
fn case_replay_export_and_rejection() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("dingo-org-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let call = |args: &[&str], input: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_huntsman-dingo"))
            .env("HUNTSMAN_INVESTIGATIONS_DB", dir.join("cases.db"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut pipe = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
        pipe.write_all(input)?;
        drop(pipe);
        child.wait_with_output()
    };
    let fixture = br#"{"organisation":"Demo","records":[
      {"url":"https://a.example/?one=1&two=2","field":"abn","value":"51 824 753 556","observed_unix":1}
    ]}
"#;
    let created = call(&["investigation-create", "Demo"], &[])?;
    assert!(created.status.success());
    let cmd = ["organisation-audit", "1"];
    for _ in 0..2 {
        assert!(call(&cmd, fixture)?.status.success());
    }
    assert!(!call(&cmd, b"{}")?.status.success());
    let history = call(&["organisation-history", "1"], &[])?;
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&history.stdout)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["invalid_abns"], 0);
    let export = call(&["organisation-export", "1", "1"], &[])?;
    assert_eq!(export.stdout, fixture);
    let wrong_case = call(&["organisation-export", "2", "1"], &[])?;
    assert!(!wrong_case.status.success());
    assert!(wrong_case.stdout.is_empty());
    fs::remove_dir_all(dir)?;
    Ok(())
}
