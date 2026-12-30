//! Offline, provider-neutral OSINT evidence normalization.
//! No network access, credentials, or persistence is performed here.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MAX_OBSERVATIONS: usize = 256;
pub const MAX_FIELD_BYTES: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceObservation {
    pub provider: String,
    pub source_url: String,
    pub observed_at: String,
    pub kind: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvidenceError {
    InvalidJson,
    TooMany,
    InvalidField,
    UnsupportedKind,
    InvalidSource,
}

fn valid_field(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= MAX_FIELD_BYTES && !s.chars().any(|c| c.is_control())
}

fn valid_source(s: &str) -> bool {
    if !valid_field(s) || !s.starts_with("https://") || s.chars().any(char::is_whitespace) {
        return false;
    }
    let authority = s["https://".len()..]
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    if authority.is_empty()
        || authority.len() > 253
        || authority
            .chars()
            .any(|c| matches!(c, '@' | ':' | '%' | '\\'))
    {
        return false;
    }
    let labels: Vec<&str> = authority.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn trim_field(field: &mut String) {
    let trimmed = field.trim();
    if trimmed.len() != field.len() {
        *field = trimmed.to_owned();
    }
}

pub fn normalize_json(input: &str) -> Result<Vec<EvidenceObservation>, EvidenceError> {
    if input.len() > 1024 * 1024 {
        return Err(EvidenceError::TooMany);
    }
    let mut rows: Vec<EvidenceObservation> =
        serde_json::from_str(input).map_err(|_| EvidenceError::InvalidJson)?;
    if rows.len() > MAX_OBSERVATIONS {
        return Err(EvidenceError::TooMany);
    }
    for row in &mut rows {
        if !valid_field(&row.provider) || !valid_field(&row.observed_at) || !valid_field(&row.value)
        {
            return Err(EvidenceError::InvalidField);
        }
        if !valid_source(&row.source_url) {
            return Err(EvidenceError::InvalidSource);
        }
        if !matches!(
            row.kind.as_str(),
            "domain" | "ip" | "asn" | "organisation" | "service" | "report"
        ) {
            return Err(EvidenceError::UnsupportedKind);
        }
        trim_field(&mut row.provider);
        trim_field(&mut row.value);
    }

    // Borrow the normalised fields for deduplication instead of cloning every
    // evidence string. Drop the borrowed keys before moving the original rows.
    let retained = {
        let mut unique = BTreeSet::new();
        rows.iter()
            .map(|row| {
                unique.insert((
                    row.provider.as_str(),
                    row.source_url.as_str(),
                    row.observed_at.as_str(),
                    row.kind.as_str(),
                    row.value.as_str(),
                ))
            })
            .collect::<Vec<_>>()
    };
    Ok(rows
        .into_iter()
        .zip(retained)
        .filter(|(_, keep)| *keep)
        .map(|(row, _)| row)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deduplicates_and_preserves_provenance() -> Result<(), Box<dyn std::error::Error>> {
        let row = r#"{"provider":"rdap","source_url":"https://rdap.example.org/domain/example.org","observed_at":"2026-12-22T00:00:00Z","kind":"domain","value":"example.org"}"#;
        let input = format!("[{row},{row}]");
        let got = normalize_json(&input)
            .map_err(|_| std::io::Error::other("evidence normalization failed"))?;
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].provider, "rdap");
        Ok(())
    }

    #[test]
    fn rejects_non_https_sources() {
        let input = r#"[{"provider":"x","source_url":"http://example.org","observed_at":"now","kind":"domain","value":"example.org"}]"#;
        assert_eq!(normalize_json(input), Err(EvidenceError::InvalidSource));
    }

    #[test]
    fn rejects_malformed_authorities() {
        for source in [
            "https://example.org@evil.org/",
            "https://example.org:443/",
            "https://bad_host.org/",
            "https://example..org/",
            "https://example.org\\\\evil.org/",
            "https://example.org /",
        ] {
            let input = serde_json::json!([{
                "provider": "rdap",
                "source_url": source,
                "observed_at": "2026-12-22T00:00:00Z",
                "kind": "domain",
                "value": "example.org"
            }]);
            assert_eq!(
                normalize_json(&input.to_string()),
                Err(EvidenceError::InvalidSource),
                "{source}"
            );
        }
    }

    #[test]
    fn retains_distinct_observation_times() -> Result<(), Box<dyn std::error::Error>> {
        let input = serde_json::json!([
            {"provider":"rdap","source_url":"https://example.org/a","observed_at":"2026-12-21T00:00:00Z","kind":"domain","value":"example.org"},
            {"provider":"rdap","source_url":"https://example.org/a","observed_at":"2026-12-22T00:00:00Z","kind":"domain","value":"example.org"}
        ]);
        let got = normalize_json(&input.to_string())
            .map_err(|_| std::io::Error::other("evidence normalization failed"))?;
        assert_eq!(got.len(), 2);
        Ok(())
    }

    #[test]
    fn dedup_preserves_order_and_provenance() -> Result<(), Box<dyn std::error::Error>> {
        let first = EvidenceObservation {
            provider: "rdap".to_owned(),
            source_url: "https://example.org/a".to_owned(),
            observed_at: "2026-12-22T00:00:00Z".to_owned(),
            kind: "domain".to_owned(),
            value: "example.org".to_owned(),
        };
        let mut padded = first.clone();
        padded.provider = "  rdap  ".to_owned();
        padded.value = "\u{2003}example.org\u{2003}".to_owned();

        let mut variants = vec![first.clone(); 5];
        variants[0].provider = "other".to_owned();
        variants[1].source_url = "https://example.org/b".to_owned();
        variants[2].observed_at = "2026-12-23T00:00:00Z".to_owned();
        variants[3].kind = "report".to_owned();
        variants[4].value = "other.example.org".to_owned();

        let mut rows = vec![padded, variants[2].clone(), first.clone()];
        rows.extend(variants.iter().cloned());
        rows.extend(variants.iter().rev().cloned());
        let expected = vec![
            first,
            variants[2].clone(),
            variants[0].clone(),
            variants[1].clone(),
            variants[3].clone(),
            variants[4].clone(),
        ];
        let actual = normalize_json(&serde_json::to_string(&rows)?)
            .map_err(|_| std::io::Error::other("evidence normalization failed"))?;
        assert_eq!(actual, expected);
        assert_eq!(normalize_json(&serde_json::to_string(&actual)?), Ok(actual));
        Ok(())
    }

    #[test]
    fn raw_limit_precedes_deduplication() -> Result<(), Box<dyn std::error::Error>> {
        let row = serde_json::json!({
            "provider": "fixture",
            "source_url": "https://example.org/",
            "observed_at": "2026-12-22T00:00:00Z",
            "kind": "report",
            "value": "synthetic"
        });
        let at_limit = serde_json::to_string(&vec![row.clone(); MAX_OBSERVATIONS])?;
        let actual = normalize_json(&at_limit)
            .map_err(|_| std::io::Error::other("evidence normalization failed"))?;
        assert_eq!(actual.len(), 1);
        let over_limit = serde_json::to_string(&vec![row; MAX_OBSERVATIONS + 1])?;
        assert_eq!(normalize_json(&over_limit), Err(EvidenceError::TooMany));
        Ok(())
    }

    #[test]
    fn rejects_unapproved_kinds() {
        let input = r#"[{"provider":"x","source_url":"https://example.org","observed_at":"now","kind":"password","value":"secret"}]"#;
        assert_eq!(normalize_json(input), Err(EvidenceError::UnsupportedKind));
    }
}
