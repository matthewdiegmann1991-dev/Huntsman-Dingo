//! Bounded, offline query planning from normalised investigation seeds.
//! Produces search suggestions, not verified facts or authorised network requests.
use crate::seed_normalize::{Seed, SeedKind};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PivotKind {
    Exact,
    Context,
    Host,
    Digest,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pivot {
    pub seed_index: usize,
    pub kind: PivotKind,
    pub query: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PivotError {
    TooManySeeds,
    InvalidLimit,
}

/// Generates deterministic, non-speculative pivots.
/// Input must already be validated with seed_normalize::normalize.
/// No relationship, alias, or identity is inferred from text.
pub fn plan(
    seeds: &[Seed],
    max_seeds: usize,
    max_pivots: usize,
    max_query_bytes: usize,
) -> Result<Vec<Pivot>, PivotError> {
    if seeds.len() > max_seeds {
        return Err(PivotError::TooManySeeds);
    }
    if max_query_bytes == 0 {
        return Err(PivotError::InvalidLimit);
    }
    let mut seen = BTreeSet::new();
    let mut pivots = Vec::new();
    let mut per_seed = Vec::new();
    for seed in seeds {
        let proposals: Vec<(PivotKind, String)> = match seed.kind {
            SeedKind::Text => {
                let exact = seed.value.replace('"', " ");
                vec![
                    (PivotKind::Exact, format!("\"{}\"", exact)),
                    (PivotKind::Context, format!("\"{}\" archive", exact)),
                    (PivotKind::Context, format!("\"{}\" primary source", exact)),
                ]
            }
            SeedKind::Domain => vec![
                (PivotKind::Host, format!("site:{}", seed.value)),
                (
                    PivotKind::Context,
                    format!("\"{}\" documentation", seed.value),
                ),
            ],
            SeedKind::Url => {
                // Query only the host; paths and query strings can contain secrets.
                let Ok(url) = url::Url::parse(&seed.value) else {
                    per_seed.push(Vec::new());
                    continue;
                };
                let Some(host) = url.host_str() else {
                    per_seed.push(Vec::new());
                    continue;
                };
                vec![(PivotKind::Host, format!("site:{}", host))]
            }
            SeedKind::Sha256 => vec![(PivotKind::Digest, format!("\"{}\"", seed.value))],
        };
        per_seed.push(proposals);
    }
    // Fair breadth-first scheduling: each seed receives a first pivot before
    // any seed receives a second, subject to deduplication and byte budgets.
    for round in 0..3 {
        for (index, proposals) in per_seed.iter().enumerate() {
            if pivots.len() >= max_pivots {
                return Ok(pivots);
            }
            let Some((kind, query)) = proposals.get(round) else {
                continue;
            };
            if query.is_empty() || query.len() > max_query_bytes {
                continue;
            }
            if seen.insert(query.clone()) {
                pivots.push(Pivot {
                    seed_index: index,
                    kind: kind.clone(),
                    query: query.clone(),
                });
            }
        }
    }
    Ok(pivots)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seed_normalize::{SeedKind, normalize};
    fn seed(kind: SeedKind, value: &str) -> Seed {
        Seed {
            kind,
            value: value.into(),
        }
    }
    #[test]
    fn text_queries_are_deterministic_and_bounded() {
        let input = normalize(&[seed(SeedKind::Text, "  sample  subject ")], 2, 80).expect("valid");
        let a = plan(&input, 2, 2, 100).expect("valid");
        let b = plan(&input, 2, 2, 100).expect("valid");
        assert_eq!(a, b);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].query, "\"sample subject\"");
    }
    #[test]
    fn duplicate_seeds_do_not_multiply_pivots() {
        let input = [
            seed(SeedKind::Domain, "example.org"),
            seed(SeedKind::Domain, "example.org"),
        ];
        let result = plan(&input, 2, 20, 200).expect("valid");
        assert_eq!(result.len(), 2);
    }
    #[test]
    fn url_query_parameters_never_enter_pivots() {
        let input = [seed(
            SeedKind::Url,
            "https://example.org/path?token=secret#part",
        )];
        let result = plan(&input, 1, 5, 200).expect("valid");
        assert_eq!(result.len(), 1);
        assert!(!result[0].query.contains("secret"));
        assert!(!result[0].query.contains("token"));
        assert!(!result[0].query.contains("#"));
    }
    #[test]
    fn resource_limits_are_enforced() {
        let input = [
            seed(SeedKind::Text, "first"),
            seed(SeedKind::Text, "second"),
        ];
        assert_eq!(plan(&input, 1, 10, 100), Err(PivotError::TooManySeeds));
        assert_eq!(plan(&input, 2, 10, 0), Err(PivotError::InvalidLimit));
        assert!(plan(&input, 2, 0, 100).expect("valid").is_empty());
        assert!(plan(&input, 2, 10, 2).expect("valid").is_empty());
    }
    #[test]
    fn small_budget_covers_distinct_seeds_before_context_expansion() {
        let input = [
            seed(SeedKind::Text, "Bilal Houcher"),
            seed(SeedKind::Text, "separate archival subject"),
            seed(SeedKind::Domain, "example.org"),
        ];
        let result = plan(&input, 3, 3, 200).expect("valid");
        assert_eq!(result.len(), 3);
        assert_eq!(
            result.iter().map(|p| p.seed_index).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert!(result.iter().all(|p| p.kind != PivotKind::Context));
    }
    #[test]
    fn all_seed_kinds_have_a_pivot() {
        let input = [
            seed(SeedKind::Text, "example"),
            seed(SeedKind::Domain, "example.org"),
            seed(SeedKind::Url, "https://another.example.net/path"),
            seed(SeedKind::Sha256, &"a".repeat(64)),
        ];
        let result = plan(&input, 4, 20, 200).expect("valid");
        assert!(result.iter().any(|p| p.kind == PivotKind::Digest));
        assert!(result.iter().any(|p| p.kind == PivotKind::Host));
        assert!(result.iter().any(|p| p.seed_index == 2));
    }
}
