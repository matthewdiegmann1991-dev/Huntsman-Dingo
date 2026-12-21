#![forbid(unsafe_code)]

use crate::core::recovery::{
    FailureClass, RecoveryLevel, bounded_backoff_secs, recovery_level_for,
};
use std::collections::{HashSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Running,
    Completed,
    Failed,
    Quarantined,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub idempotency_key: String,
    pub component: String,
    pub attempts: u32,
    pub max_attempts: u32,
    pub state: JobState,
    pub next_backoff_secs: Option<u64>,
}

// One scheduler represents one finite batch. Keep exact deduplication until
// the batch is dropped. Never evict a key that could still be in flight.
const MAX_BATCH_KEYS: usize = 8192;
const MAX_KEY_BYTES: usize = 512;
const MAX_COMPONENT_BYTES: usize = 128;

pub struct BoundedScheduler {
    capacity: usize,
    queue: VecDeque<Job>,
    seen_keys: HashSet<String>,
}

impl BoundedScheduler {
    pub fn new(capacity: usize) -> Result<Self, &'static str> {
        if capacity == 0 {
            return Err("scheduler capacity must be >= 1");
        }
        Ok(Self {
            capacity,
            queue: VecDeque::with_capacity(capacity.min(64)),
            seen_keys: HashSet::new(),
        })
    }

    pub fn enqueue(
        &mut self,
        idempotency_key: &str,
        component: &str,
        max_attempts: u32,
    ) -> Result<bool, &'static str> {
        let key = idempotency_key.trim();
        if key.is_empty() || component.trim().is_empty() || max_attempts == 0 {
            return Err("invalid job parameters");
        }
        if self.seen_keys.contains(key) {
            return Ok(false);
        }
        if key.len() > MAX_KEY_BYTES || component.trim().len() > MAX_COMPONENT_BYTES {
            return Err("job metadata exceeds byte limit");
        }
        if self.seen_keys.len() >= MAX_BATCH_KEYS {
            return Err("batch key budget exhausted");
        }
        if self.queue.len() >= self.capacity {
            return Err("queue at capacity (backpressure)");
        }
        self.seen_keys.insert(key.to_string());
        self.queue.push_back(Job {
            idempotency_key: key.to_string(),
            component: component.trim().to_string(),
            attempts: 0,
            max_attempts,
            state: JobState::Queued,
            next_backoff_secs: None,
        });
        Ok(true)
    }

    pub fn start_next(&mut self) -> Option<Job> {
        let mut job = self.queue.pop_front()?;
        job.state = JobState::Running;
        job.attempts += 1;
        Some(job)
    }

    pub fn record_failure(&mut self, job: &mut Job, class: FailureClass, base_secs: u64) {
        if job.state != JobState::Running
            || job.idempotency_key.len() > MAX_KEY_BYTES
            || job.component.len() > MAX_COMPONENT_BYTES
            || !self.seen_keys.contains(&job.idempotency_key)
        {
            job.state = JobState::Quarantined;
            job.next_backoff_secs = None;
            return;
        }
        match recovery_level_for(class) {
            RecoveryLevel::Level1Retry => {
                if let Some(delay) =
                    bounded_backoff_secs(job.attempts, base_secs, 60, job.max_attempts)
                {
                    job.state = JobState::Queued;
                    job.next_backoff_secs = Some(delay);
                    if self.queue.len() < self.capacity.min(MAX_BATCH_KEYS) {
                        self.queue.push_back(job.clone());
                    } else {
                        job.state = JobState::Quarantined;
                        job.next_backoff_secs = None;
                    }
                } else {
                    job.state = JobState::Failed;
                    job.next_backoff_secs = None;
                }
            }
            RecoveryLevel::Level2Quarantine => {
                job.state = JobState::Quarantined;
                job.next_backoff_secs = None;
            }
            RecoveryLevel::Level3ManualStop => {
                job.state = JobState::Failed;
                job.next_backoff_secs = None;
            }
        }
    }

    pub fn mark_complete(job: &mut Job) {
        job.state = JobState::Completed;
        job.next_backoff_secs = None;
    }

    pub fn cancel(job: &mut Job) {
        job.state = JobState::Cancelled;
        job.next_backoff_secs = None;
    }

    pub fn queued_len(&self) -> usize {
        self.queue.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_capacity_and_idempotency() {
        let Ok(mut sched) = BoundedScheduler::new(2) else {
            return;
        };
        assert_eq!(sched.enqueue("k1", "search", 3).ok(), Some(true));
        assert_eq!(sched.enqueue("k1", "search", 3).ok(), Some(false));
        assert_eq!(sched.enqueue("k2", "graph", 3).ok(), Some(true));
        assert!(sched.enqueue("k3", "export", 3).is_err());
        assert_eq!(sched.queued_len(), 2);
    }

    #[test]
    fn retries_transient_then_fails_at_budget() {
        let Ok(mut sched) = BoundedScheduler::new(2) else {
            return;
        };
        assert_eq!(sched.enqueue("k1", "search", 2).ok(), Some(true));
        let Some(mut job) = sched.start_next() else {
            return;
        };
        sched.record_failure(&mut job, FailureClass::Transient, 2);
        assert_eq!(job.state, JobState::Queued);
        assert_eq!(job.next_backoff_secs, Some(4));

        let Some(mut job2) = sched.start_next() else {
            return;
        };
        sched.record_failure(&mut job2, FailureClass::Transient, 2);
        assert_eq!(job2.state, JobState::Failed);
    }

    #[test]
    fn quarantines_and_stops_on_non_retryable_classes() {
        let Ok(mut sched) = BoundedScheduler::new(2) else {
            return;
        };
        assert_eq!(sched.enqueue("q1", "adapter", 3).ok(), Some(true));
        let Some(mut j1) = sched.start_next() else {
            return;
        };
        sched.record_failure(&mut j1, FailureClass::Quarantinable, 2);
        assert_eq!(j1.state, JobState::Quarantined);

        assert_eq!(sched.enqueue("s1", "keys", 3).ok(), Some(true));
        let Some(mut j2) = sched.start_next() else {
            return;
        };
        sched.record_failure(&mut j2, FailureClass::SecuritySensitive, 2);
        assert_eq!(j2.state, JobState::Failed);
    }

    #[test]
    fn supports_complete_and_cancel() {
        let Ok(mut sched) = BoundedScheduler::new(2) else {
            return;
        };
        assert_eq!(sched.enqueue("c1", "ui", 1).ok(), Some(true));
        let Some(mut j) = sched.start_next() else {
            return;
        };
        BoundedScheduler::mark_complete(&mut j);
        assert_eq!(j.state, JobState::Completed);
        BoundedScheduler::cancel(&mut j);
        assert_eq!(j.state, JobState::Cancelled);
    }

    #[test]
    fn drained_queue_still_respects_batch_budget() -> Result<(), &'static str> {
        let mut sched = BoundedScheduler::new(1)?;
        for index in 0..MAX_BATCH_KEYS {
            assert!(sched.enqueue(&index.to_string(), "local", 1)?);
            let mut job = sched.start_next().ok_or("missing job")?;
            BoundedScheduler::mark_complete(&mut job);
        }
        assert!(!sched.enqueue("0", "local", 1)?);
        assert!(sched.enqueue("overflow", "local", 1).is_err());
        assert_eq!(sched.seen_keys.len(), MAX_BATCH_KEYS);
        assert_eq!(sched.queued_len(), 0);
        Ok(())
    }

    #[test]
    fn metadata_limits_apply_before_storage_and_retry() -> Result<(), &'static str> {
        let mut sched = BoundedScheduler::new(1)?;
        let key = "k".repeat(MAX_KEY_BYTES);
        let component = "c".repeat(MAX_COMPONENT_BYTES);
        assert!(sched.enqueue(&format!("{key}x"), "local", 2).is_err());
        assert!(sched.enqueue(&key, &format!("{component}x"), 2).is_err());
        assert!(sched.seen_keys.is_empty());
        assert!(sched.enqueue(&key, &component, 2)?);
        let mut job = sched.start_next().ok_or("missing job")?;
        job.component.push('x');
        sched.record_failure(&mut job, FailureClass::Transient, 1);
        assert_eq!(job.state, JobState::Quarantined);
        assert_eq!(job.next_backoff_secs, None);
        assert_eq!(sched.queued_len(), 0);
        Ok(())
    }
}
