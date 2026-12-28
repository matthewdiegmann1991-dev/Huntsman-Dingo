// Compile and exercise the exact standalone local checkpoint engine.
// All fixture data is synthetic; no network or private evidence is required.
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

type TestResult<T> = Result<T, Box<dyn std::error::Error>>;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> TestResult<Self> {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "huntsman-checkpoint-ci-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn checked(command: &mut Command) -> TestResult<()> {
    let output = command.output()?;
    assert!(
        output.status.success(),
        "command {command:?} failed: {}\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    Ok(())
}

fn sha256(path: &Path) -> TestResult<String> {
    let output = Command::new("sha256sum").arg(path).output()?;
    assert!(output.status.success(), "sha256sum failed");
    let text = String::from_utf8(output.stdout)?;
    let digest = text
        .split_whitespace()
        .next()
        .ok_or_else(|| io::Error::other("missing SHA-256"))?;
    assert_eq!(digest.len(), 64);
    Ok(digest.to_owned())
}

#[test]
fn exact_checkpoint_engine_compiles_and_self_tests() -> TestResult<()> {
    let scratch = Scratch::new()?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = root.join("../../scripts/knowledge-checkpoint.rs");
    assert_eq!(
        sha256(&source)?,
        "29bf5dd5f99c021f11c714d122f4badb84f64d4eb8dec5c33c7286a960766646"
    );
    checked(Command::new("sqlite3").arg("--version"))?;

    let tests = scratch.0.join("checkpoint-tests");
    checked(
        Command::new("rustc")
            .args(["--edition=2021", "--test"])
            .arg(&source)
            .arg("-o")
            .arg(&tests),
    )?;
    checked(&mut Command::new(&tests))?;

    let binary = scratch.0.join("checkpoint");
    checked(
        Command::new("rustc")
            .args(["--edition=2021", "-C", "opt-level=2"])
            .arg(&source)
            .arg("-o")
            .arg(&binary),
    )?;

    let fixture = scratch.0.join("synthetic.sqlite");
    {
        let db = rusqlite::Connection::open(&fixture)?;
        db.execute_batch(include_str!("fixtures/knowledge_checkpoint.sql"))?;
    }
    let original = sha256(&fixture)?;
    checked(
        Command::new(&binary)
            .arg("self-test")
            .arg(&fixture)
            .arg(&original),
    )?;
    assert_eq!(sha256(&fixture)?, original);
    Ok(())
}
