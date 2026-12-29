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
    if max_nodes == 0 {
        return Traversal {
            visited: Vec::new(),
            truncated: true,
        };
    }
    let mut seen = BTreeSet::from([root]);
    let mut queue = VecDeque::from([(root, 0usize)]);
    let mut visited = Vec::new();
    let mut truncated = false;
    while let Some((node, depth)) = queue.pop_front() {
        visited.push(node);
        if let Some(neighbours) = graph.get(&node) {
            for &next in neighbours {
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
    Traversal { visited, truncated }
}

#[cfg(test)]
mod tests {
    use super::*;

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
