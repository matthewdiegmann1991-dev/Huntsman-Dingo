#![forbid(unsafe_code)]

use crate::core::domain::EvidenceRecord;
use rusqlite::{Connection, TransactionBehavior};
use std::collections::{HashMap, hash_map::Entry};
use std::fs::{self, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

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

#[derive(serde::Deserialize)]
struct LedgerFields {
    id: String,
    digest_sha256: String,
}

fn parse_ledger_fields(line: &str) -> Option<LedgerFields> {
    // A JSON array can deserialize positionally into a struct; require an object.
    if !line.trim_start().starts_with('{') {
        return None;
    }
    let fields: LedgerFields = serde_json::from_str(line).ok()?;
    if fields.id.trim().is_empty() || !is_sha256_hex(&fields.digest_sha256) {
        return None;
    }
    Some(fields)
}

fn register_digest(
    seen: &mut HashMap<String, String>,
    fields: LedgerFields,
    line_number: usize,
) -> Result<(), String> {
    match seen.entry(fields.id) {
        Entry::Vacant(entry) => {
            entry.insert(fields.digest_sha256);
        }
        Entry::Occupied(entry) => {
            if !entry.get().eq_ignore_ascii_case(&fields.digest_sha256) {
                return Err(format!("conflicting ledger digest at line {line_number}"));
            }
        }
    }
    Ok(())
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

// SQLite's immediate transaction serializes writers across processes.
// The NDJSON ledger stays unchanged; the sidecar is only a lock database.
fn lock_database_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".lock.sqlite3");
    PathBuf::from(name)
}

pub fn append_evidence(path: &Path, record: &EvidenceRecord) -> Result<bool, String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let lock_path = lock_database_path(path);
    // Create the lock database with private permissions before SQLite opens it.
    // Never truncate an existing database: other processes may hold its locks.
    let mut options = OpenOptions::new();
    options.write(true).create(true);
    #[cfg(unix)]
    options.mode(0o600);
    let _lock_file = options.open(&lock_path).map_err(|e| e.to_string())?;
    let mut lock = Connection::open(&lock_path).map_err(|e| e.to_string())?;
    lock.busy_timeout(Duration::from_secs(30))
        .map_err(|e| e.to_string())?;
    let transaction = lock
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let result = append_evidence_locked(path, record)?;
    transaction.commit().map_err(|e| e.to_string())?;
    Ok(result)
}

fn append_evidence_locked(path: &Path, record: &EvidenceRecord) -> Result<bool, String> {
    let line = format_evidence_ndjson(record).map_err(str::to_string)?;
    let target_id = record.id.to_string();
    let needs_separator = if path.exists() {
        let existing = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut seen = HashMap::new();
        for (index, row) in existing.lines().enumerate() {
            if row.trim().is_empty() {
                continue;
            }
            let fields = parse_ledger_fields(row)
                .ok_or_else(|| format!("malformed ledger record at line {}", index + 1))?;
            register_digest(&mut seen, fields, index + 1)?;
        }
        if let Some(digest) = seen.get(&target_id) {
            if !digest.eq_ignore_ascii_case(&record.digest_sha256) {
                return Err("conflicting digest for existing ledger id".into());
            }
            return Ok(false);
        }
        !existing.is_empty() && !existing.ends_with('\n')
    } else {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        false
    };

    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        opts.mode(0o600);
    }
    let mut file = opts.open(path).map_err(|e| e.to_string())?;
    let separator = if needs_separator { "\n" } else { "" };
    writeln!(file, "{separator}{line}").map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    Ok(true)
}

pub fn verify_ledger(path: &Path) -> Result<LedgerStats, String> {
    let content = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut valid_lines = 0_usize;
    let mut malformed_lines = 0_usize;
    let mut seen = HashMap::new();

    for (index, line) in content.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(fields) = parse_ledger_fields(trimmed) {
            valid_lines += 1;
            register_digest(&mut seen, fields, index + 1)?;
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
    fn append_preserves_valid_unterminated_line_and_decoded_id() {
        let Some(record) = sample_record("2") else {
            panic!("valid synthetic record required");
        };
        let Some(duplicate) = sample_record("1") else {
            panic!("valid synthetic record required");
        };
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = env::temp_dir().join(format!("huntsman-ledger-boundary-{ts}.ndjson"));
        let original = format!(
            r#"{{ "id" : "ev:1", "digest_sha256" : "{}" }}"#,
            "b".repeat(64)
        );
        assert!(fs::write(&path, &original).is_ok());
        assert_eq!(append_evidence(&path, &duplicate).ok(), Some(false));
        assert_eq!(append_evidence(&path, &record).ok(), Some(true));
        let content = fs::read_to_string(&path).ok();
        let result = verify_ledger(&path).ok();
        let _ = fs::remove_file(&path);
        assert!(content.is_some_and(|text| text.starts_with(&format!("{original}\n"))));
        assert_eq!(
            result,
            Some(LedgerStats {
                valid_lines: 2,
                malformed_lines: 0,
                unique_ids: 2,
            })
        );
    }

    #[test]
    fn append_rejects_same_id_with_different_digest() {
        let Some(record) = sample_record("conflict") else {
            panic!("valid synthetic record required");
        };
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = env::temp_dir().join(format!("huntsman-ledger-conflict-{ts}.ndjson"));
        assert_eq!(append_evidence(&path, &record).ok(), Some(true));
        let original = fs::read(&path).ok();
        let mut candidate = record.clone();
        candidate.digest_sha256 = "B".repeat(64);
        let identical_digest = append_evidence(&path, &candidate);
        candidate.digest_sha256 = "c".repeat(64);
        let conflict = append_evidence(&path, &candidate);
        let after = fs::read(&path).ok();
        let _ = fs::remove_file(&path);
        assert_eq!(identical_digest.ok(), Some(false));
        assert!(conflict.is_err());
        assert!(original.is_some());
        assert_eq!(original, after);
    }

    #[test]
    fn existing_digest_conflict_blocks_verification_and_append() {
        let Some(record) = sample_record("other") else {
            panic!("valid synthetic record required");
        };
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = env::temp_dir().join(format!("huntsman-ledger-existing-conflict-{ts}.ndjson"));
        let original = format!(
            "{{\"id\":\"ev:1\",\"digest_sha256\":\"{}\"}}\n{{\"id\":\"ev:1\",\"digest_sha256\":\"{}\"}}\n",
            "a".repeat(64),
            "b".repeat(64)
        );
        assert!(fs::write(&path, &original).is_ok());
        let verification = verify_ledger(&path);
        let append_result = append_evidence(&path, &record);
        let after = fs::read_to_string(&path).ok();
        let _ = fs::remove_file(&path);
        assert!(verification.is_err());
        assert!(append_result.is_err());
        assert_eq!(after.as_deref(), Some(original.as_str()));
    }

    #[test]
    fn rejects_invalid_digest() {
        let Some(mut rec) = sample_record("bad_digest") else {
            return;
        };
        rec.digest_sha256 = "not-hex".to_string();
        assert!(format_evidence_ndjson(&rec).is_err());
    }
    #[test]
    fn concurrent_duplicate_ids_are_serialized() {
        use std::sync::{Arc, Barrier};
        let Some(record) = sample_record("concurrent") else {
            panic!("synthetic evidence ID invalid");
        };
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = env::temp_dir().join(format!(
            "huntsman-ledger-race-{}-{ts}.ndjson",
            std::process::id()
        ));
        let barrier = Arc::new(Barrier::new(8));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let path = path.clone();
                let record = record.clone();
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    append_evidence(&path, &record)
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|handle| handle.join()).collect();
        assert_eq!(
            results
                .iter()
                .filter(|result| matches!(result, Ok(Ok(true))))
                .count(),
            1
        );
        assert_eq!(
            results
                .iter()
                .filter(|result| matches!(result, Ok(Ok(false))))
                .count(),
            7
        );
        assert_eq!(
            verify_ledger(&path).ok(),
            Some(LedgerStats {
                valid_lines: 1,
                malformed_lines: 0,
                unique_ids: 1,
            })
        );
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(lock_database_path(&path));
    }

    #[test]
    fn concurrent_distinct_ids_are_all_preserved() {
        use std::sync::{Arc, Barrier};
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = env::temp_dir().join(format!(
            "huntsman-ledger-distinct-{}-{ts}.ndjson",
            std::process::id()
        ));
        let barrier = Arc::new(Barrier::new(8));
        let handles: Vec<_> = (0..8)
            .map(|index| {
                let path = path.clone();
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    let record = sample_record(&format!("distinct{index}"))
                        .ok_or("invalid synthetic record")?;
                    barrier.wait();
                    append_evidence(&path, &record)
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|handle| handle.join()).collect();
        assert_eq!(
            results
                .iter()
                .filter(|result| matches!(result, Ok(Ok(true))))
                .count(),
            8
        );
        assert_eq!(
            verify_ledger(&path).ok(),
            Some(LedgerStats {
                valid_lines: 8,
                malformed_lines: 0,
                unique_ids: 8,
            })
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(lock_database_path(&path))
                .map(|metadata| metadata.permissions().mode() & 0o777);
            assert_eq!(mode.ok(), Some(0o600));
        }
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(lock_database_path(&path));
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
