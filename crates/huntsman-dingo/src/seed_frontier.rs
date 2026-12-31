//! Deterministic, resource-bounded frontier for authorised recursive evidence discovery.
//! This planner never performs network requests or grants authorisation.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Candidate {
    pub key: String,
    pub parent: Option<String>,
    pub source: String,
    pub authorised: bool,
    pub depth: usize,
    pub expected_gain: u32,
    pub verification: u32,
    pub cost: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub max_candidates: usize,
    pub max_depth: usize,
    pub max_total_cost: u64,
    pub max_selected: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FrontierError {
    DuplicateKey(String),
    UnknownParent(String),
    InvalidCandidate(String),
    TooManyCandidates,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Selection {
    pub selected: Vec<String>,
    /// Priority-preserving execution order; selected is sorted for set comparison.
    pub execution_order: Vec<String>,
    pub blocked: Vec<String>,
    pub deferred: Vec<String>,
    pub spent: u64,
}

/// Compile a frontier from caller-supplied evidence and explicit authorisation.
/// Parents must already be selected in this pass or be root seeds. Cycles are
/// rejected by requiring each child's depth to exceed its parent's depth.
/// Prioritises expected independently verifiable gain per unit cost, with
/// deterministic lexical tie-breaking and one-per-source diversification.
pub fn select(candidates: &[Candidate], limits: Limits) -> Result<Selection, FrontierError> {
    if candidates.len() > limits.max_candidates {
        return Err(FrontierError::TooManyCandidates);
    }
    let mut nodes = BTreeMap::new();
    for c in candidates {
        if c.key.trim().is_empty() || c.source.trim().is_empty() || c.cost == 0 {
            return Err(FrontierError::InvalidCandidate(c.key.clone()));
        }
        if nodes.insert(c.key.as_str(), c).is_some() {
            return Err(FrontierError::DuplicateKey(c.key.clone()));
        }
    }
    for c in candidates {
        if let Some(parent) = &c.parent {
            let p = nodes
                .get(parent.as_str())
                .ok_or_else(|| FrontierError::UnknownParent(parent.clone()))?;
            if p.depth >= c.depth {
                return Err(FrontierError::InvalidCandidate(c.key.clone()));
            }
        } else if c.depth != 0 {
            return Err(FrontierError::InvalidCandidate(c.key.clone()));
        }
    }
    let mut selected = BTreeSet::new();
    let mut execution_order = Vec::new();
    let mut blocked = BTreeSet::new();
    let mut spent = 0u64;
    let mut used_sources = BTreeSet::new();
    loop {
        if selected.len() >= limits.max_selected {
            break;
        }
        let mut ready: Vec<&Candidate> = nodes
            .values()
            .copied()
            .filter(|c| {
                !selected.contains(&c.key)
                    && !blocked.contains(&c.key)
                    && c.authorised
                    && c.expected_gain > 0
                    && c.verification > 0
                    && c.depth <= limits.max_depth
                    && c.parent.as_ref().is_none_or(|p| selected.contains(p))
                    && spent
                        .checked_add(u64::from(c.cost))
                        .is_some_and(|v| v <= limits.max_total_cost)
            })
            .collect();
        if ready.is_empty() {
            break;
        }
        ready.sort_by(|a, b| {
            let a_new = !used_sources.contains(&a.source);
            let b_new = !used_sources.contains(&b.source);
            let left = u128::from(a.expected_gain)
                * u128::from(a.verification)
                * u128::from(b.cost);
            let right = u128::from(b.expected_gain)
                * u128::from(b.verification)
                * u128::from(a.cost);
            right
                .cmp(&left)
                .then_with(|| b_new.cmp(&a_new))
                .then_with(|| a.key.cmp(&b.key))
        });
        let next = ready[0];
        spent += u64::from(next.cost);
        used_sources.insert(next.source.clone());
        selected.insert(next.key.clone());
        execution_order.push(next.key.clone());
    }
    // Exhausted budgets defer work; only explicit denial or depth constraints block.
    for c in candidates {
        if !c.authorised || c.depth > limits.max_depth {
            blocked.insert(c.key.clone());
        }
    }
    loop {
        let before = blocked.len();
        for c in candidates {
            if c.parent.as_ref().is_some_and(|p| blocked.contains(p)) {
                blocked.insert(c.key.clone());
            }
        }
        if blocked.len() == before {
            break;
        }
    }
    let deferred = nodes
        .keys()
        .filter(|k| !selected.contains::<str>(**k) && !blocked.contains::<str>(**k))
        .map(|k| (*k).to_owned())
        .collect();
    Ok(Selection {
        selected: selected.into_iter().collect(),
        execution_order,
        blocked: blocked.into_iter().collect(),
        deferred,
        spent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn c(
        key: &str,
        parent: Option<&str>,
        depth: usize,
        source: &str,
        authorised: bool,
    ) -> Candidate {
        Candidate {
            key: key.into(),
            parent: parent.map(str::to_owned),
            source: source.into(),
            authorised,
            depth,
            expected_gain: 10,
            verification: 10,
            cost: 1,
        }
    }
    fn limits() -> Limits {
        Limits {
            max_candidates: 20,
            max_depth: 3,
            max_total_cost: 4,
            max_selected: 4,
        }
    }

    #[test]
    fn recursive_expansion_and_transitive_denial() {
        let input = [
            c("root", None, 0, "a", true),
            c("child", Some("root"), 1, "b", true),
            c("denied", Some("root"), 1, "c", false),
            c("descendant", Some("denied"), 2, "d", true),
        ];
        let result = select(&input, limits()).expect("valid");
        assert_eq!(result.selected, vec!["child", "root"]);
        assert_eq!(result.execution_order, vec!["root", "child"]);
        assert_eq!(result.blocked, vec!["denied", "descendant"]);
        assert_eq!(result.spent, 2);
    }
    #[test]
    fn rejects_cycles_duplicates_and_missing_parents() {
        assert!(matches!(
            select(
                &[
                    c("a", Some("b"), 1, "x", true),
                    c("b", Some("a"), 2, "x", true)
                ],
                limits()
            ),
            Err(FrontierError::InvalidCandidate(_))
        ));
        assert!(matches!(
            select(
                &[c("a", None, 0, "x", true), c("a", None, 0, "y", true)],
                limits()
            ),
            Err(FrontierError::DuplicateKey(_))
        ));
        assert!(matches!(
            select(&[c("a", Some("missing"), 1, "x", true)], limits()),
            Err(FrontierError::UnknownParent(_))
        ));
    }
    #[test]
    fn cost_budget_and_deterministic_diversification() {
        let input = [
            c("a", None, 0, "same", true),
            c("b", None, 0, "same", true),
            c("c", None, 0, "other", true),
        ];
        let mut l = limits();
        l.max_selected = 2;
        let result = select(&input, l).expect("valid");
        assert_eq!(result.selected, vec!["a", "c"]);
        assert_eq!(result.execution_order, vec!["a", "c"]);
        assert_eq!(result.deferred, vec!["b"]);
        l.max_total_cost = 0;
        assert!(select(&input, l).expect("valid").selected.is_empty());
    }
    #[test]
    fn budget_deferred_ancestor_does_not_block_authorised_descendant() {
        let input = [
            c("root", None, 0, "a", true),
            c("child", Some("root"), 1, "b", true),
        ];
        let mut l = limits();
        l.max_total_cost = 0;
        let result = select(&input, l).expect("valid");
        assert!(result.selected.is_empty());
        assert!(result.execution_order.is_empty());
        assert!(result.blocked.is_empty());
        assert_eq!(result.deferred, vec!["child", "root"]);
    }

    #[test]
    fn priority_order_is_preserved_independently_of_lexical_output() {
        let mut high = c("z", None, 0, "one", true);
        high.expected_gain = 20;
        let low = c("a", None, 0, "one", true);
        let result = select(&[low, high], limits()).expect("valid");
        assert_eq!(result.selected, vec!["a", "z"]);
        assert_eq!(result.execution_order, vec!["z", "a"]);
    }

    #[test]
    fn zero_expected_verified_gain_is_deferred_without_consuming_budget() {
        let mut no_gain = c("no-gain", None, 0, "a", true);
        no_gain.expected_gain = 0;
        let mut unverified = c("unverified", None, 0, "b", true);
        unverified.verification = 0;
        let valuable = c("valuable", None, 0, "c", true);
        let result = select(&[no_gain, unverified, valuable], limits()).expect("valid");
        assert_eq!(result.execution_order, vec!["valuable"]);
        assert_eq!(result.deferred, vec!["no-gain", "unverified"]);
        assert_eq!(result.spent, 1);
    }

    #[test]
    fn selection_is_invariant_under_candidate_input_permutation() {
        let input = [
            c("root", None, 0, "one", true),
            c("child", Some("root"), 1, "two", true),
            c("other", None, 0, "three", true),
        ];
        let forward = select(&input, limits()).expect("valid");
        let reverse = select(
            &[input[2].clone(), input[1].clone(), input[0].clone()],
            limits(),
        )
        .expect("valid");
        assert_eq!(forward, reverse);
        assert!(
            forward.execution_order.iter().position(|key| key == "root")
                < forward
                    .execution_order
                    .iter()
                    .position(|key| key == "child")
        );
    }

    #[test]
    fn verified_information_gain_outranks_source_novelty() {
        let mut high = c("high", None, 0, "same", true);
        high.expected_gain = 100;
        let mut low = c("low", None, 0, "other", true);
        low.expected_gain = 1;
        let mut mid = c("mid", None, 0, "same", true);
        mid.expected_gain = 90;
        let mut l = limits();
        l.max_selected = 2;
        let result = select(&[high, low, mid], l).expect("valid");
        assert_eq!(result.execution_order, vec!["high", "mid"]);
        assert_eq!(result.deferred, vec!["low"]);
    }

    #[test]
    fn depth_and_capacity_are_enforced() {
        let input = [
            c("root", None, 0, "a", true),
            c("child", Some("root"), 1, "b", true),
        ];
        let mut l = limits();
        l.max_depth = 0;
        let result = select(&input, l).expect("valid");
        assert_eq!(result.selected, vec!["root"]);
        assert_eq!(result.blocked, vec!["child"]);
        l.max_candidates = 1;
        assert_eq!(select(&input, l), Err(FrontierError::TooManyCandidates));
    }
}
