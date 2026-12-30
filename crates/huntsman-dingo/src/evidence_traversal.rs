//! Bounded traversal of supplied documentary references.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Debug, PartialEq, Eq)]
pub struct Traversal {
    pub visited: Vec<usize>,
    pub truncated: bool,
}

/// Breadth-first traversal with deterministic neighbour order.
/// Input graph storage is caller-owned; traversal storage is bounded by max_nodes.
pub fn breadth_first(
    graph: &BTreeMap<usize, BTreeSet<usize>>,
    root: usize,
    max_nodes: usize,
    max_depth: usize,
) -> Traversal {
    breadth_first_budgeted(graph, root, max_nodes, max_depth, usize::MAX).traversal
}

/// Traversal with an explicit edge-inspection budget.
#[derive(Debug, PartialEq, Eq)]
pub struct BudgetedTraversal {
    pub traversal: Traversal,
    pub edges_examined: usize,
}

/// Breadth-first traversal that bounds both discovered nodes and inspected edges.
/// Already discovered nodes are retained when the edge budget is exhausted.
pub fn breadth_first_budgeted(
    graph: &BTreeMap<usize, BTreeSet<usize>>,
    root: usize,
    max_nodes: usize,
    max_depth: usize,
    max_edges: usize,
) -> BudgetedTraversal {
    let mut visited = Vec::new();
    let mut edges_examined = 0;
    let mut truncated = max_nodes == 0;
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::new();
    if max_nodes > 0 {
        seen.insert(root);
        queue.push_back((root, 0usize));
    }
    while let Some((node, depth)) = queue.pop_front() {
        visited.push(node);
        if let Some(neighbours) = graph.get(&node) {
            for &next in neighbours {
                if edges_examined == max_edges {
                    truncated = true;
                    break;
                }
                edges_examined += 1;
                if seen.contains(&next) {
                    continue;
                }
                if depth == max_depth || seen.len() == max_nodes {
                    truncated = true;
                    continue;
                }
                seen.insert(next);
                queue.push_back((next, depth + 1));
            }
        }
    }
    BudgetedTraversal {
        traversal: Traversal { visited, truncated },
        edges_examined,
    }
}

/// Depth-first traversal of supplied references with explicit resource budgets.
/// A node is expanded only on its first visit; depth limits apply to that path.
pub fn depth_first_budgeted(
    graph: &BTreeMap<usize, BTreeSet<usize>>,
    root: usize,
    max_nodes: usize,
    max_depth: usize,
    max_edges: usize,
) -> BudgetedTraversal {
    let mut visited = Vec::new();
    let mut seen = BTreeSet::new();
    let mut edges_examined = 0;
    let mut truncated = max_nodes == 0;
    let mut stack = Vec::new();
    if max_nodes > 0 {
        seen.insert(root);
        visited.push(root);
        if let Some(neighbours) = graph.get(&root) {
            stack.push((0usize, neighbours.iter()));
        }
    }
    while let Some((depth, neighbours)) = stack.last_mut() {
        let Some(&next) = neighbours.next() else {
            stack.pop();
            continue;
        };
        if edges_examined == max_edges {
            truncated = true;
            break;
        }
        edges_examined += 1;
        if seen.contains(&next) {
            continue;
        }
        if *depth == max_depth || seen.len() == max_nodes {
            truncated = true;
            continue;
        }
        let next_depth = *depth + 1;
        seen.insert(next);
        visited.push(next);
        if let Some(children) = graph.get(&next) {
            stack.push((next_depth, children.iter()));
        }
    }
    BudgetedTraversal {
        traversal: Traversal { visited, truncated },
        edges_examined,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_first_order_and_limits() {
        let graph = BTreeMap::from([(1, BTreeSet::from([2, 3])), (2, BTreeSet::from([1, 4]))]);
        let full = depth_first_budgeted(&graph, 1, 4, 2, 4);
        assert_eq!(full.traversal.visited, vec![1, 2, 4, 3]);
        assert_eq!(full.edges_examined, 4);
        assert!(!full.traversal.truncated);
        let partial = depth_first_budgeted(&graph, 1, 4, 2, 2);
        assert_eq!(partial.traversal.visited, vec![1, 2]);
        assert!(partial.traversal.truncated);
        assert_eq!(partial.edges_examined, 2);
        assert!(
            depth_first_budgeted(&graph, 1, 0, 2, 4)
                .traversal
                .visited
                .is_empty()
        );
    }

    #[test]
    fn edge_budget_counts_duplicate_and_cycle_edges() {
        let graph = BTreeMap::from([(1, BTreeSet::from([1, 2, 3])), (2, BTreeSet::from([1]))]);
        let limited = breadth_first_budgeted(&graph, 1, 10, 10, 2);
        assert_eq!(limited.edges_examined, 2);
        assert_eq!(limited.traversal.visited, vec![1, 2]);
        assert!(limited.traversal.truncated);
        let full = breadth_first_budgeted(&graph, 1, 10, 10, 4);
        assert_eq!(full.edges_examined, 4);
        assert!(!full.traversal.truncated);
        assert_eq!(full.traversal.visited, vec![1, 2, 3]);
        let empty = breadth_first_budgeted(&graph, 1, 10, 10, 0);
        assert_eq!(empty.edges_examined, 0);
        assert!(empty.traversal.truncated);
    }

    #[test]
    fn cycles_and_shared_references_are_visited_once() {
        let graph = BTreeMap::from([
            (1, BTreeSet::from([3, 2])),
            (2, BTreeSet::from([1, 4])),
            (3, BTreeSet::from([4])),
        ]);
        assert_eq!(
            breadth_first(&graph, 1, 4, 2),
            Traversal {
                visited: vec![1, 2, 3, 4],
                truncated: false,
            }
        );
        assert_eq!(
            breadth_first(&graph, 1, 2, 2),
            Traversal {
                visited: vec![1, 2],
                truncated: true,
            }
        );
        assert!(breadth_first(&graph, 1, 4, 0).truncated);
        assert!(breadth_first(&graph, 1, 0, 2).visited.is_empty());
    }
}
