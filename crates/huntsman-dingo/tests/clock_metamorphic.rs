#![forbid(unsafe_code)]

use huntsman_dingo::clock::{unix_parts_of, unix_secs_of};
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn time_translation_and_nanosecond_carry_agree_with_integer_oracle() -> Result<(), &'static str> {
    for seconds in [0, 1, 3_600, 86_400, 1_700_000_000] {
        for nano in [0, 1, 500_000_000, 999_999_998, 999_999_999] {
            for delta in [0, 1, 2, 1_000_000_000, 1_000_000_001] {
                let start = UNIX_EPOCH
                    .checked_add(Duration::new(seconds, nano))
                    .ok_or("start overflow")?;
                let changed = start
                    .checked_add(Duration::from_nanos(delta))
                    .ok_or("delta overflow")?;
                let oracle =
                    u128::from(seconds) * 1_000_000_000 + u128::from(nano) + u128::from(delta);
                let secs =
                    u64::try_from(oracle / 1_000_000_000).map_err(|_| "oracle seconds overflow")?;
                let nanos =
                    u32::try_from(oracle % 1_000_000_000).map_err(|_| "oracle nanos overflow")?;
                assert_eq!(unix_parts_of(changed), Some((secs, nanos)));
                assert_eq!(unix_secs_of(changed), Some(secs));
            }
        }
    }
    Ok(())
}

#[test]
fn composition_of_time_offsets_is_path_independent() -> Result<(), &'static str> {
    for left in [1, 999_999_999, 1_000_000_000, 5_000_000_000] {
        for right in [1, 999_999_999, 1_000_000_001] {
            let a = Duration::from_nanos(left);
            let b = Duration::from_nanos(right);
            let split = UNIX_EPOCH
                .checked_add(a)
                .and_then(|t| t.checked_add(b))
                .ok_or("split overflow")?;
            let joined = UNIX_EPOCH.checked_add(a + b).ok_or("joined overflow")?;
            assert_eq!(unix_parts_of(split), unix_parts_of(joined));
            assert_eq!(unix_secs_of(split), unix_secs_of(joined));
        }
    }
    Ok(())
}

#[test]
fn crossing_epoch_changes_none_to_exact_zero_then_positive() -> Result<(), &'static str> {
    for nanos in [1, 2, 999_999_999, 1_000_000_001] {
        let d = Duration::from_nanos(nanos);
        let before = UNIX_EPOCH.checked_sub(d).ok_or("pre-epoch overflow")?;
        assert_eq!(unix_parts_of(before), None);
        assert_eq!(unix_secs_of(before), None);
        let at = before.checked_add(d).ok_or("epoch overflow")?;
        assert_eq!(unix_parts_of(at), Some((0, 0)));
        assert_eq!(unix_secs_of(at), Some(0));
        let after = at.checked_add(d).ok_or("post-epoch overflow")?;
        assert_eq!(unix_parts_of(after), Some((d.as_secs(), d.subsec_nanos())));
    }
    Ok(())
}
