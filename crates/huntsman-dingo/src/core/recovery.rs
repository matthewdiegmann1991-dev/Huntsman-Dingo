#![forbid(unsafe_code)]

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureClass {
    Transient,
    Recoverable,
    Quarantinable,
    Permanent,
    SecuritySensitive,
    DataIntegrityCritical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryLevel {
    Level1Retry,
    Level2Quarantine,
    Level3ManualStop,
}

pub fn recovery_level_for(class: FailureClass) -> RecoveryLevel {
    match class {
        FailureClass::Transient | FailureClass::Recoverable => RecoveryLevel::Level1Retry,
        FailureClass::Quarantinable => RecoveryLevel::Level2Quarantine,
        FailureClass::Permanent
        | FailureClass::SecuritySensitive
        | FailureClass::DataIntegrityCritical => RecoveryLevel::Level3ManualStop,
    }
}

pub fn bounded_backoff_secs(
    attempt: u32,
    base_secs: u64,
    max_secs: u64,
    max_attempts: u32,
) -> Option<u64> {
    if attempt >= max_attempts || base_secs == 0 || max_secs == 0 {
        return None;
    }
    let shift = attempt.min(10);
    let factor = 1_u64.checked_shl(shift).unwrap_or(u64::MAX);
    Some(base_secs.saturating_mul(factor).min(max_secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_recovery_levels() {
        assert_eq!(
            recovery_level_for(FailureClass::Transient),
            RecoveryLevel::Level1Retry
        );
        assert_eq!(
            recovery_level_for(FailureClass::Quarantinable),
            RecoveryLevel::Level2Quarantine
        );
        assert_eq!(
            recovery_level_for(FailureClass::SecuritySensitive),
            RecoveryLevel::Level3ManualStop
        );
        assert_eq!(
            recovery_level_for(FailureClass::DataIntegrityCritical),
            RecoveryLevel::Level3ManualStop
        );
    }

    #[test]
    fn backoff_is_bounded_and_terminates() {
        assert_eq!(bounded_backoff_secs(0, 2, 30, 4), Some(2));
        assert_eq!(bounded_backoff_secs(1, 2, 30, 4), Some(4));
        assert_eq!(bounded_backoff_secs(3, 2, 30, 4), Some(16));
        assert_eq!(bounded_backoff_secs(4, 2, 30, 4), None);
        assert_eq!(bounded_backoff_secs(9, 2, 30, 12), Some(30));
    }
}
