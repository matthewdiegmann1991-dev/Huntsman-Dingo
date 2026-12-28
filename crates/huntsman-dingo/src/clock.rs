#![forbid(unsafe_code)]
// Recovered from matthewdiegmann1991-dev/Huntsman-
// Source commit: f79b73125ff1ea8c94b24e488781ce85f039782c
// Source path: src/clock.rs
// Source blob: cca06de3e05891e91cd4e9124d154f50632fcf7d

//! The wall clock as Unix time, read in one place. Every reading is measured from the Unix epoch,
//! and a clock that reads before the epoch gives 0 in every unit, so a timestamp is taken the same
//! way wherever it is recorded. Callers can adopt this shared clock incrementally.

use std::time::{Duration, SystemTime, SystemTimeError, UNIX_EPOCH};

/// Whole seconds since the Unix epoch, or 0 when the clock reads before it.
#[must_use]
pub fn unix_now() -> u64 {
    since_epoch().map_or(0, |elapsed| elapsed.as_secs())
}

/// Whole milliseconds since the Unix epoch, saturating at `u64::MAX`, or 0 when the clock reads
/// before it.
#[must_use]
pub fn unix_now_millis() -> u64 {
    since_epoch().map_or(0, |elapsed| {
        u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
    })
}

/// Nanoseconds since the Unix epoch, or 0 when the clock reads before it.
#[must_use]
pub fn unix_now_nanos() -> u128 {
    since_epoch().map_or(0, |elapsed| elapsed.as_nanos())
}

/// The nanoseconds past the last whole second since the Unix epoch, or 0 when the clock reads
/// before it.
#[must_use]
pub fn unix_subsec_nanos() -> u32 {
    since_epoch().map_or(0, |elapsed| elapsed.subsec_nanos())
}

/// Whole seconds from the Unix epoch to `time`, or `None` when `time` is before it. For a time that
/// is not the reading now, such as a file's modification time.
#[must_use]
pub fn unix_secs_of(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_secs())
}

/// Seconds and nanoseconds since the Unix epoch for a supplied timestamp.
/// Returns None for pre-epoch timestamps rather than silently losing revision information.
#[must_use]
pub fn unix_parts_of(time: SystemTime) -> Option<(u64, u32)> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|elapsed| (elapsed.as_secs(), elapsed.subsec_nanos()))
}

fn since_epoch() -> Result<Duration, SystemTimeError> {
    SystemTime::now().duration_since(UNIX_EPOCH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_readings_agree_on_one_clock() {
        // Taken in order, so each later reading is at most a few seconds after the one before.
        // Bound the conversions by readings on either side, rather than
        // assuming the test completes within an arbitrary five-second window.
        let before = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let secs = unix_now();
        let millis = unix_now_millis();
        let nanos = unix_now_nanos();
        let after = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        assert!(secs >= before.as_secs() && secs <= after.as_secs());
        assert!(u128::from(millis) >= before.as_millis());
        assert!(u128::from(millis) <= after.as_millis());
        assert!(nanos >= before.as_nanos() && nanos <= after.as_nanos());
    }

    #[test]
    fn the_subsecond_part_is_below_one_second() {
        assert!(unix_subsec_nanos() < 1_000_000_000);
    }

    #[test]
    fn epoch_boundary_and_precision_are_exact() {
        assert_eq!(unix_secs_of(UNIX_EPOCH), Some(0));
        assert_eq!(unix_parts_of(UNIX_EPOCH), Some((0, 0)));
        assert_eq!(
            unix_parts_of(UNIX_EPOCH + Duration::new(1, 999_999_999)),
            Some((1, 999_999_999))
        );
        assert_eq!(unix_secs_of(UNIX_EPOCH - Duration::from_nanos(1)), None);
    }

    #[test]
    fn file_time_parts_preserve_subsecond_precision_and_reject_pre_epoch() {
        assert_eq!(
            unix_parts_of(UNIX_EPOCH + Duration::new(7, 123_456_789)),
            Some((7, 123_456_789))
        );
        assert_eq!(unix_parts_of(UNIX_EPOCH - Duration::from_nanos(1)), None);
    }

    #[test]
    fn a_file_time_converts_to_whole_seconds_and_a_time_before_the_epoch_does_not() {
        assert_eq!(
            unix_secs_of(UNIX_EPOCH + Duration::from_millis(1_500)),
            Some(1)
        );
        assert_eq!(unix_secs_of(UNIX_EPOCH - Duration::from_secs(1)), None);
    }
}
