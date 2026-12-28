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

fn exact_source() -> TestResult<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = root.join("../../scripts/knowledge-checkpoint.rs");
    assert_eq!(
        sha256(&source)?,
        "e6a20880f073d305e354220b00d77da86e25ad1ca8cf29b0bdd5ac070f1bf62f"
    );
    checked(Command::new("sqlite3").arg("--version"))?;
    Ok(source)
}

fn build_release(scratch: &Scratch, source: &Path) -> TestResult<PathBuf> {
    let binary = scratch.0.join("checkpoint");
    checked(
        Command::new("rustc")
            .args(["--edition=2021", "-C", "opt-level=2"])
            .arg(source)
            .arg("-o")
            .arg(&binary),
    )?;
    Ok(binary)
}

fn fixture(path: &Path) -> TestResult<()> {
    let db = rusqlite::Connection::open(path)?;
    db.execute_batch(include_str!("fixtures/knowledge_checkpoint.sql"))?;
    Ok(())
}

fn rejected(command: &mut Command, diagnostic: &str) -> TestResult<()> {
    let output = command.output()?;
    assert_eq!(
        output.status.code(),
        Some(1),
        "expected controlled rejection: {command:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(diagnostic), "{command:?}: {stderr}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("PINNED_AUDIT=PASS"));
    assert!(!stdout.contains("INGEST=PASS"));
    assert!(!stdout.contains("TRANSITION=PASS"));
    Ok(())
}

#[test]
fn exact_checkpoint_engine_compiles_and_self_tests() -> TestResult<()> {
    let scratch = Scratch::new()?;
    let source = exact_source()?;
    let tests = scratch.0.join("checkpoint-tests");
    checked(
        Command::new("rustc")
            .args(["--edition=2021", "--test"])
            .arg(&source)
            .arg("-o")
            .arg(&tests),
    )?;
    checked(&mut Command::new(&tests))?;

    let binary = build_release(&scratch, &source)?;
    let fixture_path = scratch.0.join("synthetic.sqlite");
    fixture(&fixture_path)?;
    let original = sha256(&fixture_path)?;
    checked(
        Command::new(&binary)
            .arg("self-test")
            .arg(&fixture_path)
            .arg(&original),
    )?;
    assert_eq!(sha256(&fixture_path)?, original);
    Ok(())
}

#[test]
fn rejects_re_pinned_evidence_and_receipt_mutations() -> TestResult<()> {
    let scratch = Scratch::new()?;
    let binary = build_release(&scratch, &exact_source()?)?;
    let mutations = [
        (
            "payload",
            "UPDATE evidence SET content=X'616264';",
            "stored object checksum or length mismatch",
        ),
        (
            "receipt",
            "UPDATE preservation_receipt SET sha256=printf('%064d',0);",
            "checkpoint receipt inconsistent with evidence",
        ),
        (
            "missing",
            "DELETE FROM preservation_receipt;",
            "missing iteration-006 evidence receipt",
        ),
        (
            "trigger",
            "CREATE TRIGGER synthetic_trigger AFTER INSERT ON local_artifact BEGIN SELECT 1; END;",
            "unexpected trigger or virtual table",
        ),
        (
            "generation",
            "DELETE FROM graph_generation;",
            "missing generation-007 receipt",
        ),
        (
            "contradictory",
            "INSERT INTO local_artifact VALUES('ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',3,X'616263','2000-01-01T00:00:00Z','UNKNOWN');
             INSERT INTO snapshot_import_receipt VALUES(1,printf('%064d',0),'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',1,'2000-01-01T00:00:00Z','LOCAL_INTEGRITY_ONLY');
             INSERT INTO snapshot_import_receipt SELECT 2,parent_sha256,artifact_sha256,inserted,recorded_utc,assurance FROM snapshot_import_receipt WHERE sequence=1;",
            "contradictory insertion history",
        ),
    ];
    for (name, sql, diagnostic) in mutations {
        let path = scratch.0.join(format!("{name}.sqlite"));
        fixture(&path)?;
        {
            let db = rusqlite::Connection::open(&path)?;
            db.execute_batch(sql)?;
            let integrity: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
            assert_eq!(integrity, "ok", "{name}");
        }
        // Re-pin the modified bytes: a digest alone must not bypass the audit.
        let digest = sha256(&path)?;
        rejected(
            Command::new(&binary).arg("audit").arg(&path).arg(&digest),
            diagnostic,
        )?;
        assert_eq!(sha256(&path)?, digest, "{name}: input was modified");
    }
    Ok(())
}

#[test]
fn rejects_all_sqlite_sidecars_without_touching_input() -> TestResult<()> {
    let scratch = Scratch::new()?;
    let binary = build_release(&scratch, &exact_source()?)?;
    let path = scratch.0.join("sealed.sqlite");
    fixture(&path)?;
    let digest = sha256(&path)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = scratch.0.join(format!("sealed.sqlite{suffix}"));
        fs::write(&sidecar, b"synthetic sidecar")?;
        rejected(
            Command::new(&binary).arg("audit").arg(&path).arg(&digest),
            "SQLite sidecar exists; close/checkpoint the writer first",
        )?;
        assert_eq!(sha256(&path)?, digest);
        assert_eq!(fs::read(&sidecar)?, b"synthetic sidecar");
        fs::remove_file(sidecar)?;
    }
    checked(Command::new(&binary).arg("audit").arg(&path).arg(&digest))?;
    assert_eq!(sha256(&path)?, digest);
    Ok(())
}

fn ingest_command(
    binary: &Path,
    parent: &Path,
    parent_digest: &str,
    artifact: &Path,
    artifact_digest: &str,
    successor: &Path,
) -> Command {
    let mut cmd = Command::new(binary);
    cmd.arg("ingest")
        .arg(parent)
        .arg(parent_digest)
        .arg(artifact)
        .arg(artifact_digest)
        .arg(successor);
    cmd
}

#[test]
fn enforces_artifact_bounds_and_preserves_existing_outputs() -> TestResult<()> {
    const LIMIT: usize = 2 * 1024 * 1024;
    let scratch = Scratch::new()?;
    let binary = build_release(&scratch, &exact_source()?)?;
    let parent = scratch.0.join("parent.sqlite");
    fixture(&parent)?;
    let digest = sha256(&parent)?;
    let artifact = scratch.0.join("artifact.bin");
    let successor = scratch.0.join("successor.sqlite");
    for size in [0, LIMIT + 1] {
        fs::write(&artifact, vec![b'x'; size])?;
        let artifact_digest = sha256(&artifact)?;
        rejected(
            &mut ingest_command(
                &binary,
                &parent,
                &digest,
                &artifact,
                &artifact_digest,
                &successor,
            ),
            "artifact outside 1..2097152 bytes",
        )?;
        assert!(!successor.exists());
        assert_eq!(sha256(&parent)?, digest);
    }
    fs::write(&artifact, vec![b'x'; LIMIT])?;
    let artifact_digest = sha256(&artifact)?;
    checked(&mut ingest_command(
        &binary,
        &parent,
        &digest,
        &artifact,
        &artifact_digest,
        &successor,
    ))?;
    let successor_digest = sha256(&successor)?;
    checked(
        Command::new(&binary)
            .arg("audit")
            .arg(&successor)
            .arg(&successor_digest),
    )?;
    {
        let db = rusqlite::Connection::open_with_flags(
            &successor,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let (size, length): (i64, i64) = db.query_row(
            "SELECT byte_count,length(content) FROM local_artifact WHERE sha256=?1",
            [&artifact_digest],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!((size, length), (LIMIT as i64, LIMIT as i64));
        let inserted: i64 = db.query_row(
            "SELECT inserted FROM snapshot_import_receipt WHERE artifact_sha256=?1 AND parent_sha256=?2",
            [&artifact_digest, &digest],
            |r| r.get(0),
        )?;
        assert_eq!(inserted, 1);
    }
    rejected(
        &mut ingest_command(
            &binary,
            &parent,
            &digest,
            &artifact,
            &artifact_digest,
            &successor,
        ),
        "successor already exists; refusing overwrite",
    )?;
    assert_eq!(sha256(&successor)?, successor_digest);
    #[cfg(unix)]
    {
        let link = scratch.0.join("dangling.sqlite");
        let target = scratch.0.join("absent.sqlite");
        std::os::unix::fs::symlink(&target, &link)?;
        rejected(
            &mut ingest_command(
                &binary,
                &parent,
                &digest,
                &artifact,
                &artifact_digest,
                &link,
            ),
            "successor already exists; refusing overwrite",
        )?;
        assert_eq!(fs::read_link(&link)?, target);
        assert!(!target.exists());
    }
    assert_eq!(sha256(&parent)?, digest);
    assert_eq!(sha256(&artifact)?, artifact_digest);
    Ok(())
}

#[test]
fn rejects_incomplete_or_reordered_import_history() -> TestResult<()> {
    const OBJECT: &str = "INSERT INTO local_artifact VALUES('ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',3,X'616263','2000-01-01T00:00:00Z','UNKNOWN');";
    const RECEIPT: &str = "INSERT INTO snapshot_import_receipt VALUES(1,printf('%064d',0),'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',1,'2000-01-01T00:00:00Z','LOCAL_INTEGRITY_ONLY');";
    let scratch = Scratch::new()?;
    let binary = build_release(&scratch, &exact_source()?)?;
    let cases = [
        (
            "orphan",
            "",
            false,
            "missing or out-of-order first insertion receipt",
        ),
        (
            "duplicate-only",
            "UPDATE snapshot_import_receipt SET inserted=0;",
            true,
            "missing or out-of-order first insertion receipt",
        ),
        (
            "out-of-order",
            "UPDATE snapshot_import_receipt SET sequence=2;
             INSERT INTO snapshot_import_receipt SELECT 1,parent_sha256,artifact_sha256,0,recorded_utc,assurance FROM snapshot_import_receipt WHERE sequence=2;",
            true,
            "missing or out-of-order first insertion receipt",
        ),
        (
            "gap",
            "UPDATE snapshot_import_receipt SET sequence=2;",
            true,
            "non-contiguous import receipt sequence",
        ),
        (
            "negative",
            "UPDATE snapshot_import_receipt SET sequence=-1;",
            true,
            "non-contiguous import receipt sequence",
        ),
    ];
    for (name, mutation, has_receipt, diagnostic) in cases {
        let path = scratch.0.join(format!("{name}.sqlite"));
        fixture(&path)?;
        {
            let db = rusqlite::Connection::open(&path)?;
            db.execute_batch(OBJECT)?;
            if has_receipt {
                db.execute_batch(RECEIPT)?;
            }
            db.execute_batch(mutation)?;
            let integrity: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
            assert_eq!(integrity, "ok", "{name}");
        }
        let digest = sha256(&path)?;
        rejected(
            Command::new(&binary).arg("audit").arg(&path).arg(&digest),
            diagnostic,
        )?;
        assert_eq!(sha256(&path)?, digest);
    }
    // Positive control: a first insertion followed by a duplicate is valid.
    let good = scratch.0.join("valid-history.sqlite");
    fixture(&good)?;
    {
        let db = rusqlite::Connection::open(&good)?;
        db.execute_batch(OBJECT)?;
        db.execute_batch(RECEIPT)?;
        db.execute_batch("INSERT INTO snapshot_import_receipt SELECT 2,parent_sha256,artifact_sha256,0,recorded_utc,assurance FROM snapshot_import_receipt WHERE sequence=1;")?;
    }
    let digest = sha256(&good)?;
    checked(Command::new(&binary).arg("audit").arg(&good).arg(&digest))?;
    assert_eq!(sha256(&good)?, digest);
    Ok(())
}

fn runner_directory(output: &[u8], scratch: &Scratch) -> TestResult<PathBuf> {
    let text = String::from_utf8(output.to_vec())?;
    let directory = text
        .lines()
        .find_map(|line| line.strip_prefix("DIRECTORY="))
        .ok_or_else(|| io::Error::other("runner omitted evidence directory"))?;
    let directory = PathBuf::from(directory).canonicalize()?;
    let expected_parent = scratch.0.canonicalize()?;
    assert_eq!(directory.parent(), Some(expected_parent.as_path()));
    checked(
        Command::new("sha256sum")
            .current_dir(&directory)
            .args(["-c", "EVIDENCE.sha256"]),
    )?;
    Ok(directory)
}

#[test]
fn native_runner_preserves_receipts_and_rejects_bad_source_pin() -> TestResult<()> {
    let scratch = Scratch::new()?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let runner = root.join("scripts/knowledge-checkpoint-native.sh");
    let output = Command::new("bash")
        .arg(&runner)
        .arg("--local")
        .arg(&root)
        .env("HUNTSMAN_ACCEPTANCE_PARENT", &scratch.0)
        .output()?;
    assert!(
        output.status.success(),
        "runner failed: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("CHECKPOINT_ACCEPTANCE=PASS"));
    assert!(stdout.contains("EVIDENCE_MANIFEST=PASS"));
    let directory = runner_directory(&output.stdout, &scratch)?;
    let results = fs::read_to_string(directory.join("RESULT.tsv"))?;
    let self_test_log = fs::read_to_string(directory.join("logs/self_test.log"))?;
    assert_eq!(self_test_log.matches("TRANSITION=PASS").count(), 2);
    let unit_log = fs::read_to_string(directory.join("logs/unit_tests.log"))?;
    assert!(unit_log.contains("concurrent_publication_has_one_winner ... ok"));
    for gate in [
        "input_integrity",
        "unit_tests",
        "compile_release",
        "self_test",
        "valid_history",
        "final_parent_integrity",
        "final_input_integrity",
    ] {
        assert!(results.contains(&format!("{gate}\tPASS\t0\t")));
    }
    for gate in ["orphan", "duplicate_only", "reordered", "gap", "negative"] {
        assert!(results.contains(&format!("{gate}\tPASS\t1\t")));
    }
    assert!(fs::read_to_string(directory.join("ACCEPTANCE.txt"))?.starts_with("status=PASS\n"));

    let bad_root = scratch.0.join("bad-source");
    let scripts = bad_root.join("scripts");
    let fixtures = bad_root.join("crates/huntsman-dingo/tests/fixtures");
    fs::create_dir_all(&scripts)?;
    fs::create_dir_all(&fixtures)?;
    fs::write(
        scripts.join("knowledge-checkpoint.rs"),
        b"synthetic invalid source",
    )?;
    fs::copy(
        root.join("crates/huntsman-dingo/tests/fixtures/knowledge_checkpoint.sql"),
        fixtures.join("knowledge_checkpoint.sql"),
    )?;
    let rejected = Command::new("bash")
        .arg(&runner)
        .arg("--local")
        .arg(&bad_root)
        .env("HUNTSMAN_ACCEPTANCE_PARENT", &scratch.0)
        .output()?;
    assert_eq!(rejected.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&rejected.stdout);
    assert!(stdout.contains("CHECKPOINT_ACCEPTANCE=FAIL"));
    assert!(stdout.contains("EVIDENCE_MANIFEST=PASS"));
    let directory = runner_directory(&rejected.stdout, &scratch)?;
    let results = fs::read_to_string(directory.join("RESULT.tsv"))?;
    assert!(results.contains("input_integrity\tFAIL\t1\t"));
    assert!(!results.contains("compile_tests"));
    assert!(!directory.join("tests").exists());
    assert!(fs::read_to_string(directory.join("ACCEPTANCE.txt"))?.starts_with("status=FAIL\n"));
    Ok(())
}

fn transition_command(
    binary: &Path,
    parent: &Path,
    parent_digest: &str,
    successor: &Path,
    successor_digest: &str,
) -> Command {
    let mut cmd = Command::new(binary);
    cmd.arg("verify-transition")
        .arg(parent)
        .arg(parent_digest)
        .arg(successor)
        .arg(successor_digest);
    cmd
}

#[test]
fn verifies_pinned_transitions_and_rejects_rehashed_changes() -> TestResult<()> {
    let scratch = Scratch::new()?;
    let binary = build_release(&scratch, &exact_source()?)?;
    let parent = scratch.0.join("transition-parent.sqlite");
    fixture(&parent)?;
    {
        let db = rusqlite::Connection::open(&parent)?;
        db.execute_batch(
            "CREATE TABLE synthetic_extra(label TEXT COLLATE NOCASE, value BLOB);
             INSERT INTO synthetic_extra VALUES('Alpha',X'61'),('Alpha',X'61'),('other',X'62');",
        )?;
    }
    let original = sha256(&parent)?;
    let artifact = scratch.0.join("object.bin");
    fs::write(&artifact, b"synthetic transition")?;
    let object = sha256(&artifact)?;
    let first = scratch.0.join("transition-first.sqlite");
    let second = scratch.0.join("transition-second.sqlite");
    checked(&mut ingest_command(
        &binary, &parent, &original, &artifact, &object, &first,
    ))?;
    let first_digest = sha256(&first)?;
    checked(&mut ingest_command(
        &binary,
        &first,
        &first_digest,
        &artifact,
        &object,
        &second,
    ))?;
    let second_digest = sha256(&second)?;
    checked(&mut transition_command(
        &binary,
        &parent,
        &original,
        &first,
        &first_digest,
    ))?;
    checked(&mut transition_command(
        &binary,
        &first,
        &first_digest,
        &second,
        &second_digest,
    ))?;
    rejected(
        &mut transition_command(&binary, &parent, &original, &second, &second_digest),
        "transition requires exactly one appended import receipt",
    )?;

    let mutations = [
        (
            "case-change",
            "UPDATE synthetic_extra SET label='alpha' WHERE label='Alpha';",
            "transition changed previously preserved rows",
        ),
        (
            "multiplicity",
            "DELETE FROM synthetic_extra WHERE rowid=1;",
            "transition changed previously preserved rows",
        ),
        (
            "schema",
            "CREATE TABLE extra_table(x INTEGER);",
            "transition changed database schema",
        ),
        (
            "metadata",
            "PRAGMA user_version=29;",
            "transition changed database metadata",
        ),
        (
            "parent-link",
            "UPDATE snapshot_import_receipt SET parent_sha256=printf('%064d',0) WHERE sequence=2;",
            "transition receipt does not bind the pinned predecessor",
        ),
        (
            "history",
            "UPDATE snapshot_import_receipt SET recorded_utc='2001-01-01T00:00:00Z' WHERE sequence=1;",
            "transition changed previously preserved rows",
        ),
    ];
    for (name, sql, diagnostic) in mutations {
        let altered = scratch.0.join(format!("{name}.sqlite"));
        fs::copy(&second, &altered)?;
        {
            let db = rusqlite::Connection::open(&altered)?;
            db.execute_batch(sql)?;
        }
        let digest = sha256(&altered)?;
        // Each alteration is individually self-consistent under the V4 audit.
        checked(
            Command::new(&binary)
                .arg("audit")
                .arg(&altered)
                .arg(&digest),
        )?;
        rejected(
            &mut transition_command(&binary, &first, &first_digest, &altered, &digest),
            diagnostic,
        )?;
        assert_eq!(sha256(&altered)?, digest);
    }
    assert_eq!(sha256(&parent)?, original);
    assert_eq!(sha256(&first)?, first_digest);
    assert_eq!(sha256(&second)?, second_digest);
    Ok(())
}
