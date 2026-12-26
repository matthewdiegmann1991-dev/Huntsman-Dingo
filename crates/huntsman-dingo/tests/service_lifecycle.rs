#![cfg(any(target_os = "linux", target_os = "android"))]
#![forbid(unsafe_code)]

use std::fs;
use std::io;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf, AtomicBool);
impl Fixture {
    fn new() -> io::Result<Self> {
        for _ in 0..100 {
            let path = std::env::temp_dir().join(format!(
                "huntsman-lifecycle-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => {
                    fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
                    return Ok(Self(path, AtomicBool::new(false)));
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("fixture collision"))
    }

    fn invoke(&self, args: &[&str]) -> io::Result<Output> {
        let script =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/huntsman-service.sh");
        Command::new("bash")
            .arg(script)
            .args(args)
            .env("HOME", &self.0)
            .env("HUNTSMAN_STATE_DIR", &self.0)
            .env_remove("HUNTSMAN_INVESTIGATIONS_DB")
            .env_remove("BASH_ENV")
            .env_remove("ENV")
            .output()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if self.1.load(Ordering::Relaxed) {
            eprintln!(
                "preserved unconfirmed lifecycle fixture: {}",
                self.0.display()
            );
        } else {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

struct OwnedChild(Child);
impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn read_only_service_commands_do_not_create_or_chmod_state()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let state = fixture.0.join("absent-state");
    let script =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/huntsman-service.sh");
    let invoke = |args: &[&str]| {
        Command::new("bash")
            .arg(&script)
            .args(args)
            .env("HOME", &fixture.0)
            .env("HUNTSMAN_STATE_DIR", &state)
            .env_remove("HUNTSMAN_INVESTIGATIONS_DB")
            .env_remove("BASH_ENV")
            .env_remove("ENV")
            .output()
    };
    let commands: [(&[&str], i32, &str); 4] = [
        (&["status", "8080"], 1, "STOPPED"),
        (&["list"], 0, ""),
        (&["logs", "8080"], 0, "No logs"),
        (&["stack", "status"], 1, "STOPPED"),
    ];
    for &(args, code, expected) in &commands {
        let out = invoke(args)?;
        assert_eq!(out.status.code(), Some(code), "{args:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains(expected));
        assert!(!state.exists(), "read-only command created state: {args:?}");
    }
    fs::create_dir(&state)?;
    fs::set_permissions(&state, fs::Permissions::from_mode(0o750))?;
    for &(args, code, expected) in &commands {
        let out = invoke(args)?;
        assert_eq!(out.status.code(), Some(code), "{args:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains(expected));
        assert_eq!(
            fs::metadata(&state)?.permissions().mode() & 0o777,
            0o750,
            "read-only command changed state permissions: {args:?}"
        );
        assert_eq!(fs::read_dir(&state)?.count(), 0);
    }
    Ok(())
}

#[test]
fn service_log_rejects_symlink_and_nonregular_paths() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let log = fixture.0.join("instance-8080.log");
    let target = fixture.0.join("unrelated-fixture.txt");
    fs::write(&target, "unrelated synthetic content\n")?;
    symlink(&target, &log)?;
    let out = fixture.invoke(&["logs", "8080"])?;
    assert!(!out.status.success(), "log command followed a symlink");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("unrelated synthetic content"));
    assert!(fs::symlink_metadata(&log)?.file_type().is_symlink());
    fs::remove_file(&log)?;
    assert_eq!(
        fs::read_to_string(&target)?,
        "unrelated synthetic content\n"
    );
    fs::create_dir(&log)?;
    let out = fixture.invoke(&["logs", "8080"])?;
    assert!(!out.status.success(), "nonregular log accepted");
    assert!(String::from_utf8_lossy(&out.stderr).contains("UNSAFE_LOG_PATH"));
    let start = fixture.invoke(&["start", "8080"])?;
    assert!(!start.status.success());
    assert!(String::from_utf8_lossy(&start.stderr).contains("UNSAFE_LOG_PATH"));
    assert!(!fixture.0.join("instance-8080.pid").exists());
    assert!(log.is_dir());
    fs::remove_dir(&log)?;
    fs::write(&log, "synthetic service log\n")?;
    expect_launcher(fixture.invoke(&["logs", "8080"])?, "synthetic service log");
    assert_eq!(fs::read_to_string(&log)?, "synthetic service log\n");
    Ok(())
}

#[test]
fn refuses_unverified_live_pid_without_signalling_it() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let mut child = OwnedChild(Command::new("sleep").arg("30").spawn()?);
    let pidfile = fixture.0.join("instance-8080.pid");
    let record = format!("{}\n", child.0.id());
    fs::write(&pidfile, &record)?;
    let out = fixture.invoke(&["stop", "8080"])?;
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("UNVERIFIED_PROCESS"));
    assert!(child.0.try_wait()?.is_none());
    assert_eq!(fs::read_to_string(&pidfile)?, record);
    let start = fixture.invoke(&["start", "8080"])?;
    assert!(!start.status.success());
    assert!(String::from_utf8_lossy(&start.stderr).contains("UNVERIFIED_PROCESS"));
    let status = fixture.invoke(&["status", "8080"])?;
    assert!(!status.status.success());
    assert!(String::from_utf8_lossy(&status.stdout).contains("UNVERIFIED_OR_UNHEALTHY"));
    assert!(child.0.try_wait()?.is_none());
    assert_eq!(fs::read_to_string(&pidfile)?, record);
    Ok(())
}

#[test]
fn mutation_lock_rejects_a_concurrent_start() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    fs::create_dir(fixture.0.join(".service-mutation.lock"))?;
    let out = fixture.invoke(&["start", "8080"])?;
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("SERVICE_LOCKED"));
    assert!(!fixture.0.join("instance-8080.pid").exists());
    let lock = fixture.0.join(".service-mutation.lock");
    assert!(lock.is_dir());
    let stop = fixture.invoke(&["stop", "8080"])?;
    assert!(!stop.status.success());
    assert!(String::from_utf8_lossy(&stop.stderr).contains("SERVICE_LOCKED"));
    assert!(lock.is_dir());
    // Only the test owns this synthetic marker, so its removal is safe.
    fs::remove_dir(&lock)?;
    expect_launcher(
        fixture.invoke(&["stop", "8080"])?,
        "NOT_RUNNING service=huntsman-dingo",
    );
    assert!(!lock.exists());
    Ok(())
}

#[test]
fn verified_identity_stops_owned_child() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let binary = PathBuf::from(env!("CARGO_BIN_EXE_huntsman-dingo"));
    let bin_dir = fixture.0.join(".local/bin");
    fs::create_dir_all(&bin_dir)?;
    symlink(&binary, bin_dir.join("huntsman-dingo"))?;

    // Reserve an ephemeral loopback port; never use the production port.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let address = listener.local_addr()?;
    let port = address.port().to_string();
    drop(listener);

    // Own and reap the fixture child directly even if any assertion fails.
    let mut child = OwnedChild(
        Command::new(&binary)
            .args(["serve", &port])
            .env("HUNTSMAN_STATE_DIR", &fixture.0)
            .env(
                "HUNTSMAN_INVESTIGATIONS_DB",
                fixture.0.join("investigations.sqlite3"),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let pid = child.0.id().to_string();
    let identity = Command::new(&binary)
        .args(["service-identity", &pid])
        .arg(&binary)
        .output()?;
    assert!(
        identity.status.success(),
        "{}",
        String::from_utf8_lossy(&identity.stderr)
    );
    let pidfile = fixture.0.join(format!("instance-{port}.pid"));
    let sidecar = fixture.0.join(format!("instance-{port}.pid.identity"));
    fs::write(&pidfile, format!("{pid}\n"))?;
    fs::write(&sidecar, &identity.stdout)?;

    let mut ready = false;
    for _ in 0..100 {
        if TcpStream::connect_timeout(&address, Duration::from_millis(50)).is_ok() {
            ready = true;
            break;
        }
        if child.0.try_wait()?.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(ready, "owned local server did not become ready");
    let status = fixture.invoke(&["status", &port])?;
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stdout)
    );
    assert!(String::from_utf8_lossy(&status.stdout).contains(&format!("pid={pid}")));

    // A stale or mismatched identity must not be accepted or signal the child.
    fs::write(&sidecar, "v1:invalid\n")?;
    let rejected = fixture.invoke(&["stop", &port])?;
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("UNVERIFIED_PROCESS"));
    assert!(child.0.try_wait()?.is_none());
    assert!(pidfile.exists());

    // Restore the captured identity and let the real launcher stop this child.
    // Reap concurrently so it cannot remain visible as a zombie to the launcher.
    fs::write(&sidecar, &identity.stdout)?;
    let stopped = thread::scope(|scope| -> io::Result<Output> {
        let worker = scope.spawn(|| fixture.invoke(&["stop", &port]));
        for _ in 0..250 {
            if child.0.try_wait()?.is_some() || worker.is_finished() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        worker
            .join()
            .map_err(|_| io::Error::other("stop fixture panicked"))?
    })?;
    assert!(
        stopped.status.success(),
        "{}",
        String::from_utf8_lossy(&stopped.stderr)
    );
    assert!(String::from_utf8_lossy(&stopped.stdout).contains("STOPPED service=huntsman-dingo"));
    assert!(child.0.try_wait()?.is_some());
    assert!(!pidfile.exists());
    assert!(!sidecar.exists());
    assert!(!fixture.0.join(".service-mutation.lock").exists());
    assert!(TcpStream::connect_timeout(&address, Duration::from_millis(50)).is_err());
    Ok(())
}

struct LauncherGuard<'a> {
    fixture: &'a Fixture,
    port: String,
}
impl Drop for LauncherGuard<'_> {
    fn drop(&mut self) {
        // Use the same fail-closed ownership checks as the real launcher.
        // If cleanup cannot be confirmed, retain the state and log evidence.
        let stopped = self.fixture.invoke(&["stop", &self.port]);
        if !stopped.is_ok_and(|out| out.status.success()) {
            self.fixture.1.store(true, Ordering::Relaxed);
        }
    }
}

fn expect_launcher(output: Output, expected: &str) {
    assert!(
        output.status.success(),
        "launcher status={} stdout={} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains(expected),
        "expected {expected}; got {}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn launcher_start_stop_and_restart() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let binary = PathBuf::from(env!("CARGO_BIN_EXE_huntsman-dingo"));
    let bin_dir = fixture.0.join(".local/bin");
    fs::create_dir_all(&bin_dir)?;
    symlink(&binary, bin_dir.join("huntsman-dingo"))?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let address = listener.local_addr()?;
    let port = address.port().to_string();
    assert_ne!(port, "8080");
    drop(listener);

    let _guard = LauncherGuard {
        fixture: &fixture,
        port: port.clone(),
    };
    let pidfile = fixture.0.join(format!("instance-{port}.pid"));
    let sidecar = fixture.0.join(format!("instance-{port}.pid.identity"));

    expect_launcher(
        fixture.invoke(&["start", &port])?,
        "RUNNING service=huntsman-dingo",
    );
    let first_pid = fs::read_to_string(&pidfile)?;
    let first_identity = fs::read_to_string(&sidecar)?;
    assert!(first_identity.starts_with("v1:"));
    expect_launcher(
        fixture.invoke(&["start", &port])?,
        "ALREADY_RUNNING service=huntsman-dingo",
    );
    assert_eq!(fs::read_to_string(&pidfile)?, first_pid);
    assert_eq!(fs::read_to_string(&sidecar)?, first_identity);
    expect_launcher(
        fixture.invoke(&["status", &port])?,
        "RUNNING service=huntsman-dingo",
    );

    expect_launcher(
        fixture.invoke(&["stop", &port])?,
        "STOPPED service=huntsman-dingo",
    );
    assert!(!pidfile.exists());
    assert!(!sidecar.exists());
    assert!(TcpStream::connect_timeout(&address, Duration::from_millis(50)).is_err());

    expect_launcher(
        fixture.invoke(&["start", &port])?,
        "RUNNING service=huntsman-dingo",
    );
    let second_identity = fs::read_to_string(&sidecar)?;
    assert!(second_identity.starts_with("v1:"));
    assert_ne!(second_identity, first_identity);
    expect_launcher(
        fixture.invoke(&["status", &port])?,
        "RUNNING service=huntsman-dingo",
    );
    expect_launcher(
        fixture.invoke(&["stop", &port])?,
        "STOPPED service=huntsman-dingo",
    );
    assert!(!pidfile.exists());
    assert!(!sidecar.exists());
    assert!(!fixture.0.join(".service-mutation.lock").exists());
    assert!(TcpStream::connect_timeout(&address, Duration::from_millis(50)).is_err());
    Ok(())
}

#[test]
fn occupied_port_failure_allows_safe_retry() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let binary = PathBuf::from(env!("CARGO_BIN_EXE_huntsman-dingo"));
    let bin_dir = fixture.0.join(".local/bin");
    fs::create_dir_all(&bin_dir)?;
    symlink(&binary, bin_dir.join("huntsman-dingo"))?;

    // The test owns this listener, which deliberately occupies the port.
    // No production listener can be affected.
    let blocker = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let address = blocker.local_addr()?;
    let port = address.port().to_string();
    assert_ne!(port, "8080");
    let _guard = LauncherGuard {
        fixture: &fixture,
        port: port.clone(),
    };
    let pidfile = fixture.0.join(format!("instance-{port}.pid"));
    let sidecar = fixture.0.join(format!("instance-{port}.pid.identity"));
    let lock = fixture.0.join(".service-mutation.lock");

    let failed = fixture.invoke(&["start", &port])?;
    assert!(!failed.status.success(), "occupied port was accepted");
    assert!(
        String::from_utf8_lossy(&failed.stderr).contains("START_FAILED"),
        "{}",
        String::from_utf8_lossy(&failed.stderr)
    );
    assert!(!pidfile.exists(), "failed startup retained a PID record");
    assert!(!sidecar.exists(), "failed startup retained an identity");
    assert!(!lock.exists(), "failed startup retained a mutation lock");
    assert_eq!(blocker.local_addr()?, address);
    assert_eq!(
        TcpListener::bind(address).err().map(|e| e.kind()),
        Some(io::ErrorKind::AddrInUse)
    );

    let status = fixture.invoke(&["status", &port])?;
    assert!(!status.status.success());
    assert!(String::from_utf8_lossy(&status.stdout).contains("STOPPED service=huntsman-dingo"));

    // Release only the fixture-owned blocker, then retry the same port.
    drop(blocker);
    expect_launcher(
        fixture.invoke(&["start", &port])?,
        "RUNNING service=huntsman-dingo",
    );
    expect_launcher(
        fixture.invoke(&["status", &port])?,
        "RUNNING service=huntsman-dingo",
    );
    expect_launcher(
        fixture.invoke(&["stop", &port])?,
        "STOPPED service=huntsman-dingo",
    );
    assert!(!pidfile.exists());
    assert!(!sidecar.exists());
    assert!(!lock.exists());
    assert!(TcpStream::connect_timeout(&address, Duration::from_millis(50)).is_err());
    Ok(())
}

#[test]
fn interrupted_preflight_recovers_when_owner_is_known() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let binary = PathBuf::from(env!("CARGO_BIN_EXE_huntsman-dingo"));
    let bin_dir = fixture.0.join(".local/bin");
    fs::create_dir_all(&bin_dir)?;
    let helper = bin_dir.join("huntsman-dingo");
    symlink(&binary, bin_dir.join("real-huntsman-dingo"))?;
    let bash = Command::new("bash")
        .args(["-c", "command -v bash"])
        .env_remove("BASH_ENV")
        .output()?;
    assert!(bash.status.success());
    let shell = String::from_utf8(bash.stdout)?;
    let shell = shell.trim();
    assert!(shell.starts_with('/') && !shell.contains(char::is_whitespace));

    // A bounded fixture shim pauses the actual launcher in its preflight.
    // It delegates owner capture and read-only diagnosis to the real helper.
    fs::write(
        &helper,
        format!(
            "#!{shell}\nreal=\"$HUNTSMAN_STATE_DIR/.local/bin/real-huntsman-dingo\"\n\
             if [[ \"$1\" == service-lock-status ]]; then exec \"$real\" \"$@\"; fi\n\
             if [[ ! -f \"$HUNTSMAN_STATE_DIR/owner-captured\" ]]; then\n\
               printf 'capturing\\n' > \"$HUNTSMAN_STATE_DIR/owner-captured\"\n\
               exec \"$real\" \"$@\"\n\
             fi\n\
             printf 'ready\\n' > \"$HUNTSMAN_STATE_DIR/preflight-ready\"\n\
             for _ in {{1..100}}; do\n\
               [[ -f \"$HUNTSMAN_STATE_DIR/preflight-release\" ]] && break\n\
               sleep 0.05\n\
             done\n\
             printf 'done\\n' > \"$HUNTSMAN_STATE_DIR/preflight-done\"\nexit 1\n"
        ),
    )?;
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700))?;

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let address = listener.local_addr()?;
    let port = address.port().to_string();
    assert_ne!(port, "8080");
    drop(listener);
    let _guard = LauncherGuard {
        fixture: &fixture,
        port: port.clone(),
    };
    let script =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/huntsman-service.sh");
    let mut launcher = OwnedChild(
        Command::new("bash")
            .arg(script)
            .args(["start", &port])
            .env("HOME", &fixture.0)
            .env("HUNTSMAN_STATE_DIR", &fixture.0)
            .env_remove("HUNTSMAN_INVESTIGATIONS_DB")
            .env_remove("BASH_ENV")
            .env_remove("ENV")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let ready = fixture.0.join("preflight-ready");
    let release = fixture.0.join("preflight-release");
    let done = fixture.0.join("preflight-done");
    let lock = fixture.0.join(".service-mutation.lock");
    let pidfile = fixture.0.join(format!("instance-{port}.pid"));
    let sidecar = fixture.0.join(format!("instance-{port}.pid.identity"));

    for _ in 0..100 {
        if ready.exists() || launcher.0.try_wait()?.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        ready.exists(),
        "launcher never entered the fixture preflight"
    );
    assert!(lock.is_dir());
    assert!(!pidfile.exists());
    assert!(!sidecar.exists());
    let owner = lock.join("owner");
    let captured_owner = fs::read_to_string(&owner)?;
    assert!(captured_owner.starts_with(&format!("{}\n", launcher.0.id())));
    expect_launcher(fixture.invoke(&["lock-status"])?, "LOCK_OWNER_MATCHED");
    assert_eq!(fs::read_to_string(&owner)?, captured_owner);

    // Signal only the directly owned launcher child. SIGKILL cannot run EXIT traps.
    launcher.0.kill()?;
    assert_eq!(launcher.0.wait()?.signal(), Some(9));
    assert!(lock.is_dir());
    let diagnosis = fixture.invoke(&["lock-status"])?;
    assert!(diagnosis.status.success());
    let diagnosis = String::from_utf8_lossy(&diagnosis.stdout);
    assert!(
        diagnosis.contains("LOCK_OWNER_UNAVAILABLE") || diagnosis.contains("LOCK_OWNER_MISMATCH")
    );
    assert_eq!(fs::read_to_string(&owner)?, captured_owner);

    for command in ["start", "stop"] {
        let refused = fixture.invoke(&[command, &port])?;
        assert!(!refused.status.success());
        assert!(String::from_utf8_lossy(&refused.stderr).contains("SERVICE_LOCKED"));
        assert!(lock.is_dir());
        assert!(!pidfile.exists());
    }
    // Release the bounded test shim; the killed parent cannot resume startup.
    fs::write(&release, b"release\n")?;
    for _ in 0..150 {
        if done.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        done.exists(),
        "fixture preflight did not exit its bounded wait"
    );
    assert!(!pidfile.exists());
    assert!(!sidecar.exists());
    assert!(TcpStream::connect_timeout(&address, Duration::from_millis(50)).is_err());

    // This is the fixture's own abandoned lock, whose owner is reaped.
    // No application or production lock is ever automatically reclaimed.
    fs::remove_file(&owner)?;
    fs::remove_dir(&lock)?;
    fs::remove_file(&helper)?;
    symlink(&binary, &helper)?;
    expect_launcher(
        fixture.invoke(&["start", &port])?,
        "RUNNING service=huntsman-dingo",
    );
    expect_launcher(
        fixture.invoke(&["stop", &port])?,
        "STOPPED service=huntsman-dingo",
    );
    assert!(!pidfile.exists());
    assert!(!sidecar.exists());
    assert!(!lock.exists());
    assert!(TcpStream::connect_timeout(&address, Duration::from_millis(50)).is_err());
    Ok(())
}

#[test]
fn lock_diagnosis_does_not_modify_unverified_record() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let binary = PathBuf::from(env!("CARGO_BIN_EXE_huntsman-dingo"));
    let bin_dir = fixture.0.join(".local/bin");
    fs::create_dir_all(&bin_dir)?;
    symlink(&binary, bin_dir.join("huntsman-dingo"))?;
    let lock = fixture.0.join(".service-mutation.lock");
    let owner = lock.join("owner");

    expect_launcher(fixture.invoke(&["lock-status"])?, "LOCK_ABSENT");
    assert!(!lock.exists());
    fs::create_dir(&lock)?;
    expect_launcher(fixture.invoke(&["lock-status"])?, "LOCK_OWNER_UNRECORDED");
    assert!(!owner.exists());

    let pid = std::process::id();
    let stale = format!("{pid}\nv1:{pid}:0:0:0:boot-id-unavailable\n");
    fs::write(&owner, &stale)?;
    expect_launcher(fixture.invoke(&["lock-status"])?, "LOCK_OWNER_MISMATCH");
    assert_eq!(fs::read_to_string(&owner)?, stale);

    // Only canonical identity tokens may reach the live-owner comparison.
    for token in [
        format!("v1:{pid}:0:0:0:invalid-boot-id"),
        format!("v1:{pid}:0:0:0:{}", "-".repeat(36)),
        format!("v1:{pid}:+0:0:0:boot-id-unavailable"),
        format!("v1:{pid}:0:00:0:boot-id-unavailable"),
    ] {
        let malformed = format!("{pid}\n{token}\n");
        fs::write(&owner, &malformed)?;
        expect_launcher(
            fixture.invoke(&["lock-status"])?,
            "LOCK_OWNER_MALFORMED_OR_UNAVAILABLE",
        );
        assert_eq!(fs::read_to_string(&owner)?, malformed);
    }

    fs::write(&owner, "malformed\n")?;
    expect_launcher(
        fixture.invoke(&["lock-status"])?,
        "LOCK_OWNER_MALFORMED_OR_UNAVAILABLE",
    );
    assert_eq!(fs::read_to_string(&owner)?, "malformed\n");

    fs::remove_file(&owner)?;
    let target = fixture.0.join("fixture-only");
    fs::write(&target, "untouched")?;
    symlink(&target, &owner)?;
    expect_launcher(
        fixture.invoke(&["lock-status"])?,
        "LOCK_OWNER_MALFORMED_OR_UNAVAILABLE",
    );
    assert!(fs::symlink_metadata(&owner)?.file_type().is_symlink());
    assert_eq!(fs::read_to_string(&target)?, "untouched");
    assert!(lock.is_dir());
    Ok(())
}
