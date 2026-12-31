#![forbid(unsafe_code)]
use serde::{Deserialize, Serialize};
use serde_json::{Value, json, value::RawValue};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufWriter, Write},
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    artifact: String,
    source: String,
    sha256: String,
}

struct LimitedRows;

impl<'de> serde::de::Visitor<'de> for LimitedRows {
    type Value = Vec<&'de RawValue>;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an array of 1..256 records")
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut rows = Vec::new();
        while let Some(row) = seq.next_element::<&'de RawValue>()? {
            if rows.len() == 256 {
                return Err(serde::de::Error::custom("manifest exceeds 256 records"));
            }
            rows.push(row);
        }
        if rows.is_empty() {
            return Err(serde::de::Error::custom("empty manifest"));
        }
        Ok(rows)
    }
}

fn parse(data: &[u8]) -> serde_json::Result<Vec<&RawValue>> {
    let mut decoder = serde_json::Deserializer::from_slice(data);
    let rows = serde::Deserializer::deserialize_seq(&mut decoder, LimitedRows)?;
    decoder.end()?;
    Ok(rows)
}

fn compare(data: &[u8]) -> Result<Value, String> {
    if data.len() > 65536 {
        return Err("manifest exceeds 65536 bytes".into());
    }
    let raw = parse(data).map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    let mut hashes: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut files: BTreeMap<String, BTreeMap<String, Vec<usize>>> = BTreeMap::new();
    for (i, item) in raw.iter().enumerate() {
        if !item.get().starts_with('{') {
            return Err(format!("record {i}: expected object"));
        }
        let r: Row = serde_json::from_str(item.get()).map_err(|e| format!("record {i}: {e}"))?;
        for label in [&r.artifact, &r.source] {
            if !(1..=64).contains(&label.len())
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            {
                return Err(format!("record {i}: invalid label"));
            }
        }
        if r.sha256.len() != 64 || !r.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("record {i}: invalid SHA-256"));
        }
        let h = r.sha256.to_ascii_lowercase();
        hashes.entry(h.clone()).or_default().push(i);
        files
            .entry(r.artifact.clone())
            .or_default()
            .entry(h)
            .or_default()
            .push(i);
        rows.push(r);
    }
    let matches: Vec<_> = hashes
        .into_iter()
        .filter(|(_, v)| v.len() > 1)
        .map(|(h, v)| {
            let labels: BTreeSet<_> = v.iter().map(|&i| &rows[i].source).collect();
            json!({"sha256":h,"rows":v,"source_labels":labels})
        })
        .collect();
    let conflicts: Vec<_> = files
        .into_iter()
        .filter(|(_, v)| v.len() > 1)
        .map(|(a, v)| json!({"artifact":a,"variants":v}))
        .collect();
    Ok(
        json!({"records":rows,"digest_matches":matches,"artifact_conflicts":conflicts,"network_checked":false,"source_independence_verified":false,"meaning":"Matching declared digests are not proof of provenance or independent corroboration."}),
    )
}
fn emit(out: impl Write, result: &Value) -> io::Result<()> {
    let mut writer = BufWriter::new(out);
    serde_json::to_writer(&mut writer, result)?;
    writer.flush()
}

mod cli;
mod report;
mod web;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    cli::run(std::env::args_os().skip(1), io::stdin(), io::stdout())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parity() {
        assert_eq!(
            compare(include_bytes!("fixtures/case.json")).expect("valid comparison fixture"),
            serde_json::from_str::<Value>(include_str!("fixtures/expected.json"))
                .expect("valid expected fixture")
        )
    }
    #[test]
    fn boundaries() {
        let r = json!({"artifact":"x","source":"z","sha256":"a".repeat(64)});
        for n in [0, 1, 256, 257] {
            assert_eq!(
                compare(json!(vec![&r; n]).to_string().as_bytes()).is_ok(),
                (1..=256).contains(&n)
            )
        }
        let mut data = json!([r]).to_string().into_bytes();
        data.resize(65536, b' ');
        assert!(compare(&data).is_ok());
        data.push(b' ');
        assert!(compare(&data).is_err());
    }
    #[test]
    fn rejects() {
        let h = "a".repeat(64);
        for s in [
            r#"[{"artifact":"a","source":"z","source":"b","sha256":"H"}]"#,
            r#"[["a","z","H"]]"#,
            r#"[{"artifact":"../","source":"b","sha256":"H"}]"#,
            r#"[{"artifact":"a","source":"b","sha256":"0"}]"#,
            r#"[{"artifact":"a","source":"b","sha256":"H","extra":0}]"#,
        ] {
            assert!(compare(s.replace('H', &h).as_bytes()).is_err())
        }
        assert!(compare(&[255]).is_err());
    }
    #[test]
    fn flush_failure_is_reported() {
        struct FailFlush;
        impl Write for FailFlush {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Err(io::Error::other("flush failed"))
            }
        }
        assert!(emit(FailFlush, &Value::Null).is_err());
    }

    #[test]
    fn repeated_source_counts_once() {
        let row = json!({"artifact":"x","source":"Z","sha256":"F".repeat(64)});
        let data = json!([row, row]).to_string();
        let result = compare(data.as_bytes()).expect("valid repeated-source fixture");
        assert_eq!(result["digest_matches"][0]["source_labels"], json!(["Z"]));
        assert_eq!(result["artifact_conflicts"], json!([]));
        let mut output = Vec::new();
        emit(&mut output, &result).expect("write to memory succeeds");
        assert_eq!(
            serde_json::from_slice::<Value>(&output).expect("emitted JSON is valid"),
            result
        );
    }

    #[test]
    fn label_limits() {
        for n in [0, 1, 64, 65] {
            let row = json!({"artifact":"_".repeat(n),"source":"z","sha256":"a".repeat(64)});
            let data = json!([row]).to_string();
            assert_eq!(compare(data.as_bytes()).is_ok(), (1..=64).contains(&n));
        }
    }
    #[test]
    fn stop_before_invalid_tail() {
        let input = format!("[{}broken]", "0,".repeat(257));
        let err = parse(input.as_bytes()).expect_err("excess records must be rejected");
        assert!(err.to_string().contains("exceeds 256"));
    }

    #[test]
    fn reject_trailing_data() {
        assert!(parse(b"[{}] []").is_err());
        assert!(parse(b"[{}]  ").is_ok());
    }

    #[test]
    fn compare_retained_entries() {
        let input = format!("[{}0]", "0,".repeat(32766));
        let old: Vec<&RawValue> = serde_json::from_str(&input).expect("valid historical fixture");
        assert_eq!(old.len(), 32767);
        assert!(parse(input.as_bytes()).is_err());
        println!(
            "old entries {}, old slot bytes {}, new entry limit 256, slot size {}",
            old.len(),
            std::mem::size_of_val(old.as_slice()),
            std::mem::size_of::<&RawValue>()
        );
    }
}
