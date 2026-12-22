//! Offline, provider-neutral OSINT evidence normalization.
//! No network access, credentials, or persistence is performed here.
use std::collections::BTreeSet;
use serde::{Deserialize, Serialize};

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
    !s.trim().is_empty()
        && s.len() <= MAX_FIELD_BYTES
        && !s.chars().any(|c| c.is_control())
}

fn valid_source(s: &str) -> bool {
    if !valid_field(s) || !s.starts_with("https://") { return false; }
    let host = s.trim_start_matches("https://").split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty() && !host.contains('@') && !host.contains(':')
        && !host.starts_with('.') && host.contains('.')
}

pub fn normalize_json(input: &str) -> Result<Vec<EvidenceObservation>, EvidenceError> {
    if input.len() > 1024 * 1024 { return Err(EvidenceError::TooMany); }
    let rows: Vec<EvidenceObservation> =
        serde_json::from_str(input).map_err(|_| EvidenceError::InvalidJson)?;
    if rows.len() > MAX_OBSERVATIONS { return Err(EvidenceError::TooMany); }
    let mut unique = BTreeSet::new();
    let mut result = Vec::new();
    for mut row in rows {
        if !valid_field(&row.provider) || !valid_field(&row.observed_at)
            || !valid_field(&row.value) { return Err(EvidenceError::InvalidField); }
        if !valid_source(&row.source_url) { return Err(EvidenceError::InvalidSource); }
        if !matches!(row.kind.as_str(), "domain" | "ip" | "asn" | "organisation" | "service" | "report") {
            return Err(EvidenceError::UnsupportedKind);
        }
        row.provider = row.provider.trim().to_owned();
        row.value = row.value.trim().to_owned();
        if unique.insert((row.provider.clone(), row.source_url.clone(), row.kind.clone(), row.value.clone())) {
            result.push(row);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deduplicates_and_preserves_provenance() {
        let row = r#"{"provider":"rdap","source_url":"https://rdap.example.org/domain/example.org","observed_at":"2026-12-22T00:00:00Z","kind":"domain","value":"example.org"}"#;
        let input = format!("[{row},{row}]");
        let got = normalize_json(&input).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].provider, "rdap");
    }
    #[test]
    fn rejects_non_https_sources() {
        let input = r#"[{"provider":"x","source_url":"http://example.org","observed_at":"now","kind":"domain","value":"example.org"}]"#;
        assert_eq!(normalize_json(input), Err(EvidenceError::InvalidSource));
    }
    #[test]
    fn rejects_unapproved_kinds() {
        let input = r#"[{"provider":"x","source_url":"https://example.org","observed_at":"now","kind":"password","value":"secret"}]"#;
        assert_eq!(normalize_json(input), Err(EvidenceError::UnsupportedKind));
    }
}
