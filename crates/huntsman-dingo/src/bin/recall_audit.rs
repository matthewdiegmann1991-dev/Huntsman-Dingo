//! Offline audit of ordered openFDA enforcement pages read from standard input.
use ring::digest::{SHA256, digest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::{self, Read, Write};
use std::process::ExitCode;

const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_ROWS: usize = 10_000;

#[derive(Deserialize)]
struct Page {
    meta: Meta,
    results: Vec<Record>,
}

#[derive(Deserialize)]
struct Meta {
    last_updated: String,
    results: Window,
}

#[derive(Deserialize)]
struct Window {
    skip: usize,
    limit: usize,
    total: usize,
}

#[derive(Deserialize)]
struct Record {
    recall_number: String,
    event_id: String,
}

#[derive(Debug, Serialize)]
struct Summary {
    input_sha256: String,
    last_updated: String,
    pages: usize,
    recall_numbers: usize,
    events: usize,
}

fn audit(reader: impl Read) -> Result<Summary, &'static str> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "input read failed")?;
    if bytes.len() > MAX_BYTES {
        return Err("input exceeds 4 MiB");
    }
    let mut recalls = BTreeSet::new();
    let mut events = BTreeSet::new();
    let mut snapshot = None;
    let mut pages = 0;
    for item in serde_json::Deserializer::from_slice(&bytes).into_iter::<Page>() {
        let page = item.map_err(|_| "invalid enforcement page")?;
        let window = page.meta.results;
        let date = page.meta.last_updated;
        if date.len() != 10 || chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d").is_err() {
            return Err("invalid update date");
        }
        if window.total > MAX_ROWS {
            return Err("row budget exceeded");
        }
        let key = (date, window.total);
        if snapshot.as_ref().is_some_and(|prior| prior != &key) {
            return Err("update date or total changed");
        }
        snapshot = Some(key);
        if window.skip != recalls.len()
            || window.limit == 0
            || page.results.len() > window.limit
            || page.results.is_empty() && (pages != 0 || window.total != 0)
            || window.skip + page.results.len() > window.total
        {
            return Err("invalid or overlapping page window");
        }
        for row in page.results {
            let number = row.recall_number;
            let event = row.event_id;
            if !(1..=64).contains(&number.len())
                || !number
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                || !number.bytes().any(|b| b.is_ascii_digit())
                || !(1..=32).contains(&event.len())
                || !event.bytes().all(|b| b.is_ascii_digit())
            {
                return Err("invalid record identifier");
            }
            if !recalls.insert(number) {
                return Err("duplicate recall number");
            }
            events.insert(event);
        }
        pages += 1;
    }
    let (last_updated, total) = snapshot.ok_or("missing input")?;
    if recalls.len() != total {
        return Err("incomplete result set");
    }
    let mut input_sha256 = String::with_capacity(64);
    for byte in digest(&SHA256, &bytes).as_ref() {
        use std::fmt::Write;
        write!(input_sha256, "{byte:02x}").map_err(|_| "digest formatting failed")?;
    }
    Ok(Summary {
        input_sha256,
        last_updated,
        pages,
        recall_numbers: total,
        events: events.len(),
    })
}

fn run() -> Result<(), &'static str> {
    if std::env::args_os().len() != 1 {
        return Err("usage: recall_audit < pages.json");
    }
    let summary = audit(io::stdin().lock())?;
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, &summary).map_err(|_| "output failed")?;
    out.write_all(b"\n").map_err(|_| "output failed")
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("recall_audit: {reason}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page(skip: usize, total: usize, pairs: &[(&str, &str)]) -> String {
        let rows: Vec<_> = pairs
            .iter()
            .map(|(n, e)| json!({"recall_number": n, "event_id": e}))
            .collect();
        json!({
            "meta": {
                "last_updated": "2024-02-29",
                "results": {"skip": skip, "total": total, "limit": 100}
            },
            "results": rows
        })
        .to_string()
    }

    #[test]
    fn groups_across_pages_without_exposing_identifiers() {
        let a = page(0, 3, &[("A-1", "5"), ("A-2", "7")]);
        let b = page(2, 3, &[("A-3", "5")]);
        let data = format!("{a}\n{b}");
        let s = audit(data.as_bytes()).expect("complete pages");
        assert_eq!((s.pages, s.recall_numbers, s.events), (2, 3, 2));
        assert_eq!(s.input_sha256.len(), 64);
        let output = serde_json::to_string(&s).expect("summary");
        assert!(!output.contains("A-1"));
    }

    #[test]
    fn rejects_replay_gaps_and_drift() {
        let a = page(0, 2, &[("X1", "1")]);
        let b = page(1, 2, &[("X2", "2")]);
        assert!(audit(a.as_bytes()).is_err());
        for tail in [
            a.clone(),
            page(2, 2, &[("X2", "2")]),
            page(1, 2, &[("X1", "2")]),
            page(1, 3, &[("X2", "2"), ("X3", "3")]),
            b.replace("2024-02-29", "2024-02-28"),
        ] {
            assert!(audit(format!("{a}{tail}").as_bytes()).is_err());
        }
    }

    #[test]
    fn distinguishes_empty_results_from_errors() {
        let empty = page(0, 0, &[]);
        assert_eq!(audit(empty.as_bytes()).expect("empty page").events, 0);
        assert!(audit(b"".as_slice()).is_err());
        assert!(audit(br#"{"error":"failed"}"#.as_slice()).is_err());
        assert!(audit(format!("{empty}garbage").as_bytes()).is_err());
        assert!(audit(format!("{empty}{empty}").as_bytes()).is_err());
    }

    #[test]
    fn rejects_invalid_ids_dates_and_budgets() {
        for input in [
            page(0, 1, &[("X1", "")]),
            page(0, 1, &[("X1", " 2")]),
            page(0, 1, &[("X\n1", "2")]),
            page(0, 0, &[]).replace("2024-02-29", "2023-02-29"),
            page(0, MAX_ROWS + 1, &[]),
        ] {
            assert!(audit(input.as_bytes()).is_err());
        }
        let mut bytes = page(0, 0, &[]).into_bytes();
        bytes.resize(MAX_BYTES, b' ');
        assert!(audit(bytes.as_slice()).is_ok());
        bytes.push(b' ');
        assert!(audit(bytes.as_slice()).is_err());
    }

    #[test]
    fn skewed_event_counts_and_exact_input_hash() {
        let mut data = String::from(
            r#"{"meta":{"last_updated":"2024-03-01","results":{"skip":0,"limit":100,"total":26}},"results":["#,
        );
        for i in 0..26 {
            if i > 0 {
                data.push(',');
            }
            let event = match i {
                0..=19 => 1,
                20..=24 => 2,
                _ => 3,
            };
            data.push_str(&format!(
                r#"{{"recall_number":"R-{i}","event_id":"{event}"}}"#
            ));
        }
        data.push_str("]}");
        let summary = audit(data.as_bytes()).expect("valid synthetic page");
        assert_eq!((summary.recall_numbers, summary.events), (26, 3));
        assert_eq!(
            summary.input_sha256,
            "071aa4ca671456ca97483edef9b91ff36644e01fefa442d04827b1de37a1b08d"
        );
    }
}
