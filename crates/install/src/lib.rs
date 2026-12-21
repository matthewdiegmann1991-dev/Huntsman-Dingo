#![forbid(unsafe_code)]

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Error};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn prefix() -> io::Result<PathBuf> {
    let p = PathBuf::from(env::var_os("PREFIX").ok_or(Error::other("missing PREFIX"))?);
    if !p.is_absolute() || p.starts_with("/sdcard") || p.starts_with("/storage") {
        return Err(Error::other("expected private Termux prefix"));
    }
    Ok(p)
}

pub fn root() -> io::Result<PathBuf> {
    let path = prefix()?.join("var/lib/huntsman-dingo");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&path)?;
    let meta = fs::symlink_metadata(&path)?;
    if !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
        return Err(Error::other("expected private directory with mode 0700"));
    }
    Ok(path)
}

pub fn database() -> io::Result<PathBuf> {
    match env::var_os("HUNTSMAN_INVESTIGATIONS_DB") {
        Some(path) => Ok(PathBuf::from(path)),
        None => Ok(root()?.join("cases.sqlite3")),
    }
}

fn integrity(path: &Path) -> io::Result<()> {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let db = rusqlite::Connection::open_with_flags(path, flags).map_err(Error::other)?;
    let result: String = db
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .map_err(Error::other)?;
    if result != "ok" {
        return Err(Error::other("database failed quick_check"));
    }
    Ok(())
}

pub fn doctor() -> io::Result<()> {
    let dir = root()?;
    let path = database()?;
    if path.try_exists()? {
        integrity(&path)?;
    }
    let env_file = dir.join("credentials.env");
    if env_file.try_exists()? {
        let meta = fs::symlink_metadata(env_file)?;
        if !meta.is_file() || meta.permissions().mode() & 0o777 != 0o600 {
            return Err(Error::other("credentials.env must have mode 0600"));
        }
    }
    println!("HUNTSMAN_DOCTOR_OK");
    Ok(())
}

fn check(path: &Path) -> io::Result<()> {
    let out = Command::new(path).arg("doctor").output()?;
    if !out.status.success() || out.stdout != b"HUNTSMAN_DOCTOR_OK\n" {
        return Err(Error::other("candidate doctor failed"));
    }
    Ok(())
}

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn identical(source: &Path, target: &Path) -> io::Result<bool> {
    use std::io::Read;
    let mut left = File::open(source)?;
    let mut right = File::open(target)?;
    let mut remaining = left.metadata()?.len();
    if remaining != right.metadata()?.len() {
        return Ok(false);
    }
    let mut a = [0; 16384];
    let mut b = [0; 16384];
    while remaining != 0 {
        let n = remaining.min(a.len() as u64) as usize;
        left.read_exact(&mut a[..n])?;
        right.read_exact(&mut b[..n])?;
        if a[..n] != b[..n] {
            return Ok(false);
        }
        remaining -= n as u64;
    }
    Ok(true)
}

pub fn enable_boot() -> io::Result<()> {
    use std::io::Write;
    let home = PathBuf::from(env::var_os("HOME").ok_or(Error::other("missing HOME"))?);
    let dir = home.join(".termux/boot");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    if !fs::symlink_metadata(&dir)?.is_dir() {
        return Err(Error::other("expected a boot directory"));
    }
    let target = dir.join("90-huntsman-dingo");
    let script = concat!(
        "#!/data/data/com.termux/files/usr/bin/sh\n",
        "exec \"$PREFIX/bin/huntsman-dingo\" start\n"
    )
    .as_bytes();
    if target.try_exists()? {
        let meta = fs::symlink_metadata(&target)?;
        if meta.is_file() && meta.len() == script.len() as u64 && fs::read(&target)? == script {
            return fs::set_permissions(target, fs::Permissions::from_mode(0o700));
        }
        return Err(Error::other("refusing to overwrite existing boot script"));
    }
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o700)
        .open(target)?;
    file.write_all(script)?;
    file.sync_all()
}

pub fn install(source: &Path) -> io::Result<()> {
    let dir = root()?;
    let config = dir.join("credentials.env");
    if !config.try_exists()? {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(config)?;
    }
    doctor()?;
    let bin = prefix()?.join("bin");
    fs::create_dir_all(&bin)?;
    let target = bin.join("huntsman-dingo");
    let lock = bin.join(".huntsman-dingo.install.lock");
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&lock)?;
    let _lock = Temp(lock);
    if target.try_exists()? {
        if !fs::symlink_metadata(&target)?.is_file() {
            return Err(Error::other("refusing to replace non-file"));
        }
        if identical(source, &target)? {
            return check(&target);
        }
    }
    let tmp = bin.join(".huntsman-dingo.new");
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o700)
        .open(&tmp)?;
    let guard = Temp(tmp);
    io::copy(&mut File::open(source)?, &mut file)?;
    file.sync_all()?;
    drop(file);
    check(&guard.0)?;
    let previous = bin.join(".huntsman-dingo.previous");
    let replacing = target.try_exists()?;
    if replacing {
        let meta = fs::symlink_metadata(&target)?;
        if !meta.is_file() {
            return Err(Error::other("refusing to replace non-file"));
        }
        check(&target)?;
        let link = bin.join(".huntsman-dingo.rollback");
        fs::hard_link(&target, &link)?;
        fs::rename(link, &previous)?;
    }
    let fallback = replacing.then_some(previous.as_path());
    activate(&guard.0, &target, fallback, check)?;
    File::open(bin)?.sync_all()
}

fn activate(
    staged: &Path,
    target: &Path,
    rollback: Option<&Path>,
    validate: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    fs::rename(staged, target)?;
    if let Err(err) = validate(target) {
        if let Some(previous) = rollback {
            fs::rename(previous, target)?;
        } else {
            fs::remove_file(target)?;
        }
        return Err(err);
    }
    Ok(())
}

pub fn backup() -> io::Result<PathBuf> {
    let path = database()?;
    integrity(&path)?;
    let name = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(Error::other)?
        .as_nanos();
    let output = root()?.join(format!("backup-{name}.sqlite3"));
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let db = rusqlite::Connection::open_with_flags(path, flags).map_err(Error::other)?;
    db.backup(rusqlite::DatabaseName::Main, &output, None)
        .map_err(Error::other)?;
    integrity(&output)?;
    Ok(output)
}

pub fn restore(name: &str) -> io::Result<()> {
    if !name.starts_with("backup-") || !name.ends_with(".sqlite3") || name.contains('/') {
        return Err(Error::other("expected a local backup filename"));
    }
    let input = root()?.join(name);
    if !fs::symlink_metadata(&input)?.is_file() {
        return Err(Error::other("invalid backup"));
    }
    integrity(&input)?;
    let path = database()?;
    if path.try_exists()? {
        println!("Recovery copy: {}", backup()?.display());
    }
    let mut db = rusqlite::Connection::open(&path).map_err(Error::other)?;
    db.restore(rusqlite::DatabaseName::Main, input, None::<fn(_)>)
        .map_err(Error::other)?;
    integrity(&path)
}

#[test]
fn restores_previous_bytes_after_failed_activation() -> io::Result<()> {
    let dir = env::temp_dir().join(format!("hd-revert-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let staged = dir.join("staged");
    let target = dir.join("target");
    let old = dir.join("previous");
    fs::write(&target, b"known-good")?;
    fs::hard_link(&target, &old)?;
    fs::write(&staged, b"candidate")?;
    let result = activate(&staged, &target, Some(&old), |path| {
        assert_eq!(fs::read(path)?, b"candidate");
        Err(Error::other("doctor failed"))
    });
    assert!(result.is_err());
    assert_eq!(fs::read(&target)?, b"known-good");
    fs::remove_dir_all(dir)
}
