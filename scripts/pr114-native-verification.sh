#!/data/data/com.termux/files/usr/bin/bash
# PR #114 pinned native verification. No network, installs, checkout or source edits.
set -euo pipefail
umask 077
export TZ=Australia/Brisbane CARGO_NET_OFFLINE=true GIT_OPTIONAL_LOCKS=0 GIT_TERMINAL_PROMPT=0
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_NAMESPACE
for tool in git rustc cargo realpath; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        printf 'BLOCKED: missing %s\n' "$tool" >&2
        exit 2
    fi
done
OUT="${OUT:-$HOME/Huntsman-Dingo-verification/pr114-upgrade}"
OUT="$(realpath -m -- "$OUT")"
ancestor="$OUT"
while [[ ! -d "$ancestor" ]]; do
    ancestor="$(dirname -- "$ancestor")"
done
if git -C "$ancestor" rev-parse --git-dir >/dev/null 2>&1; then
    printf 'BLOCKED: evidence path is within a Git repository: %s\n' "$OUT" >&2
    exit 2
fi
mkdir -p -- "$OUT"
OUT="$(cd -- "$OUT" && pwd -P)"
RUN="$(mktemp -d "$OUT/pr114-native-$(date +%Y%m%dT%H%M%S)-XXXXXXXX")"
printf 'EVIDENCE=%s\n' "$RUN"

cat > "$RUN/runner.rs" <<'RUST'
#![forbid(unsafe_code)]
use std::{
    collections::BTreeSet,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

const HEAD: &str = "1ad8415f3d5dd059de534302a46eae89b036a707";
const MERGE: &str = "8f33feb42dc2acdbd086ef2bb7f671a3b800a9c9";
const LOCK_BLOB: &str = "68ad6f35ca47aa64e78da5b145efb28c93ded757";
const NATIVE_TARGET: &str = "aarch64-linux-android";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

// The named fields keep source-preservation comparisons explicit.
#[derive(PartialEq, Eq)]
struct Snapshot {
    head: String,
    status: Vec<u8>,
    lock: Vec<u8>,
}

enum DiagnosticOutcome {
    Complete,
    Blocked,
}

fn err(msg: impl Into<String>) -> Box<dyn std::error::Error> {
    io::Error::other(msg.into()).into()
}
fn capture(cmd: &mut Command) -> Result<Vec<u8>> {
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(err(format!("{cmd:?}: {}: {}", out.status,
            String::from_utf8_lossy(&out.stderr))));
    }
    Ok(out.stdout)
}
fn git(path: &Path, args: &[&str]) -> Result<Vec<u8>> {
    capture(Command::new("git").arg("-C").arg(path).args(args))
}
fn git_text(path: &Path, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8(git(path, args)?)?.trim_end_matches(['\r', '\n']).to_owned())
}
fn identity(path: &Path) -> Result<(PathBuf, String)> {
    let path = path.canonicalize()?;
    if git_text(&path, &["rev-parse", "--is-inside-work-tree"])? != "true" {
        return Err(err("not inside Git worktree"));
    }
    let top = PathBuf::from(git_text(&path, &["rev-parse", "--show-toplevel"])?).canonicalize()?;
    if top != path {
        return Err(err("path is not the actual worktree root"));
    }
    let head = git_text(&path, &["rev-parse", "--verify", "HEAD"])?;
    if head != HEAD && head != MERGE {
        return Err(err(format!("unexpected HEAD {head}")));
    }
    Ok((path, head))
}
fn discover(home: &Path) -> Result<(PathBuf, String)> {
    if let Some(explicit) = env::var_os("WT") {
        return identity(Path::new(&explicit));
    }
    let preferred = home.join("Huntsman-Dingo-pr114-device-20261226T145838-16016");
    match identity(&preferred) {
        Ok(found) => return Ok(found),
        Err(e) => eprintln!("PREFERRED WORKTREE REJECTED: {}: {e}", preferred.display()),
    }
    let main = home.join("Huntsman-Dingo");
    let mut candidates = BTreeSet::new();
    candidates.insert(main.clone());
    if let Ok(bytes) = git(&main, &["worktree", "list", "--porcelain", "-z"]) {
        // Git emits unquoted, NUL-terminated worktree paths in porcelain -z.
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            for entry in bytes.split(|b| *b == 0) {
                if let Some(path) = entry.strip_prefix(b"worktree ") {
                    candidates.insert(PathBuf::from(std::ffi::OsStr::from_bytes(path)));
                }
            }
        }
    }
    for dir in fs::read_dir(home)? {
        let dir = dir?;
        if dir.file_name().to_string_lossy().starts_with("Huntsman-Dingo-pr114-device-") {
            candidates.insert(dir.path());
        }
    }
    let mut found = BTreeSet::new();
    for candidate in candidates {
        match identity(&candidate) {
            Ok(valid) => { found.insert(valid); }
            Err(e) => eprintln!("CANDIDATE REJECTED: {}: {e}", candidate.display()),
        }
    }
    if found.len() != 1 {
        for (path, head) in &found {
            eprintln!("CANDIDATE: {} {head}", path.display());
        }
        return Err(err(format!("{} matching worktrees; set WT to the intended exact root", found.len())));
    }
    found.into_iter().next().ok_or_else(|| err("no exact matching worktree"))
}
fn record(run: &Path, status: &str, check: &str, detail: &str) -> Result<()> {
    let stamp = String::from_utf8(capture(Command::new("date").arg("+%Y-%m-%dT%H:%M:%S%z"))?)?;
    let detail = detail.replace(['\t', '\n', '\r'], " ");
    let line = format!("{}\t{status}\t{check}\t{detail}\n", stamp.trim());
    print!("{line}");
    fs::OpenOptions::new().create(true).append(true).open(run.join("results.tsv"))?
        .write_all(line.as_bytes())?;
    Ok(())
}
fn logged(run: &Path, label: &str, cmd: &mut Command) -> Result<()> {
    let stdout = run.join(format!("{label}.stdout"));
    let stderr = run.join(format!("{label}.stderr"));
    println!("COMMAND {label}: {cmd:?}");
    let status = cmd.stdout(Stdio::from(fs::File::create(&stdout)?))
        .stderr(Stdio::from(fs::File::create(&stderr)?)).status()?;
    let detail = format!("{status}; stdout={}; stderr={}", stdout.display(), stderr.display());
    if !status.success() {
        record(run, "FAIL", label, &detail)?;
        return Err(err(format!("{label}: {status}; inspect {}", stderr.display())));
    }
    record(run, "PASS", label, &detail)
}
fn snapshot(path: &Path) -> Result<Snapshot> {
    Ok(Snapshot {
        head: git_text(path, &["rev-parse", "--verify", "HEAD"])?,
        status: git(path, &["status", "--porcelain=v1", "-z", "--untracked-files=all"])?,
        lock: fs::read(path.join("Cargo.lock"))?,
    })
}
fn rustix_versions(lock: &str) -> Vec<String> {
    lock.split("[[package]]").skip(1).filter_map(|package| {
        let mut name = None;
        let mut version = None;
        for line in package.lines().map(str::trim) {
            if let Some(value) = line.strip_prefix("name = \"").and_then(|s| s.strip_suffix('"')) {
                name = Some(value);
            }
            if let Some(value) = line.strip_prefix("version = \"").and_then(|s| s.strip_suffix('"')) {
                version = Some(value);
            }
        }
        if name == Some("rustix") { version.map(str::to_owned) } else { None }
    }).collect()
}
fn cache_evidence(run: &Path, home: &Path, lock: &[u8]) -> Result<()> {
    let lock = std::str::from_utf8(lock)?;
    let versions = rustix_versions(lock);
    record(run, "PASS", "LOCKED_RUSTIX", &format!("{} exact versions: {versions:?}", versions.len()))?;
    let cargo_home = env::var_os("CARGO_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".cargo"));
    let mut f = fs::File::create(run.join("rustix-cache.txt"))?;
    for kind in ["src", "cache"] {
        let root = cargo_home.join("registry").join(kind);
        writeln!(f, "ROOT {}", root.display())?;
        match fs::read_dir(&root) {
            Ok(registries) => {
                for registry in registries {
                    let registry = registry?;
                    match fs::read_dir(registry.path()) {
                        Ok(entries) => for entry in entries {
                            let entry = entry?;
                            if entry.file_name().to_string_lossy().starts_with("rustix-") {
                                writeln!(f, "{}", entry.path().display())?;
                            }
                        },
                        Err(e) => writeln!(f, "UNREADABLE {}: {e}", registry.path().display())?,
                    }
                }
            }
            Err(e) => writeln!(f, "UNAVAILABLE: {e}")?,
        }
    }
    record(run, "PASS", "CACHE_INVENTORY", "Evidence collected; cache entries alone do not prove resolution")
}
fn publication(run: &Path, wt: &Path) -> Result<()> {
    // Compile the exact committed, dependency-free module; do not edit the checkout.
    fs::write(run.join("publication.rs"), git(wt, &["show", "HEAD:crates/manifest-compare/publication.rs"])?)?;
    fs::write(run.join("publication_probe.rs"), r##"
#![forbid(unsafe_code)]
mod publication;
use publication::NoReplaceFile;
use std::{fs, io::{self, Write}, sync::{Arc, Barrier}, thread};

#[test]
fn simultaneous_publishers_never_clobber() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("pr114-race-{}", std::process::id()));
    fs::create_dir(&root)?;
    let dest = root.join("output");
    let barrier = Arc::new(Barrier::new(8));
    let mut workers = Vec::new();
    // Prepare all files before spawning, so a setup failure cannot strand a barrier.
    let mut prepared = Vec::new();
    for id in 0..8u8 {
        let mut temp = NoReplaceFile::create(&dest)?;
        temp.file_mut()?.write_all(&vec![id; 4096])?;
        prepared.push((id, temp));
    }
    for (id, temp) in prepared {
        let dst = dest.clone();
        let gate = Arc::clone(&barrier);
        workers.push(thread::spawn(move || {
            gate.wait();
            (id, temp.publish(&dst))
        }));
    }
    let mut winners = Vec::new();
    for worker in workers {
        let (id, result) = worker.join().map_err(|_| io::Error::other("worker panicked"))?;
        match result {
            Ok(()) => winners.push(id),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {},
            Err(e) => return Err(e),
        }
    }
    assert_eq!(winners.len(), 1);
    assert_eq!(fs::read(&dest)?, vec![winners[0]; 4096]);
    assert_eq!(fs::read_dir(&root)?.count(), 1);
    fs::remove_dir_all(root)
}

#[test]
fn drop_unpublished_removes_only_temporary_file() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("pr114-drop-{}", std::process::id()));
    fs::create_dir(&root)?;
    let dest = root.join("output");
    fs::write(&dest, b"original")?;
    {
        let mut temp = NoReplaceFile::create(&dest)?;
        temp.file_mut()?.write_all(b"unpublished")?;
    }
    assert_eq!(fs::read(&dest)?, b"original");
    assert_eq!(fs::read_dir(&root)?.count(), 1);
    fs::remove_dir_all(root)
}
"##)?;
    let binary = run.join("publication-probe");
    logged(run, "PUBLICATION_COMPILE", Command::new("rustc").arg("--edition=2024")
        .arg("--test").arg(run.join("publication_probe.rs")).arg("-o").arg(&binary))?;
    logged(run, "PUBLICATION_TESTS", Command::new(&binary).env("TMPDIR", run).arg("--test-threads=1"))?;
    Ok(())
}
fn verify_native_host(run: &Path) -> Result<DiagnosticOutcome> {
    let rustc = String::from_utf8(capture(Command::new("rustc").arg("-vV"))?)?;
    fs::write(run.join("rustc-version.txt"), &rustc)?;
    let arch = String::from_utf8(capture(Command::new("uname").arg("-m"))?)?;
    let host = rustc.lines().find_map(|s| s.strip_prefix("host: ")).unwrap_or("");
    if host != NATIVE_TARGET || arch.trim() != "aarch64" {
        record(run, "BLOCKED", "NATIVE_ANDROID", &format!("host={host}, uname={}", arch.trim()))?;
        return Ok(DiagnosticOutcome::Blocked);
    }
    record(run, "PASS", "NATIVE_ANDROID", host)?;
    if let Ok(sdk) = capture(Command::new("getprop").arg("ro.build.version.sdk")) {
        fs::write(run.join("android-sdk.txt"), sdk)?;
    }
    Ok(DiagnosticOutcome::Complete)
}

fn cargo_gate(run: &Path, wt: &Path, target: &Path, label: &str, args: &[&str]) -> Result<()> {
    logged(
        run,
        label,
        Command::new("cargo").current_dir(wt).env("CARGO_TARGET_DIR", target).args(args),
    )
}

fn workspace_gates(run: &Path, wt: &Path, full: bool) -> Result<()> {
    let target = run.join("target");
    cargo_gate(
        run,
        wt,
        &target,
        "METADATA",
        &["metadata", "--locked", "--offline", "--format-version", "1", "--filter-platform", NATIVE_TARGET],
    )?;
    if fs::metadata(run.join("METADATA.stdout"))?.len() == 0 {
        return Err(err("Cargo metadata unexpectedly empty"));
    }
    if !full {
        return record(run, "UNKNOWN", "FULL_WORKSPACE_GATES", "Set FULL=1 for full native gates; tests above are publication-only");
    }
    for (label, args) in [
        ("FMT", &["fmt", "--all", "--", "--check"][..]),
        ("CHECK", &["check", "--workspace", "--all-targets", "--target", NATIVE_TARGET, "--locked", "--offline"][..]),
        ("CLIPPY", &["clippy", "--workspace", "--all-targets", "--target", NATIVE_TARGET, "--locked", "--offline", "--", "-D", "warnings"][..]),
        ("TEST", &["test", "--workspace", "--target", NATIVE_TARGET, "--locked", "--offline"][..]),
        ("RELEASE", &["build", "--workspace", "--release", "--target", NATIVE_TARGET, "--locked", "--offline"][..]),
    ] {
        cargo_gate(run, wt, &target, label, args)?;
    }
    Ok(())
}

fn diagnostics(run: &Path, wt: &Path, head: &str, home: &Path, lock: &[u8], full: bool) -> Result<DiagnosticOutcome> {
    record(run, "PASS", "PINNED_HEAD", head)?;
    let blob = git_text(wt, &["hash-object", "--no-filters", "Cargo.lock"])?;
    if blob != LOCK_BLOB {
        return Err(err(format!("unexpected Cargo.lock blob {blob}")));
    }
    record(run, "PASS", "LOCK_BLOB", &blob)?;
    cache_evidence(run, home, lock)?;

    match verify_native_host(run)? {
        DiagnosticOutcome::Blocked => return Ok(DiagnosticOutcome::Blocked),
        DiagnosticOutcome::Complete => {}
    }
    logged(run, "CARGO_VERSION", Command::new("cargo").arg("--version"))?;
    publication(run, wt)?;
    workspace_gates(run, wt, full)?;
    Ok(DiagnosticOutcome::Complete)
}
fn execute(run: &Path) -> Result<u8> {
    fs::write(run.join("results.tsv"), "timestamp\tstatus\tcheck\tdetail\n")?;
    let home = PathBuf::from(env::var_os("HOME").ok_or_else(|| err("HOME not set"))?);
    let (wt, head) = match discover(&home) {
        Ok(found) => found,
        Err(e) => {
            record(run, "BLOCKED", "WORKTREE_DISCOVERY", &e.to_string())?;
            return Ok(2);
        }
    };
    record(run, "PASS", "WORKTREE_DISCOVERY", &wt.display().to_string())?;
    // The evidence directory must not be located inside the checkout.
    if run.starts_with(&wt) {
        record(run, "BLOCKED", "EVIDENCE_LOCATION", "OUT must be outside the worktree")?;
        return Ok(2);
    }
    let before = snapshot(&wt)?;
    fs::write(run.join("git-status-before.bin"), &before.status)?;
    if !before.status.is_empty() {
        record(run, "BLOCKED", "WORKTREE_CLEAN", "Existing changes preserved; use a clean pinned checkout")?;
        return Ok(2);
    }
    record(run, "PASS", "WORKTREE_CLEAN", "No tracked or non-ignored untracked changes")?;
    let full = env::var("FULL").as_deref() == Ok("1");
    let result = diagnostics(run, &wt, &head, &home, &before.lock, full);
    let after = snapshot(&wt)?;
    fs::write(run.join("git-status-after.bin"), &after.status)?;
    if before != after {
        record(run, "FAIL", "SOURCE_PRESERVATION", "HEAD, lockfile bytes or Git status changed; no rollback attempted")?;
        return Ok(1);
    }
    record(run, "PASS", "SOURCE_PRESERVATION", "HEAD, lockfile bytes and Git status unchanged")?;
    match result {
        Ok(DiagnosticOutcome::Complete) => {
            record(run, "PASS", if full { "FULL_NATIVE_GATES" } else { "NATIVE_DIAGNOSTICS" },
                "Only executed gates are accepted")?;
            Ok(0)
        }
        Ok(DiagnosticOutcome::Blocked) => Ok(2),
        Err(e) => {
            record(run, "FAIL", "DIAGNOSTIC_STOP", &e.to_string())?;
            Ok(1)
        }
    }
}
fn main() -> ExitCode {
    let Some(run) = env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("BLOCKED: missing evidence directory");
        return ExitCode::from(2);
    };
    match execute(&run) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("FAIL: {e}");
            let _ = record(&run, "FAIL", "UNHANDLED", &e.to_string());
            ExitCode::from(1)
        }
    }
}
RUST

if rustc --edition=2024 "$RUN/runner.rs" -o "$RUN/runner" >"$RUN/launcher.stdout" 2>"$RUN/launcher.stderr"; then
    :
else
    rc=$?
    cat "$RUN/launcher.stderr" >&2
    printf 'FAIL: launcher compilation exit=%s; evidence=%s\n' "$rc" "$RUN" >&2
    exit 1
fi

set +e
"$RUN/runner" "$RUN" 2>&1 | tee "$RUN/console.log"
codes=("${PIPESTATUS[@]}")
set -e
printf 'RUNNER_EXIT=%s TEE_EXIT=%s EVIDENCE=%s\n' "${codes[0]}" "${codes[1]}" "$RUN"
if (( codes[1] != 0 )); then exit 1; fi
exit "${codes[0]}"
