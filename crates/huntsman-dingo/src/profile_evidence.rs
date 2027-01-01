//! Offline interpretation of saved response excerpts. Never asserts ownership.
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const LIMIT: usize = 256 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    version: u8,
    records: Vec<Record>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    id: String,
    status: Option<u16>,
    body: String,
    profile_marker: String,
    missing_marker: String,
    blocked: bool,
    redirected: bool,
}

#[derive(Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
enum Signal {
    Profile,
    Missing,
    Unknown,
}

#[derive(Serialize)]
struct Finding {
    id: String,
    signal: Signal,
    reason: &'static str,
}

fn classify(
    status: Option<u16>,
    gated: bool,
    positive: bool,
    negative: bool,
) -> (Signal, &'static str) {
    use Signal::*;
    match (status, gated, positive, negative) {
        (_, true, _, _) => (Unknown, "blocked_or_redirected"),
        (None, _, _, _) => (Unknown, "no_response"),
        (_, _, true, true) => (Unknown, "conflicting_markers"),
        (Some(200), _, true, false) => (Profile, "profile_marker"),
        (Some(200 | 404 | 410), _, false, true) => (Missing, "missing_marker"),
        (_, _, false, false) => (Unknown, "no_marker"),
        _ => (Unknown, "incompatible_status"),
    }
}

/// Accept one strict v1 batch. Reject the entire batch on any invalid input.
/// Only caller-supplied opaque IDs and classification metadata leave the parser.
pub fn audit(bytes: &[u8]) -> Result<String, &'static str> {
    if bytes.len() > LIMIT {
        return Err("batch exceeds 256 KiB");
    }
    let batch: Batch = serde_json::from_slice(bytes).map_err(|_| "invalid audit JSON")?;
    if batch.version != 1 || !(1..=256).contains(&batch.records.len()) {
        return Err("expected v1 and 1–256 records");
    }
    let mut ids = HashSet::new();
    let mut results = Vec::new();
    for r in batch.records {
        let p = r.profile_marker.as_str();
        let m = r.missing_marker.as_str();
        if !(1..=64).contains(&r.id.len())
            || !r
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            || !ids.insert(r.id.clone())
        {
            return Err("invalid or duplicate record ID");
        }
        if r.status.is_some_and(|s| !(100..=599).contains(&s))
            || [p, m].iter().any(|v| v.trim().is_empty() || v.len() > 256)
            || p.contains(m)
            || m.contains(p)
        {
            return Err("invalid status or ambiguous markers");
        }
        let (signal, reason) = classify(
            r.status,
            r.blocked || r.redirected,
            r.body.contains(p),
            r.body.contains(m),
        );
        results.push(Finding {
            id: r.id,
            signal,
            reason,
        });
    }
    Ok(serde_json::json!({"schema":"profile-evidence-v1","ownership_verified":false,"results":results}).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exhaustive_decision_table() {
        for code in 100..600 {
            for bits in 0..8 {
                let expected = match (bits, code) {
                    (1, 200) => Signal::Profile,
                    (2, 200 | 404 | 410) => Signal::Missing,
                    _ => Signal::Unknown,
                };
                assert_eq!(
                    classify(Some(code), bits & 4 != 0, bits & 1 != 0, bits & 2 != 0).0,
                    expected
                );
            }
        }
    }
}

#[cfg(test)]
mod batch_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn limits_conflicts_and_redaction() {
        let record = json!({"id":"a","status":200,"body":"secret yes no","profile_marker":"yes","missing_marker":"no","blocked":false,"redirected":false});
        let batch = |rows: Vec<serde_json::Value>| json!({"version":1,"records":rows}).to_string();
        let raw = batch(vec![record.clone()]);
        let report = audit(raw.as_bytes()).expect("valid");
        assert!(report.contains("conflicting_markers") && !report.contains("secret"));
        for bad in [
            batch(vec![]),
            batch(vec![record.clone(), record]),
            raw.replace("yes", "no"),
            raw.replace("200", "600"),
            raw.replace("blocked", "extra"),
            raw.replace("false", "null"),
            raw.replace("\"version\":1", "\"version\":2"),
        ] {
            assert!(audit(bad.as_bytes()).is_err());
        }
        let mut padded = raw.into_bytes();
        padded.resize(LIMIT, b' ');
        assert!(audit(&padded).is_ok());
        padded.push(b' ');
        assert!(audit(&padded).is_err());
    }
}

#[cfg(test)]
#[test]
fn replay_saved_response_shapes() {
    // Use identical markers even when an endpoint has changed its missing message.
    let cases = [
        (200, "profile", "profile"),
        (404, "missing", "missing"),
        (200, "missing", "missing"),
        (200, "sign in", "unknown"),
        (429, "wait", "unknown"),
        (403, "blocked", "unknown"),
        (503, "maintenance", "unknown"),
        (302, "", "unknown"),
        (200, "profile", "profile"),
        (200, "missing", "missing"),
        (200, "no such member", "unknown"),
        (200, "<span id=\"challenge-error-text\">", "unknown"),
        (200, "profile", "profile"),
        (404, "missing", "missing"),
    ];
    let records: Vec<_> = cases
        .iter()
        .enumerate()
        .map(|(i, (status, body, _))| {
            serde_json::json!({
                "id":i.to_string(),"status":status,"body":body,"profile_marker":"profile",
                "missing_marker":"missing","blocked":false,"redirected":false
            })
        })
        .collect();
    let raw = serde_json::json!({"version":1,"records":records}).to_string();
    let response: serde_json::Value =
        serde_json::from_str(&audit(raw.as_bytes()).expect("valid fixtures")).expect("report");
    for (i, (_, _, expected)) in cases.into_iter().enumerate() {
        assert_eq!(response["results"][i]["signal"], expected, "case {i}");
    }
}
