//! Typed, bounded offline correlations between independently acquired observations.
//! Correlation never establishes common ownership, control, or payment.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Subject {
    Url(String),
    Host(String),
    Ip(String),
    MailExchanger(String),
    CertificateSha256(String),
    OpenPgpFingerprint(String),
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Relation {
    AdvertisesUrl,
    ResolvesTo,
    RoutesMailTo,
    PresentsCertificate,
    AdvertisesFingerprint,
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct EvidenceRef {
    /// Source-content SHA-256, lowercase hex.
    pub source_sha256: String,
    /// Acquisition time, RFC3339 UTC, provided by the acquiring system.
    pub observed_at: String,
    /// Distinguishes independently acquired evidence streams.
    pub source_kind: String,
    /// Distinguishes observations within the same acquired document.
    /// None is appropriate for source-level DNS/TLS records without per-record receipts.
    pub observation_sha256: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Edge {
    pub from: Subject,
    pub relation: Relation,
    pub to: Subject,
    pub evidence: EvidenceRef,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    InvalidEvidence,
    InvalidSubject,
    InvalidRelation,
    CapacityExceeded,
}
#[derive(Debug, Clone)]
pub struct Graph {
    edges: BTreeSet<Edge>,
    max_edges: usize,
}
fn valid_hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|c| c.is_ascii_hexdigit())
}
fn valid_subject(subject: &Subject) -> bool {
    match subject {
        Subject::Url(v) => v.starts_with("https://") || v.starts_with("http://"),
        Subject::Host(v) | Subject::MailExchanger(v) => {
            !v.is_empty()
                && v.len() <= 253
                && !v.contains(char::is_whitespace)
                && !v.contains('/')
                && !v.contains('@')
        }
        Subject::Ip(v) => v.parse::<std::net::IpAddr>().is_ok(),
        Subject::CertificateSha256(v) => valid_hex(v, 64),
        Subject::OpenPgpFingerprint(v) => valid_hex(v, 40) || valid_hex(v, 64),
    }
}
fn valid_relation(edge: &Edge) -> bool {
    matches!(
        (&edge.from, &edge.relation, &edge.to),
        (Subject::Host(_), Relation::AdvertisesUrl, Subject::Url(_))
            | (Subject::Host(_), Relation::ResolvesTo, Subject::Ip(_))
            | (
                Subject::Host(_),
                Relation::RoutesMailTo,
                Subject::MailExchanger(_)
            )
            | (
                Subject::Host(_),
                Relation::PresentsCertificate,
                Subject::CertificateSha256(_)
            )
            | (
                Subject::Host(_),
                Relation::AdvertisesFingerprint,
                Subject::OpenPgpFingerprint(_)
            )
    )
}
fn validate(edge: &Edge) -> Result<(), Error> {
    if !valid_hex(&edge.evidence.source_sha256, 64)
        || edge
            .evidence
            .observation_sha256
            .as_ref()
            .is_some_and(|v| !valid_hex(v, 64))
        || edge.evidence.observed_at.is_empty()
        || edge.evidence.observed_at.len() > 64
        || edge.evidence.source_kind.is_empty()
        || edge.evidence.source_kind.len() > 64
    {
        return Err(Error::InvalidEvidence);
    }
    if !valid_subject(&edge.from) || !valid_subject(&edge.to) {
        return Err(Error::InvalidSubject);
    }
    if !valid_relation(edge) {
        return Err(Error::InvalidRelation);
    }
    Ok(())
}
impl Graph {
    /// Validates a batch before modifying the graph. Memory scales with the
    /// number of distinct *new* edges, rather than cloning all existing edges.
    pub fn insert_batch_atomic<I>(&mut self, edges: I) -> Result<usize, Error>
    where
        I: IntoIterator<Item = Edge>,
    {
        let mut pending = BTreeSet::new();
        for edge in edges {
            validate(&edge)?;
            if !self.edges.contains(&edge) {
                pending.insert(edge);
                if pending.len() > self.max_edges.saturating_sub(self.edges.len()) {
                    return Err(Error::CapacityExceeded);
                }
            }
        }
        let added = pending.len();
        self.edges.extend(pending);
        Ok(added)
    }
    pub fn new(max_edges: usize) -> Self {
        Self {
            edges: BTreeSet::new(),
            max_edges,
        }
    }
    pub fn insert(&mut self, edge: Edge) -> Result<bool, Error> {
        validate(&edge)?;
        if !self.edges.contains(&edge) && self.edges.len() >= self.max_edges {
            return Err(Error::CapacityExceeded);
        }
        Ok(self.edges.insert(edge))
    }
    pub fn len(&self) -> usize {
        self.edges.len()
    }
    pub fn is_empty(&self) -> bool {
        self.edges.is_empty()
    }
    pub fn edges(&self) -> impl Iterator<Item = &Edge> {
        self.edges.iter()
    }
    /// Returns every observed edge for a subject without asserting transitive ownership.
    pub fn adjacent<'a>(&'a self, subject: &'a Subject) -> impl Iterator<Item = &'a Edge> {
        self.edges
            .iter()
            .filter(move |edge| &edge.from == subject || &edge.to == subject)
    }
    /// Groups evidence receipts by a typed, exact correlation endpoint.
    pub fn evidence_by_subject(&self) -> BTreeMap<Subject, BTreeSet<EvidenceRef>> {
        let mut result: BTreeMap<Subject, BTreeSet<EvidenceRef>> = BTreeMap::new();
        for edge in &self.edges {
            result
                .entry(edge.from.clone())
                .or_default()
                .insert(edge.evidence.clone());
            result
                .entry(edge.to.clone())
                .or_default()
                .insert(edge.evidence.clone());
        }
        result
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn evidence() -> EvidenceRef {
        EvidenceRef {
            source_sha256: "a".repeat(64),
            observed_at: "2026-12-28T10:44:29Z".into(),
            source_kind: "dns".into(),
            observation_sha256: None,
        }
    }
    fn edge() -> Edge {
        Edge {
            from: Subject::Host("example.org".into()),
            relation: Relation::ResolvesTo,
            to: Subject::Ip("192.0.2.10".into()),
            evidence: evidence(),
        }
    }
    #[test]
    fn exact_duplicates_are_idempotent() {
        let mut g = Graph::new(1);
        assert_eq!(g.insert(edge()), Ok(true));
        assert_eq!(g.insert(edge()), Ok(false));
        assert_eq!(g.len(), 1);
    }
    #[test]
    fn independent_observations_are_retained() {
        let mut g = Graph::new(2);
        assert_eq!(g.insert(edge()), Ok(true));
        let mut second = edge();
        second.evidence.observed_at = "2026-12-29T10:44:29Z".into();
        assert_eq!(g.insert(second), Ok(true));
        assert_eq!(g.adjacent(&Subject::Host("example.org".into())).count(), 2);
    }
    #[test]
    fn reject_invalid_relation() {
        let mut g = Graph::new(2);
        let mut wrong = edge();
        wrong.relation = Relation::PresentsCertificate;
        assert_eq!(g.insert(wrong), Err(Error::InvalidRelation));
    }
    #[test]
    fn capacity_rejects_new_edges() {
        let mut g = Graph::new(0);
        assert_eq!(g.insert(edge()), Err(Error::CapacityExceeded));
    }
    #[test]
    fn atomic_batch_preserves_prior_edges_on_invalid_input() {
        let mut graph = Graph::new(3);
        assert_eq!(graph.insert(edge()), Ok(true));
        let mut valid = edge();
        valid.to = Subject::Ip("192.0.2.11".into());
        let mut invalid = edge();
        invalid.to = Subject::Ip("invalid-ip".into());
        assert_eq!(
            graph.insert_batch_atomic([valid, invalid]),
            Err(Error::InvalidSubject)
        );
        assert_eq!(graph.len(), 1);
    }
    #[test]
    fn atomic_batch_deduplicates_and_checks_capacity() {
        let mut graph = Graph::new(2);
        assert_eq!(graph.insert_batch_atomic([edge(), edge()]), Ok(1));
        let mut another = edge();
        another.to = Subject::Ip("192.0.2.12".into());
        assert_eq!(graph.insert_batch_atomic([another.clone()]), Ok(1));
        let mut third = another;
        third.to = Subject::Ip("192.0.2.13".into());
        assert_eq!(
            graph.insert_batch_atomic([third]),
            Err(Error::CapacityExceeded)
        );
        assert_eq!(graph.len(), 2);
    }
    #[test]
    fn distinct_receipts_are_not_collapsed() {
        let mut graph = Graph::new(2);
        let mut first = edge();
        first.evidence.observation_sha256 = Some("b".repeat(64));
        let mut second = first.clone();
        second.evidence.observation_sha256 = Some("c".repeat(64));
        assert_eq!(graph.insert_batch_atomic([first.clone(), second]), Ok(2));
        assert_eq!(graph.insert(first), Ok(false));
        assert_eq!(graph.len(), 2);
    }
    #[test]
    fn malformed_receipt_is_rejected() {
        let mut graph = Graph::new(1);
        let mut invalid = edge();
        invalid.evidence.observation_sha256 = Some("not-a-hash".into());
        assert_eq!(graph.insert(invalid), Err(Error::InvalidEvidence));
        assert!(graph.is_empty());
    }
    #[test]
    fn fingerprint_is_not_a_host() {
        let mut g = Graph::new(2);
        let mut wrong = edge();
        wrong.to = Subject::OpenPgpFingerprint("A".repeat(40));
        assert_eq!(g.insert(wrong), Err(Error::InvalidRelation));
    }
}
