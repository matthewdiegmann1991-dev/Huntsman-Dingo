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

fn analyse(bytes: &[u8]) -> Result<Value, String> {
    let report: Report = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let rows = &report.records;
    if report.organisation.trim().is_empty() || !(1..=256).contains(&rows.len()) {
        return Err("expected one named organisation and 1..256 records".into());
    }
    let mut roots = Vec::new();
    let mut claims = BTreeSet::new();
    let mut duplicates = Vec::new();
    let mut fields = BTreeMap::<&str, BTreeSet<&str>>::new();
    for (i, row) in rows.iter().enumerate() {
        let host = row
            .url
            .strip_prefix("https://")
            .and_then(|s| s.split(['/', '?', '#']).next())
            .unwrap_or_default();
        if host.is_empty()
            || host.contains('@')
            || row.url.chars().any(char::is_whitespace)
            || row.value.trim().is_empty()
            || !matches!(
                row.field.as_str(),
                "registered_name" | "trading_name" | "abn" | "website" | "business_status"
            )
        {
            return Err(format!("invalid organisation record {i}"));
        }
        let mut seen = BTreeSet::new();
        let mut index = i;
        loop {
            if !seen.insert(index) {
                return Err(format!("parent cycle at {index}"));
            }
            let source = rows.get(index).ok_or("missing parent record")?;
            match source.parent {
                Some(next) => index = next,
                None => {
                    roots.push(index);
                    break;
                }
            }
        }
        if !claims.insert((&row.url, &row.field, &row.value)) {
            duplicates.push(i);
        }
        fields.entry(&row.field).or_default().insert(&row.value);
    }
    let mut timeline: Vec<_> = (0..rows.len()).collect();
    timeline.sort_by_key(|&i| rows[i].observed_unix);
    let differences: Vec<_> = fields
        .iter()
        .filter_map(|(field, values)| (values.len() > 1).then_some(*field))
        .collect();
    Ok(json!({
        "input": report,
        "root_by_index": roots,
        "timeline": timeline,
        "repeated_claims": duplicates,
        "fields_with_multiple_values": differences,
        "source_independence": "unknown"
    }))
}

pub(crate) fn run() -> Result<(), String> {
    let mut bytes = Vec::new();
    io::stdin()
        .take(262_145)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 262_144 {
        return Err("input exceeds 256 KiB".into());
    }
    println!("{}", analyse(&bytes)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
