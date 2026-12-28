#![forbid(unsafe_code)]

#[path = "provenance_history.rs"]
mod history;
#[path = "provenance_manifest.rs"]
mod manifest;
#[path = "publication.rs"]
mod publication;

use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

struct Sha256 {
    context: ring::digest::Context,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            context: ring::digest::Context::new(&ring::digest::SHA256),
        }
    }

    fn update(&mut self, input: &[u8]) {
        self.context.update(input);
    }

    fn finalize(self) -> [u8; 32] {
        let digest = self.context.finish();
        let mut output = [0u8; 32];
        output.copy_from_slice(digest.as_ref());
        output
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[(byte >> 4) as usize]));
        out.push(char::from(DIGITS[(byte & 0x0f) as usize]));
    }
    out
}

struct ChildGuard {
    child: Child,
    finished: bool,
}

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self {
            child,
            finished: false,
        }
    }

    fn wait_success(&mut self, label: &str) -> io::Result<()> {
        let status = self.child.wait()?;
        self.finished = true;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("{label} exited with {status}")))
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if !self.finished {
            if self.child.try_wait().ok().flatten().is_none() {
                let _ = self.child.kill();
            }
            let _ = self.child.wait();
            self.finished = true;
        }
    }
}

struct CatFileBatch {
    child: ChildGuard,
    stdin: Option<std::process::ChildStdin>,
    stdout: BufReader<std::process::ChildStdout>,
}

impl CatFileBatch {
    fn spawn(repo: &Path) -> io::Result<Self> {
        let child = Command::new("git")
            .args(["cat-file", "--batch"])
            .current_dir(repo)
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut child = ChildGuard::new(child);
        let stdin = child
            .child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("git cat-file stdin unavailable"))?;
        let stdout = child
            .child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("git cat-file stdout unavailable"))?;
        Ok(Self {
            child,
            stdin: Some(stdin),
            stdout: BufReader::new(stdout),
        })
    }

    fn hash_blob(&mut self, oid: &str) -> io::Result<[u8; 32]> {
        let input = self
            .stdin
            .as_mut()
            .ok_or_else(|| io::Error::other("git cat-file batch is closed"))?;
        writeln!(input, "{oid}")?;
        input.flush()?;

        let mut header = Vec::new();
        if self.stdout.read_until(b'\n', &mut header)? == 0 {
            return Err(io::Error::other("git cat-file returned no header"));
        }
        let fields: Vec<&[u8]> = header
            .split(|b| b.is_ascii_whitespace())
            .filter(|field| !field.is_empty())
            .collect();
        if fields.len() != 3 || fields[0] != oid.as_bytes() || fields[1] != b"blob" {
            return Err(io::Error::other(format!(
                "unexpected cat-file response for {oid}: {}",
                String::from_utf8_lossy(&header)
            )));
        }
        let size_text =
            std::str::from_utf8(fields[2]).map_err(|_| io::Error::other("non-UTF-8 blob size"))?;
        let mut remaining: u64 = size_text
            .parse()
            .map_err(|_| io::Error::other("invalid blob size"))?;

        let mut hasher = Sha256::new();
        let mut buffer = [0u8; 64 * 1024];
        while remaining > 0 {
            let take = usize::try_from(remaining.min(buffer.len() as u64))
                .map_err(|_| io::Error::other("blob chunk size overflow"))?;
            self.stdout.read_exact(&mut buffer[..take])?;
            hasher.update(&buffer[..take]);
            remaining -= take as u64;
        }
        let mut delimiter = [0u8; 1];
        self.stdout.read_exact(&mut delimiter)?;
        if delimiter[0] != b'\n' {
            return Err(io::Error::other("missing cat-file batch delimiter"));
        }
        Ok(hasher.finalize())
    }

    fn finish(mut self) -> io::Result<()> {
        drop(self.stdin.take());
        self.child.wait_success("git cat-file --batch")
    }
}

struct ObjectInventory {
    objects: u64,
    blobs: u64,
    object_fingerprint: String,
    blob_fingerprint: String,
    type_counts: BTreeMap<String, u64>,
    blob_matches: BTreeMap<String, String>,
}

fn scan_objects(repo: &Path, requested: &BTreeSet<String>) -> io::Result<ObjectInventory> {
    let inventory = Command::new("git")
        .args([
            "cat-file",
            "--batch-all-objects",
            "--batch-check=%(objectname) %(objecttype)",
        ])
        .current_dir(repo)
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut inventory = ChildGuard::new(inventory);
    let stdout = inventory
        .child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("object inventory stdout unavailable"))?;
    let mut lines = BufReader::new(stdout);
    let mut batch = CatFileBatch::spawn(repo)?;
    let mut objects = 0u64;
    let mut blobs = 0u64;
    let mut object_inventory_hasher = Sha256::new();
    let mut blob_inventory_hasher = Sha256::new();
    let mut object_type_counts = BTreeMap::<String, u64>::new();
    let mut blob_matches = BTreeMap::new();
    let mut line = Vec::new();

    loop {
        line.clear();
        if lines.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let fields: Vec<&[u8]> = line
            .split(|b| b.is_ascii_whitespace())
            .filter(|field| !field.is_empty())
            .collect();
        if fields.len() != 2 {
            return Err(io::Error::other("malformed Git object inventory row"));
        }
        let oid = std::str::from_utf8(fields[0])
            .map_err(|_| io::Error::other("non-ASCII Git object ID"))?;
        objects = objects
            .checked_add(1)
            .ok_or_else(|| io::Error::other("Git object count overflow"))?;
        let object_type = std::str::from_utf8(fields[1])
            .map_err(|_| io::Error::other("non-UTF-8 Git object type"))?;
        let type_count = object_type_counts
            .entry(object_type.to_owned())
            .or_default();
        *type_count = type_count
            .checked_add(1)
            .ok_or_else(|| io::Error::other("Git object type count overflow"))?;
        object_inventory_hasher.update(fields[0]);
        object_inventory_hasher.update(&[0]);
        object_inventory_hasher.update(fields[1]);
        object_inventory_hasher.update(b"\n");
        if fields[1] == b"blob" {
            blobs = blobs
                .checked_add(1)
                .ok_or_else(|| io::Error::other("Git blob count overflow"))?;
            let digest = batch.hash_blob(oid)?;
            if !requested.is_empty() {
                let hash = hex(&digest);
                if requested.contains(&hash) {
                    blob_matches.entry(hash).or_insert_with(|| oid.to_owned());
                }
            }
            blob_inventory_hasher.update(oid.as_bytes());
            blob_inventory_hasher.update(&[0]);
            blob_inventory_hasher.update(&digest);
        }
    }

    drop(lines);
    inventory.wait_success("git cat-file --batch-all-objects")?;
    batch.finish()?;
    Ok(ObjectInventory {
        objects,
        blobs,
        object_fingerprint: hex(&object_inventory_hasher.finalize()),
        blob_fingerprint: hex(&blob_inventory_hasher.finalize()),
        type_counts: object_type_counts,
        blob_matches,
    })
}

fn count_reachable_objects(repo: &Path) -> io::Result<u64> {
    let child = Command::new("git")
        .args([
            "rev-list",
            "--objects",
            "--no-object-names",
            "--all",
            "--reflog",
            "HEAD",
        ])
        .current_dir(repo)
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut child = ChildGuard::new(child);
    let stdout = child
        .child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("reachable-object stdout unavailable"))?;
    let mut reader = BufReader::new(stdout);
    let mut count = 0u64;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let oid = line.strip_suffix(b"\n").unwrap_or(&line);
        let oid = oid.strip_suffix(b"\r").unwrap_or(oid);
        if !matches!(oid.len(), 40 | 64) || !oid.iter().all(u8::is_ascii_hexdigit) {
            return Err(io::Error::other("malformed object ID from git rev-list"));
        }
        count = count
            .checked_add(1)
            .ok_or_else(|| io::Error::other("reachable object count overflow"))?;
    }
    drop(reader);
    child.wait_success("git rev-list --objects")?;
    Ok(count)
}

fn git_output(repo: &Path, args: &[&str]) -> io::Result<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo)
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .stdin(Stdio::null())
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "git {args:?} failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    String::from_utf8(output.stdout)
        .map(|s| s.trim().to_owned())
        .map_err(|_| io::Error::other("git returned non-UTF-8 metadata"))
}

fn parse_args() -> io::Result<(PathBuf, PathBuf, PathBuf)> {
    let mut repo = PathBuf::from(".");
    let mut manifest = PathBuf::from("PROVENANCE.json");
    let mut output = None;
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--repo") => {
                repo = args
                    .next()
                    .map(PathBuf::from)
                    .ok_or_else(|| io::Error::other("--repo requires a path"))?;
            }
            Some("--manifest") => {
                manifest = args
                    .next()
                    .map(PathBuf::from)
                    .ok_or_else(|| io::Error::other("--manifest requires a path"))?;
            }
            Some("--output") => {
                output = Some(
                    args.next()
                        .map(PathBuf::from)
                        .ok_or_else(|| io::Error::other("--output requires a path"))?,
                );
            }
            Some("--help") | Some("-h") => {
                println!(
                    "provenance-audit --repo PATH --manifest PROVENANCE.json --output NEW_REPORT.json"
                );
                std::process::exit(0);
            }
            _ => return Err(io::Error::other("unknown argument; use --help")),
        }
    }
    Ok((
        repo,
        manifest,
        output.ok_or_else(|| io::Error::other("--output is required"))?,
    ))
}

fn run() -> io::Result<()> {
    let (repo, manifest_path, output) = parse_args()?;
    let repo = repo.canonicalize()?;
    if !repo.is_dir() {
        return Err(io::Error::other("repository path is not a directory"));
    }
    let head = git_output(&repo, &["rev-parse", "HEAD"])?;
    let branch_output = Command::new("git")
        .args(["symbolic-ref", "-q", "--short", "HEAD"])
        .current_dir(&repo)
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .stdin(Stdio::null())
        .output()?;
    let branch = if branch_output.status.success() {
        Some(
            String::from_utf8_lossy(&branch_output.stdout)
                .trim()
                .to_owned(),
        )
    } else if branch_output.status.code() == Some(1) {
        None
    } else {
        return Err(io::Error::other("git symbolic-ref failed unexpectedly"));
    };
    let shallow = git_output(&repo, &["rev-parse", "--is-shallow-repository"])? == "true";
    let object_format = git_output(&repo, &["rev-parse", "--show-object-format"])?;
    let manifest_path = if manifest_path.is_absolute() {
        manifest_path
    } else {
        repo.join(manifest_path)
    };
    let manifest_input = manifest::ManifestInput::load(&manifest_path)?;
    let inventory = scan_objects(&repo, &manifest_input.requested_digests)?;
    let reachable_objects = count_reachable_objects(&repo)?;
    if reachable_objects > inventory.objects {
        return Err(io::Error::other(format!(
            "reachable object count ({reachable_objects}) exceeds available object count ({})",
            inventory.objects
        )));
    }
    let history_output = output.with_extension("history.jsonl");
    let (historical_commits_scanned, historical_path_events) =
        history::reconstruct(&repo, &history_output)?;

    let manifest_assessment = manifest::audit_loaded(
        &repo,
        &manifest_path,
        &manifest_input,
        &history_output,
        Some(&head),
        &inventory.blob_matches,
    )?;

    let generated_unix_time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_secs();

    let report = serde_json::json!({
        "schema": "huntsman-rust-provenance-audit-v2",
        "generated_unix_time": generated_unix_time,
        "repository": repo,
        "head": head,
        "branch": branch,
        "detached_head": branch_output.status.code().unwrap_or(1) != 0,
        "shallow_repository": shallow,
        "git_object_format": object_format,
        "git_objects_scanned": inventory.objects,
        "git_commit_tree_blob_objects_reachable_from_refs_head_or_reflogs": reachable_objects,
        "available_objects_outside_rev_list_commit_tree_blob_walk": inventory.objects.saturating_sub(reachable_objects),
        "unreachable_object_count_exact": false,
        "reachable_object_scope": "all refs, HEAD, and reflogs; commit/tree/blob closure from git rev-list --objects; annotated tag objects are not included in this count",
        "git_blobs_sha256_scanned": inventory.blobs,
        "git_object_type_counts": inventory.type_counts,
        "ordered_git_object_inventory_fingerprint": inventory.object_fingerprint,
        "ordered_blob_sha256_inventory_fingerprint": inventory.blob_fingerprint,
        "ordered_sha256_inventory_fingerprint": inventory.blob_fingerprint,
        "inventory_fingerprint_order": "Git cat-file --batch-all-objects enumeration order",
        "sha256_scope": "raw blob contents; independent of Git object ID format",
        "path_history_reconstruction": "STREAMED_NDJSON_EVENTS",
        "historical_commits_scanned": historical_commits_scanned,
        "historical_path_events": historical_path_events,
        "historical_path_events_file": history_output,
        "manifest_classification": "INDEPENDENT_INVENTORIES_ASSESSED",
        "unexplained_loss_assessment": "CANDIDATES_REPORTED_WITH_RENAME_LINEAGE",
        "manifest_assessment": manifest_assessment,
        "available_object_database_scan_complete": true,
        "full_historical_reconstruction_complete": false
    });
    let mut atomic_output = publication::NoReplaceFile::create(&output)?;
    serde_json::to_writer_pretty(atomic_output.file_mut()?, &report).map_err(io::Error::other)?;
    atomic_output.file_mut()?.write_all(b"\n")?;
    atomic_output.publish(&output)?;
    println!(
        "{}",
        serde_json::to_string(&serde_json::json!({
            "status": "PASS",
            "head": head,
            "objects": inventory.objects,
            "reachable_objects": reachable_objects,
            "available_objects_outside_rev_list_commit_tree_blob_walk": inventory.objects.saturating_sub(reachable_objects),
            "unreachable_object_count_exact": false,
            "blobs": inventory.blobs,
            "ordered_git_object_inventory_fingerprint": inventory.object_fingerprint,
            "ordered_blob_sha256_inventory_fingerprint": inventory.blob_fingerprint,
            "git_object_type_counts": inventory.type_counts,
            "shallow_repository": shallow,
            "report": output
        }))
        .map_err(io::Error::other)?
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("FAIL: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vectors() {
        let empty = Sha256::new();
        assert_eq!(
            hex(&empty.finalize()),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let mut abc = Sha256::new();
        abc.update(b"abc");
        assert_eq!(
            hex(&abc.finalize()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn sha256_streaming_boundaries() {
        let input = vec![b'a'; 100_000];
        let mut one = Sha256::new();
        one.update(&input);
        let mut many = Sha256::new();
        for chunk in input.chunks(997) {
            many.update(chunk);
        }
        assert_eq!(one.finalize(), many.finalize());
    }

    #[test]
    fn output_is_lowercase_hex() {
        assert_eq!(hex(&[0x00, 0xab, 0xff]), "00abff");
    }

    #[test]
    fn sha256_long_known_vector() {
        let mut hasher = Sha256::new();
        let chunk = [b'a'; 1000];
        for _ in 0..1000 {
            hasher.update(&chunk);
        }
        assert_eq!(
            hex(&hasher.finalize()),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn git_inventory_streams_committed_and_orphan_blobs() -> io::Result<()> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let repo = env::temp_dir().join(format!(
            "huntsman-provenance-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&repo)?;
        let result = (|| -> io::Result<()> {
            let init = Command::new("git")
                .args(["init", "-q"])
                .current_dir(&repo)
                .status()?;
            if !init.success() {
                return Err(io::Error::other("git init failed in fixture"));
            }
            for args in [
                ["config", "user.name", "Provenance Test"],
                ["config", "user.email", "provenance@example.invalid"],
            ] {
                let status = Command::new("git").args(args).current_dir(&repo).status()?;
                if !status.success() {
                    return Err(io::Error::other("git config failed in fixture"));
                }
            }
            std::fs::write(repo.join("committed.txt"), b"committed fixture\n")?;
            let add = Command::new("git")
                .args(["add", "committed.txt"])
                .current_dir(&repo)
                .status()?;
            if !add.success() {
                return Err(io::Error::other("git add failed in fixture"));
            }
            let commit = Command::new("git")
                .args(["commit", "-qm", "fixture"])
                .current_dir(&repo)
                .status()?;
            if !commit.success() {
                return Err(io::Error::other("git commit failed in fixture"));
            }
            std::fs::write(repo.join("orphan.txt"), b"unreachable fixture\n")?;
            let orphan = Command::new("git")
                .args(["hash-object", "-w", "orphan.txt"])
                .current_dir(&repo)
                .status()?;
            if !orphan.success() {
                return Err(io::Error::other("git hash-object failed in fixture"));
            }
            let inventory = scan_objects(&repo, &BTreeSet::new())?;
            let reachable = count_reachable_objects(&repo)?;
            assert!(
                inventory.objects >= 4,
                "expected commits, trees and blobs to be inventoried"
            );
            assert!(
                reachable < inventory.objects,
                "orphan blob must be excluded from reachable traversal"
            );
            assert!(
                inventory.blobs >= 2,
                "expected committed and orphan blobs to be inventoried"
            );
            assert_eq!(inventory.object_fingerprint.len(), 64);
            assert_eq!(inventory.blob_fingerprint.len(), 64);
            assert_eq!(inventory.type_counts.get("blob"), Some(&inventory.blobs));
            assert!(inventory.type_counts.contains_key("commit"));
            assert!(inventory.type_counts.contains_key("tree"));
            let mut failing_batch = CatFileBatch::spawn(&repo)?;
            assert!(failing_batch.hash_blob("not-a-valid-object-id").is_err());
            drop(failing_batch);
            Ok(())
        })();
        let cleanup = std::fs::remove_dir_all(&repo);
        result?;
        cleanup?;
        Ok(())
    }

    #[test]
    fn history_reconstructs_renames_copies_modifications_and_deletions() -> io::Result<()> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let root = env::temp_dir().join(format!("huntsman-history-{}-{nonce}", std::process::id()));
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("create test repository {}: {error}", repo.display()),
            )
        })?;
        let run_git = |args: &[&str]| -> io::Result<()> {
            let status = Command::new("git").args(args).current_dir(&repo).status()?;
            if status.success() {
                Ok(())
            } else {
                Err(io::Error::other(format!("git {args:?} failed: {status}")))
            }
        };
        let result = (|| -> io::Result<()> {
            run_git(&["init", "-q"])?;
            run_git(&["config", "user.name", "History Test"])?;
            run_git(&["config", "user.email", "history@example.invalid"])?;
            std::fs::write(repo.join("alpha.txt"), b"same historical content\n")?;
            run_git(&["add", "-A"])?;
            run_git(&["commit", "-qm", "initial"])?;
            run_git(&["mv", "alpha.txt", "beta.txt"])?;
            run_git(&["commit", "-qm", "rename"])?;
            std::fs::write(repo.join("copy.txt"), b"same historical content\n")?;
            run_git(&["add", "-A"])?;
            run_git(&["commit", "-qm", "copy"])?;
            std::fs::write(repo.join("beta.txt"), b"modified historical content\n")?;
            run_git(&["add", "-A"])?;
            run_git(&["commit", "-qm", "modify"])?;
            run_git(&["rm", "-q", "beta.txt"])?;
            run_git(&["commit", "-qm", "delete"])?;
            run_git(&["checkout", "--detach", "HEAD"])?;
            let detached = Command::new("git")
                .args(["symbolic-ref", "-q", "--short", "HEAD"])
                .current_dir(&repo)
                .status()?;
            assert_eq!(detached.code(), Some(1), "fixture must be detached");
            let history = root.join("history.jsonl");
            let (commits, events) = history::reconstruct(&repo, &history)?;
            assert!(commits >= 5);
            assert!(events >= 5);
            let records = std::fs::read_to_string(&history)?;
            assert!(
                records.contains("\"classification\":\"rename\""),
                "{records}"
            );
            assert!(records.contains("\"classification\":\"copy\""), "{records}");
            assert!(
                records.contains("\"classification\":\"modification\""),
                "{records}"
            );
            assert!(
                records.contains("\"classification\":\"historical_deletion\""),
                "{records}"
            );
            assert!(records.contains("\"old_blob_sha256\""), "{records}");
            assert!(records.contains("\"new_blob_sha256\""), "{records}");
            assert!(records.contains("\"old_path_bytes_hex\""), "{records}");
            assert!(records.contains("\"commit_tree_oid\""), "{records}");
            assert!(records.contains("\"parent_commits\""), "{records}");
            Ok(())
        })();
        let cleanup = std::fs::remove_dir_all(&root);
        result?;
        cleanup?;
        Ok(())
    }

    #[test]
    fn shallow_history_is_reported_as_partial_by_git() -> io::Result<()> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let root = env::temp_dir().join(format!("huntsman-shallow-{}-{nonce}", std::process::id()));
        let source = root.join("source");
        let clone = root.join("clone");
        std::fs::create_dir_all(&source).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("create test source {}: {error}", source.display()),
            )
        })?;
        let result = (|| -> io::Result<()> {
            let run = |repo: &Path, args: &[&str]| -> io::Result<()> {
                let status = Command::new("git").args(args).current_dir(repo).status()?;
                if status.success() {
                    Ok(())
                } else {
                    Err(io::Error::other(format!("git {args:?} failed: {status}")))
                }
            };
            run(&source, &["init", "-q"])?;
            run(&source, &["config", "user.name", "Shallow Test"])?;
            run(
                &source,
                &["config", "user.email", "shallow@example.invalid"],
            )?;
            std::fs::write(source.join("one.txt"), b"one\n")?;
            run(&source, &["add", "-A"])?;
            run(&source, &["commit", "-qm", "one"])?;
            std::fs::write(source.join("one.txt"), b"two\n")?;
            run(&source, &["add", "-A"])?;
            run(&source, &["commit", "-qm", "two"])?;
            let url = format!("file://{}", source.display());
            let status = Command::new("git")
                .args(["clone", "--quiet", "--depth=1", "--no-local", &url])
                .arg(&clone)
                .status()?;
            if !status.success() {
                return Err(io::Error::other("shallow clone failed"));
            }
            let shallow = Command::new("git")
                .args(["rev-parse", "--is-shallow-repository"])
                .current_dir(&clone)
                .output()?;
            assert!(shallow.status.success());
            assert_eq!(String::from_utf8_lossy(&shallow.stdout).trim(), "true");
            let history = root.join("shallow-history.jsonl");
            let (commits, _) = history::reconstruct(&clone, &history)?;
            assert_eq!(
                commits, 1,
                "depth-one clone should expose one reachable commit"
            );
            Ok(())
        })();
        let cleanup = std::fs::remove_dir_all(&root);
        result?;
        cleanup?;
        Ok(())
    }

    #[test]
    fn ring_sha256_matches_openssl() -> io::Result<()> {
        let input = vec![b'Z'; 1_000_003];
        let mut hasher = Sha256::new();
        for chunk in input.chunks(8191) {
            hasher.update(chunk);
        }
        let expected = hex(&hasher.finalize());
        let mut child = Command::new("openssl")
            .args(["dgst", "-sha256"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("openssl stdin unavailable"))?
            .write_all(&input)?;
        let output = child.wait_with_output()?;
        if !output.status.success() {
            return Err(io::Error::other("openssl dgst failed"));
        }
        let independent = std::str::from_utf8(&output.stdout)
            .map_err(io::Error::other)?
            .split_whitespace()
            .last()
            .ok_or_else(|| io::Error::other("openssl returned no digest"))?;
        assert_eq!(expected, independent);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn history_preserves_non_utf8_path_bytes() -> io::Result<()> {
        use std::os::unix::ffi::OsStringExt;

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let root = env::temp_dir().join(format!("huntsman-nonutf8-{}-{nonce}", std::process::id()));
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("create test repository {}: {error}", repo.display()),
            )
        })?;
        let result = (|| -> io::Result<()> {
            for args in [
                ["init", "-q", ""],
                ["config", "user.name", "Byte Path Test"],
                ["config", "user.email", "bytes@example.invalid"],
            ] {
                let args: Vec<&str> = args.into_iter().filter(|s| !s.is_empty()).collect();
                let status = Command::new("git").args(args).current_dir(&repo).status()?;
                if !status.success() {
                    return Err(io::Error::other("git fixture setup failed"));
                }
            }
            let name = std::ffi::OsString::from_vec(vec![0xff, b'.', b't', b'x', b't']);
            std::fs::write(repo.join(name), b"opaque path bytes\n")?;
            let add = Command::new("git")
                .args(["add", "-A"])
                .current_dir(&repo)
                .status()?;
            if !add.success() {
                return Err(io::Error::other("git add failed"));
            }
            let commit = Command::new("git")
                .args(["commit", "-qm", "non-UTF8 path"])
                .current_dir(&repo)
                .status()?;
            if !commit.success() {
                return Err(io::Error::other("git commit failed"));
            }
            let history = root.join("history.jsonl");
            history::reconstruct(&repo, &history)?;
            let records = std::fs::read_to_string(history)?;
            assert!(
                records.contains("\"new_path_bytes_hex\":\"ff2e747874\""),
                "{records}"
            );
            assert!(records.contains("\"new_path_utf8\":null"), "{records}");
            Ok(())
        })();
        let cleanup = std::fs::remove_dir_all(&root);
        result?;
        cleanup?;
        Ok(())
    }
}
