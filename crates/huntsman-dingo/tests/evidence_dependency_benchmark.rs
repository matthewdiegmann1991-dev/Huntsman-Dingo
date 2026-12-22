//! Isolated synthetic evidence-dependency benchmark. No production code changes.
//! Ground truth is fixture-defined, NOT independently adjudicated field evidence.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Supported,
    Refuted,
    Undetermined,
}

#[derive(Clone, Debug)]
struct Observation {
    id: &'static str,
    root: &'static str,
    supports: bool,
}

fn baseline(rows: &[Observation]) -> Verdict {
    let yes = rows.iter().filter(|r| r.supports).count();
    if yes * 2 > rows.len() {
        Verdict::Supported
    } else {
        Verdict::Refuted
    }
}

fn dependency_aware(rows: &[Observation]) -> Verdict {
    let mut roots: BTreeMap<&str, BTreeSet<bool>> = BTreeMap::new();
    for row in rows {
        roots.entry(row.root).or_default().insert(row.supports);
    }
    let mut yes = 0;
    let mut no = 0;
    for votes in roots.values() {
        if votes.len() != 1 {
            continue;
        }
        if votes.contains(&true) {
            yes += 1;
        } else {
            no += 1;
        }
    }
    match yes.cmp(&no) {
        std::cmp::Ordering::Greater => Verdict::Supported,
        std::cmp::Ordering::Less => Verdict::Refuted,
        std::cmp::Ordering::Equal => Verdict::Undetermined,
    }
}

fn fixtures() -> Vec<(&'static str, Verdict, Vec<Observation>)> {
    let o = |id, root, supports| Observation { id, root, supports };
    vec![
        (
            "duplicate_false",
            Verdict::Refuted,
            vec![
                o("a", "wire", true),
                o("b", "wire", true),
                o("c", "wire", true),
                o("d", "official", false),
            ],
        ),
        (
            "duplicate_true",
            Verdict::Supported,
            vec![
                o("a", "rumor", false),
                o("b", "primary", true),
                o("c", "primary", true),
                o("d", "primary", true),
            ],
        ),
        (
            "confirmation",
            Verdict::Supported,
            vec![
                o("a", "primary", true),
                o("b", "secondary", true),
                o("c", "rumor", false),
            ],
        ),
        (
            "refutation",
            Verdict::Refuted,
            vec![
                o("a", "primary", false),
                o("b", "secondary", false),
                o("c", "rumor", true),
            ],
        ),
        (
            "conflict",
            Verdict::Undetermined,
            vec![o("a", "primary", true), o("b", "secondary", false)],
        ),
        ("single", Verdict::Supported, vec![o("a", "primary", true)]),
    ]
}

#[test]
fn preserves_all_individual_fixture_records() {
    let cases = fixtures();
    let count: usize = cases.iter().map(|(_, _, rows)| rows.len()).sum();
    assert_eq!(count, 17);
    for (_, _, rows) in &cases {
        let ids: BTreeSet<_> = rows.iter().map(|r| r.id).collect();
        assert_eq!(ids.len(), rows.len(), "evidence IDs must remain distinct");
    }
}

#[test]
fn baseline_and_candidate_are_measured_without_claiming_improvement() {
    let mut baseline_correct = 0;
    let mut candidate_correct = 0;
    let mut abstentions = 0;
    for (name, expected, rows) in fixtures() {
        let b = baseline(&rows);
        let c = dependency_aware(&rows);
        baseline_correct += usize::from(b == expected);
        candidate_correct += usize::from(c == expected);
        abstentions += usize::from(c == Verdict::Undetermined);
        eprintln!("{name}: truth={expected:?} baseline={b:?} candidate={c:?}");
    }
    assert_eq!(baseline_correct, 4);
    assert_eq!(candidate_correct, 4);
    assert_eq!(abstentions, 3);
    // No promotion: the candidate has not demonstrated accuracy improvement.
}

#[test]
fn dependency_duplication_does_not_change_candidate_decision() {
    for (_, _, rows) in fixtures() {
        let mut duplicated = rows.clone();
        duplicated.extend(rows.iter().cloned());
        assert_eq!(dependency_aware(&rows), dependency_aware(&duplicated));
    }
}

#[test]
fn observation_order_does_not_change_decisions() {
    for (_, _, mut rows) in fixtures() {
        let b = baseline(&rows);
        let c = dependency_aware(&rows);
        rows.reverse();
        assert_eq!(baseline(&rows), b);
        assert_eq!(dependency_aware(&rows), c);
    }
}

#[test]
fn contradictory_reports_within_one_root_abstain() {
    let rows = vec![
        Observation {
            id: "a",
            root: "shared",
            supports: true,
        },
        Observation {
            id: "b",
            root: "shared",
            supports: false,
        },
    ];
    assert_eq!(dependency_aware(&rows), Verdict::Undetermined);
}
