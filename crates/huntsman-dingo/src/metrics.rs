//! Fixed-cardinality, allocation-bounded Prometheus text exposition.
//! No external monitoring service or dependency is required.
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static REQUESTS: AtomicU64 = AtomicU64::new(0);
static ERRORS: AtomicU64 = AtomicU64::new(0);
static CLIENT_ERRORS: AtomicU64 = AtomicU64::new(0);
static SERVER_ERRORS: AtomicU64 = AtomicU64::new(0);
static MODULE_RUNS: AtomicU64 = AtomicU64::new(0);
static MODULE_FAILURES: AtomicU64 = AtomicU64::new(0);
static MODULE_DURATION_US: AtomicU64 = AtomicU64::new(0);
static ACTIVE: AtomicU64 = AtomicU64::new(0);
static DURATION_US: AtomicU64 = AtomicU64::new(0);
static BUCKETS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
const LIMITS_US: [u64; 5] = [1_000, 10_000, 50_000, 250_000, 1_000_000];

pub fn enabled() -> bool {
    std::env::var("HUNTSMAN_METRICS").is_ok_and(|value| value == "1")
}

pub struct Guard(std::time::Instant);
impl Guard {
    pub fn begin() -> Option<Self> {
        if !enabled() {
            return None;
        }
        ACTIVE.fetch_add(1, Ordering::Relaxed);
        Some(Self(std::time::Instant::now()))
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        let elapsed = self.0.elapsed();
        REQUESTS.fetch_add(1, Ordering::Relaxed);
        ACTIVE.fetch_sub(1, Ordering::Relaxed);
        let us = elapsed.as_micros().min(u64::MAX as u128) as u64;
        DURATION_US.fetch_add(us, Ordering::Relaxed);
        let index = LIMITS_US.iter().position(|&limit| us <= limit).unwrap_or(5);
        BUCKETS[index].fetch_add(1, Ordering::Relaxed);
    }
}
pub fn record_module(success: bool, elapsed: Duration) {
    if !enabled() {
        return;
    }
    MODULE_RUNS.fetch_add(1, Ordering::Relaxed);
    if !success {
        MODULE_FAILURES.fetch_add(1, Ordering::Relaxed);
    }
    MODULE_DURATION_US.fetch_add(
        elapsed.as_micros().min(u64::MAX as u128) as u64,
        Ordering::Relaxed,
    );
}
pub fn record_status(status: &str) {
    if !enabled() {
        return;
    }
    if status.starts_with('4') {
        CLIENT_ERRORS.fetch_add(1, Ordering::Relaxed);
        ERRORS.fetch_add(1, Ordering::Relaxed);
    } else if status.starts_with('5') {
        SERVER_ERRORS.fetch_add(1, Ordering::Relaxed);
        ERRORS.fetch_add(1, Ordering::Relaxed);
    }
}
pub fn render() -> String {
    let mut out = String::with_capacity(1400);
    let requests = REQUESTS.load(Ordering::Relaxed);
    let errors = ERRORS.load(Ordering::Relaxed);
    let active = ACTIVE.load(Ordering::Relaxed);
    out.push_str("# HELP huntsman_http_requests_total Completed HTTP requests\n# TYPE huntsman_http_requests_total counter\n");
    out.push_str(&format!("huntsman_http_requests_total {requests}\n"));
    out.push_str("# HELP huntsman_http_errors_total HTTP 4xx and 5xx responses\n# TYPE huntsman_http_errors_total counter\n");
    out.push_str(&format!("huntsman_http_errors_total {errors}\n"));
    out.push_str("# HELP huntsman_http_client_errors_total HTTP 4xx responses\n# TYPE huntsman_http_client_errors_total counter\n");
    out.push_str(&format!(
        "huntsman_http_client_errors_total {}\n",
        CLIENT_ERRORS.load(Ordering::Relaxed)
    ));
    out.push_str("# HELP huntsman_http_server_errors_total HTTP 5xx responses\n# TYPE huntsman_http_server_errors_total counter\n");
    out.push_str(&format!(
        "huntsman_http_server_errors_total {}\n",
        SERVER_ERRORS.load(Ordering::Relaxed)
    ));
    out.push_str("# HELP huntsman_http_active_requests In-flight HTTP requests\n# TYPE huntsman_http_active_requests gauge\n");
    out.push_str(&format!("huntsman_http_active_requests {active}\n"));
    out.push_str("# HELP huntsman_http_request_duration_seconds Completed request duration\n# TYPE huntsman_http_request_duration_seconds histogram\n");
    let mut cumulative = 0;
    for (i, limit) in LIMITS_US.iter().enumerate() {
        cumulative += BUCKETS[i].load(Ordering::Relaxed);
        out.push_str(&format!(
            "huntsman_http_request_duration_seconds_bucket{{le=\"{}\"}} {cumulative}\n",
            *limit as f64 / 1_000_000.0
        ));
    }
    cumulative += BUCKETS[5].load(Ordering::Relaxed);
    out.push_str(&format!(
        "huntsman_http_request_duration_seconds_bucket{{le=\"+Inf\"}} {cumulative}\n"
    ));
    out.push_str(&format!(
        "huntsman_http_request_duration_seconds_sum {}\n",
        Duration::from_micros(DURATION_US.load(Ordering::Relaxed)).as_secs_f64()
    ));
    out.push_str(&format!(
        "huntsman_http_request_duration_seconds_count {cumulative}\n"
    ));
    out.push_str("# HELP huntsman_module_executions_total Completed incident ingestion operations\n# TYPE huntsman_module_executions_total counter\n");
    out.push_str(&format!(
        "huntsman_module_executions_total {}\n",
        MODULE_RUNS.load(Ordering::Relaxed)
    ));
    out.push_str("# HELP huntsman_module_failures_total Failed incident ingestion operations\n# TYPE huntsman_module_failures_total counter\n");
    out.push_str(&format!(
        "huntsman_module_failures_total {}\n",
        MODULE_FAILURES.load(Ordering::Relaxed)
    ));
    out.push_str("# HELP huntsman_module_duration_seconds_total Total incident ingestion execution time\n# TYPE huntsman_module_duration_seconds_total counter\n");
    out.push_str(&format!(
        "huntsman_module_duration_seconds_total {}\n",
        Duration::from_micros(MODULE_DURATION_US.load(Ordering::Relaxed)).as_secs_f64()
    ));
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn histogram_consistency() -> Result<(), Box<dyn std::error::Error>> {
        let output = render();
        let count = output
            .lines()
            .find_map(|line| line.strip_prefix("huntsman_http_request_duration_seconds_count "))
            .and_then(|v| v.parse::<u64>().ok());
        let infinite = output
            .lines()
            .find_map(|line| {
                line.strip_prefix("huntsman_http_request_duration_seconds_bucket{le=\"+Inf\"} ")
            })
            .and_then(|v| v.parse::<u64>().ok());
        assert_eq!(count, infinite);
        let buckets: Vec<u64> = output
            .lines()
            .filter(|line| line.starts_with("huntsman_http_request_duration_seconds_bucket{"))
            .filter_map(|line| line.split_ascii_whitespace().last())
            .map(str::parse::<u64>)
            .collect::<Result<_, _>>()?;
        assert_eq!(buckets.len(), LIMITS_US.len() + 1);
        assert!(buckets.windows(2).all(|pair| pair[0] <= pair[1]));
        Ok(())
    }
    #[test]
    fn bounded_exposition() {
        let output = render();
        assert!(output.contains("le=\"+Inf\""));
        assert!(output.len() < 4096);
        assert!(!output.contains("target="));
    }
}
