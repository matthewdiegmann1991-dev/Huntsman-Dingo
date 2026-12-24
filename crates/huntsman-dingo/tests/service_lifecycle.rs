#![cfg(any(target_os = "linux", target_os = "android"))]
#![forbid(unsafe_code)]

use std::fs;
use std::io;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::os::unix::fs::symlink;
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
                Ok(()) => return Ok(Self(path, AtomicBool::new(false))),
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
    assert!(fixture.0.join(".service-mutation.lock").is_dir());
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
            .env_remove("HUNTSMAN_INVESTIGATIONS_DB")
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
