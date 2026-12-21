#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

#[derive(Debug, Default, PartialEq, Eq)]
enum Circuit {
    #[default]
    Closed,
    Open,
    HalfOpen,
}

/// Each fixed loopback service owns its own cache and failure budget.
#[derive(Default)]
pub struct Health {
    state: Circuit,
    failures: u32,
    cached: Option<(&'static str, Instant)>,
}

impl Health {
    pub fn read(&mut self, now: Instant, check: impl FnOnce() -> &'static str) -> &'static str {
        if let Some((status, _)) = self.cached.filter(|(_, until)| now < *until) {
            return status;
        }
        if self.state == Circuit::Open {
            self.state = Circuit::HalfOpen;
        }
        let status = check();
        let ttl = if status == "online" {
            self.state = Circuit::Closed;
            self.failures = 0;
            5
        } else {
            self.failures = (self.failures + 1).min(7);
            if self.failures >= 3 {
                self.state = Circuit::Open;
            }
            (1_u64 << (self.failures - 1)).min(60)
        };
        self.cached = Some((status, now + Duration::from_secs(ttl)));
        status
    }
}

#[test]
fn isolates_failures_and_rechecks_after_cooldown() {
    let mut a = Health::default();
    let mut b = Health::default();
    let now = Instant::now();
    let at = |seconds| now + Duration::from_secs(seconds);
    for t in [0, 1, 3] {
        assert_eq!(a.read(at(t), || "offline"), "offline");
    }
    assert_eq!(a.state, Circuit::Open);
    assert_eq!(a.read(at(6), || panic!("unexpected check")), "offline");
    assert_eq!(b.read(at(6), || "online"), "online");
    assert_eq!(a.read(at(7), || "unhealthy"), "unhealthy");
    assert_eq!(a.state, Circuit::Open);
    assert_eq!(a.read(at(14), || panic!("early retry")), "unhealthy");
    assert_eq!(a.read(at(15), || "online"), "online");
    assert_eq!(a.state, Circuit::Closed);
    assert_eq!(a.read(at(19), || panic!("expired too early")), "online");
    assert_eq!(a.read(at(20), || "offline"), "offline");
}
