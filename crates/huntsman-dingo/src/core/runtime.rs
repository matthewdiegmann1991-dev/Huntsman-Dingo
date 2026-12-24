#![forbid(unsafe_code)]

use std::env;
use std::fs::{self, File};
use std::io::{self, Read};
use std::net::{SocketAddr, TcpStream};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const RSS_CEILING_KB: u64 = 131_072; // 128 MiB
pub const MIN_FREE_DISK_KB: u64 = 524_288; // 512 MiB
pub const LOOPBACK_PORTS: [u16; 3] = [8080, 18866, 18867];
pub const STAYWATCH_PORT: u16 = 8765;
pub const CORE_MODULES: [&str; 10] = [
    "domain",
    "graph",
    "ingest",
    "ledger",
    "recovery",
    "runtime",
    "scheduler",
    "search",
    "spatial",
    "transport",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaReport {
    pub status: String,
    pub mode_octal: String,
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortReport {
    pub port: u16,
    pub open: bool,
}

pub fn escape_json(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

pub fn json_opt_u64(val: Option<u64>) -> String {
    val.map_or_else(|| "null".to_string(), |v| v.to_string())
}

pub fn json_opt_bool(val: Option<bool>) -> &'static str {
    match val {
        Some(true) => "true",
        Some(false) => "false",
        None => "null",
    }
}

pub fn unix_timestamp_utc() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn parse_proc_status_kb(status_text: &str, key: &str) -> Option<u64> {
    let mut matches = status_text
        .lines()
        .filter_map(|line| line.strip_prefix(key));
    let mut fields = matches.next()?.split_whitespace();
    let digits = fields.next()?;
    if !digits.bytes().all(|b| b.is_ascii_digit())
        || fields.next()? != "kB"
        || fields.next().is_some()
        || matches.next().is_some()
    {
        return None;
    }
    digits.parse::<u64>().ok()
}

pub fn read_self_memory_kb() -> (Option<u64>, Option<u64>) {
    let content = match fs::read_to_string("/proc/self/status") {
        Ok(c) => c,
        Err(_) => return (None, None),
    };
    (
        parse_proc_status_kb(&content, "VmRSS:"),
        parse_proc_status_kb(&content, "VmHWM:"),
    )
}

pub fn rss_within_ceiling(rss_kb: u64) -> bool {
    rss_kb <= RSS_CEILING_KB
}

/// Parses `df -Pk` available 1024-byte blocks, handling wrapped device/mount lines.
pub fn parse_df_pk_available_kb(output: &str) -> Option<u64> {
    let mut lines = output.lines();
    let _header = lines.next()?;
    let tokens: Vec<&str> = lines.flat_map(str::split_whitespace).collect();
    // Locate the numeric POSIX columns rather than counting from the end:
    // a filesystem or mount path may contain whitespace. Reject ambiguity.
    let mut candidates = tokens.windows(6).filter_map(|row| {
        row[1].parse::<u64>().ok()?;
        row[2].parse::<u64>().ok()?;
        let available = row[3].parse::<u64>().ok()?;
        row[4].strip_suffix('%')?.parse::<u64>().ok()?;
        Some(available)
    });
    let available = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    Some(available)
}

pub fn read_free_disk_kb(path: &Path) -> Option<u64> {
    let target = if path.exists() { path } else { Path::new(".") };
    let out = Command::new("df").arg("-Pk").arg(target).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    parse_df_pk_available_kb(&text)
}

pub fn classify_private_mode(mode: u32) -> (String, bool) {
    let perms = mode & 0o777;
    let octal = format!("{perms:04o}");
    let ok = (perms & 0o077) == 0;
    (octal, ok)
}

fn classify_metadata_error(error: &io::Error) -> MetaReport {
    let missing = error.kind() == io::ErrorKind::NotFound;
    MetaReport {
        status: if missing { "missing" } else { "unavailable" }.to_string(),
        mode_octal: "none".to_string(),
        ok: missing,
    }
}

/// Inspects only filesystem metadata for keys.json. Never opens or reads file contents.
pub fn inspect_keys_metadata(path: &Path) -> MetaReport {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(error) => return classify_metadata_error(&error),
    };
    if meta.file_type().is_symlink() {
        return MetaReport {
            status: "symlink_disallowed".to_string(),
            mode_octal: "invalid".to_string(),
            ok: false,
        };
    }
    if !meta.is_file() {
        return MetaReport {
            status: "non_file".to_string(),
            mode_octal: "invalid".to_string(),
            ok: false,
        };
    }
    #[cfg(unix)]
    {
        let (octal, ok) = classify_private_mode(meta.permissions().mode());
        let status = if ok { "strict" } else { "insecure" };
        MetaReport {
            status: status.to_string(),
            mode_octal: octal,
            ok,
        }
    }
    #[cfg(not(unix))]
    {
        MetaReport {
            status: "unchecked".to_string(),
            mode_octal: "n/a".to_string(),
            ok: true,
        }
    }
}

pub fn inspect_dir_metadata(path: &Path) -> MetaReport {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(error) => return classify_metadata_error(&error),
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return MetaReport {
            status: "non_dir".to_string(),
            mode_octal: "invalid".to_string(),
            ok: false,
        };
    }
    #[cfg(unix)]
    {
        let (octal, ok) = classify_private_mode(meta.permissions().mode());
        let status = if ok { "strict" } else { "insecure" };
        MetaReport {
            status: status.to_string(),
            mode_octal: octal,
            ok,
        }
    }
    #[cfg(not(unix))]
    {
        MetaReport {
            status: "unchecked".to_string(),
            mode_octal: "n/a".to_string(),
            ok: true,
        }
    }
}

pub fn is_elf_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && &bytes[0..4] == b"\x7fELF"
}

pub fn check_self_elf() -> bool {
    let exe = match env::current_exe() {
        Ok(p) => p,
        Err(_) => return false,
    };
    let mut file = match File::open(exe) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).is_ok() && is_elf_magic(&magic)
}

pub fn probe_loopback_port(port: u16, timeout_ms: u64) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(timeout_ms)).is_ok()
}

pub fn probe_default_loopback_ports(timeout_ms: u64) -> Vec<PortReport> {
    LOOPBACK_PORTS
        .iter()
        .map(|&port| PortReport {
            port,
            open: probe_loopback_port(port, timeout_ms),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_escaping_handles_quotes_slashes_and_controls() {
        assert_eq!(
            escape_json("a\"b\\c\n\r\t\x07"),
            "a\\\"b\\\\c\\n\\r\\t\\u0007"
        );
    }

    #[test]
    fn parses_vm_rss_and_vm_hwm_kb_lines() {
        let sample = "Name:\tdoctor\nVmHWM:\t   6144 kB\nVmRSS:\t   4012 kB\n";
        assert_eq!(parse_proc_status_kb(sample, "VmRSS:"), Some(4012));
        assert_eq!(parse_proc_status_kb(sample, "VmHWM:"), Some(6144));
        assert_eq!(parse_proc_status_kb("Name:\tdoctor\n", "VmRSS:"), None);
    }

    #[test]
    fn memory_measurement_requires_one_exact_kib_field() {
        for invalid in [
            "VmRSS: 1 MB\n",
            "VmRSS: 1\n",
            "VmRSS: 1 kB extra\n",
            "VmRSS: +1 kB\n",
            "VmRSS: -1 kB\n",
            "VmRSS: 18446744073709551616 kB\n",
            "VmRSS: 1 kB\nVmRSS: 999999 kB\n",
            "VmRSS: 1 kB\nVmRSS: 1 kB\n",
        ] {
            assert_eq!(parse_proc_status_kb(invalid, "VmRSS:"), None, "{invalid:?}");
        }
        assert_eq!(parse_proc_status_kb("VmRSS:\t0 kB\n", "VmRSS:"), Some(0));
        assert_eq!(
            parse_proc_status_kb("VmHWM: 4096 kB\nVmRSS: 2048 kB\n", "VmHWM:"),
            Some(4096)
        );
    }

    #[test]
    fn parses_df_pk_single_and_wrapped_lines() {
        let single = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/block/dm-0 100000 40000 60000 40% /data\n";
        let wrapped = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/block/very-long-mapper-name\n  100000 40000 59000 41% /data\n";
        assert_eq!(parse_df_pk_available_kb(single), Some(60_000));
        assert_eq!(parse_df_pk_available_kb(wrapped), Some(59_000));
        assert_eq!(parse_df_pk_available_kb("header only\n"), None);
    }

    #[test]
    fn df_parser_handles_whitespace_paths_and_rejects_ambiguous_records() {
        let header = "Filesystem 1024-blocks Used Available Capacity Mounted on\n";
        let spaced =
            format!("{header}/dev/mapper/my disk 100000 40000 60000 40% /mnt/my volume 1 2 3\n");
        assert_eq!(parse_df_pk_available_kb(&spaced), Some(60_000));
        let multiple = format!("{header}/dev/a 100 20 80 20% /a\n/dev/b 200 40 160 20% /b\n");
        assert_eq!(parse_df_pk_available_kb(&multiple), None);
        let malformed = format!("{header}/dev/a 100 bad 80 20% /a\n");
        assert_eq!(parse_df_pk_available_kb(&malformed), None);
        let missing_capacity = format!("{header}/dev/a 100 20 80 bad /a\n");
        assert_eq!(parse_df_pk_available_kb(&missing_capacity), None);
    }

    #[cfg(unix)]
    #[test]
    fn disk_check_does_not_substitute_current_filesystem() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let invalid = root.join("Cargo.toml").join("not-a-directory");
        assert!(read_free_disk_kb(root).is_some());
        assert_eq!(read_free_disk_kb(&invalid), None);
    }

    #[test]
    fn classifies_private_modes_and_elf_magic() {
        assert_eq!(classify_private_mode(0o100600), ("0600".to_string(), true));
        assert_eq!(classify_private_mode(0o040700), ("0700".to_string(), true));
        assert_eq!(classify_private_mode(0o100644), ("0644".to_string(), false));
        assert_eq!(classify_private_mode(0o040755), ("0755".to_string(), false));
        assert!(is_elf_magic(b"\x7fELF\x02"));
        assert!(!is_elf_magic(b"#!/b"));
        assert!(!is_elf_magic(b"\x7fE"));
    }

    #[test]
    fn metadata_errors_distinguish_absence_from_failed_inspection() {
        let missing = classify_metadata_error(&io::Error::from(io::ErrorKind::NotFound));
        assert_eq!(missing.status, "missing");
        assert!(missing.ok);
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::NotADirectory,
            io::ErrorKind::Other,
        ] {
            let report = classify_metadata_error(&io::Error::from(kind));
            assert_eq!(report.status, "unavailable");
            assert!(!report.ok);
        }
    }

    #[cfg(unix)]
    #[test]
    fn cannot_inspect_child_of_regular_file() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("Cargo.toml")
            .join("unreachable");
        for report in [inspect_keys_metadata(&path), inspect_dir_metadata(&path)] {
            assert_eq!(report.status, "unavailable");
            assert!(!report.ok);
        }
    }

    #[test]
    fn validates_rss_ceiling_and_closed_port() {
        assert!(rss_within_ceiling(RSS_CEILING_KB));
        assert!(!rss_within_ceiling(RSS_CEILING_KB + 1));
        assert!(!probe_loopback_port(18899, 50));
    }
}
