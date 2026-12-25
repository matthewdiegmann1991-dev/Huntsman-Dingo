//! Read-only identity for an owned local service process. PID alone is not identity.
use std::path::Path;

fn is_boot_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn is_canonical_u64(value: &str) -> bool {
    value.parse::<u64>().is_ok_and(|n| n.to_string() == value)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn start_ticks(stat: &str, pid: u32) -> Result<u64, String> {
    let (prefix, tail) = stat.rsplit_once(')').ok_or("invalid proc stat")?;
    let (actual_pid, _) = prefix.split_once(" (").ok_or("invalid proc stat PID")?;
    if actual_pid.parse::<u32>().ok() != Some(pid) {
        return Err("proc stat PID mismatch".into());
    }
    let mut fields = tail.split_ascii_whitespace();
    let state = fields.next().ok_or("missing process state")?;
    if matches!(state, "Z" | "X" | "x") || state.len() != 1 {
        return Err("process is not live".into());
    }
    // Field 22: starttime, measured in kernel clock ticks since boot.
    fields
        .nth(18)
        .ok_or("missing process start time")?
        .parse::<u64>()
        .map_err(|_| "invalid process start time".into())
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn capture(pid: u32, binary: &Path) -> Result<String, String> {
    use std::fs;
    use std::os::unix::fs::MetadataExt;

    if !(2..=i32::MAX as u32).contains(&pid) {
        return Err("invalid service PID".into());
    }
    let proc_dir = Path::new("/proc").join(pid.to_string());
    let stat = proc_dir.join("stat");
    let exe = proc_dir.join("exe");
    let read_start = || {
        let value = fs::read_to_string(&stat).map_err(|e| e.to_string())?;
        start_ticks(&value, pid)
    };
    let initial = read_start()?;
    let expected = fs::canonicalize(binary).map_err(|e| e.to_string())?;
    let actual = fs::read_link(&exe).map_err(|e| e.to_string())?;
    if actual != expected {
        return Err("service executable path mismatch".into());
    }
    let expected_meta = fs::metadata(&expected).map_err(|e| e.to_string())?;
    let actual_meta = fs::metadata(&exe).map_err(|e| e.to_string())?;
    if !expected_meta.is_file()
        || expected_meta.dev() != actual_meta.dev()
        || expected_meta.ino() != actual_meta.ino()
    {
        return Err("service executable identity mismatch".into());
    }
    if read_start()? != initial {
        return Err("process identity changed during inspection".into());
    }
    // Some Android builds restrict access to boot_id. Keep that uncertainty
    // explicit rather than inventing a boot identity.
    let boot_id = fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| is_boot_uuid(s))
        .unwrap_or_else(|| "boot-id-unavailable".into());
    Ok(format!(
        "v1:{pid}:{initial}:{}:{}:{boot_id}",
        actual_meta.dev(),
        actual_meta.ino()
    ))
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn capture(_pid: u32, _binary: &Path) -> Result<String, String> {
    Err("process identity requires Linux or Android procfs".into())
}

pub fn command(pid: &str, binary: &str) -> Result<(), String> {
    let pid = pid.parse::<u32>().map_err(|_| "invalid service PID")?;
    println!("{}", capture(pid, Path::new(binary))?);
    Ok(())
}

// Inspection never removes a lock or signals its owner. Absence of procfs
// evidence is not proof that a process is absent, especially on Android.
fn inspect_lock(lock: &Path) -> String {
    use std::fs;
    use std::io::{ErrorKind, Read};

    match fs::symlink_metadata(lock) {
        Err(e) if e.kind() == ErrorKind::NotFound => return "LOCK_ABSENT".into(),
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
        _ => return "LOCK_UNSAFE_OR_UNAVAILABLE".into(),
    }
    let owner = lock.join("owner");
    match fs::symlink_metadata(&owner) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return "LOCK_OWNER_UNRECORDED".into();
        }
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() && meta.len() <= 256 => {}
        _ => return "LOCK_OWNER_MALFORMED_OR_UNAVAILABLE".into(),
    }
    let mut record = String::new();
    let result = fs::File::open(&owner).and_then(|file| file.take(257).read_to_string(&mut record));
    if result.is_err() || record.len() > 256 {
        return "LOCK_OWNER_MALFORMED_OR_UNAVAILABLE".into();
    }
    let mut lines = record.lines();
    let (Some(pid_text), Some(token), None) = (lines.next(), lines.next(), lines.next()) else {
        return "LOCK_OWNER_MALFORMED_OR_UNAVAILABLE".into();
    };
    let Ok(pid) = pid_text.parse::<u32>() else {
        return "LOCK_OWNER_MALFORMED_OR_UNAVAILABLE".into();
    };
    if !(2..=i32::MAX as u32).contains(&pid) || pid.to_string() != pid_text {
        return "LOCK_OWNER_MALFORMED_OR_UNAVAILABLE".into();
    }
    let fields: Vec<_> = token.split(':').collect();
    if fields.len() != 6
        || fields[0] != "v1"
        || fields[1] != pid_text
        || fields[2..5].iter().any(|v| !is_canonical_u64(v))
        || (fields[5] != "boot-id-unavailable" && !is_boot_uuid(fields[5]))
    {
        return "LOCK_OWNER_MALFORMED_OR_UNAVAILABLE".into();
    }
    let exe = Path::new("/proc").join(pid_text).join("exe");
    match capture(pid, &exe) {
        Ok(actual) if actual == token => format!("LOCK_OWNER_MATCHED pid={pid}"),
        Ok(_) => format!("LOCK_OWNER_MISMATCH pid={pid}"),
        Err(_) => format!("LOCK_OWNER_UNAVAILABLE pid={pid}"),
    }
}

pub fn lock_status(lock: &str) {
    println!("{}", inspect_lock(Path::new(lock)));
}

#[cfg(all(test, any(target_os = "linux", target_os = "android")))]
mod tests {
    use super::*;

    fn stat(pid: u32, state: &str, ticks: &str) -> String {
        format!(
            "{pid} (name with ) parentheses) {state} {} {ticks}",
            "0 ".repeat(18).trim()
        )
    }

    #[test]
    fn parses_start_time_not_comm_fields() {
        // After state, fields 4..21 contain eighteen values.
        let value = stat(42, "S", "98765");
        assert_eq!(start_ticks(&value, 42), Ok(98765));
        assert!(start_ticks(&value, 43).is_err());
        assert!(start_ticks("42 (broken) S 0", 42).is_err());
    }

    #[test]
    fn rejects_zombies_and_bad_values() {
        assert!(start_ticks(&stat(42, "Z", "99"), 42).is_err());
        assert!(start_ticks(&stat(42, "S", "invalid"), 42).is_err());
        assert!(capture(0, Path::new("/proc/self/exe")).is_err());
        assert!(capture(1, Path::new("/proc/self/exe")).is_err());
    }

    #[test]
    fn stable_owned_identity() -> Result<(), Box<dyn std::error::Error>> {
        let pid = std::process::id();
        let exe = std::env::current_exe()?;
        let a = capture(pid, &exe)?;
        let b = capture(pid, &exe)?;
        assert_eq!(a, b);
        assert!(capture(pid, Path::new("/proc/self/stat")).is_err());
        Ok(())
    }
}
