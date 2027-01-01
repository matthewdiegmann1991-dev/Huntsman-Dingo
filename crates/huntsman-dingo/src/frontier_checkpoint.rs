//! Versioned, deterministic checkpoints for explicitly authorised frontier execution.
//! Persistence and execution are delegated to the caller; no network access occurs.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::seed_frontier::Selection;

pub const CHECKPOINT_VERSION: u32 = 1;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub version: u32,
    pub execution_order: Vec<String>,
    pub completed: BTreeSet<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckpointError {
    UnsupportedVersion,
    DuplicateTask,
    UnknownTask,
    OutOfOrder,
    InvalidTask,
}

impl Checkpoint {
    pub fn new(selection: &Selection) -> Result<Self, CheckpointError> {
        let checkpoint = Self {
            version: CHECKPOINT_VERSION,
            execution_order: selection.execution_order.clone(),
            completed: BTreeSet::new(),
        };
        checkpoint.validate()?;
        Ok(checkpoint)
    }

    pub fn validate(&self) -> Result<(), CheckpointError> {
        if self.version != CHECKPOINT_VERSION {
            return Err(CheckpointError::UnsupportedVersion);
        }
        let mut seen = BTreeSet::new();
        for key in &self.execution_order {
            if key.trim().is_empty() {
                return Err(CheckpointError::InvalidTask);
            }
            if !seen.insert(key.as_str()) {
                return Err(CheckpointError::DuplicateTask);
            }
        }
        if !self.completed.iter().all(|key| seen.contains(key.as_str())) {
            return Err(CheckpointError::UnknownTask);
        }
        // Only a contiguous prefix can be completed. Prevent skipping prerequisites.
        let mut unfinished = false;
        for key in &self.execution_order {
            if self.completed.contains(key) {
                if unfinished {
                    return Err(CheckpointError::OutOfOrder);
                }
            } else {
                unfinished = true;
            }
        }
        Ok(())
    }

    pub fn next(&self) -> Result<Option<&str>, CheckpointError> {
        self.validate()?;
        Ok(self
            .execution_order
            .iter()
            .find(|key| !self.completed.contains(*key))
            .map(String::as_str))
    }

    /// Record completion only after the caller has durably verified the task.
    pub fn complete(&mut self, key: &str) -> Result<(), CheckpointError> {
        let expected = self.next()?;
        if !self
            .execution_order
            .iter()
            .any(|candidate| candidate == key)
        {
            return Err(CheckpointError::UnknownTask);
        }
        if expected != Some(key) {
            return Err(CheckpointError::OutOfOrder);
        }
        self.completed.insert(key.to_owned());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Checkpoint {
        Checkpoint {
            version: CHECKPOINT_VERSION,
            execution_order: vec!["root".into(), "child".into()],
            completed: BTreeSet::new(),
        }
    }

    #[test]
    fn checkpoint_round_trip_and_resume() {
        let mut state = sample();
        assert_eq!(state.next().expect("checkpoint test fixture must be valid"), Some("root"));
        state.complete("root").expect("checkpoint test fixture must be valid");
        let json = serde_json::to_string(&state).expect("checkpoint test fixture must be valid");
        let mut restored: Checkpoint = serde_json::from_str(&json).expect("checkpoint test fixture must be valid");
        assert_eq!(restored.next().expect("checkpoint test fixture must be valid"), Some("child"));
        restored.complete("child").expect("checkpoint test fixture must be valid");
        assert_eq!(restored.next().expect("checkpoint test fixture must be valid"), None);
    }

    #[test]
    fn reject_skips_and_unknown_tasks() {
        let mut state = sample();
        assert_eq!(state.complete("child"), Err(CheckpointError::OutOfOrder));
        assert_eq!(state.complete("other"), Err(CheckpointError::UnknownTask));
        state.completed.insert("child".into());
        assert_eq!(state.validate(), Err(CheckpointError::OutOfOrder));
    }

    #[test]
    fn reject_tampered_or_unsupported_checkpoints() {
        let mut state = sample();
        state.execution_order.push("root".into());
        assert_eq!(state.validate(), Err(CheckpointError::DuplicateTask));
        state = sample();
        state.completed.insert("missing".into());
        assert_eq!(state.validate(), Err(CheckpointError::UnknownTask));
        state = sample();
        state.version += 1;
        assert_eq!(state.validate(), Err(CheckpointError::UnsupportedVersion));
    }
}
