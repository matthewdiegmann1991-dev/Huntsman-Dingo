#![forbid(unsafe_code)]

use std::io;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Durable work lives in SQLite. The channel only signals that work may exist.
pub struct Reviewer {
    signal: Option<SyncSender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl Reviewer {
    pub fn start() -> io::Result<Self> {
        Self::spawn(|limit| {
            db::investigations::with_db(true, |conn| {
                let sql = "SELECT EXISTS(SELECT 1 FROM sqlite_schema
                           WHERE type='table' AND name='hd_review_v1')";
                let ready: bool = conn.query_row(sql, [], |r| r.get(0))?;
                if !ready {
                    return Ok(0);
                }
                db::review::batch(conn, limit)
            })
        })
    }

    fn spawn(task: impl FnMut(usize) -> io::Result<usize> + Send + 'static) -> io::Result<Self> {
        let (tx, rx) = sync_channel(1);
        let worker = thread::Builder::new()
            .name("seal-review".into())
            .spawn(move || drain(rx, task))?;
        let reviewer = Self {
            signal: Some(tx),
            worker: Some(worker),
        };
        reviewer.notify();
        Ok(reviewer)
    }

    pub fn notify(&self) {
        if let Some(tx) = &self.signal {
            let _ = tx.try_send(());
        }
    }
}

impl Drop for Reviewer {
    fn drop(&mut self) {
        self.signal.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn budget(rss: u64, slow: bool) -> usize {
    match rss {
        122880.. => 0,
        98304.. => 4,
        _ if slow => 8,
        _ => 32,
    }
}

fn rss_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn drain(rx: Receiver<()>, mut task: impl FnMut(usize) -> io::Result<usize>) {
    while rx.recv().is_ok() {
        let mut slow = false;
        let mut retries = 0;
        loop {
            let limit = budget(rss_kib().unwrap_or(98304), slow);
            let start = Instant::now();
            let pause = if limit == 0 {
                Duration::from_secs(1)
            } else {
                match task(limit) {
                    Ok(0) => break,
                    Ok(_) => {
                        retries = 0;
                        slow = start.elapsed() > Duration::from_millis(30);
                        Duration::from_millis(if slow { 25 } else { 2 })
                    }
                    Err(err) => {
                        let Some(delay) = crate::recovery::bounded_backoff_secs(retries, 1, 8, 5)
                        else {
                            eprintln!("Review paused after repeated errors: {err}");
                            break;
                        };
                        retries += 1;
                        Duration::from_secs(delay)
                    }
                }
            };
            if let Err(std::sync::mpsc::RecvTimeoutError::Disconnected) = rx.recv_timeout(pause) {
                return;
            }
        }
    }
}

#[test]
fn pressure_limits_work() {
    assert_eq!(budget(1024, false), 32);
    assert_eq!(budget(1024, true), 8);
    assert_eq!(budget(100000, false), 4);
    assert_eq!(budget(125000, false), 0);
}

#[test]
fn startup_and_later_notifications() -> io::Result<()> {
    let (tx, rx) = sync_channel(2);
    let reviewer = Reviewer::spawn(move |_| {
        tx.send(()).map_err(io::Error::other)?;
        Ok(0)
    })?;
    let timeout = Duration::from_secs(3);
    let wait = || rx.recv_timeout(timeout).map_err(io::Error::other);
    wait()?;
    reviewer.notify();
    wait()
}
