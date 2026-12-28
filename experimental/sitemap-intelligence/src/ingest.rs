//! Converts sitemap observations into typed, provenance-linked graph edges.
//! The source host advertises URLs; this does not assert ownership of the targets.
use crate::correlation::{Edge, Error as GraphError, EvidenceRef, Graph, Relation, Subject};
use crate::Inventory;
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    InvalidSourceUrl,
    InconsistentSourceHash,
    Graph(GraphError),
}
impl From<GraphError> for Error {
    fn from(value: GraphError) -> Self {
        Self::Graph(value)
    }
}
/// Uses a caller-provided acquisition timestamp and preserves each source document's hash.
/// Existing graph entries remain unchanged on validation failure: all new edges are
/// checked against a temporary copy before the graph is replaced.
pub fn ingest_sitemap(
    graph: &mut Graph,
    source_url: &str,
    inventory: &Inventory,
    acquired_at: &str,
) -> Result<usize, Error> {
    let source = Url::parse(source_url).map_err(|_| Error::InvalidSourceUrl)?;
    if !matches!(source.scheme(), "http" | "https")
        || !source.username().is_empty()
        || source.password().is_some()
    {
        return Err(Error::InvalidSourceUrl);
    }
    let host = source
        .host_str()
        .ok_or(Error::InvalidSourceUrl)?
        .to_ascii_lowercase();
    if inventory
        .observations
        .iter()
        .any(|observation| observation.source_sha256 != inventory.source_sha256)
    {
        return Err(Error::InconsistentSourceHash);
    }
    let edges = inventory.observations.iter().map(|observation| Edge {
        from: Subject::Host(host.clone()),
        relation: Relation::AdvertisesUrl,
        to: Subject::Url(observation.url.clone()),
        evidence: EvidenceRef {
            source_sha256: observation.source_sha256.clone(),
            observed_at: acquired_at.to_owned(),
            source_kind: "sitemap".to_owned(),
            observation_sha256: Some(observation.receipt_sha256.clone()),
        },
    });
    graph.insert_batch_atomic(edges).map_err(Error::from)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse, Limits};
    const XML: &str = r#"<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><url><loc>https://example.org/a</loc></url><url><loc>https://other.example/b</loc></url></urlset>"#;
    #[test]
    fn ingests_cross_host_advertisements_without_ownership_inference() {
        let inventory = parse(
            "https://example.org/sitemap.xml",
            XML.as_bytes(),
            &Limits::default(),
        )
        .expect("fixture");
        let mut graph = Graph::new(2);
        assert_eq!(
            ingest_sitemap(
                &mut graph,
                "https://example.org/sitemap.xml",
                &inventory,
                "2026-12-28T00:00:00Z"
            ),
            Ok(2)
        );
        assert_eq!(graph.len(), 2);
        assert_eq!(
            ingest_sitemap(
                &mut graph,
                "https://example.org/sitemap.xml",
                &inventory,
                "2026-12-28T00:00:00Z"
            ),
            Ok(0)
        );
    }
    #[test]
    fn retains_duplicate_advertisements_with_distinct_receipts() {
        let xml = r#"<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><url><loc>https://example.org/a</loc><lastmod>2020</lastmod></url><url><loc>https://example.org/a</loc><lastmod>2021</lastmod></url></urlset>"#;
        let inventory = parse(
            "https://example.org/sitemap.xml",
            xml.as_bytes(),
            &Limits::default(),
        )
        .expect("fixture");
        assert_eq!(inventory.duplicate_urls, 1);
        let mut graph = Graph::new(2);
        assert_eq!(
            ingest_sitemap(
                &mut graph,
                "https://example.org/sitemap.xml",
                &inventory,
                "2026-12-28T00:00:00Z"
            ),
            Ok(2)
        );
        let receipts: std::collections::BTreeSet<_> = graph
            .edges()
            .filter_map(|edge| edge.evidence.observation_sha256.as_ref())
            .collect();
        assert_eq!(receipts.len(), 2);
        assert_eq!(
            ingest_sitemap(
                &mut graph,
                "https://example.org/sitemap.xml",
                &inventory,
                "2026-12-28T00:00:00Z"
            ),
            Ok(0)
        );
    }
    #[test]
    fn failed_capacity_check_is_atomic() {
        let inventory = parse(
            "https://example.org/sitemap.xml",
            XML.as_bytes(),
            &Limits::default(),
        )
        .expect("fixture");
        let mut graph = Graph::new(1);
        assert_eq!(
            ingest_sitemap(
                &mut graph,
                "https://example.org/sitemap.xml",
                &inventory,
                "2026-12-28T00:00:00Z"
            ),
            Err(Error::Graph(GraphError::CapacityExceeded))
        );
        assert!(graph.is_empty());
    }
    #[test]
    fn rejects_inconsistent_source_hash_atomically() {
        let mut inventory = parse(
            "https://example.org/sitemap.xml",
            XML.as_bytes(),
            &Limits::default(),
        )
        .expect("fixture");
        inventory.observations[1].source_sha256 = "0".repeat(64);
        let mut graph = Graph::new(2);
        assert_eq!(
            ingest_sitemap(
                &mut graph,
                "https://example.org/sitemap.xml",
                &inventory,
                "2026-12-28T00:00:00Z"
            ),
            Err(Error::InconsistentSourceHash)
        );
        assert!(graph.is_empty());
    }
    #[test]
    fn rejects_credentials_in_source_url() {
        let inventory = parse(
            "https://example.org/sitemap.xml",
            XML.as_bytes(),
            &Limits::default(),
        )
        .expect("fixture");
        let mut graph = Graph::new(2);
        assert_eq!(
            ingest_sitemap(
                &mut graph,
                "https://user:secret@example.org/sitemap.xml",
                &inventory,
                "2026-12-28T00:00:00Z"
            ),
            Err(Error::InvalidSourceUrl)
        );
    }
}
