//! Offline comparison of supplied organisation records. Never dereference URLs.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    url: String,
    parent: Option<usize>,
    observed_unix: u64,
    field: String,
    value: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Report {
    organisation: String,
    records: Vec<Record>,
}

fn source_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    if url.len() > 4096 || url.contains('\\') || url.chars().any(char::is_whitespace) {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = match authority.split_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok_and(|n| n > 0) => host,
        Some(_) => return false,
        None => authority,
    };
    host.len() <= 253
        && host.contains('.')
        && !url.chars().any(char::is_control)
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}

fn abn(input: &str) -> Option<String> {
    let digits = input.replace(' ', "");
    if digits.len() != 11 || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let weights = [10, 1, 3, 5, 7, 9, 11, 13, 15, 17, 19];
    let total = digits
        .bytes()
        .zip(weights)
        .map(|(c, w)| i32::from(c - b'0') * w)
        .sum::<i32>();
    ((total - 10) % 89 == 0).then_some(digits)
}

fn lineage(rows: &[Record]) -> Result<Vec<usize>, String> {
    let mut roots = vec![usize::MAX; rows.len()];
    let mut active = vec![false; rows.len()];
    for i in 0..rows.len() {
        let mut path = Vec::new();
        let mut index = i;
        let root = loop {
            let row = rows.get(index).ok_or("missing parent record")?;
            if roots[index] != usize::MAX {
                break roots[index];
            }
            if active[index] {
                return Err(format!("parent cycle at {index}"));
            }
            active[index] = true;
            path.push(index);
            match row.parent {
                Some(next) => index = next,
                None => break index,
            }
        };
        for node in path {
            roots[node] = root;
        }
    }
    Ok(roots)
}

fn analyse(bytes: &[u8]) -> Result<Value, String> {
    let report: Report = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let rows = &report.records;
    if report.organisation.trim().is_empty()
        || report.organisation.len() > 256
        || !(1..=256).contains(&rows.len())
    {
        return Err("expected one named organisation and 1..256 records".into());
    }
    let roots = lineage(rows)?;
    let mut invalid_abns = Vec::new();
    let mut grouped = BTreeMap::<(&str, u64), BTreeSet<String>>::new();
    let mut root_groups = BTreeMap::<(&str, String), BTreeSet<usize>>::new();
    let mut claims = BTreeSet::new();
    let mut duplicates = Vec::new();
    let mut fields = BTreeMap::<&str, BTreeSet<String>>::new();
    for (i, row) in rows.iter().enumerate() {
        if !source_url(&row.url)
            || row.value.len() > 4096
            || row.value.trim().is_empty()
            || !matches!(
                row.field.as_str(),
                "registered_name" | "trading_name" | "abn" | "website" | "business_status"
            )
        {
            return Err(format!("invalid organisation record {i}"));
        }
        if !claims.insert((&row.url, &row.field, &row.value)) {
            duplicates.push(i);
        }
        let key = match row.field.as_str() {
            "abn" => abn(&row.value).unwrap_or_else(|| {
                invalid_abns.push(i);
                row.value.clone()
            }),
            "website" => row.value.clone(),
            _ => row.value.split_whitespace().collect::<Vec<_>>().join(" "),
        };
        fields.entry(&row.field).or_default().insert(key.clone());
        grouped
            .entry((&row.field, row.observed_unix))
            .or_default()
            .insert(key.clone());
        root_groups
            .entry((&row.field, key))
            .or_default()
            .insert(roots[i]);
    }
    let mut timeline: Vec<_> = (0..rows.len()).collect();
    timeline.sort_by_key(|&i| rows[i].observed_unix);
    let differences: Vec<_> = fields
        .iter()
        .filter_map(|(field, values)| (values.len() > 1).then_some(*field))
        .collect();
    let simultaneous: Vec<_> = grouped
        .iter()
        .filter(|(_, values)| values.len() > 1)
        .map(|((field, at), _)| json!({"field": field, "observed_unix": at}))
        .collect();
    let support: Vec<_> = root_groups
        .iter()
        .map(|((field, key), sources)| {
            json!({"field":field, "comparison_value":key, "root_indices":sources,
                "survives_single_root_removal": sources.len() > 1})
        })
        .collect();
    Ok(json!({
        "invalid_abn_indices": invalid_abns,
        "same_time_differences": simultaneous,
        "claim_support": support,
        "input": report,
        "root_by_index": roots,
        "timeline": timeline,
        "repeated_claims": duplicates,
        "fields_with_multiple_values": differences,
        "source_independence": "unknown"
    }))
}

pub(crate) fn run(case: Option<&str>) -> Result<(), String> {
    let mut bytes = Vec::new();
    io::stdin()
        .take(262_145)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 262_144 {
        return Err("input exceeds 256 KiB".into());
    }
    let result = analyse(&bytes)?;
    if let Some(id) = case {
        let case_id = id.parse::<i64>().map_err(|_| "invalid case")?;
        let revision = crate::investigations::with_db(true, |db| save(db, case_id, &bytes))
            .map_err(|e| e.to_string())?;
        eprintln!("Saved revision {revision}");
    }
    println!("{result}");
    Ok(())
}

fn save(db: &rusqlite::Connection, case_id: i64, bytes: &[u8]) -> rusqlite::Result<i64> {
    let tx = db.unchecked_transaction()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS organisation_audits (
            revision INTEGER PRIMARY KEY,
            case_id INTEGER NOT NULL REFERENCES investigations(id),
            stored INTEGER NOT NULL DEFAULT (unixepoch()),
            payload BLOB NOT NULL CHECK(length(payload) BETWEEN 1 AND 262144)
        );
        CREATE INDEX IF NOT EXISTS audit_history ON organisation_audits(case_id,revision);",
    )?;
    let existing_case = tx.query_row(
        "SELECT id FROM investigations WHERE id=?1",
        [case_id],
        |row| row.get::<_, i64>(0),
    )?;
    tx.execute(
        "INSERT INTO organisation_audits(case_id,payload)
         SELECT ?1,?2 WHERE (SELECT payload FROM organisation_audits
         WHERE case_id=?1 ORDER BY revision DESC LIMIT 1) IS NOT ?2",
        rusqlite::params![existing_case, bytes],
    )?;
    let saved = tx.query_row(
        "SELECT max(revision) FROM organisation_audits WHERE case_id=?1",
        [case_id],
        |row| row.get(0),
    )?;
    tx.commit()?;
    Ok(saved)
}

fn history(db: &rusqlite::Connection, case_id: Option<i64>) -> rusqlite::Result<String> {
    if !db.table_exists(None, "organisation_audits")? {
        return Ok("[]".into());
    }
    let mut query = db.prepare(
        "SELECT revision, case_id, stored, payload FROM organisation_audits
         WHERE (?1 IS NULL OR case_id=?1) ORDER BY revision DESC LIMIT 20",
    )?;
    let mut rows = query.query([case_id])?;
    let mut items = Vec::new();
    while let Some(row) = rows.next()? {
        let bytes: Vec<u8> = row.get(3)?;
        let result = analyse(&bytes).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let name = result["input"]["organisation"].as_str().unwrap_or_default();
        items.push(json!({
            "revision": row.get::<_, i64>(0)?,
            "case_id": row.get::<_, i64>(1)?,
            "stored_unix": row.get::<_, i64>(2)?,
            "organisation": name,
            "fields_with_multiple_values": result["fields_with_multiple_values"],
            "same_time_differences": result["same_time_differences"].as_array().map(Vec::len),
            "invalid_abns": result["invalid_abn_indices"].as_array().map(Vec::len),
            "repeats": result["repeated_claims"].as_array().map(Vec::len)
        }));
    }
    Ok(Value::Array(items).to_string())
}

pub(crate) fn recent(case_id: Option<i64>) -> io::Result<String> {
    crate::investigations::with_db(false, |db| history(db, case_id))
}

pub(crate) fn export(case: &str, revision: &str) -> Result<(), String> {
    let case_id = case.parse::<i64>().map_err(|_| "invalid case")?;
    let rev = revision.parse::<i64>().map_err(|_| "invalid revision")?;
    let bytes: Vec<u8> = crate::investigations::with_db(false, |db| {
        db.query_row(
            "SELECT payload FROM organisation_audits WHERE case_id=?1 AND revision=?2",
            [case_id, rev],
            |row| row.get(0),
        )
    })
    .map_err(|e| e.to_string())?;
    use std::io::Write;
    io::stdout().write_all(&bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_and_labels() {
        assert_eq!(abn("51 824 753 556").as_deref(), Some("51824753556"));
        assert_eq!(abn("51 824 753 557"), None);
        assert_eq!(abn("###########"), None);
        assert!(source_url("https://a.example:443/a?x=1&y=2"));
        for url in ["https://[", "https://a.example:bad", "https://x@y.example"] {
            assert!(!source_url(url));
        }
    }

    #[test]
    fn persisted_replay_and_rollback() -> rusqlite::Result<()> {
        let db = rusqlite::Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE investigations(id INTEGER PRIMARY KEY);")?;
        db.execute("INSERT INTO investigations VALUES(1)", [])?;
        let input = json!({"organisation":"Demo","records":[
            {"url":"https://a.example","field":"abn","observed_unix":1,"value":"51 824 753 556"},
            {"url":"https://b.example","field":"abn","observed_unix":1,"value":"51824753556"}
        ]});
        let data = input.to_string();
        assert_eq!(history(&db, None)?, "[]");
        assert!(save(&db, 2, data.as_bytes()).is_err());
        assert_eq!(save(&db, 1, data.as_bytes())?, 1);
        assert_eq!(save(&db, 1, data.as_bytes())?, 1);
        let report = analyse(data.as_bytes()).unwrap();
        assert_eq!(report["fields_with_multiple_values"], json!([]));
        assert_eq!(report["claim_support"][0]["root_indices"], json!([0, 1]));
        assert_eq!(history(&db, Some(2))?, "[]");
        let changed = data.replace("51824753556", "51824753557");
        assert_eq!(save(&db, 1, changed.as_bytes())?, 2);
        let result: Value = serde_json::from_str(&history(&db, Some(1))?).unwrap();
        assert_eq!(result[0]["invalid_abns"], 1);
        assert_eq!(result[0]["same_time_differences"], 1);
        assert_eq!(result[1]["same_time_differences"], 0);
        Ok(())
    }

    #[test]
    fn lineage_and_history() {
        let mut data = json!({
            "organisation": "Synthetic",
            "records": [
                {"url":"https://a.example/?a=1&b=2","observed_unix":2,"field":"abn","value":"A"},
                {"url":"https://a.example/?a=1&b=2","observed_unix":3,"field":"abn","value":"A","parent":0},
                {"url":"https://b.example/","observed_unix":1,"field":"abn","value":"B","parent":1}
            ]
        });
        let out = analyse(data.to_string().as_bytes()).unwrap();
        assert_eq!(out["root_by_index"], json!([0, 0, 0]));
        assert_eq!(out["timeline"], json!([2, 0, 1]));
        assert_eq!(out["repeated_claims"], json!([1]));
        assert_eq!(out["fields_with_multiple_values"], json!(["abn"]));
        assert_eq!(
            out["input"]["records"][0]["url"],
            "https://a.example/?a=1&b=2"
        );
        for parent in [2, 99] {
            data["records"][0]["parent"] = json!(parent);
            assert!(analyse(data.to_string().as_bytes()).is_err());
        }
    }
}
