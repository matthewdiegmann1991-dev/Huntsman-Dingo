#![forbid(unsafe_code)]

use huntsman_dingo::core::runtime::{
    MIN_FREE_DISK_KB, MetaReport, PortReport, RSS_CEILING_KB, check_self_elf, escape_json,
    inspect_dir_metadata, inspect_keys_metadata, json_opt_bool, json_opt_u64,
    probe_default_loopback_ports, read_free_disk_kb, read_self_memory_kb, rss_within_ceiling,
    unix_timestamp_utc,
};
use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const LOOPBACK_TIMEOUT_MS: u64 = 250;

#[derive(Debug, Clone, PartialEq, Eq)]
struct RepoReport {
    path: String,
    head_short: String,
    branch: String,
    dirty: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DiagnosticReport {
    timestamp_utc: u64,
    arch: String,
    os: String,
    rustc_version: String,
    cargo_version: String,
    repo: RepoReport,
    elf_ok: bool,
    vm_rss_kb: Option<u64>,
    vm_hwm_kb: Option<u64>,
    rss_ceiling_kb: u64,
    rss_ok: bool,
    disk_free_kb: Option<u64>,
    disk_min_kb: u64,
    disk_ok: bool,
    state_dir: MetaReport,
    keys_file: MetaReport,
    ports: Vec<PortReport>,
    overall_ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CliOptions {
    bundle: bool,
    strict: bool,
    help: bool,
    repo_dir: PathBuf,
    state_dir: Option<PathBuf>,
}

fn parse_args<I>(args: I) -> Result<CliOptions, String>
where
    I: IntoIterator<Item = String>,
{
    let mut opts = CliOptions {
        bundle: false,
        strict: false,
        help: false,
        repo_dir: PathBuf::from("."),
        state_dir: None,
    };
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--bundle" => opts.bundle = true,
            "--strict" => opts.strict = true,
            "--help" | "-h" => opts.help = true,
            "--repo" => {
                let val = iter
                    .next()
                    .filter(|value| !value.is_empty() && !value.starts_with('-'))
                    .ok_or_else(|| "--repo requires a directory path".to_string())?;
                opts.repo_dir = PathBuf::from(val);
            }
            "--state-dir" => {
                let val = iter
                    .next()
                    .filter(|value| !value.is_empty() && !value.starts_with('-'))
                    .ok_or_else(|| "--state-dir requires a directory path".to_string())?;
                opts.state_dir = Some(PathBuf::from(val));
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(opts)
}

fn run_single_line_cmd(program: &str, args: &[&str]) -> String {
    match Command::new(program).args(args).output() {
        Ok(out) if out.status.success() => {
            let line = String::from_utf8_lossy(&out.stdout)
                .lines()
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
            if line.is_empty() {
                "unknown".to_string()
            } else {
                line
            }
        }
        _ => "unknown".to_string(),
    }
}

fn run_git_cmd(repo_dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("--no-pager")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(repo_dir)
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

fn inspect_repo(repo_dir: &Path) -> RepoReport {
    let head_short = run_git_cmd(repo_dir, &["rev-parse", "--short", "HEAD"])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    let branch = run_git_cmd(repo_dir, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    let dirty = run_git_cmd(
        repo_dir,
        &["status", "--porcelain", "--untracked-files=all"],
    )
    .map(|s| !s.trim().is_empty());
    RepoReport {
        path: repo_dir.to_string_lossy().to_string(),
        head_short,
        branch,
        dirty,
    }
}

fn format_bundle_json(report: &DiagnosticReport) -> String {
    let ports_json: Vec<String> = report
        .ports
        .iter()
        .map(|p| format!("{{\"port\":{},\"open\":{}}}", p.port, p.open))
        .collect();
    format!(
        "{{\"timestamp_utc\":{},\"arch\":\"{}\",\"os\":\"{}\",\"rustc\":\"{}\",\"cargo\":\"{}\",\"repo\":{{\"path\":\"{}\",\"branch\":\"{}\",\"head\":\"{}\",\"dirty\":{}}},\"elf_ok\":{},\"vm_rss_kb\":{},\"vm_hwm_kb\":{},\"rss_ceiling_kb\":{},\"rss_ok\":{},\"disk_free_kb\":{},\"disk_min_kb\":{},\"disk_ok\":{},\"state_dir\":{{\"status\":\"{}\",\"mode\":\"{}\",\"ok\":{}}},\"keys_file\":{{\"status\":\"{}\",\"mode\":\"{}\",\"ok\":{}}},\"ports\":[{}],\"overall_ok\":{}}}",
        report.timestamp_utc,
        escape_json(&report.arch),
        escape_json(&report.os),
        escape_json(&report.rustc_version),
        escape_json(&report.cargo_version),
        escape_json(&report.repo.path),
        escape_json(&report.repo.branch),
        escape_json(&report.repo.head_short),
        json_opt_bool(report.repo.dirty),
        report.elf_ok,
        json_opt_u64(report.vm_rss_kb),
        json_opt_u64(report.vm_hwm_kb),
        report.rss_ceiling_kb,
        report.rss_ok,
        json_opt_u64(report.disk_free_kb),
        report.disk_min_kb,
        report.disk_ok,
        escape_json(&report.state_dir.status),
        escape_json(&report.state_dir.mode_octal),
        report.state_dir.ok,
        escape_json(&report.keys_file.status),
        escape_json(&report.keys_file.mode_octal),
        report.keys_file.ok,
        ports_json.join(","),
        report.overall_ok,
    )
}

fn build_report(opts: &CliOptions) -> DiagnosticReport {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let state_path = opts
        .state_dir
        .clone()
        .unwrap_or_else(|| home.join(".local").join("state").join("huntsman-dingo"));
    let keys_path = home.join(".huntsman").join("keys.json");

    let (vm_rss_kb, vm_hwm_kb) = read_self_memory_kb();
    let rss_ok = vm_rss_kb.is_some_and(rss_within_ceiling);
    let disk_free_kb = read_free_disk_kb(&home);
    let disk_ok = disk_free_kb.is_some_and(|kb| kb >= MIN_FREE_DISK_KB);
    let elf_ok = check_self_elf();
    let state_dir = inspect_dir_metadata(&state_path);
    let keys_file = inspect_keys_metadata(&keys_path);
    let ports = probe_default_loopback_ports(LOOPBACK_TIMEOUT_MS);
    let repo = inspect_repo(&opts.repo_dir);
    let overall_ok = elf_ok && rss_ok && disk_ok && state_dir.ok && keys_file.ok;

    DiagnosticReport {
        timestamp_utc: unix_timestamp_utc(),
        arch: env::consts::ARCH.to_string(),
        os: env::consts::OS.to_string(),
        rustc_version: run_single_line_cmd("rustc", &["--version"]),
        cargo_version: run_single_line_cmd("cargo", &["--version"]),
        repo,
        elf_ok,
        vm_rss_kb,
        vm_hwm_kb,
        rss_ceiling_kb: RSS_CEILING_KB,
        rss_ok,
        disk_free_kb,
        disk_min_kb: MIN_FREE_DISK_KB,
        disk_ok,
        state_dir,
        keys_file,
        ports,
        overall_ok,
    }
}

fn print_human(report: &DiagnosticReport) {
    println!(
        "arch={} os={} overall_ok={}",
        report.arch, report.os, report.overall_ok
    );
    println!("rustc={}", report.rustc_version);
    println!("cargo={}", report.cargo_version);
    println!(
        "repo={} branch={} head={} dirty={}",
        report.repo.path,
        report.repo.branch,
        report.repo.head_short,
        json_opt_bool(report.repo.dirty)
    );
    println!(
        "elf_ok={} vm_rss_kb={} vm_hwm_kb={} rss_ceiling_kb={} rss_ok={}",
        report.elf_ok,
        json_opt_u64(report.vm_rss_kb),
        json_opt_u64(report.vm_hwm_kb),
        report.rss_ceiling_kb,
        report.rss_ok
    );
    println!(
        "disk_free_kb={} disk_min_kb={} disk_ok={}",
        json_opt_u64(report.disk_free_kb),
        report.disk_min_kb,
        report.disk_ok
    );
    println!(
        "state_dir={}:{} ok={}",
        report.state_dir.status, report.state_dir.mode_octal, report.state_dir.ok
    );
    println!(
        "keys_file={}:{} ok={}",
        report.keys_file.status, report.keys_file.mode_octal, report.keys_file.ok
    );
    for p in &report.ports {
        println!(
            "loopback:{}={}",
            p.port,
            if p.open { "open" } else { "closed" }
        );
    }
}

fn main() -> ExitCode {
    let opts = match parse_args(env::args().skip(1)) {
        Ok(o) => o,
        Err(msg) => {
            eprintln!("doctor error: {msg}");
            eprintln!("usage: doctor [--bundle] [--strict] [--repo <path>] [--state-dir <path>]");
            return ExitCode::from(2);
        }
    };
    if opts.help {
        println!("usage: doctor [--bundle] [--strict] [--repo <path>] [--state-dir <path>]");
        return ExitCode::SUCCESS;
    }
    let report = build_report(&opts);
    if opts.bundle {
        println!("{}", format_bundle_json(&report));
    } else {
        print_human(&report);
    }
    if opts.strict && !report.overall_ok {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_flags_and_rejects_invalid_args() {
        let ok = parse_args(vec![
            "--bundle".to_string(),
            "--strict".to_string(),
            "--repo".to_string(),
            "/tmp/repo".to_string(),
            "--state-dir".to_string(),
            "/tmp/state".to_string(),
        ]);
        assert!(ok.is_ok());
        assert!(parse_args(vec!["--repo".to_string()]).is_err());
        assert!(parse_args(vec!["--nope".to_string()]).is_err());
    }

    #[test]
    fn directory_options_cannot_swallow_diagnostic_flags() {
        for option in ["--repo", "--state-dir"] {
            for value in ["--strict", "--bundle", "--help", "-h", "--unknown", ""] {
                assert!(
                    parse_args(vec![option.to_string(), value.to_string()]).is_err(),
                    "{option} {value:?} must fail instead of consuming a flag or empty path"
                );
            }
        }

        let opts = parse_args(
            [
                "--repo",
                "./--strict",
                "--state-dir",
                "state directory",
                "--strict",
                "--bundle",
            ]
            .into_iter()
            .map(str::to_string),
        )
        .expect("explicit paths and diagnostic flags remain supported");
        assert_eq!(opts.repo_dir, PathBuf::from("./--strict"));
        assert_eq!(opts.state_dir, Some(PathBuf::from("state directory")));
        assert!(opts.strict && opts.bundle);
    }

    #[test]
    fn repository_status_ignores_hidden_untracked_configuration() -> std::io::Result<()> {
        use std::fs;
        use std::time::{SystemTime, UNIX_EPOCH};

        struct TempRepo(PathBuf);
        impl Drop for TempRepo {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(std::io::Error::other)?
            .as_nanos();
        let path = env::temp_dir().join(format!("dingo-doctor-{}-{nonce}", std::process::id()));
        fs::create_dir(&path)?;
        let repo = TempRepo(path);
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&repo.0)
                .args(["init", "--quiet", "--template="])
                .status()?
                .success()
        );
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&repo.0)
                .args(["config", "--local", "status.showUntrackedFiles", "no"])
                .status()?
                .success()
        );
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&repo.0)
                .args(["config", "--local", "core.excludesFile", "/dev/null"])
                .status()?
                .success()
        );
        assert_eq!(inspect_repo(&repo.0).dirty, Some(false));
        fs::write(repo.0.join("untracked"), "fixture")?;
        assert_eq!(inspect_repo(&repo.0).dirty, Some(true));
        fs::remove_file(repo.0.join("untracked"))?;
        assert_eq!(inspect_repo(&repo.0).dirty, Some(false));
        assert_eq!(inspect_repo(&repo.0.join("missing")).dirty, None);
        Ok(())
    }

    #[test]
    fn bundle_json_excludes_legacy_port_and_includes_sections() {
        let report = DiagnosticReport {
            timestamp_utc: 1_797_740_000,
            arch: "aarch64".to_string(),
            os: "android".to_string(),
            rustc_version: "rustc 1.100.1".to_string(),
            cargo_version: "cargo 1.100.1".to_string(),
            repo: RepoReport {
                path: "/tmp/wt".to_string(),
                head_short: "afd6cb2b2".to_string(),
                branch: "refactor/core".to_string(),
                dirty: Some(false),
            },
            elf_ok: true,
            vm_rss_kb: Some(4012),
            vm_hwm_kb: Some(4200),
            rss_ceiling_kb: RSS_CEILING_KB,
            rss_ok: true,
            disk_free_kb: Some(57_000_000),
            disk_min_kb: MIN_FREE_DISK_KB,
            disk_ok: true,
            state_dir: MetaReport {
                status: "strict".to_string(),
                mode_octal: "0700".to_string(),
                ok: true,
            },
            keys_file: MetaReport {
                status: "strict".to_string(),
                mode_octal: "0600".to_string(),
                ok: true,
            },
            ports: vec![PortReport {
                port: 18865,
                open: false,
            }],
            overall_ok: true,
        };
        let out = format_bundle_json(&report);
        assert!(out.contains("\"overall_ok\":true"));
        assert!(
            out.contains("\"keys_file\":{\"status\":\"strict\",\"mode\":\"0600\",\"ok\":true}")
        );
        assert!(!out.contains("8765"));
    }
}
