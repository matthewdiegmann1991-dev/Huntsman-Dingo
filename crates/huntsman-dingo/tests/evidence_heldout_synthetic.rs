//! Synthetic out-of-sample checks, isolated from production decision logic.
//! Fixtures are authored independently of the six development fixtures but are
//! NOT externally adjudicated or a representative field-data sample.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Yes,
    No,
    Abstain,
}

#[derive(Clone, Copy)]
struct Record {
    id: &'static str,
    source: &'static str,
    supports: bool,
}

fn naive(records: &[Record]) -> Verdict {
    let yes = records.iter().filter(|r| r.supports).count();
    if yes * 2 > records.len() {
        Verdict::Yes
    } else {
        Verdict::No
    }
}

fn dependent(records: &[Record]) -> Verdict {
    let mut by_source: BTreeMap<&str, BTreeSet<bool>> = BTreeMap::new();
    for record in records {
        by_source
            .entry(record.source)
            .or_default()
            .insert(record.supports);
    }
    let yes = by_source
        .values()
        .filter(|votes| votes.len() == 1 && votes.contains(&true))
        .count();
    let no = by_source
        .values()
        .filter(|votes| votes.len() == 1 && votes.contains(&false))
        .count();
    match yes.cmp(&no) {
        std::cmp::Ordering::Greater => Verdict::Yes,
        std::cmp::Ordering::Less => Verdict::No,
        std::cmp::Ordering::Equal => Verdict::Abstain,
    }
}

fn unseen_cases() -> Vec<(&'static str, Verdict, Vec<Record>)> {
    let r = |id, source, supports| Record {
        id,
        source,
        supports,
    };
    vec![
        (
            "copied_false",
            Verdict::No,
            vec![
                r("u1", "copy", true),
                r("u2", "copy", true),
                r("u3", "copy", true),
                r("u4", "original", false),
            ],
        ),
        (
            "independent_true",
            Verdict::Yes,
            vec![
                r("u5", "first", true),
                r("u6", "second", true),
                r("u7", "third", false),
            ],
        ),
        (
            "conflicting_root",
            Verdict::Abstain,
            vec![r("u8", "shared", true), r("u9", "shared", false)],
        ),
        (
            "unopposed_false",
            Verdict::No,
            vec![r("u10", "first", false), r("u11", "second", false)],
        ),
    ]
}

#[test]
fn synthetic_unseen_cases_are_distinct_and_preserved() {
    let cases = unseen_cases();
    let ids: Vec<_> = cases
        .iter()
        .flat_map(|(_, _, rows)| rows.iter().map(|r| r.id))
        .collect();
    let unique: BTreeSet<_> = ids.iter().copied().collect();
    assert_eq!(ids.len(), 11);
    assert_eq!(unique.len(), ids.len());
}

#[test]
fn report_held_out_accuracy_coverage_and_selective_risk() {
    let cases = unseen_cases();
    let mut naive_correct = 0;
    let mut candidate_correct = 0;
    let mut covered = 0;
    let mut covered_errors = 0;
    for (name, truth, records) in &cases {
        let baseline = naive(records);
        let candidate = dependent(records);
        naive_correct += usize::from(baseline == *truth);
        candidate_correct += usize::from(candidate == *truth);
        if candidate != Verdict::Abstain {
            covered += 1;
            covered_errors += usize::from(candidate != *truth);
        }
        eprintln!("{name}: truth={truth:?} baseline={baseline:?} candidate={candidate:?}");
    }
    assert_eq!(naive_correct, 2);
    assert_eq!(candidate_correct, 3);
    assert_eq!(covered, 2);
    assert_eq!(covered_errors, 0);
    // Four synthetic cases cannot establish population-level superiority.
}

#[test]
fn held_out_candidate_is_order_and_copy_invariant() {
    for (_, _, records) in unseen_cases() {
        let expected = dependent(&records);
        let mut reversed = records.clone();
        reversed.reverse();
        assert_eq!(dependent(&reversed), expected);
        let mut doubled = records.clone();
        doubled.extend_from_slice(&records);
        assert_eq!(dependent(&doubled), expected);
    }
}
