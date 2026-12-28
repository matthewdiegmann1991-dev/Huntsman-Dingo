//! Read-only local public-key inventory. Never reads private-key contents.
//! Run on the device being audited. No network or account mutations.
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};

fn is_public_key_name(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "pub")
}
fn scan(dir: &Path, out: &mut dyn Write) -> io::Result<()> {
    if !dir.is_dir() {
        writeln!(out, "UNAVAILABLE\t{}", dir.display())?;
        return Ok(());
    }
    let mut entries = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        if !is_public_key_name(&path) || !entry.file_type()?.is_file() {
            continue;
        }
        let meta = fs::metadata(&path)?;
        if meta.len() > 1024 * 1024 {
            writeln!(out, "SKIPPED_TOO_LARGE\t{}", path.display())?;
            continue;
        }
        // ssh-keygen reads only the .pub file and computes its fingerprint.
        match Command::new("ssh-keygen").arg("-lf").arg(&path).output() {
            Ok(result) if result.status.success() => {
                let summary = String::from_utf8_lossy(&result.stdout);
                for line in summary.lines() {
                    writeln!(out, "PUBLIC_KEY\t{}\t{}", path.display(), line)?;
                }
            }
            Ok(result) => writeln!(
                out,
                "UNPARSEABLE_PUBLIC_KEY\t{}\texit={}",
                path.display(),
                result.status
            )?,
            Err(e) => writeln!(
                out,
                "SSH_KEYGEN_UNAVAILABLE\t{}\t{}",
                path.display(),
                e.kind()
            )?,
        }
    }
    Ok(())
}
fn main() -> io::Result<()> {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is unset"))?;
    let stdout = io::stdout();
    let mut out = stdout.lock();
    writeln!(out, "HUNTSMAN_PUBLIC_KEY_INVENTORY_V1")?;
    writeln!(
        out,
        "SCOPE\tlocal ~/.ssh/*.pub only; no private keys, no account API, no writes"
    )?;
    scan(&home.join(".ssh"), &mut out)?;
    writeln!(
        out,
        "GPG\tNOT_INSPECTED; use gpg --list-public-keys --with-fingerprint locally"
    )?;
    writeln!(
        out,
        "GITHUB\tNOT_INSPECTED; account signing/authentication keys require GitHub settings API or browser"
    )?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_extension_only() {
        assert!(is_public_key_name(Path::new("id_ed25519.pub")));
        assert!(!is_public_key_name(Path::new("id_ed25519")));
        assert!(!is_public_key_name(Path::new("known_hosts")));
    }
}
