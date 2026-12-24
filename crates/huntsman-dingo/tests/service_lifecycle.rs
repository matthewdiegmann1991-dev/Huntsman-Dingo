#![cfg(any(target_os = "linux", target_os = "android"))]
#![forbid(unsafe_code)]

use std::fs;
use std::io;
use std::path::PathBuf;
use std::process::{Child, Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> io::Result<Self> {
        for _ in 0..100 {
            let path = std::env::temp_dir().join(format!(
                "huntsman-lifecycle-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("fixture collision"))
    }

    fn invoke(&self, args: &[&str]) -> io::Result<Output> {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/huntsman-service.sh");
        Command::new("bash")
            .arg(script)
            .args(args)
            .env("HOME", &self.0)
            .env("HUNTSMAN_STATE_DIR", &self.0)
            .output()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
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
