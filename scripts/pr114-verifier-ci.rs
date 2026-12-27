#![forbid(unsafe_code)]
//! Dependency-free CI support for the PR114 verifier. Synthetic tools are
//! deliberately confined to the paired regression fixture, never device proof.

use std::{
    collections::BTreeSet,
    env,
    error::Error,
    ffi::{OsStr, OsString},
    fs,
    io::{self, Write},
    os::unix::{ffi::OsStrExt, fs::symlink, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
type Gate = (&'static str, &'static str);
const PIN: &str = "1ad8415f3d5dd059de534302a46eae89b036a707";
const TARGET: &str = "aarch64-linux-android";
const FIXTURE: &str = "pr114-equivalence-created-fixture";

fn error(message: impl Into<String>) -> Box<dyn Error> {
    io::Error::other(message.into()).into()
}

fn require(condition: bool, message: impl Into<String>) -> Result<()> {
    if condition { Ok(()) } else { Err(error(message)) }
}

fn required_env(key: &str) -> Result<OsString> {
    env::var_os(key).ok_or_else(|| error(format!("missing environment: {key}")))
}

fn is_set(key: &str) -> bool {
    env::var_os(key).as_deref() == Some(OsStr::new("1"))
}

fn command_output(command: &mut Command) -> Result<Vec<u8>> {
    let output = command.output()?;
    require(output.status.success(), format!(
        "{command:?}: {}; {}", output.status, String::from_utf8_lossy(&output.stderr),
    ))?;
    Ok(output.stdout)
}

fn git(wt: &Path, args: &[&str]) -> Result<Vec<u8>> {
    command_output(Command::new("git").arg("-C").arg(wt).args(args))
}

fn check_clean(wt: &Path) -> Result<()> {
    require(git(wt, &["status", "--porcelain"])?.is_empty(), "fixture worktree is dirty")
}

fn extract(script: &Path, output: &Path) -> Result<()> {
    let text = fs::read_to_string(script)?;
    let (_, rest) = text.split_once("<<'RUST'\n").ok_or_else(|| error("runner marker missing"))?;
    let (runner, _) = rest.split_once("\nRUST\n").ok_or_else(|| error("runner end missing"))?;
    let (_, rest) = runner.split_once("r##\"\n").ok_or_else(|| error("probe marker missing"))?;
    let (probe, _) = rest.split_once("\n\"##)?;").ok_or_else(|| error("probe end missing"))?;
    fs::write(output.join("runner.rs"), format!("{runner}\n"))?;
    fs::write(output.join("publication_probe.rs"), format!("{probe}\n"))?;
    Ok(())
}

fn check_elf(header: &Path, segments: &Path) -> Result<()> {
    let header = fs::read_to_string(header)?;
    require(header.lines().any(|line| line.trim_start().strip_prefix("Machine:")
        .is_some_and(|machine| machine.trim() == "AArch64")), "ELF architecture is not AArch64")?;
    let segments = fs::read_to_string(segments)?;
    let mut count = 0;
    for line in segments.lines() {
        let mut fields = line.split_whitespace();
        if fields.next() != Some("LOAD") {
            continue;
        }
        let field = fields.last().ok_or_else(|| error("missing ELF LOAD alignment"))?;
        let align = u64::from_str_radix(field.trim_start_matches("0x"), 16)?;
        require(align >= 16384, format!("ELF LOAD alignment below 16 KiB: {field}"))?;
        count += 1;
    }
    require(count != 0, "missing ELF LOAD segments")?;
    println!("ELF_AARCH64_16K_ALIGNMENT_PASS");
    Ok(())
}

struct Case {
    name: &'static str,
    overrides: &'static [(&'static str, &'static str)],
    exit: i32,
    gates: Vec<Gate>,
    calls: usize,
}

fn pass(name: &'static str) -> Gate { ("PASS", name) }
fn fail(name: &'static str) -> Gate { ("FAIL", name) }
fn blocked(name: &'static str) -> Gate { ("BLOCKED", name) }
fn extend(parts: &[&[Gate]]) -> Vec<Gate> {
    parts.iter().flat_map(|part| part.iter().copied()).collect()
}

fn cases() -> Vec<Case> {
    let prefix = ["WORKTREE_DISCOVERY", "WORKTREE_CLEAN", "PINNED_HEAD",
        "LOCK_BLOB", "LOCKED_RUSTIX", "CACHE_INVENTORY"].map(pass);
    let native = extend(&[&prefix, &["NATIVE_ANDROID", "CARGO_VERSION",
        "PUBLICATION_COMPILE", "PUBLICATION_TESTS"].map(pass)]);
    let metadata = extend(&[&native, &[pass("METADATA")]]);
    let preserved = [pass("SOURCE_PRESERVATION")];
    let stop = [pass("SOURCE_PRESERVATION"), fail("DIAGNOSTIC_STOP")];
    let full = ["FMT", "CHECK", "CLIPPY", "TEST", "RELEASE"].map(pass);
    let diagnostic = [("UNKNOWN", "FULL_WORKSPACE_GATES")];
    vec![
        Case { name: "real_non_native", overrides: &[("MOCK_NATIVE", "0")], exit: 2,
            gates: extend(&[&prefix, &[blocked("NATIVE_ANDROID")], &preserved]), calls: 0 },
        Case { name: "diagnostic", overrides: &[], exit: 0,
            gates: extend(&[&metadata, &diagnostic, &preserved, &[pass("NATIVE_DIAGNOSTICS")]]), calls: 2 },
        Case { name: "full", overrides: &[("FULL", "1")], exit: 0,
            gates: extend(&[&metadata, &full, &preserved, &[pass("FULL_NATIVE_GATES")]]), calls: 7 },
        Case { name: "metadata_failure", overrides: &[("MOCK_CARGO_FAIL", "metadata")], exit: 1,
            gates: extend(&[&native, &[fail("METADATA")], &stop]), calls: 2 },
        Case { name: "metadata_empty", overrides: &[("MOCK_EMPTY", "1")], exit: 1,
            gates: extend(&[&metadata, &stop]), calls: 2 },
        Case { name: "clippy_failure", overrides: &[("FULL", "1"), ("MOCK_CARGO_FAIL", "clippy")], exit: 1,
            gates: extend(&[&metadata, &full[..2], &[fail("CLIPPY")], &stop]), calls: 5 },
        Case { name: "publication_compile_failure", overrides: &[("MOCK_PUBLICATION_FAIL", "1")], exit: 1,
            gates: extend(&[&native[..native.len()-2], &[fail("PUBLICATION_COMPILE")], &stop]), calls: 1 },
        Case { name: "detected_source_mutation", overrides: &[("MOCK_MUTATE", "1")], exit: 1,
            gates: extend(&[&metadata, &diagnostic, &[fail("SOURCE_PRESERVATION")]]), calls: 2 },
    ]
}

fn expected_calls() -> Vec<Vec<&'static str>> {
    vec![
        vec!["--version"],
        vec!["metadata", "--locked", "--offline", "--format-version", "1", "--filter-platform", TARGET],
        vec!["fmt", "--all", "--", "--check"],
        vec!["check", "--workspace", "--all-targets", "--target", TARGET, "--locked", "--offline"],
        vec!["clippy", "--workspace", "--all-targets", "--target", TARGET, "--locked", "--offline", "--", "-D", "warnings"],
        vec!["test", "--workspace", "--target", TARGET, "--locked", "--offline"],
        vec!["build", "--workspace", "--release", "--target", TARGET, "--locked", "--offline"],
    ]
}

struct Fixture {
    root: PathBuf,
    wt: PathBuf,
    path: OsString,
    rustc: PathBuf,
    uname: PathBuf,
    rustup_home: OsString,
}

impl Fixture {
    fn new(root: &Path, wt: PathBuf) -> Result<Self> {
        let original_path = required_env("PATH")?;
        let find = |name: &str| -> Result<PathBuf> {
            env::split_paths(&original_path).map(|path| path.join(name))
                .find(|path| path.is_file()).ok_or_else(|| error(format!("missing tool: {name}")))
        };
        let rustc = find("rustc")?;
        let uname = find("uname")?;
        let rustup_home = match env::var_os("RUSTUP_HOME") {
            Some(home) => home,
            None => PathBuf::from(required_env("HOME")?).join(".rustup").into_os_string(),
        };
        let root = root.join("pr114-equivalence-rust");
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        let bin = root.join("bin");
        fs::create_dir(&bin)?;
        let current_exe = env::current_exe()?.canonicalize()?;
        for name in ["rustc", "uname", "cargo", "getprop"] {
            symlink(&current_exe, bin.join(name))?;
        }
        let path = env::join_paths(std::iter::once(bin).chain(env::split_paths(&original_path)))?;
        Ok(Self { root, wt, path, rustc, uname, rustup_home })
    }

    fn command(&self, script: &Path, out: &Path, trace: &Path, case: &Case) -> Command {
        let mut command = Command::new("timeout");
        command.args(["--kill-after=5s", "120s", "bash"]).arg(script)
            .env_remove("CARGO_TARGET_DIR")
            .env("PATH", &self.path).env("WT", &self.wt)
            .env("CARGO_HOME", self.root.join("cargo-home"))
            .env("RUSTUP_HOME", &self.rustup_home)
            .env("REAL_RUSTC", &self.rustc).env("REAL_UNAME", &self.uname)
            .env("MOCK_NATIVE", "1").env("FULL", "0")
            .env("MOCK_PUBLICATION_FAIL", "0").env("MOCK_CARGO_FAIL", "")
            .env("MOCK_EMPTY", "0").env("MOCK_MUTATE", "0")
            .env("OUT", out).env("CALL_TRACE", trace)
            .envs(case.overrides.iter().copied());
        command
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Observation {
    records: Vec<String>,
    calls: Vec<Vec<String>>,
    artifacts: BTreeSet<OsString>,
    before: Vec<u8>,
    after: Vec<u8>,
}

fn trace_calls(trace: &Path, evidence: &Path, wt: &Path) -> Result<Vec<Vec<String>>> {
    let bytes = match fs::read(trace) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut calls = Vec::new();
    for line in bytes.split(|&byte| byte == b'\n').filter(|line| !line.is_empty()) {
        let line = line.strip_suffix(b"\0").ok_or_else(|| error("unterminated Cargo trace"))?;
        let fields = line.split(|&byte| byte == 0)
            .map(|field| String::from_utf8(field.to_vec()))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        require(fields.len() >= 4, "incomplete Cargo trace")?;
        let cwd = &fields[0];
        let offline = &fields[1];
        let target = &fields[2];
        let args = fields[3..].to_vec();
        require(offline == "true", format!("Cargo offline gate missing: {args:?}"))?;
        if args[0] != "--version" {
            require(Path::new(cwd) == wt && Path::new(target) == evidence.join("target"),
                format!("incorrect Cargo context: {fields:?}"))?;
        }
        calls.push(args);
    }
    Ok(calls)
}

fn paired_run(fixture: &Fixture, script: &Path, label: &str, case: &Case) -> Result<Observation> {
    let out = fixture.root.join(case.name).join(label);
    fs::create_dir_all(&out)?;
    let trace = out.join("cargo-calls.bin");
    let result = fixture.command(script, &out, &trace, case).output()?;
    require(result.status.code() == Some(case.exit), format!(
        "{}/{label} expected exit {}, got {}\n{}\n{}",
        case.name, case.exit, result.status,
        String::from_utf8_lossy(&result.stdout), String::from_utf8_lossy(&result.stderr),
    ))?;
    let mut dirs = Vec::new();
    for entry in fs::read_dir(&out)? {
        let entry = entry?;
        if entry.file_name().as_bytes().starts_with(b"pr114-native-") && entry.file_type()?.is_dir() {
            dirs.push(entry.path());
        }
    }
    require(dirs.len() == 1, format!("unexpected evidence paths: {dirs:?}"))?;
    let evidence = &dirs[0];
    let text = fs::read_to_string(evidence.join("results.tsv"))?;
    let mut actual = Vec::new();
    let mut records = Vec::new();
    for line in text.lines().skip(1) {
        let fields: Vec<_> = line.splitn(4, '\t').collect();
        require(fields.len() == 4, format!("malformed status record: {line}"))?;
        actual.push((fields[1], fields[2]));
        records.push(format!("{}\t{}\t{}", fields[1], fields[2],
            fields[3].replace(evidence.to_string_lossy().as_ref(), "<RUN>")));
    }
    require(actual == case.gates, format!("{}/{label}: gate mismatch {actual:?}", case.name))?;
    let calls = trace_calls(&trace, evidence, &fixture.wt)?;
    let borrowed: Vec<Vec<&str>> = calls.iter().map(|args| args.iter().map(String::as_str).collect()).collect();
    require(borrowed == expected_calls()[..case.calls], format!("{}/{label}: Cargo call mismatch {calls:?}", case.name))?;
    let probe = evidence.join("PUBLICATION_TESTS.stdout");
    if actual.contains(&pass("PUBLICATION_TESTS")) {
        require(fs::read_to_string(probe)?.contains("4 passed; 0 failed; 0 ignored"), "publication probe failed")?;
    } else {
        require(!probe.exists(), "unexpected publication probe output")?;
    }
    let artifacts = fs::read_dir(evidence)?.map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<io::Result<BTreeSet<_>>>()?;
    Ok(Observation {
        records, calls, artifacts,
        before: fs::read(evidence.join("git-status-before.bin"))?,
        after: fs::read(evidence.join("git-status-after.bin"))?,
    })
}

fn equivalence(baseline: &Path, candidate: &Path, wt: &Path, root: &Path) -> Result<()> {
    let baseline = baseline.canonicalize()?;
    let candidate = candidate.canonicalize()?;
    let wt = wt.canonicalize()?;
    require(String::from_utf8(git(&wt, &["rev-parse", "HEAD"])?)?.trim() == PIN, "fixture HEAD mismatch")?;
    check_clean(&wt)?;
    let marker = wt.join(FIXTURE);
    require(!marker.exists(), "fixture marker already exists")?;
    let fixture = Fixture::new(root, wt)?;
    let cases = cases();
    for case in &cases {
        let mut observations = Vec::new();
        for (script, label) in [(&baseline, "baseline"), (&candidate, "candidate")] {
            let observation = paired_run(&fixture, script, label, case);
            let mutated = marker.exists();
            if mutated {
                fs::remove_file(&marker)?;
            }
            check_clean(&fixture.wt)?;
            observations.push(observation?);
            require(mutated == (case.name == "detected_source_mutation"), "mutation fixture mismatch")?;
        }
        if observations[0] != observations[1] {
            return Err(error(format!("{}: baseline and candidate differ: {observations:?}", case.name)));
        }
        println!("EQUIVALENCE_PASS {} exit={} gates={} cargo_calls={}", case.name, case.exit, case.gates.len(), case.calls);
    }
    println!("PAIRED_REGRESSION_PASS cases={}; synthetic native/Cargo fixtures, not device acceptance", cases.len());
    Ok(())
}

fn exec_real(key: &str, args: &[OsString]) -> Result<u8> {
    Err(Command::new(required_env(key)?).args(args).exec().into())
}

fn mock_cargo(args: &[OsString]) -> Result<u8> {
    let mut trace = fs::OpenOptions::new().create(true).append(true).open(required_env("CALL_TRACE")?)?;
    let cwd = env::current_dir()?;
    let offline = env::var_os("CARGO_NET_OFFLINE").unwrap_or_default();
    let target = env::var_os("CARGO_TARGET_DIR").unwrap_or_default();
    for field in [cwd.as_os_str(), offline.as_os_str(), target.as_os_str()].into_iter()
        .chain(args.iter().map(OsString::as_os_str))
    {
        trace.write_all(field.as_bytes())?;
        trace.write_all(b"\0")?;
    }
    trace.write_all(b"\n")?;
    let first = args.first().ok_or_else(|| error("missing synthetic Cargo subcommand"))?;
    if env::var_os("MOCK_CARGO_FAIL").as_ref() == Some(first) {
        eprintln!("synthetic cargo failure: {}", first.to_string_lossy());
        return Ok(19);
    }
    match first.to_str() {
        Some("--version") => println!("cargo synthetic fixture"),
        Some("metadata") => {
            if is_set("MOCK_MUTATE") {
                let mut file = fs::OpenOptions::new().write(true).create_new(true).open(FIXTURE)?;
                file.write_all(b"synthetic mutation\n")?;
            }
            if !is_set("MOCK_EMPTY") {
                println!("{{\"packages\":[]}}");
            }
        }
        _ => println!("synthetic cargo gate: {}", first.to_string_lossy()),
    }
    Ok(0)
}

fn mock_tool(name: &str, args: &[OsString]) -> Result<u8> {
    match name {
        "rustc" => {
            if args.len() == 1 && args[0] == OsStr::new("-vV") && is_set("MOCK_NATIVE") {
                println!("rustc synthetic fixture\nhost: {TARGET}");
                return Ok(0);
            }
            if is_set("MOCK_PUBLICATION_FAIL") && args.iter().any(|arg| arg == "--test") {
                eprintln!("synthetic publication compilation failure");
                return Ok(17);
            }
            exec_real("REAL_RUSTC", args)
        }
        "uname" => {
            if args.len() == 1 && args[0] == OsStr::new("-m") && is_set("MOCK_NATIVE") {
                println!("aarch64");
                Ok(0)
            } else {
                exec_real("REAL_UNAME", args)
            }
        }
        "getprop" => {
            require(args.len() == 1 && args[0] == OsStr::new("ro.build.version.sdk"),
                "unexpected synthetic getprop arguments")?;
            println!("35");
            Ok(0)
        }
        "cargo" => mock_cargo(args),
        _ => Err(error("unknown fixture tool")),
    }
}

fn dispatch() -> Result<u8> {
    let mut args = env::args_os();
    let argv0 = args.next().ok_or_else(|| error("missing argv0"))?;
    let args: Vec<_> = args.collect();
    let name = Path::new(&argv0).file_name().and_then(OsStr::to_str).unwrap_or("");
    if matches!(name, "rustc" | "uname" | "getprop" | "cargo") {
        return mock_tool(name, &args);
    }
    match args.as_slice() {
        [cmd, script, out] if cmd == "extract" => extract(Path::new(script), Path::new(out))?,
        [cmd, header, segments] if cmd == "check-elf" => check_elf(Path::new(header), Path::new(segments))?,
        [cmd, baseline, candidate, wt, root] if cmd == "equivalence" =>
            equivalence(Path::new(baseline), Path::new(candidate), Path::new(wt), Path::new(root))?,
        _ => return Err(error("usage: pr114-verifier-ci extract SCRIPT OUT | check-elf HEADER SEGMENTS | equivalence BASE CANDIDATE WORKTREE TEMP")),
    }
    Ok(0)
}

fn main() -> ExitCode {
    match dispatch() {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("FAIL: {error}");
            ExitCode::FAILURE
        }
    }
}
