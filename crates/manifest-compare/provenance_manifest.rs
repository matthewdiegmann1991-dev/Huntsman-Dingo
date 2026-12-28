#![forbid(unsafe_code)]

use ring::digest::{Context, SHA256};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, BufRead, BufReader, Read},
    path::{Component, Path, PathBuf},
};

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[(byte >> 4) as usize]));
        out.push(char::from(DIGITS[(byte & 0x0f) as usize]));
    }
    out
}

fn hash_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut context = Context::new(&SHA256);
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        context.update(&buffer[..read]);
    }
    Ok(hex(context.finish().as_ref()))
}

fn safe_path(repo: &Path, raw: &str) -> io::Result<PathBuf> {
    let relative = Path::new(raw);
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(io::Error::other(
            "manifest path is not a safe relative path",
        ));
    }
    let joined = repo.join(relative);
    let canonical = joined.canonicalize()?;
    if !canonical.starts_with(repo) {
        return Err(io::Error::other(
            "manifest path resolves outside repository",
        ));
    }
    if !canonical.is_file() {
        return Err(io::Error::other("manifest path is not a regular file"));
    }
    Ok(canonical)
}

fn string_array<'a>(value: Option<&'a Value>, label: &str) -> io::Result<&'a [Value]> {
    value
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| {
            io::Error::other(format!("manifest field {label} is missing or not an array"))
        })
}

struct RenameLineage {
    current: BTreeMap<String, String>,
    deleted: BTreeSet<String>,
    historical: BTreeMap<(String, String), Value>,
}

fn read_rename_lineage(
    history: &Path,
    paths: &[String],
    requested: &BTreeMap<String, BTreeSet<String>>,
) -> io::Result<RenameLineage> {
    let mut current = BTreeMap::<String, String>::new();
    let mut reverse = BTreeMap::<String, Vec<String>>::new();
    let mut deleted = BTreeSet::new();
    let mut historical = BTreeMap::new();
    for path in paths {
        current.entry(path.clone()).or_insert_with(|| path.clone());
        reverse.entry(path.clone()).or_default().push(path.clone());
    }
    let file = File::open(history)?;
    for line in BufReader::new(file).lines() {
        let line = line?;
        if line.is_empty() {
            continue;
        }
        let event: Value = serde_json::from_str(&line).map_err(io::Error::other)?;
        // Match only requested path/digest pairs in actual history events.
        // A matching digest attached to a different path is not evidence here.
        for (side, path_key, hash_key, oid_key) in [
            ("old", "old_path_utf8", "old_blob_sha256", "old_blob_oid"),
            ("new", "new_path_utf8", "new_blob_sha256", "new_blob_oid"),
        ] {
            let (Some(path), Some(hash), Some(commit), Some(oid)) = (
                event.get(path_key).and_then(Value::as_str),
                event.get(hash_key).and_then(Value::as_str),
                event.get("commit").and_then(Value::as_str),
                event.get(oid_key).and_then(Value::as_str),
            ) else {
                continue;
            };
            let valid_oid = |value: &str| {
                matches!(value.len(), 40 | 64)
                    && value.bytes().all(|byte| byte.is_ascii_hexdigit())
                    && value.bytes().any(|byte| byte != b'0')
            };
            if !valid_oid(commit) || !valid_oid(oid) {
                continue;
            }
            if requested
                .get(path)
                .is_some_and(|digests| digests.contains(hash))
            {
                historical.entry((path.to_owned(), hash.to_owned())).or_insert_with(|| {
                    json!({"commit":commit,"blob_oid":oid,"path":path,"sha256":hash,"event_side":side})
                });
            }
        }

        match event.get("classification").and_then(Value::as_str) {
            Some("rename") => {
                let Some(old) = event.get("old_path_utf8").and_then(Value::as_str) else {
                    continue;
                };
                let Some(new) = event.get("new_path_utf8").and_then(Value::as_str) else {
                    continue;
                };
                if let Some(origins) = reverse.remove(old) {
                    for origin in &origins {
                        current.insert(origin.clone(), new.to_owned());
                    }
                    reverse.entry(new.to_owned()).or_default().extend(origins);
                }
            }
            Some("historical_deletion") => {
                let Some(old) = event.get("old_path_utf8").and_then(Value::as_str) else {
                    continue;
                };
                if let Some(origins) = reverse.remove(old) {
                    deleted.extend(origins);
                }
            }
            _ => {}
        }
    }
    Ok(RenameLineage {
        current,
        deleted,
        historical,
    })
}

struct HeadInventory {
    commit: String,
    files: BTreeMap<String, Value>,
}

/// Read only the requested paths from the pinned commit, independently of
/// working-tree contents, using the existing streaming Git blob hasher.
fn read_head_inventory(
    repo: &Path,
    commit: &str,
    requested: &BTreeMap<String, BTreeSet<String>>,
) -> io::Result<HeadInventory> {
    use std::process::{Command, Stdio};
    if !matches!(commit.len(), 40 | 64) || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(io::Error::other("invalid pinned commit object ID"));
    }
    let child = Command::new("git")
        .args(["ls-tree", "-r", "-z", commit])
        .current_dir(repo)
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut child = super::ChildGuard::new(child);
    let stdout = child
        .child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("missing tree output"))?;
    let mut stream = BufReader::new(stdout);
    let mut blobs = super::CatFileBatch::spawn(repo)?;
    let mut files = BTreeMap::new();
    let mut entry = Vec::new();
    loop {
        entry.clear();
        if stream.read_until(0, &mut entry)? == 0 {
            break;
        }
        if entry.pop() != Some(0) {
            return Err(io::Error::other("truncated tree entry"));
        }
        let tab = entry
            .iter()
            .position(|&byte| byte == b'\t')
            .ok_or_else(|| io::Error::other("malformed tree entry"))?;
        let Ok(path) = std::str::from_utf8(&entry[tab + 1..]) else {
            continue;
        };
        if !requested.contains_key(path) {
            continue;
        }
        let header = std::str::from_utf8(&entry[..tab]).map_err(io::Error::other)?;
        let mut parts = header.split_ascii_whitespace();
        let (Some(mode), Some(kind), Some(oid), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(io::Error::other("malformed tree header"));
        };
        let observation = if kind == "blob" {
            json!({"state":"present_blob","mode":mode,"blob_oid":oid,"sha256":hex(&blobs.hash_blob(oid)?)})
        } else {
            json!({"state":"non_blob","mode":mode,"object_oid":oid,"object_type":kind})
        };
        files.insert(path.to_owned(), observation);
    }
    drop(stream);
    child.wait_success("git ls-tree")?;
    blobs.finish()?;
    Ok(HeadInventory {
        commit: commit.to_owned(),
        files,
    })
}

fn inventory_rows(
    repo: &Path,
    rows: &[Value],
    declared_removed: &BTreeSet<String>,
    lineage: &RenameLineage,
    head: Option<&HeadInventory>,
    available_blob_matches: &BTreeMap<String, String>,
) -> io::Result<Value> {
    let mut entries = Vec::with_capacity(rows.len());
    let mut counts = BTreeMap::<String, u64>::new();
    for (index, row) in rows.iter().enumerate() {
        let path = row
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| io::Error::other(format!("inventory row {index} has no string path")))?;
        let expected = row
            .get("sha256")
            .and_then(Value::as_str)
            .ok_or_else(|| io::Error::other(format!("inventory row {index} has no SHA-256")))?;
        if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(io::Error::other(format!(
                "inventory row {index} has invalid SHA-256"
            )));
        }
        let (actual_path, actual_hash, classification) = match safe_path(repo, path) {
            Ok(file) => {
                let actual = hash_file(&file)?;
                // A manifest declaration is not proof of removal. Preserve the
                // contradictory worktree observation and both hashes; neither
                // establishes intent or the state of Git HEAD.
                let status = if declared_removed.contains(path) {
                    "manifest_declared_removal_path_present"
                } else if actual.eq_ignore_ascii_case(expected) {
                    "match"
                } else {
                    "content_changed"
                };
                (path.to_owned(), Some(actual), status)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if declared_removed.contains(path) {
                    let classification = if head
                        .and_then(|inventory| inventory.files.get(path))
                        .is_some_and(|observation| observation["state"] == "present_blob")
                    {
                        "manifest_declared_removal_head_present"
                    } else {
                        "manifest_declared_removal"
                    };
                    (path.to_owned(), None, classification)
                } else if lineage.deleted.contains(path) {
                    (path.to_owned(), None, "historical_deletion_observed")
                } else if let Some(candidate) = lineage
                    .current
                    .get(path)
                    .filter(|candidate| candidate.as_str() != path)
                {
                    match safe_path(repo, candidate) {
                        Ok(file) => {
                            let actual = hash_file(&file)?;
                            let status = if actual.eq_ignore_ascii_case(expected) {
                                "historically_renamed_match"
                            } else {
                                "historically_renamed_content_changed"
                            };
                            (candidate.clone(), Some(actual), status)
                        }
                        Err(_) => (path.to_owned(), None, "unexplained_loss_candidate"),
                    }
                } else {
                    (path.to_owned(), None, "unexplained_loss_candidate")
                }
            }
            Err(error)
                if error.to_string().contains("safe relative path")
                    || error.to_string().contains("outside repository") =>
            {
                (path.to_owned(), None, "invalid_or_unsafe_path")
            }
            Err(error) if error.kind() == io::ErrorKind::NotADirectory => {
                (path.to_owned(), None, "missing_or_not_a_file")
            }
            Err(error) => return Err(error),
        };
        let count = counts.entry(classification.to_owned()).or_default();
        *count = count
            .checked_add(1)
            .ok_or_else(|| io::Error::other("inventory classification count overflow"))?;
        entries.push(json!({
            "path": path,
            "resolved_current_path": actual_path,
            "expected_sha256": expected.to_ascii_lowercase(),
            "actual_sha256": actual_hash,
            "classification": classification,
            "historical_exact_match": lineage.historical.get(&(path.to_owned(), expected.to_ascii_lowercase())),
            "head_observation": head.map(|inventory| {
                inventory.files.get(path).cloned().unwrap_or_else(|| json!({"state":"absent"}))
            }),
            "available_blob_match": available_blob_matches.get(&expected.to_ascii_lowercase()).map(|oid| {
                json!({"blob_oid":oid,"sha256":expected.to_ascii_lowercase(),"path_proven":false})
            })
        }));
    }
    Ok(json!({
        "declared_count": rows.len(),
        "classification_counts": counts,
        "entries": entries
    }))
}

/// Compares the original and derived inventories separately. The manifest is
/// bounded to 16 MiB; file content hashing is streamed in 64 KiB blocks.
pub(crate) struct ManifestInput {
    root: Value,
    pub(crate) requested_digests: BTreeSet<String>,
}
impl ManifestInput {
    pub(crate) fn load(path: &Path) -> io::Result<Self> {
        const LIMIT: u64 = 16 * 1024 * 1024;
        if !path.is_file() {
            return Err(io::Error::other("manifest must be a regular file"));
        }
        // Prevent a file-to-FIFO replacement between the preflight and open
        // from blocking the audit on Linux/Android.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let file: File = rustix::fs::open(
            path,
            rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )
        .map_err(|error| io::Error::from_raw_os_error(error.raw_os_error()))?
        .into();
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let file = File::open(path)?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("manifest must be a regular file"));
        }
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT {
            return Err(io::Error::other("provenance manifest exceeds 16 MiB"));
        }
        let root: Value = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        let original = string_array(root.get("files"), "files")?;
        let derived = string_array(
            root.get("derived_workspace")
                .and_then(|v| v.get("current_file_hashes")),
            "derived_workspace.current_file_hashes",
        )?;
        let requested_digests = original
            .iter()
            .chain(derived.iter())
            .filter_map(|row| row.get("sha256").and_then(Value::as_str))
            .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_ascii_lowercase)
            .collect();
        Ok(Self {
            root,
            requested_digests,
        })
    }
}

#[cfg(test)]
fn audit(
    repo: &Path,
    manifest: &Path,
    history: &Path,
    pinned_head: Option<&str>,
) -> io::Result<Value> {
    let input = ManifestInput::load(manifest)?;
    let matches = if pinned_head.is_some() {
        super::scan_objects(repo, &input.requested_digests)?.blob_matches
    } else {
        BTreeMap::new()
    };
    audit_loaded(repo, manifest, &input, history, pinned_head, &matches)
}

pub(crate) fn audit_loaded(
    repo: &Path,
    manifest: &Path,
    input: &ManifestInput,
    history: &Path,
    pinned_head: Option<&str>,
    available_blob_matches: &BTreeMap<String, String>,
) -> io::Result<Value> {
    let root = &input.root;
    let original = string_array(root.get("files"), "files")?;
    let derived = string_array(
        root.get("derived_workspace")
            .and_then(|v| v.get("current_file_hashes")),
        "derived_workspace.current_file_hashes",
    )?;
    let removed_values = root
        .get("derived_workspace")
        .and_then(|v| v.get("removed_lockfiles"));
    let removed = match removed_values {
        Some(value) => string_array(Some(value), "derived_workspace.removed_lockfiles")?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<BTreeSet<_>>(),
        None => BTreeSet::new(),
    };
    let mut paths = Vec::new();
    let mut requested = BTreeMap::<String, BTreeSet<String>>::new();
    for row in original.iter().chain(derived.iter()) {
        if let Some(path) = row.get("path").and_then(Value::as_str) {
            paths.push(path.to_owned());
            if let Some(hash) = row.get("sha256").and_then(Value::as_str).filter(|hash| {
                hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            }) {
                requested
                    .entry(path.to_owned())
                    .or_default()
                    .insert(hash.to_ascii_lowercase());
            }
        }
    }
    let lineage = read_rename_lineage(history, &paths, &requested)?;
    let head = pinned_head
        .map(|commit| read_head_inventory(repo, commit, &requested))
        .transpose()?;
    let original_result = inventory_rows(
        repo,
        original,
        &removed,
        &lineage,
        head.as_ref(),
        available_blob_matches,
    )?;
    let derived_result = inventory_rows(
        repo,
        derived,
        &removed,
        &lineage,
        head.as_ref(),
        available_blob_matches,
    )?;
    Ok(json!({
        "manifest": manifest.display().to_string(),
        "original_inventory": original_result,
        "derived_inventory": derived_result,
        "declared_removed_lockfiles": removed,
        "removal_semantics": "manifest_declared_removal_is_explicit_metadata_not_proof_of_intent",
        "loss_semantics": "unexplained_loss_candidate_is_unresolved_until rename lineage and independent source evidence are exhausted",
        "inventories_assessed_independently": true,
        "manifest_head_commit": head.as_ref().map(|inventory| &inventory.commit),
        "available_blob_match_semantics":"content hash match in available Git object database; not proof of path, reachability or intent"
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    // Host fixture; Android app sandboxes may forbid creating a FIFO.
    #[cfg(target_os = "linux")]
    #[test]
    fn manifest_input_rejects_fifo() -> io::Result<()> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "huntsman-manifest-fifo-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&root)?;
        let result = (|| -> io::Result<()> {
            let path = root.join("manifest.fifo");
            rustix::fs::mknodat(
                rustix::fs::CWD,
                &path,
                rustix::fs::FileType::Fifo,
                rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
                0,
            )
            .map_err(|error| io::Error::from_raw_os_error(error.raw_os_error()))?;
            assert!(ManifestInput::load(&path).is_err());
            Ok(())
        })();
        let cleanup = std::fs::remove_dir_all(&root);
        result?;
        cleanup
    }

    #[test]
    fn available_blob_match_does_not_prove_a_missing_path() -> io::Result<()> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "huntsman-orphan-match-{}-{nonce}",
            std::process::id()
        ));
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo)?;
        let result = (|| -> io::Result<()> {
            let git = |args: &[&str]| -> io::Result<String> {
                let out = std::process::Command::new("git")
                    .args(args)
                    .current_dir(&repo)
                    .output()?;
                if !out.status.success() {
                    return Err(io::Error::other(
                        String::from_utf8_lossy(&out.stderr).into_owned(),
                    ));
                }
                Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
            };
            git(&["init", "-q"])?;
            std::fs::write(repo.join("committed.txt"), b"committed")?;
            git(&["add", "committed.txt"])?;
            git(&[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-qm",
                "initial",
            ])?;
            std::fs::write(repo.join("loose.txt"), b"unreachable content")?;
            let hash = hash_file(&repo.join("loose.txt"))?;
            let oid = git(&["hash-object", "-w", "loose.txt"])?;
            std::fs::remove_file(repo.join("loose.txt"))?;
            let history = root.join("history.jsonl");
            super::super::history::reconstruct(&repo, &history)?;
            let manifest = root.join("manifest.json");
            std::fs::write(
                &manifest,
                serde_json::to_vec(&json!({
                    "files":[{"path":"missing.txt","sha256":hash}],
                    "derived_workspace":{"current_file_hashes":[]}
                }))
                .map_err(io::Error::other)?,
            )?;
            let head = git(&["rev-parse", "HEAD"])?;
            let report = audit(&repo, &manifest, &history, Some(&head))?;
            let entry = &report["original_inventory"]["entries"][0];
            assert_eq!(entry["classification"], "unexplained_loss_candidate");
            assert!(entry["historical_exact_match"].is_null());
            assert_eq!(entry["head_observation"]["state"], "absent");
            assert_eq!(entry["available_blob_match"]["blob_oid"], oid);
            assert_eq!(entry["available_blob_match"]["path_proven"], false);
            Ok(())
        })();
        let cleanup = std::fs::remove_dir_all(&root);
        result?;
        cleanup
    }

    #[test]
    fn committed_content_and_worktree_content_are_distinct_observations() -> io::Result<()> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "huntsman-head-worktree-{}-{nonce}",
            std::process::id()
        ));
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo)?;
        let result = (|| -> io::Result<()> {
            let git = |args: &[&str]| -> io::Result<()> {
                let out = std::process::Command::new("git")
                    .args(args)
                    .current_dir(&repo)
                    .output()?;
                if !out.status.success() {
                    return Err(io::Error::other(
                        String::from_utf8_lossy(&out.stderr).into_owned(),
                    ));
                }
                Ok(())
            };
            git(&["init", "-q"])?;
            std::fs::write(repo.join("tracked.txt"), b"committed")?;
            let committed = hash_file(&repo.join("tracked.txt"))?;
            git(&["add", "tracked.txt"])?;
            git(&[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-qm",
                "initial",
            ])?;
            std::fs::write(repo.join("tracked.txt"), b"modified")?;
            let modified = hash_file(&repo.join("tracked.txt"))?;
            std::fs::write(repo.join("untracked.txt"), b"committed")?;
            let history = root.join("history.jsonl");
            super::super::history::reconstruct(&repo, &history)?;
            let manifest = root.join("manifest.json");
            std::fs::write(&manifest, serde_json::to_vec(&json!({
                "files":[{"path":"tracked.txt","sha256":committed},{"path":"untracked.txt","sha256":committed}],
                "derived_workspace":{"current_file_hashes":[]}
            })).map_err(io::Error::other)?)?;
            let pinned = super::super::git_output(&repo, &["rev-parse", "HEAD"])?;
            let report = audit(&repo, &manifest, &history, Some(&pinned))?;
            let rows = &report["original_inventory"]["entries"];
            assert_eq!(rows[0]["actual_sha256"], modified);
            assert_eq!(rows[0]["classification"], "content_changed");
            assert_eq!(rows[0]["head_observation"]["state"], "present_blob");
            assert_eq!(rows[0]["head_observation"]["sha256"], committed);
            assert_eq!(rows[1]["head_observation"]["state"], "absent");
            assert_eq!(rows[1]["classification"], "match");

            // A local deletion does not establish a committed removal.
            std::fs::remove_file(repo.join("tracked.txt"))?;
            std::fs::write(&manifest, serde_json::to_vec(&json!({
                "files":[{"path":"tracked.txt","sha256":committed}],
                "derived_workspace":{"current_file_hashes":[],"removed_lockfiles":["tracked.txt"]}
            })).map_err(io::Error::other)?)?;
            let report = audit(&repo, &manifest, &history, Some(&pinned))?;
            let row = &report["original_inventory"]["entries"][0];
            assert_eq!(
                row["classification"],
                "manifest_declared_removal_head_present"
            );
            assert_eq!(row["head_observation"]["sha256"], committed);
            assert!(row["actual_sha256"].is_null());
            Ok(())
        })();
        let cleanup = std::fs::remove_dir_all(&root);
        result?;
        cleanup
    }

    #[test]
    fn exact_historical_hash_requires_the_same_path() -> io::Result<()> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "huntsman-historical-match-{}-{nonce}",
            std::process::id()
        ));
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo)?;
        let result = (|| -> io::Result<()> {
            let git = |args: &[&str]| -> io::Result<()> {
                let out = std::process::Command::new("git")
                    .args(args)
                    .current_dir(&repo)
                    .output()?;
                if !out.status.success() {
                    return Err(io::Error::other(
                        String::from_utf8_lossy(&out.stderr).into_owned(),
                    ));
                }
                Ok(())
            };
            git(&["init", "-q"])?;
            std::fs::write(repo.join("deleted.txt"), b"historical bytes")?;
            let hash = hash_file(&repo.join("deleted.txt"))?;
            git(&["add", "deleted.txt"])?;
            git(&[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-qm",
                "add",
            ])?;
            git(&["rm", "-q", "deleted.txt"])?;
            git(&[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-qm",
                "delete",
            ])?;
            let history = root.join("history.jsonl");
            super::super::history::reconstruct(&repo, &history)?;
            let manifest = root.join("manifest.json");
            std::fs::write(&manifest, serde_json::to_vec(&json!({
                "files":[{"path":"deleted.txt","sha256":hash},{"path":"unproven.txt","sha256":hash}],
                "derived_workspace":{"current_file_hashes":[]}
            })).map_err(io::Error::other)?)?;
            let report = audit(&repo, &manifest, &history, None)?;
            let rows = &report["original_inventory"]["entries"];
            assert_eq!(rows[0]["historical_exact_match"]["sha256"], hash);
            assert!(
                rows[0]["historical_exact_match"]["commit"]
                    .as_str()
                    .is_some()
            );
            assert!(rows[1]["historical_exact_match"].is_null());
            assert_eq!(rows[1]["classification"], "unexplained_loss_candidate");
            Ok(())
        })();
        let cleanup = std::fs::remove_dir_all(&root);
        result?;
        cleanup
    }

    #[test]
    fn declared_removal_with_present_worktree_file_is_not_silently_matched() -> io::Result<()> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "huntsman-removal-conflict-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&root)?;
        let result = (|| -> io::Result<()> {
            let path = root.join("present.lock");
            std::fs::write(&path, b"retained bytes")?;
            let expected = hash_file(&path)?;
            let rows = vec![
                json!({"path":"present.lock","sha256":expected}),
                json!({"path":"present.lock","sha256":"a".repeat(64)}),
            ];
            let removed = BTreeSet::from(["present.lock".to_owned()]);
            let lineage = RenameLineage {
                current: BTreeMap::new(),
                deleted: BTreeSet::new(),
                historical: BTreeMap::new(),
            };
            let report = inventory_rows(&root, &rows, &removed, &lineage, None, &BTreeMap::new())?;
            assert_eq!(report["declared_count"], 2);
            for entry in report["entries"]
                .as_array()
                .ok_or_else(|| io::Error::other("missing entries"))?
            {
                assert_eq!(
                    entry["classification"],
                    "manifest_declared_removal_path_present"
                );
                assert_eq!(entry["actual_sha256"], expected);
            }
            Ok(())
        })();
        let cleanup = std::fs::remove_dir_all(&root);
        result?;
        cleanup
    }

    #[test]
    fn original_and_derived_inventories_remain_independent() -> io::Result<()> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("huntsman-manifest-{}-{nonce}", std::process::id()));
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo)?;
        let result = (|| -> io::Result<()> {
            std::fs::write(repo.join("original.txt"), b"original bytes\n")?;
            std::fs::write(repo.join("derived.txt"), b"derived bytes\n")?;
            let original_hash = hash_file(&repo.join("original.txt"))?;
            let derived_hash = hash_file(&repo.join("derived.txt"))?;
            let manifest = root.join("PROVENANCE.json");
            let value = json!({
                "files": [
                    {"path":"original.txt","sha256":original_hash},
                    {"path":"removed.txt","sha256":"a".repeat(64)},
                    {"path":"historical.txt","sha256":"c".repeat(64)},
                    {"path":"unexplained.txt","sha256":"d".repeat(64)}
                ],
                "derived_workspace": {
                    "current_file_hashes": [
                        {"path":"derived.txt","sha256":derived_hash},
                        {"path":"missing-derived.txt","sha256":"b".repeat(64)}
                    ],
                    "removed_lockfiles": ["removed.txt"]
                }
            });
            std::fs::write(
                &manifest,
                serde_json::to_vec(&value).map_err(io::Error::other)?,
            )?;
            let history = root.join("history.jsonl");
            std::fs::write(
                &history,
                b"{\"classification\":\"rename\",\"old_path_utf8\":\"historical.txt\",\"new_path_utf8\":\"renamed.txt\"}\n{\"classification\":\"historical_deletion\",\"old_path_utf8\":\"renamed.txt\"}\n",
            )?;
            let report = audit(&repo, &manifest, &history, None)?;
            assert!(
                report["inventories_assessed_independently"]
                    .as_bool()
                    .unwrap_or(false)
            );
            assert_eq!(report["original_inventory"]["declared_count"], 4);
            assert_eq!(report["derived_inventory"]["declared_count"], 2);
            assert_eq!(
                report["original_inventory"]["entries"][0]["classification"],
                "match"
            );
            assert_eq!(
                report["original_inventory"]["entries"][1]["classification"],
                "manifest_declared_removal"
            );
            assert_eq!(
                report["original_inventory"]["entries"][2]["classification"],
                "historical_deletion_observed"
            );
            assert_eq!(
                report["original_inventory"]["entries"][3]["classification"],
                "unexplained_loss_candidate"
            );
            assert_eq!(
                report["derived_inventory"]["entries"][0]["classification"],
                "match"
            );
            assert_eq!(
                report["derived_inventory"]["entries"][1]["classification"],
                "unexplained_loss_candidate"
            );
            Ok(())
        })();
        let cleanup = std::fs::remove_dir_all(&root);
        result?;
        cleanup?;
        Ok(())
    }
}
