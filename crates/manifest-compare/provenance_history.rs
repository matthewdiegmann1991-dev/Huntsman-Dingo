#![forbid(unsafe_code)]

use ring::digest::{Context, SHA256};
use serde_json::json;
use std::{
    fs::{self, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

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
    fn wait(&mut self, label: &str) -> io::Result<()> {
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

struct BlobReader {
    child: ChildGuard,
    input: Option<std::process::ChildStdin>,
    output: BufReader<std::process::ChildStdout>,
}
impl BlobReader {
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
        let input = child
            .child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("cat-file stdin unavailable"))?;
        let output = child
            .child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("cat-file stdout unavailable"))?;
        Ok(Self {
            child,
            input: Some(input),
            output: BufReader::new(output),
        })
    }
    fn digest(&mut self, oid: &[u8]) -> io::Result<Option<String>> {
        let oid_text = std::str::from_utf8(oid).map_err(io::Error::other)?;
        if oid_text.bytes().all(|b| b == b'0') {
            return Ok(None);
        }
        let input = self
            .input
            .as_mut()
            .ok_or_else(|| io::Error::other("cat-file batch closed"))?;
        writeln!(input, "{oid_text}")?;
        input.flush()?;
        let mut header = Vec::new();
        if self.output.read_until(b'\n', &mut header)? == 0 {
            return Err(io::Error::other("cat-file returned no header"));
        }
        let fields: Vec<&[u8]> = header
            .split(|b| b.is_ascii_whitespace())
            .filter(|x| !x.is_empty())
            .collect();
        if fields.len() != 3 || fields[0] != oid || fields[1] != b"blob" {
            return Err(io::Error::other(format!(
                "unexpected cat-file header: {}",
                String::from_utf8_lossy(&header)
            )));
        }
        let size: u64 = std::str::from_utf8(fields[2])
            .map_err(io::Error::other)?
            .parse()
            .map_err(|_| io::Error::other("invalid blob size"))?;
        let mut remaining = size;
        let mut ctx = Context::new(&SHA256);
        let mut buffer = [0u8; 64 * 1024];
        while remaining > 0 {
            let n =
                usize::try_from(remaining.min(buffer.len() as u64)).map_err(io::Error::other)?;
            self.output.read_exact(&mut buffer[..n])?;
            ctx.update(&buffer[..n]);
            remaining -= n as u64;
        }
        let mut newline = [0u8; 1];
        self.output.read_exact(&mut newline)?;
        if newline[0] != b'\n' {
            return Err(io::Error::other("cat-file blob delimiter missing"));
        }
        Ok(Some(hex(ctx.finish().as_ref())))
    }
    fn finish(mut self) -> io::Result<()> {
        drop(self.input.take());
        self.child.wait("git cat-file --batch")
    }
}
fn hex(bytes: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from(H[(b >> 4) as usize]));
        out.push(char::from(H[(b & 15) as usize]));
    }
    out
}
fn path_hex(path: &[u8]) -> String {
    hex(path)
}
fn git_child(repo: &Path, args: &[&str]) -> io::Result<ChildGuard> {
    let child = Command::new("git")
        .args(args)
        .current_dir(repo)
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(ChildGuard::new(child))
}

struct PathEvent<'a> {
    commit: &'a str,
    tree_oid: &'a str,
    parents: &'a [String],
    status: &'a str,
    old_mode: &'a str,
    new_mode: &'a str,
    old_oid: &'a [u8],
    new_oid: &'a [u8],
    old_path: Option<&'a [u8]>,
    new_path: Option<&'a [u8]>,
}

fn write_event(
    writer: &mut impl Write,
    blobs: &mut BlobReader,
    event: PathEvent<'_>,
) -> io::Result<()> {
    let PathEvent {
        commit,
        tree_oid,
        parents,
        status,
        old_mode,
        new_mode,
        old_oid,
        new_oid,
        old_path,
        new_path,
    } = event;
    let old_sha256 = if old_mode.starts_with("100") || old_mode == "120000" {
        blobs.digest(old_oid)?
    } else {
        None
    };
    let new_sha256 = if new_mode.starts_with("100") || new_mode == "120000" {
        blobs.digest(new_oid)?
    } else {
        None
    };
    let old_object_oid = std::str::from_utf8(old_oid).ok();
    let new_object_oid = std::str::from_utf8(new_oid).ok();
    let old_blob_oid = if old_mode.starts_with("100") || old_mode == "120000" {
        old_object_oid
    } else {
        None
    };
    let new_blob_oid = if new_mode.starts_with("100") || new_mode == "120000" {
        new_object_oid
    } else {
        None
    };
    let kind = match status.as_bytes().first().copied() {
        Some(b'A') => "addition",
        Some(b'D') => "historical_deletion",
        Some(b'M') => "modification",
        Some(b'T') => "type_change",
        Some(b'R') => "rename",
        Some(b'C') => "copy",
        Some(b'U') => "unmerged",
        _ => "other",
    };
    let record = json!({
        "schema": "huntsman-path-history-event-v1",
        "commit": commit, "commit_tree_oid": tree_oid, "parent_commits": parents,
        "status": status, "classification": kind,
        "old_mode": old_mode, "new_mode": new_mode,
        "old_object_oid": old_object_oid,
        "new_object_oid": new_object_oid,
        "old_blob_oid": old_blob_oid,
        "new_blob_oid": new_blob_oid,
        "old_blob_sha256": old_sha256, "new_blob_sha256": new_sha256,
        "old_path_bytes_hex": old_path.map(path_hex),
        "new_path_bytes_hex": new_path.map(path_hex),
        "old_path_utf8": old_path.and_then(|p| std::str::from_utf8(p).ok()),
        "new_path_utf8": new_path.and_then(|p| std::str::from_utf8(p).ok()),
        "loss_assessment": "historical_deletion_is_an_observed_diff_not_proof_of_unexplained_loss"
    });
    serde_json::to_writer(&mut *writer, &record).map_err(io::Error::other)?;
    writer.write_all(b"\n")
}

fn parse_commit_diff(
    repo: &Path,
    commit: &str,
    tree_oid: &str,
    parents: &[String],
    writer: &mut impl Write,
    blobs: &mut BlobReader,
) -> io::Result<u64> {
    let args = [
        "diff-tree",
        "--root",
        "-r",
        "--raw",
        "--no-ext-diff",
        "--no-textconv",
        "-z",
        "--no-commit-id",
        "-M",
        "-C",
        "--find-copies-harder",
        "-m",
        commit,
    ];
    let mut child = git_child(repo, &args)?;
    let stdout = child
        .child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("diff-tree stdout unavailable"))?;
    let mut reader = BufReader::new(stdout);
    let mut token = Vec::new();
    let mut count = 0u64;
    loop {
        token.clear();
        if reader.read_until(0, &mut token)? == 0 {
            break;
        }
        if token.last() == Some(&0) {
            token.pop();
        }
        if token.is_empty() {
            continue;
        }
        if token[0] != b':' {
            return Err(io::Error::other("malformed raw diff header"));
        }
        let fields: Vec<&[u8]> = token
            .split(|b| b.is_ascii_whitespace())
            .filter(|x| !x.is_empty())
            .collect();
        if fields.len() != 5 {
            return Err(io::Error::other(
                "raw diff header has unexpected field count",
            ));
        }
        let old_mode = std::str::from_utf8(fields[0].strip_prefix(b":").unwrap_or(fields[0]))
            .map_err(io::Error::other)?;
        let new_mode = std::str::from_utf8(fields[1]).map_err(io::Error::other)?;
        let old_oid = fields[2];
        let new_oid = fields[3];
        let status = std::str::from_utf8(fields[4]).map_err(io::Error::other)?;
        let mut old_path = Vec::new();
        if reader.read_until(0, &mut old_path)? == 0 {
            return Err(io::Error::other("raw diff missing path"));
        }
        if old_path.last() == Some(&0) {
            old_path.pop();
        }
        let mut new_path = Vec::new();
        let (old_path_ref, new_path_ref) = if status.starts_with('R') || status.starts_with('C') {
            if reader.read_until(0, &mut new_path)? == 0 {
                return Err(io::Error::other("raw rename/copy missing destination path"));
            }
            if new_path.last() == Some(&0) {
                new_path.pop();
            }
            (Some(old_path.as_slice()), Some(new_path.as_slice()))
        } else if status.starts_with('A') {
            (None, Some(old_path.as_slice()))
        } else if status.starts_with('D') {
            (Some(old_path.as_slice()), None)
        } else {
            (Some(old_path.as_slice()), Some(old_path.as_slice()))
        };
        write_event(
            writer,
            blobs,
            PathEvent {
                commit,
                tree_oid,
                parents,
                status,
                old_mode,
                new_mode,
                old_oid,
                new_oid,
                old_path: old_path_ref,
                new_path: new_path_ref,
            },
        )?;
        count = count
            .checked_add(1)
            .ok_or_else(|| io::Error::other("history event count overflow"))?;
    }
    drop(reader);
    child.wait("git diff-tree")?;
    Ok(count)
}

/// Lossless bounded-memory NDJSON stream of path events from refs, HEAD and reflogs.
/// A deletion event is not, by itself, evidence of unexplained loss or intent.
pub fn reconstruct(repo: &Path, destination: &Path) -> io::Result<(u64, u64)> {
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !parent.is_dir() {
        return Err(io::Error::other("history output parent does not exist"));
    }
    let name = destination
        .file_name()
        .ok_or_else(|| io::Error::other("history output has no filename"))?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let temp = parent.join(format!(
        ".{}.{}.{}.tmp",
        name.to_string_lossy(),
        std::process::id(),
        nonce
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| -> io::Result<(u64, u64)> {
        let mut commits_child = git_child(
            repo,
            &[
                "log",
                "--reverse",
                "--topo-order",
                "--all",
                "--reflog",
                "--format=%H%x09%T%x09%P",
                "HEAD",
            ],
        )?;
        let stdout = commits_child
            .child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("rev-list stdout unavailable"))?;
        let mut commits = BufReader::new(stdout);
        let mut blobs = BlobReader::spawn(repo)?;
        let mut commit_line = Vec::new();
        let mut commit_count = 0u64;
        let mut event_count = 0u64;
        loop {
            commit_line.clear();
            if commits.read_until(b'\n', &mut commit_line)? == 0 {
                break;
            }
            while matches!(commit_line.last(), Some(b'\n' | b'\r')) {
                commit_line.pop();
            }
            let line = std::str::from_utf8(&commit_line).map_err(io::Error::other)?;
            if line.is_empty() {
                continue;
            }
            let mut fields = line.splitn(3, '\t');
            let commit = fields
                .next()
                .ok_or_else(|| io::Error::other("missing commit ID"))?;
            let tree_oid = fields
                .next()
                .ok_or_else(|| io::Error::other("missing commit tree ID"))?;
            let parents: Vec<String> = fields
                .next()
                .unwrap_or("")
                .split_whitespace()
                .map(str::to_owned)
                .collect();
            if !matches!(commit.len(), 40 | 64) || !matches!(tree_oid.len(), 40 | 64) {
                return Err(io::Error::other("malformed commit or tree object ID"));
            }
            event_count = event_count
                .checked_add(parse_commit_diff(
                    repo, commit, tree_oid, &parents, &mut file, &mut blobs,
                )?)
                .ok_or_else(|| io::Error::other("history event count overflow"))?;
            commit_count = commit_count
                .checked_add(1)
                .ok_or_else(|| io::Error::other("commit count overflow"))?;
        }
        drop(commits);
        commits_child.wait("git log")?;
        blobs.finish()?;
        file.sync_all()?;
        fs::hard_link(&temp, destination)?;
        fs::remove_file(&temp)?;
        Ok((commit_count, event_count))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}
