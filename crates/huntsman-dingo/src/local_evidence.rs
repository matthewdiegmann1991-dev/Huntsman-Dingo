//! Read once, hash the exact parsed bytes and never follow document references.
use ring::digest::{SHA256, digest};
use std::fmt::Write as _;
use std::fs::File;
use std::io::Read;

const MAX_BYTES: u64 = 8 * 1024 * 1024;

pub(crate) fn read(path: &str) -> Result<(Vec<u8>, String), &'static str> {
    let mut bytes = Vec::new();
    // Reject named pipes before open, then recheck the actual file handle.
    if !std::path::Path::new(path).is_file() {
        return Err("expected regular file");
    }
    let file = File::open(path).map_err(|_| "cannot open snapshot")?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err("expected regular file");
    }
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read snapshot")?;
    if bytes.len() as u64 > MAX_BYTES || bytes.contains(&0) {
        return Err("oversize snapshot or NUL");
    }
    let mut sha256 = String::with_capacity(64);
    for b in digest(&SHA256, &bytes).as_ref() {
        write!(&mut sha256, "{b:02x}").map_err(|_| "digest formatting")?;
    }
    Ok((bytes, sha256))
}
