//! Deterministic, bounded scheduling of explicitly authorised investigative tasks.
//! This module does not perform network access or infer permission from a seed.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Task {
    pub id: String,
    pub dependencies: Vec<String>,
    pub authorised: bool,
    pub cost_units: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PlanError {
    DuplicateId(String),
    UnknownDependency(String),
    Cycle,
    TooManyTasks,
    InvalidCost(String),
    BudgetExceeded,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plan {
    pub batches: Vec<Vec<String>>,
    pub blocked: Vec<String>,
    pub total_cost: u64,
}

/// Compile an offline task DAG. Tasks without authorisation never execute;
/// their transitive dependants remain blocked, even when individually authorised.
pub fn compile(tasks: &[Task], max_tasks: usize, budget: u64) -> Result<Plan, PlanError> {
    if tasks.len() > max_tasks {
        return Err(PlanError::TooManyTasks);
    }
    let mut nodes = BTreeMap::new();
    for task in tasks {
        if task.cost_units == 0 {
            return Err(PlanError::InvalidCost(task.id.clone()));
        }
        if nodes.insert(task.id.as_str(), task).is_some() {
            return Err(PlanError::DuplicateId(task.id.clone()));
        }
    }
    for task in tasks {
        for dep in &task.dependencies {
            if !nodes.contains_key(dep.as_str()) {
                return Err(PlanError::UnknownDependency(dep.clone()));
            }
        }
    }
    let mut done = BTreeSet::new();
    let mut blocked = BTreeSet::new();
    let mut batches = Vec::new();
    let mut total_cost = 0u64;
    while done.len() + blocked.len() < nodes.len() {
        let mut ready = Vec::new();
        let mut newly_blocked = Vec::new();
        for (id, task) in &nodes {
            if done.contains(*id) || blocked.contains(*id) {
                continue;
            }
            if !task.authorised
                || task
                    .dependencies
                    .iter()
                    .any(|d| blocked.contains(d.as_str()))
            {
                newly_blocked.push((*id).to_owned());
            } else if task.dependencies.iter().all(|d| done.contains(d.as_str())) {
                ready.push((*id).to_owned());
            }
        }
        if !newly_blocked.is_empty() {
            blocked.extend(newly_blocked);
            continue;
        }
        if ready.is_empty() {
            return Err(PlanError::Cycle);
        }
        // Validate the entire batch before committing any of its tasks.
        let batch_cost = ready.iter().try_fold(0u64, |sum, id| {
            sum.checked_add(u64::from(nodes[id.as_str()].cost_units))
                .ok_or(PlanError::BudgetExceeded)
        })?;
        total_cost = total_cost
            .checked_add(batch_cost)
            .filter(|cost| *cost <= budget)
            .ok_or(PlanError::BudgetExceeded)?;
        done.extend(ready.iter().cloned());
        batches.push(ready);
    }
    Ok(Plan {
        batches,
        blocked: blocked.into_iter().collect(),
        total_cost,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, dependencies: &[&str], authorised: bool) -> Task {
        Task {
            id: id.to_owned(),
            dependencies: dependencies.iter().map(|d| (*d).to_owned()).collect(),
            authorised,
            cost_units: 1,
        }
    }

    #[test]
    fn deterministic_dependency_batches() {
        let tasks = [
            task("z", &["a"], true),
            task("a", &[], true),
            task("b", &[], true),
        ];
        let plan = compile(&tasks, 3, 3).expect("valid DAG");
        assert_eq!(
            plan.batches,
            vec![vec!["a".to_owned(), "b".to_owned()], vec!["z".to_owned()]]
        );
        assert_eq!(plan.total_cost, 3);
    }

    #[test]
    fn denies_transitive_unauthorised_work() {
        let tasks = [task("a", &[], false), task("b", &["a"], true)];
        let plan = compile(&tasks, 2, 0).expect("blocked tasks cost nothing");
        assert!(plan.batches.is_empty());
        assert_eq!(plan.blocked, vec!["a", "b"]);
    }

    #[test]
    fn rejects_cycles_and_missing_dependencies() {
        assert_eq!(
            compile(&[task("a", &["a"], true)], 1, 1),
            Err(PlanError::Cycle)
        );
        assert_eq!(
            compile(&[task("a", &["missing"], true)], 1, 1),
            Err(PlanError::UnknownDependency("missing".to_owned()))
        );
    }

    #[test]
    fn enforces_budget_and_limits() {
        let tasks = [task("a", &[], true), task("b", &[], true)];
        assert_eq!(compile(&tasks, 1, 2), Err(PlanError::TooManyTasks));
        assert_eq!(compile(&tasks, 2, 1), Err(PlanError::BudgetExceeded));
    }

    #[test]
    fn budget_exactly_at_limit_and_empty_plan() {
        let tasks = [task("b", &["a"], true), task("a", &[], true)];
        let plan = compile(&tasks, 2, 2).expect("exact budget");
        assert_eq!(plan.total_cost, 2);
        assert_eq!(plan.batches.len(), 2);
        assert_eq!(
            compile(&[], 0, 0),
            Ok(Plan {
                batches: vec![],
                blocked: vec![],
                total_cost: 0,
            })
        );
    }

    #[test]
    fn blocked_chain_does_not_consume_budget() {
        let tasks = [
            task("c", &["b"], true),
            task("b", &["a"], true),
            task("a", &[], false),
            task("independent", &[], true),
        ];
        let plan = compile(&tasks, 4, 1).expect("only independent task runs");
        assert_eq!(plan.blocked, vec!["a", "b", "c"]);
        assert_eq!(plan.batches, vec![vec!["independent".to_owned()]]);
        assert_eq!(plan.total_cost, 1);
    }

    #[test]
    fn rejects_duplicates_and_zero_cost() {
        assert_eq!(
            compile(&[task("a", &[], true), task("a", &[], true)], 2, 2),
            Err(PlanError::DuplicateId("a".to_owned()))
        );
        let mut t = task("a", &[], true);
        t.cost_units = 0;
        assert_eq!(
            compile(&[t], 1, 1),
            Err(PlanError::InvalidCost("a".to_owned()))
        );
    }
}
