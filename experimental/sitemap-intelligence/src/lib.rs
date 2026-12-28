//! Offline sitemap evidence processing. No HTTP requests are made.
//! Sitemap advertisements are observations, not proof of ownership or payments.
pub mod correlation;
pub mod infrastructure;
pub mod ingest;
pub mod traversal;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use url::Url;

pub const SITEMAP_NS: &str = "http://www.sitemaps.org/schemas/sitemap/0.9";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    TooLarge,
    TooManyEntries,
    InvalidXml,
    InvalidBase,
    InvalidUrl,
    InvalidRoot,
    ForbiddenDeclaration,
}

#[derive(Debug, Clone)]
pub struct Limits {
    pub max_bytes: usize,
    pub max_entries: usize,
    pub max_url_bytes: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: 4 * 1024 * 1024,
            max_entries: 50_000,
            max_url_bytes: 8192,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum RecordKind {
    Page,
    ChildSitemap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub kind: RecordKind,
    pub url: String,
    pub advertised_lastmod: Option<String>,
    pub source_sha256: String,
    pub receipt_sha256: String,
}
#[derive(Debug, Clone)]
pub struct Inventory {
    pub source_sha256: String,
    pub observations: Vec<Observation>,
    pub duplicate_urls: usize,
}
fn sha256(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn normalise(base: &Url, raw: &str, limit: usize) -> Result<String, Error> {
    if raw.len() > limit || raw.chars().any(char::is_control) {
        return Err(Error::InvalidUrl);
    }
    let mut url = base.join(raw).map_err(|_| Error::InvalidUrl)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(Error::InvalidUrl);
    }
    url.set_fragment(None);
    let result = url.to_string();
    if result.len() > limit {
        return Err(Error::InvalidUrl);
    }
    Ok(result)
}
fn valid_base(source: &str, limit: usize) -> Result<Url, Error> {
    if source.len() > limit {
        return Err(Error::InvalidBase);
    }
    let base = Url::parse(source).map_err(|_| Error::InvalidBase)?;
    if !matches!(base.scheme(), "http" | "https")
        || base.host_str().is_none()
        || !base.username().is_empty()
        || base.password().is_some()
    {
        return Err(Error::InvalidBase);
    }
    Ok(base)
}
/// Retains all observations, including duplicate URLs with contradictory metadata.
/// The input byte limit is enforced before XML document-tree allocation.
pub fn parse(source_url: &str, xml: &[u8], limits: &Limits) -> Result<Inventory, Error> {
    if xml.len() > limits.max_bytes {
        return Err(Error::TooLarge);
    }
    let base = valid_base(source_url, limits.max_url_bytes)?;
    let content = std::str::from_utf8(xml).map_err(|_| Error::InvalidXml)?;
    if xml.windows(9).any(|w| w.eq_ignore_ascii_case(b"<!DOCTYPE"))
        || xml.windows(8).any(|w| w.eq_ignore_ascii_case(b"<!ENTITY"))
    {
        return Err(Error::ForbiddenDeclaration);
    }
    let doc = roxmltree::Document::parse(content).map_err(|_| Error::InvalidXml)?;
    let root = doc.root_element();
    if root.tag_name().namespace() != Some(SITEMAP_NS) {
        return Err(Error::InvalidRoot);
    }
    let (item_name, kind) = match root.tag_name().name() {
        "urlset" => ("url", RecordKind::Page),
        "sitemapindex" => ("sitemap", RecordKind::ChildSitemap),
        _ => return Err(Error::InvalidRoot),
    };
    let source_sha256 = sha256(xml);
    let mut observations = Vec::new();
    let mut seen = BTreeSet::new();
    let mut duplicate_urls = 0;
    let mut examined = 0usize;
    for item in root.children().filter(|n| {
        n.is_element()
            && n.tag_name().name() == item_name
            && n.tag_name().namespace() == Some(SITEMAP_NS)
    }) {
        examined += 1;
        if examined > limits.max_entries {
            return Err(Error::TooManyEntries);
        }
        let field = |name: &str| {
            item.children()
                .find(|n| {
                    n.is_element()
                        && n.tag_name().name() == name
                        && n.tag_name().namespace() == Some(SITEMAP_NS)
                })
                .and_then(|n| n.text())
                .map(str::trim)
        };
        let raw = field("loc").ok_or(Error::InvalidUrl)?;
        let url = normalise(&base, raw, limits.max_url_bytes)?;
        if !seen.insert(url.clone()) {
            duplicate_urls += 1;
        }
        let advertised_lastmod = field("lastmod").map(str::to_owned);
        let mut receipt_bytes = Vec::new();
        for part in [
            "huntsman-sitemap-observation-v1",
            &source_sha256,
            &examined.to_string(),
            &url,
            advertised_lastmod.as_deref().unwrap_or(""),
        ] {
            receipt_bytes.extend_from_slice(&(part.len() as u64).to_be_bytes());
            receipt_bytes.extend_from_slice(part.as_bytes());
        }
        observations.push(Observation {
            kind: kind.clone(),
            url,
            advertised_lastmod,
            source_sha256: source_sha256.clone(),
            receipt_sha256: sha256(&receipt_bytes),
        });
    }
    Ok(Inventory {
        source_sha256,
        observations,
        duplicate_urls,
    })
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pivot {
    Host(String),
    Origin(String),
    PathPrefix(String),
    Extension(String),
    QueryKey(String),
}

/// Extracts URL-derived candidates; query values are never emitted.
pub fn pivots(
    inventory: &Inventory,
    max_pivots: usize,
) -> Result<BTreeMap<Pivot, BTreeSet<String>>, Error> {
    let mut result: BTreeMap<Pivot, BTreeSet<String>> = BTreeMap::new();
    for obs in &inventory.observations {
        let url = Url::parse(&obs.url).map_err(|_| Error::InvalidUrl)?;
        let host = url.host_str().ok_or(Error::InvalidUrl)?;
        let mut candidates = vec![
            Pivot::Host(host.to_owned()),
            Pivot::Origin(url.origin().ascii_serialization()),
        ];
        let mut path = String::new();
        if let Some(segments) = url.path_segments() {
            for segment in segments.filter(|s| !s.is_empty()) {
                path.push('/');
                path.push_str(segment);
                candidates.push(Pivot::PathPrefix(path.clone()));
            }
        }
        if let Some(name) = url.path_segments().and_then(|mut s| s.next_back()) {
            if let Some((_, ext)) = name.rsplit_once('.') {
                if !ext.is_empty() {
                    candidates.push(Pivot::Extension(ext.to_ascii_lowercase()));
                }
            }
        }
        for (key, _) in url.query_pairs() {
            candidates.push(Pivot::QueryKey(key.into_owned()));
        }
        for pivot in candidates {
            if !result.contains_key(&pivot) && result.len() >= max_pivots {
                return Err(Error::TooManyEntries);
            }
            result
                .entry(pivot)
                .or_default()
                .insert(obs.receipt_sha256.clone());
        }
    }
    Ok(result)
}
/// Sitemap absence is not evidence that a page has been deleted.
pub fn advertised_url_diff(
    old: &Inventory,
    new: &Inventory,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let before: BTreeSet<_> = old.observations.iter().map(|o| o.url.clone()).collect();
    let after: BTreeSet<_> = new.observations.iter().map(|o| o.url.clone()).collect();
    (
        after.difference(&before).cloned().collect(),
        before.difference(&after).cloned().collect(),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    const BASE: &str = "https://example.org/sitemap.xml";
    const NS: &str = "http://www.sitemaps.org/schemas/sitemap/0.9";
    #[test]
    fn retains_duplicate_metadata() {
        let xml = format!(
            r#"<urlset xmlns="{NS}"><url><loc>https://example.org/a</loc><lastmod>2020</lastmod></url><url><loc>https://example.org/a</loc><lastmod>2021</lastmod></url></urlset>"#
        );
        let inv = parse(BASE, xml.as_bytes(), &Limits::default()).unwrap();
        assert_eq!(inv.duplicate_urls, 1);
        assert_eq!(inv.observations.len(), 2);
        assert_ne!(
            inv.observations[0].receipt_sha256,
            inv.observations[1].receipt_sha256
        );
    }
    #[test]
    fn rejects_entity_declarations() {
        let xml = format!(r#"<!DOCTYPE urlset [<!ENTITY x "bad">]><urlset xmlns="{NS}"/>"#);
        assert_eq!(
            parse(BASE, xml.as_bytes(), &Limits::default()).unwrap_err(),
            Error::ForbiddenDeclaration
        );
    }
    #[test]
    fn rejects_expanded_url_limit() {
        let xml = format!(r#"<urlset xmlns="{NS}"><url><loc>a</loc></url></urlset>"#);
        assert_eq!(
            parse(
                BASE,
                xml.as_bytes(),
                &Limits {
                    max_url_bytes: 20,
                    ..Limits::default()
                }
            )
            .unwrap_err(),
            Error::InvalidBase
        );
    }
    #[test]
    fn pivot_provenance_and_query_key() {
        let xml = format!(
            r#"<urlset xmlns="{NS}"><url><loc>https://example.org/a?x=secret&amp;y=1</loc></url></urlset>"#
        );
        let inv = parse(BASE, xml.as_bytes(), &Limits::default()).unwrap();
        let piv = pivots(&inv, 20).unwrap();
        assert!(piv.contains_key(&Pivot::QueryKey("x".into())));
        assert!(!format!("{piv:?}").contains("secret"));
    }
    #[test]
    fn entry_limit() {
        let xml = format!(
            r#"<urlset xmlns="{NS}"><url><loc>/a</loc></url><url><loc>/b</loc></url></urlset>"#
        );
        assert_eq!(
            parse(
                BASE,
                xml.as_bytes(),
                &Limits {
                    max_entries: 1,
                    ..Limits::default()
                }
            )
            .unwrap_err(),
            Error::TooManyEntries
        );
    }
}
