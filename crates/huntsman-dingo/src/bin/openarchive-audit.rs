//! Run openarchive-audit DIRECTORY. File numbers follow sorted openarchive-*.txt paths.
//! Compares complete whitespace-normalised bodies. No identity or field matching.
#![forbid(unsafe_code)]
use std::{env, fs, io::Read, process::ExitCode};

#[path = "openarchive_audit/audit.rs"]
mod audit;
use audit::{Audit, Result, LIMIT};


fn run() -> Result<String> {
    let mut args = env::args_os().skip(1);
    let dir = args
        .next()
        .filter(|_| args.next().is_none())
        .ok_or("usage: openarchive-audit DIRECTORY")?;
    let err = "cannot read input";
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir).map_err(|_| err)? {
        let item = entry.map_err(|_| err)?;
        let name = item.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("openarchive-") && name.ends_with(".txt") {
            if !item.file_type().map_err(|_| err)?.is_file() {
                return Err("regular files required");
            }
            if paths.len() == 64 {
                return Err(LIMIT);
            }
            paths.push(item.path());
        }
    }
    if paths.is_empty() {
        return Err("no openarchive-*.txt exports");
    }
    paths.sort();
    let mut audit = Audit::default();
    let mut remaining = 16 * 1024 * 1024usize;
    for path in paths {
        let mut data = String::new();
        fs::File::open(path)
            .map_err(|_| err)?
            .take(remaining as u64 + 1)
            .read_to_string(&mut data)
            .map_err(|_| err)?;
        remaining = remaining.checked_sub(data.len()).ok_or(LIMIT)?;
        audit.add(&data)?;
    }
    Ok(audit.report())
}
fn main() -> ExitCode {
    match run() {
        Ok(report) => {
            println!("{report}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

