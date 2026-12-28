#![forbid(unsafe_code)]

use crate::core::domain::{ClaimState, TypedId};
use std::collections::{HashMap, HashSet, VecDeque};

pub const DEFAULT_MAX_DEPTH: usize = 2;
pub const DEFAULT_MAX_NODES: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceEdge {
    pub from: TypedId,
    pub to: TypedId,
    pub relation: String,
    pub source_hosts: HashSet<String>,
    /// Caller-reported primary label, not verified authenticity.
    pub has_primary: bool,
    pub contested: bool,
}

impl EvidenceEdge {
    pub fn claim_state(&self) -> ClaimState {
        ClaimState::from_distinct_sources(self.source_hosts.len(), self.has_primary, self.contested)
    }
}

#[derive(Debug, Default)]
pub struct EntityGraph {
    edges: HashMap<(String, String, String), EvidenceEdge>,
    adjacency: HashMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpansionResult {
    pub visited: Vec<String>,
    pub truncated: bool,
}

// Source labels are hosts, not URLs. A terminal DNS root dot and ASCII case
// do not identify a second source. Invalid labels cannot establish primacy.
fn source_identity(raw: &str) -> Option<String> {
    let host = raw.trim();
    let host = host.strip_suffix('.').unwrap_or(host);
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return Some(ip.to_canonical().to_string());
    }
    if host.len() > 253 || host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    for label in host.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return None;
        }
    }
    Some(host.to_ascii_lowercase())
}

impl EntityGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_observation(
        &mut self,
        from: TypedId,
        to: TypedId,
        relation: &str,
        source_host: &str,
        is_primary: bool,
        conflicts_existing: bool,
    ) {
        let rel = relation.trim().to_ascii_lowercase();
        let from_key = from.to_string();
        let to_key = to.to_string();
        let key = (from_key.clone(), to_key.clone(), rel.clone());

        let entry = self.edges.entry(key).or_insert_with(|| EvidenceEdge {
            from,
            to,
            relation: rel,
            source_hosts: HashSet::new(),
            has_primary: false,
            contested: false,
        });
        if let Some(host) = source_identity(source_host) {
            entry.source_hosts.insert(host);
            // An unattributed observation cannot establish primary evidence.
            entry.has_primary |= is_primary;
        }
        entry.contested |= conflicts_existing;

        let nbrs = self.adjacency.entry(from_key).or_default();
        if !nbrs.iter().any(|n| n == &to_key) {
            nbrs.push(to_key);
        }
    }

    pub fn edge_state(&self, from: &TypedId, to: &TypedId, relation: &str) -> Option<ClaimState> {
        let key = (
            from.to_string(),
            to.to_string(),
            relation.trim().to_ascii_lowercase(),
        );
        self.edges.get(&key).map(EvidenceEdge::claim_state)
    }

    pub fn expand_bfs(
        &self,
        seed: &TypedId,
        max_depth: usize,
        max_nodes: usize,
    ) -> ExpansionResult {
        if max_nodes == 0 {
            return ExpansionResult {
                visited: Vec::new(),
                truncated: true,
            };
        }
        let start = seed.to_string();
        let mut seen = HashSet::new();
        let mut queue = VecDeque::new();
        let mut visited = Vec::new();
        let mut truncated = false;

        seen.insert(start.clone());
        queue.push_back((start, 0_usize));

        while let Some((node, depth)) = queue.pop_front() {
            if visited.len() >= max_nodes {
                truncated = true;
                break;
            }
            visited.push(node.clone());
            if depth >= max_depth {
                continue;
            }
            if let Some(neighbors) = self.adjacency.get(&node) {
                for next in neighbors {
                    if seen.contains(next) {
                        continue;
                    }
                    if seen.len() == max_nodes {
                        truncated = true;
                        break;
                    }
                    seen.insert(next.clone());
                    queue.push_back((next.clone(), depth + 1));
                }
            }
        }

        ExpansionResult { visited, truncated }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_labels_and_primary_assertions_do_not_verify_independence() -> Result<(), &'static str> {
        let a = TypedId::new("fixture", "a")?;
        let b = TypedId::new("fixture", "b")?;
        let mut graph = EntityGraph::new();
        // Same underlying notice could be republished by both hosts. No
        // evidence of source independence or primary authenticity was supplied.
        graph.add_observation(
            a.clone(),
            b.clone(),
            "link",
            "mirror-one.invalid",
            false,
            false,
        );
        graph.add_observation(
            a.clone(),
            b.clone(),
            "link",
            "mirror-two.invalid",
            true,
            false,
        );
        assert_eq!(graph.edge_state(&a, &b, "link"), Some(ClaimState::Inferred));
        graph.add_observation(
            a.clone(),
            b.clone(),
            "link",
            "mirror-three.invalid",
            false,
            true,
        );
        assert_eq!(
            graph.edge_state(&a, &b, "link"),
            Some(ClaimState::Unresolved)
        );
        Ok(())
    }

    #[test]
    fn aliases_and_malformed_sources_cannot_promote_claims() -> Result<(), &'static str> {
        let a = TypedId::new("fixture", "a")?;
        let b = TypedId::new("fixture", "b")?;
        for aliases in [
            ["EXAMPLE.org.", "example.org"],
            ["::ffff:192.0.2.1", "192.0.2.1"],
            ["2001:db8::1", "2001:0db8:0:0:0:0:0:1"],
        ] {
            let mut g = EntityGraph::new();
            for host in aliases {
                g.add_observation(a.clone(), b.clone(), "link", host, false, false);
            }
            for host in [".", "example..org", "user@host", "https://example.org"] {
                g.add_observation(a.clone(), b.clone(), "link", host, true, false);
            }
            assert_eq!(g.edge_state(&a, &b, "link"), Some(ClaimState::Inferred));
            g.add_observation(a.clone(), b.clone(), "link", "other.org", false, false);
            assert_eq!(g.edge_state(&a, &b, "link"), Some(ClaimState::Inferred));
            g.add_observation(a.clone(), b.clone(), "link", "", false, true);
            assert_eq!(g.edge_state(&a, &b, "link"), Some(ClaimState::Unresolved));
        }
        Ok(())
    }

    #[test]
    fn distinct_source_hosts_remain_unverified_observations() {
        let Ok(a) = TypedId::new("domain", "example.org") else {
            return;
        };
        let Ok(b) = TypedId::new("ip", "1.1.1.1") else {
            return;
        };
        let mut g = EntityGraph::new();
        g.add_observation(a.clone(), b.clone(), "resolves_to", "dns.one", false, false);
        assert_eq!(
            g.edge_state(&a, &b, "resolves_to"),
            Some(ClaimState::Inferred)
        );
        g.add_observation(a.clone(), b.clone(), "resolves_to", "dns.one", false, false);
        assert_eq!(
            g.edge_state(&a, &b, "resolves_to"),
            Some(ClaimState::Inferred)
        );
        g.add_observation(a.clone(), b.clone(), "resolves_to", "dns.two", false, false);
        assert_eq!(
            g.edge_state(&a, &b, "resolves_to"),
            Some(ClaimState::Inferred)
        );
    }

    #[test]
    fn blank_and_reported_primary_sources_do_not_verify_claims() -> Result<(), &'static str> {
        let a = TypedId::new("fixture", "a")?;
        let b = TypedId::new("fixture", "b")?;
        for reverse in [false, true] {
            let mut g = EntityGraph::new();
            let observations = if reverse {
                [("secondary.invalid", false), ("  ", true)]
            } else {
                [("  ", true), ("secondary.invalid", false)]
            };
            for (host, primary) in observations {
                g.add_observation(a.clone(), b.clone(), "link", host, primary, false);
            }
            assert_eq!(g.edge_state(&a, &b, "link"), Some(ClaimState::Inferred));
            g.add_observation(a.clone(), b.clone(), "link", "primary.invalid", true, false);
            assert_eq!(g.edge_state(&a, &b, "link"), Some(ClaimState::Inferred));
            g.add_observation(a.clone(), b.clone(), "link", "", false, true);
            assert_eq!(g.edge_state(&a, &b, "link"), Some(ClaimState::Unresolved));
        }
        Ok(())
    }

    #[test]
    fn conflict_marks_edge_unresolved() {
        let Ok(a) = TypedId::new("entity", "org1") else {
            return;
        };
        let Ok(b) = TypedId::new("entity", "org2") else {
            return;
        };
        let mut g = EntityGraph::new();
        g.add_observation(a.clone(), b.clone(), "owns", "abr.gov.au", true, false);
        assert_eq!(g.edge_state(&a, &b, "owns"), Some(ClaimState::Inferred));
        g.add_observation(a.clone(), b.clone(), "owns", "asic.gov.au", false, true);
        assert_eq!(g.edge_state(&a, &b, "owns"), Some(ClaimState::Unresolved));
    }

    #[test]
    fn bfs_respects_max_depth_and_node_cap() {
        let Ok(n0) = TypedId::new("n", "0") else {
            return;
        };
        let Ok(n1) = TypedId::new("n", "1") else {
            return;
        };
        let Ok(n2) = TypedId::new("n", "2") else {
            return;
        };
        let Ok(n3) = TypedId::new("n", "3") else {
            return;
        };
        let mut g = EntityGraph::new();
        g.add_observation(n0.clone(), n1.clone(), "link", "s1", false, false);
        g.add_observation(n1.clone(), n2.clone(), "link", "s1", false, false);
        g.add_observation(n2, n3, "link", "s1", false, false);

        let depth_res = g.expand_bfs(&n0, DEFAULT_MAX_DEPTH, DEFAULT_MAX_NODES);
        assert_eq!(depth_res.visited.len(), 3);
        assert!(!depth_res.truncated);

        let cap_res = g.expand_bfs(&n0, 3, 2);
        assert_eq!(cap_res.visited.len(), 2);
        assert!(cap_res.truncated);
    }

    #[test]
    fn zero_node_cap_truncates_immediately() {
        let Ok(n0) = TypedId::new("n", "0") else {
            return;
        };
        let g = EntityGraph::new();
        let res = g.expand_bfs(&n0, 2, 0);
        assert!(res.visited.is_empty());
        assert!(res.truncated);
    }
}
