#![forbid(unsafe_code)]

use std::{
    env,
    fs::OpenOptions,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

struct Sha256 {
    state: [u32; 8],
    block: [u8; 64],
    used: usize,
    bytes: u64,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            block: [0; 64],
            used: 0,
            bytes: 0,
        }
    }

    fn update(&mut self, mut input: &[u8]) {
        self.bytes = self.bytes.wrapping_add(input.len() as u64);
        if self.used != 0 {
            let take = (64 - self.used).min(input.len());
            self.block[self.used..self.used + take].copy_from_slice(&input[..take]);
            self.used += take;
            input = &input[take..];
            if self.used == 64 {
                let block = self.block;
                self.compress(&block);
                self.used = 0;
            }
        }
        while input.len() >= 64 {
            let mut block = [0; 64];
            block.copy_from_slice(&input[..64]);
            self.compress(&block);
            input = &input[64..];
        }
        if !input.is_empty() {
            self.block[..input.len()].copy_from_slice(input);
            self.used = input.len();
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, chunk) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..64 {
            let x = w[i - 15];
            let y = w[i - 2];
            let s0 = x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3);
            let s1 = y.rotate_right(17) ^ y.rotate_right(19) ^ (y >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, value) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(value);
        }
    }

    fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.bytes.wrapping_mul(8);
        self.block[self.used] = 0x80;
        self.used += 1;
        if self.used > 56 {
            self.block[self.used..].fill(0);
            let block = self.block;
            self.compress(&block);
            self.block = [0; 64];
            self.used = 0;
        }
        self.block[self.used..56].fill(0);
        self.block[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.block;
        self.compress(&block);
        let mut output = [0; 32];
        for (chunk, word) in output.as_chunks_mut::<4>().0.iter_mut().zip(self.state) {
            chunk.copy_from_slice(&word.to_be_bytes());
        }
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

fn scan_objects(repo: &Path) -> io::Result<(u64, u64, String)> {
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
    let mut inventory_hasher = Sha256::new();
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
        objects = objects.saturating_add(1);
        if fields[1] == b"blob" {
            blobs = blobs.saturating_add(1);
            let digest = batch.hash_blob(oid)?;
            inventory_hasher.update(oid.as_bytes());
            inventory_hasher.update(&[0]);
            inventory_hasher.update(&digest);
        }
    }

    drop(lines);
    inventory.wait_success("git cat-file --batch-all-objects")?;
    batch.finish()?;
    Ok((objects, blobs, hex(&inventory_hasher.finalize())))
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

fn parse_args() -> io::Result<(PathBuf, PathBuf)> {
    let mut repo = PathBuf::from(".");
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
            Some("--output") => {
                output = Some(
                    args.next()
                        .map(PathBuf::from)
                        .ok_or_else(|| io::Error::other("--output requires a path"))?,
                );
            }
            Some("--help") | Some("-h") => {
                println!("provenance-audit --repo PATH --output NEW_REPORT.json");
                std::process::exit(0);
            }
            _ => return Err(io::Error::other("unknown argument; use --help")),
        }
    }
    Ok((
        repo,
        output.ok_or_else(|| io::Error::other("--output is required"))?,
    ))
}

fn run() -> io::Result<()> {
    let (repo, output) = parse_args()?;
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
    let (objects, blobs, inventory_fingerprint) = scan_objects(&repo)?;
    let generated_unix_time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_secs();

    let report = serde_json::json!({
        "schema": "huntsman-rust-object-inventory-v1",
        "generated_unix_time": generated_unix_time,
        "repository": repo,
        "head": head,
        "branch": branch,
        "detached_head": branch_output.status.code().unwrap_or(1) != 0,
        "shallow_repository": shallow,
        "git_object_format": object_format,
        "git_objects_scanned": objects,
        "git_blobs_sha256_scanned": blobs,
        "ordered_sha256_inventory_fingerprint": inventory_fingerprint,
        "inventory_fingerprint_order": "Git cat-file --batch-all-objects enumeration order",
        "sha256_scope": "raw blob contents; independent of Git object ID format",
        "path_history_reconstruction": "NOT_YET_IMPLEMENTED",
        "manifest_classification": "NOT_YET_IMPLEMENTED",
        "available_object_database_scan_complete": true,
        "full_historical_reconstruction_complete": false
    });
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !parent.is_dir() {
        return Err(io::Error::other("report parent directory does not exist"));
    }
    let file_name = output
        .file_name()
        .ok_or_else(|| io::Error::other("report path has no filename"))?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let temp_name = format!(
        ".{}.{}.{}.tmp",
        file_name.to_string_lossy(),
        std::process::id(),
        nonce
    );
    let temp_path = parent.join(temp_name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp_path)?;
    let write_result = (|| -> io::Result<()> {
        serde_json::to_writer_pretty(&mut file, &report).map_err(io::Error::other)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        std::fs::hard_link(&temp_path, &output)?;
        std::fs::remove_file(&temp_path)?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = std::fs::remove_file(&temp_path);
    }
    write_result?;
    println!(
        "{}",
        serde_json::to_string(&serde_json::json!({
            "status": "PASS",
            "head": head,
            "objects": objects,
            "blobs": blobs,
            "ordered_sha256_inventory_fingerprint": inventory_fingerprint,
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
            let (objects, blobs, fingerprint) = scan_objects(&repo)?;
            assert!(
                objects >= 4,
                "expected commits, trees and blobs to be inventoried"
            );
            assert!(
                blobs >= 2,
                "expected committed and orphan blobs to be inventoried"
            );
            assert_eq!(fingerprint.len(), 64);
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
}
