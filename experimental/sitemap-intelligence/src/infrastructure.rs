//! Offline DNS/TLS observation adapters. No DNS or TLS connections are initiated.
//! Upstream acquisition must supply and verify the raw source hash.
use crate::correlation::{Edge, Error as GraphError, EvidenceRef, Graph, Relation, Subject};
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    InvalidHostname,
    Graph(GraphError),
}
impl From<GraphError> for Error {
    fn from(value: GraphError) -> Self {
        Self::Graph(value)
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    Address(String),
    MailExchanger(String),
    CertificateSha256(String),
}
/// Atomically adds typed observations from one evidence acquisition.
/// A shared MX, IP or issuer is never interpreted as common ownership.
pub fn ingest(
    graph: &mut Graph,
    hostname: &str,
    records: &[Record],
    evidence: &EvidenceRef,
) -> Result<usize, Error> {
    if hostname.is_empty()
        || hostname.len() > 253
        || hostname.contains('/')
        || hostname.contains('@')
        || hostname.chars().any(char::is_whitespace)
    {
        return Err(Error::InvalidHostname);
    }
    let host = Subject::Host(hostname.to_ascii_lowercase());
    let edges = records.iter().map(|record| {
        let (relation, target) = match record {
            Record::Address(ip) => (Relation::ResolvesTo, Subject::Ip(ip.clone())),
            Record::MailExchanger(mx) => (
                Relation::RoutesMailTo,
                Subject::MailExchanger(mx.to_ascii_lowercase()),
            ),
            Record::CertificateSha256(sha) => (
                Relation::PresentsCertificate,
                Subject::CertificateSha256(sha.to_ascii_lowercase()),
            ),
        };
        Edge {
            from: host.clone(),
            relation,
            to: target,
            evidence: evidence.clone(),
        }
    });
    graph.insert_batch_atomic(edges).map_err(Error::from)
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
    #[test]
    fn dns_and_tls_edges_are_typed() {
        let mut graph = Graph::new(3);
        let records = [
            Record::Address("192.0.2.1".into()),
            Record::MailExchanger("mail.example.org".into()),
            Record::CertificateSha256("B".repeat(64)),
        ];
        assert_eq!(
            ingest(&mut graph, "EXAMPLE.ORG", &records, &evidence()),
            Ok(3)
        );
        assert_eq!(graph.len(), 3);
        assert_eq!(
            ingest(&mut graph, "example.org", &records, &evidence()),
            Ok(0)
        );
    }
    #[test]
    fn invalid_address_rolls_back() {
        let mut graph = Graph::new(3);
        let records = [
            Record::Address("192.0.2.1".into()),
            Record::Address("not-an-ip".into()),
        ];
        assert_eq!(
            ingest(&mut graph, "example.org", &records, &evidence()),
            Err(Error::Graph(GraphError::InvalidSubject))
        );
        assert!(graph.is_empty());
    }
    #[test]
    fn over_capacity_rolls_back() {
        let mut graph = Graph::new(1);
        let records = [
            Record::Address("192.0.2.1".into()),
            Record::Address("192.0.2.2".into()),
        ];
        assert_eq!(
            ingest(&mut graph, "example.org", &records, &evidence()),
            Err(Error::Graph(GraphError::CapacityExceeded))
        );
        assert!(graph.is_empty());
    }
}
