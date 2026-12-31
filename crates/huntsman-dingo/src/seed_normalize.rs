//! Offline, deterministic seed normalization for authorised discovery.
//! No network access, identity resolution, or inferred authorisation.
use std::collections::BTreeSet;
use url::Url;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SeedKind {
    Text,
    Domain,
    Url,
    Sha256,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Seed {
    pub kind: SeedKind,
    pub value: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SeedError {
    TooMany,
    TooLong,
    Invalid(String),
}

/// Preserve first-seen order, while deduplicating canonical seeds.
/// Limits are enforced before allocations proportional to untrusted input.
pub fn normalize(
    seeds: &[Seed],
    max_seeds: usize,
    max_bytes: usize,
) -> Result<Vec<Seed>, SeedError> {
    if seeds.len() > max_seeds {
        return Err(SeedError::TooMany);
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for seed in seeds {
        if seed.value.len() > max_bytes {
            return Err(SeedError::TooLong);
        }
        let raw = seed.value.trim();
        if raw.is_empty() {
            return Err(SeedError::Invalid(seed.value.clone()));
        }
        let value = match seed.kind {
            SeedKind::Text => raw.split_whitespace().collect::<Vec<_>>().join(" "),
            SeedKind::Domain => {
                let d = raw.trim_end_matches('.').to_ascii_lowercase();
                if d.len() > 253
                    || d.is_empty()
                    || d.contains("..")
                    || !d.split('.').all(|part| {
                        !part.is_empty()
                            && part.len() <= 63
                            && !part.starts_with('-')
                            && !part.ends_with('-')
                            && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                    })
                {
                    return Err(SeedError::Invalid(seed.value.clone()));
                }
                d
            }
            SeedKind::Url => {
                let mut url =
                    Url::parse(raw).map_err(|_| SeedError::Invalid(seed.value.clone()))?;
                if !matches!(url.scheme(), "https" | "http")
                    || url.host_str().is_none()
                    || !url.username().is_empty()
                    || url.password().is_some()
                {
                    return Err(SeedError::Invalid(seed.value.clone()));
                }
                url.set_fragment(None);
                url.to_string()
            }
            SeedKind::Sha256 => {
                if raw.len() != 64 || !raw.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err(SeedError::Invalid(seed.value.clone()));
                }
                raw.to_ascii_lowercase()
            }
        };
        let tag = match seed.kind {
            SeedKind::Text => 0,
            SeedKind::Domain => 1,
            SeedKind::Url => 2,
            SeedKind::Sha256 => 3,
        };
        if seen.insert((tag, value.clone())) {
            out.push(Seed {
                kind: seed.kind.clone(),
                value,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(kind: SeedKind, value: &str) -> Seed {
        Seed {
            kind,
            value: value.into(),
        }
    }
    #[test]
    fn deterministic_first_seen_deduplication() {
        let inputs = [
            s(SeedKind::Domain, "EXAMPLE.org."),
            s(SeedKind::Domain, "example.org"),
            s(SeedKind::Text, "  Bilal   Houcher  "),
            s(SeedKind::Text, "Bilal Houcher"),
        ];
        let got = normalize(&inputs, 8, 256).expect("valid");
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].value, "example.org");
        assert_eq!(got[1].value, "Bilal Houcher");
    }
    #[test]
    fn url_fragment_removed_but_query_retained() {
        let got = normalize(
            &[s(SeedKind::Url, "https://EXAMPLE.org/a?q=1#private")],
            1,
            128,
        )
        .expect("valid");
        assert_eq!(got[0].value, "https://example.org/a?q=1");
    }
    #[test]
    fn invalid_or_dangerous_url_rejected() {
        for raw in [
            "file:///etc/passwd",
            "https://user:pass@example.org/",
            "javascript:alert(1)",
            "https://",
        ] {
            assert!(matches!(
                normalize(&[s(SeedKind::Url, raw)], 1, 128),
                Err(SeedError::Invalid(_))
            ));
        }
    }
    #[test]
    fn invalid_domains_and_hashes_rejected() {
        for raw in ["bad..domain", "-bad.example", "bad/domain"] {
            assert!(normalize(&[s(SeedKind::Domain, raw)], 1, 256).is_err());
        }
        assert!(normalize(&[s(SeedKind::Sha256, "xyz")], 1, 256).is_err());
    }
    #[test]
    fn budgets_and_empty_seeds_fail_closed() {
        assert_eq!(
            normalize(&[s(SeedKind::Text, "a")], 0, 20),
            Err(SeedError::TooMany)
        );
        assert_eq!(
            normalize(&[s(SeedKind::Text, "abc")], 1, 2),
            Err(SeedError::TooLong)
        );
        assert!(normalize(&[s(SeedKind::Text, "  ")], 1, 20).is_err());
    }
    #[test]
    fn hash_case_normalization() {
        let a = "A".repeat(64);
        let b = "a".repeat(64);
        assert_eq!(
            normalize(&[s(SeedKind::Sha256, &a), s(SeedKind::Sha256, &b)], 2, 64)
                .expect("valid")
                .len(),
            1
        );
    }
}
