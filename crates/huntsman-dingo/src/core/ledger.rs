#![forbid(unsafe_code)]

use crate::core::domain::EvidenceRecord;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

fn escape_json(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn extract_json_str<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":\"");
    let rest = line.split_once(&needle)?.1;
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerStats {
    pub valid_lines: usize,
    pub malformed_lines: usize,
    pub unique_ids: usize,
}

pub fn format_evidence_ndjson(record: &EvidenceRecord) -> Result<String, &'static str> {
    if !record.is_digest_valid() {
        return Err("evidence record digest must be 64 hex chars");
    }
    Ok(format!(
        "{{\"id\":\"{}\",\"investigation_id\":\"{}\",\"source_id\":\"{}\",\"observed_utc\":{},\"claim_state\":\"{:?}\",\"digest_sha256\":\"{}\"}}",
        escape_json(&record.id.to_string()),
        escape_json(&record.investigation_id.to_string()),
        escape_json(&record.source_id.to_string()),
        record.observed_utc,
        record.claim_state,
        escape_json(&record.digest_sha256),
    ))
}

pub fn append_evidence(path: &Path, record: &EvidenceRecord) -> Result<bool, String> {
    let line = format_evidence_ndjson(record).map_err(str::to_string)?;
    let target_id = escape_json(&record.id.to_string());
    if path.exists() {
        let existing = fs::read_to_string(path).map_err(|e| e.to_string())?;
        if existing
            .lines()
            .any(|l| extract_json_str(l, "id") == Some(target_id.as_str()))
        {
            return Ok(false);
        }
    } else if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        opts.mode(0o600);
    }
    let mut file = opts.open(path).map_err(|e| e.to_string())?;
    writeln!(file, "{line}").map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    Ok(true)
}

pub fn verify_ledger(path: &Path) -> Result<LedgerStats, String> {
    let content = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut valid_lines = 0_usize;
    let mut malformed_lines = 0_usize;
    let mut seen = HashSet::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('{')
            && trimmed.ends_with('}')
            && let Some(id) = extract_json_str(trimmed, "id")
            && let Some(digest) = extract_json_str(trimmed, "digest_sha256")
            && is_sha256_hex(digest)
        {
            valid_lines += 1;
            seen.insert(id.to_string());
        } else {
            malformed_lines += 1;
        }
    }

    Ok(LedgerStats {
        valid_lines,
        malformed_lines,
        unique_ids: seen.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::domain::{ClaimState, TypedId};
    use std::env;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn sample_record(id_val: &str) -> Option<EvidenceRecord> {
        Some(EvidenceRecord {
            id: TypedId::new("ev", id_val).ok()?,
            investigation_id: TypedId::new("inv", "main").ok()?,
            source_id: TypedId::new("src", "abn").ok()?,
            observed_utc: 1_797_724_000,
            claim_state: ClaimState::Corroborated,
            digest_sha256: "b".repeat(64),
        })
    }

    #[test]
    fn append_deduplicates_exact_id_and_verifies_ledger() {
        let Some(rec1) = sample_record("1") else {
            return;
        };
        let Some(rec10) = sample_record("10") else {
            return;
        };
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = env::temp_dir().join(format!("huntsman-ledger-{ts}.ndjson"));
        let _ = fs::remove_file(&path);

        assert_eq!(append_evidence(&path, &rec1).ok(), Some(true));
        assert_eq!(append_evidence(&path, &rec1).ok(), Some(false));
        assert_eq!(append_evidence(&path, &rec10).ok(), Some(true));
        assert_eq!(
            verify_ledger(&path).ok(),
            Some(LedgerStats {
                valid_lines: 2,
                malformed_lines: 0,
                unique_ids: 2,
            })
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn verify_rejects_short_digest_and_malformed_lines() {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = env::temp_dir().join(format!("huntsman-ledger-bad-{ts}.ndjson"));
        let valid_hex = "a".repeat(64);
        let content = format!(
            "{{\"id\":\"ev:1\",\"digest_sha256\":\"{valid_hex}\"}}\n{{\"id\":\"ev:2\",\"digest_sha256\":\"short\"}}\nnot-json\n"
        );
        assert!(fs::write(&path, content).is_ok());
        assert_eq!(
            verify_ledger(&path).ok(),
            Some(LedgerStats {
                valid_lines: 1,
                malformed_lines: 2,
                unique_ids: 1,
            })
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn verify_requires_structural_json_and_top_level_fields() {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = env::temp_dir().join(format!("huntsman-ledger-structure-{ts}.ndjson"));
        let digest = "a".repeat(64);
        let content = [
            format!(r#"{{"id":"ev:1","digest_sha256":"{digest}"}}"#),
            format!(r#"{{ "id" : "ev:2", "digest_sha256" : "{digest}" }}"#),
            format!(r#"{{"id":"ev:3","digest_sha256":"{digest}",}}"#),
            format!(r#"{{"nested":{{"id":"ev:4","digest_sha256":"{digest}"}}}}"#),
            format!(r#"{{"id":"ev:5","id":"ev:6","digest_sha256":"{digest}"}}"#),
            format!(r#"{{"id":"ev:7","digest_sha256":"short","digest_sha256":"{digest}"}}"#),
            format!(r#"["ev:8","{digest}"]"#),
            format!(r#"{{"id":"","digest_sha256":"{digest}"}}"#),
        ]
        .join("\n");
        assert!(fs::write(&path, content).is_ok());
        let result = verify_ledger(&path);
        let _ = fs::remove_file(&path);
        assert_eq!(
            result.ok(),
            Some(LedgerStats {
                valid_lines: 2,
                malformed_lines: 6,
                unique_ids: 2,
            })
        );
    }

    #[test]
    fn append_refuses_malformed_existing_ledger_without_writing() {
        let Some(rec) = sample_record("1") else {
            panic!("valid synthetic record required");
        };
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = env::temp_dir().join(format!("huntsman-ledger-append-{ts}.ndjson"));
        let original = format!(
            r#"{{"nested":{{"id":"ev:1","digest_sha256":"{}"}}}}"#,
            "a".repeat(64)
        );
        assert!(fs::write(&path, &original).is_ok());
        let result = append_evidence(&path, &rec);
        let unchanged = fs::read_to_string(&path).ok();
        let _ = fs::remove_file(&path);
        assert!(result.is_err());
        assert_eq!(unchanged.as_deref(), Some(original.as_str()));
    }

    #[test]
    fn rejects_invalid_digest() {
        let Some(mut rec) = sample_record("bad_digest") else {
            return;
        };
        rec.digest_sha256 = "not-hex".to_string();
        assert!(format_evidence_ndjson(&rec).is_err());
    }
}
