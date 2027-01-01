//! Offline, provider-neutral interpretation of bounded breach search responses.
//! A missing record is never proof that an address has not been exposed.
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreachSearch {
    pub found: bool,
    #[serde(rename = "breachCount")]
    pub breach_count: usize,
    pub breaches: Vec<BreachRecord>,
    pub truncated: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreachRecord {
    pub source: String,
    #[serde(rename = "breachDate")]
    pub breach_date: Option<String>,
    #[serde(rename = "dataTypes")]
    pub data_types: Vec<String>,
    #[serde(rename = "affectedUsers")]
    pub affected_users: Option<u64>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStatus {
    MatchReported,
    NotReportedInCompleteResponse,
    Unknown,
}

#[derive(Debug, Serialize)]
pub struct Assessment {
    pub status: EvidenceStatus,
    pub reason: &'static str,
    pub returned: usize,
    pub reported_total: usize,
    pub truncated: bool,
}

/// Compare exact, caller-supplied service aliases, not substrings or fuzzy names.
/// Do not pass identifiers, passwords, or raw breach contents to this function.
pub fn assess(input: &[u8], aliases: &[&str]) -> Assessment {
    let unknown = |reason| Assessment {
        status: EvidenceStatus::Unknown,
        reason,
        returned: 0,
        reported_total: 0,
        truncated: false,
    };
    if input.len() > 256 * 1024 || input.is_empty() {
        return unknown("invalid_size");
    }
    let Ok(result) = serde_json::from_slice::<BreachSearch>(input) else {
        return unknown("invalid_response");
    };
    let count = result.breaches.len();
    let base = |status, reason| Assessment {
        status,
        reason,
        returned: count,
        reported_total: result.breach_count,
        truncated: result.truncated,
    };
    if count > 20 || count > result.breach_count || result.found != (result.breach_count > 0) {
        return base(EvidenceStatus::Unknown, "contradictory_counts");
    }
    let mut seen = HashSet::new();
    for record in &result.breaches {
        let key = record.source.trim().to_ascii_lowercase();
        if key.is_empty() || !seen.insert(key) {
            return base(EvidenceStatus::Unknown, "invalid_or_duplicate_source");
        }
    }
    let aliases: HashSet<String> = aliases
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if aliases.is_empty() {
        return base(EvidenceStatus::Unknown, "missing_aliases");
    }
    if result
        .breaches
        .iter()
        .any(|r| aliases.contains(&r.source.trim().to_ascii_lowercase()))
    {
        return base(EvidenceStatus::MatchReported, "exact_source_match");
    }
    if result.truncated || count != result.breach_count {
        return base(EvidenceStatus::Unknown, "incomplete_response");
    }
    base(
        EvidenceStatus::NotReportedInCompleteResponse,
        "not_reported_not_proof_of_safety",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(s: &str) -> Assessment {
        assess(s.as_bytes(), &["Canva", "canva.com"])
    }
    #[test]
    fn exact_match_and_no_substring_attribution() {
        let yes = r#"{"found":true,"breachCount":1,"breaches":[{"source":"Canva","breachDate":"2019-05-24","dataTypes":["Emails"]}],"truncated":false}"#;
        assert_eq!(run(yes).status, EvidenceStatus::MatchReported);
        let other = yes.replace("Canva", "Canva-lookalike");
        assert_eq!(
            run(&other).status,
            EvidenceStatus::NotReportedInCompleteResponse
        );
    }
    #[test]
    fn missing_is_unknown_when_partial() {
        let s = r#"{"found":true,"breachCount":2,"breaches":[{"source":"Other","breachDate":null,"dataTypes":[]}],"truncated":true}"#;
        assert_eq!(run(s).status, EvidenceStatus::Unknown);
    }
    #[test]
    fn empty_complete_is_not_a_safety_claim() {
        let s = r#"{"found":false,"breachCount":0,"breaches":[],"truncated":false}"#;
        assert_eq!(run(s).status, EvidenceStatus::NotReportedInCompleteResponse);
    }
    #[test]
    fn rejects_duplicates_and_inconsistent_counts() {
        let duplicate = r#"{"found":true,"breachCount":2,"breaches":[{"source":"Canva","breachDate":null,"dataTypes":[]},{"source":"canva","breachDate":null,"dataTypes":[]}],"truncated":false}"#;
        assert_eq!(run(duplicate).status, EvidenceStatus::Unknown);
        let inconsistent = r#"{"found":false,"breachCount":1,"breaches":[],"truncated":false}"#;
        assert_eq!(run(inconsistent).status, EvidenceStatus::Unknown);
    }
    #[test]
    fn invalid_input_fails_closed() {
        assert_eq!(run("{}").status, EvidenceStatus::Unknown);
        assert_eq!(
            assess(&vec![b'x'; 256 * 1024 + 1], &["Canva"]).status,
            EvidenceStatus::Unknown
        );
        assert_eq!(assess(b"{}", &[]).status, EvidenceStatus::Unknown);
    }
}
