use crate::investigations::with_db;
use huntsman_dingo::core::domain::TypedId;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Read};

const LIMIT: u64 = 65536;
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS hd_incident_v1(
 seq INTEGER PRIMARY KEY,
 investigation INTEGER NOT NULL REFERENCES investigations(id),
 provider TEXT NOT NULL, incident TEXT NOT NULL, observation TEXT NOT NULL,
 acquired INTEGER NOT NULL DEFAULT(unixepoch()),
 UNIQUE(investigation,provider,incident,observation)
);";

#[derive(Serialize)]
struct Observation {
    incident: String,
    breach_date: String,
    provider_verified: bool,
    categories: Vec<String>,
    ignored_fields: usize,
    parser: &'static str,
}

trait Adapter {
    const PROVIDER: &'static str;
    fn parse(bytes: &[u8]) -> Result<Observation, &'static str>;
}

struct Hibp;
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Breach {
    name: String,
    breach_date: String,
    is_verified: bool,
    data_classes: Vec<String>,
    #[serde(flatten)]
    other: std::collections::BTreeMap<String, serde::de::IgnoredAny>,
}

fn valid_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !b
            .iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return false;
    }
    let year = s[..4].parse::<u32>().unwrap_or_default();
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let max = match &s[5..7] {
        "02" => 28 + u8::from(leap),
        "04" | "06" | "09" | "11" => 30,
        "01" | "03" | "05" | "07" | "08" | "10" | "12" => 31,
        _ => return false,
    };
    year > 0 && (1..=max).contains(&s[8..].parse::<u8>().unwrap_or_default())
}

impl Adapter for Hibp {
    const PROVIDER: &'static str = "hibp-v3";
    fn parse(bytes: &[u8]) -> Result<Observation, &'static str> {
        let mut v: Breach = serde_json::from_slice(bytes).map_err(|_| "invalid schema")?;
        TypedId::new("incident", &v.name)?;
        if v.name.trim() != v.name || !valid_date(&v.breach_date) {
            return Err("invalid identifier or date");
        }
        if v.data_classes.is_empty()
            || v.data_classes.len() > 64
            || v.data_classes.iter().any(|c| {
                !matches!(
                    c.as_str(),
                    "Email addresses"
                        | "Passwords"
                        | "Usernames"
                        | "Names"
                        | "Phone numbers"
                        | "IP addresses"
                        | "Dates of birth"
                        | "Physical addresses"
                )
            })
        {
            return Err("unsupported data classes");
        }
        v.data_classes.sort();
        v.data_classes.dedup();
        Ok(Observation {
            incident: v.name,
            breach_date: v.breach_date,
            provider_verified: v.is_verified,
            categories: v.data_classes,
            ignored_fields: v.other.len(),
            parser: "hibp-v3/1",
        })
    }
}

#[derive(Default, Serialize)]
struct Stats {
    inserted: usize,
    duplicates: usize,
    rejected: usize,
    ignored_fields: usize,
}

fn ingest<A: Adapter>(
    db: &Connection,
    case_id: i64,
    mut input: impl BufRead,
) -> rusqlite::Result<Stats> {
    db.execute_batch("PRAGMA foreign_keys=ON;")?;
    db.query_row(
        "SELECT id FROM investigations WHERE id=?1",
        [case_id],
        |_| Ok(()),
    )?;
    db.execute_batch(SCHEMA)?;
    let mut stats = Stats::default();
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        let mut n = input
            .by_ref()
            .take(LIMIT + 1)
            .read_until(b'\n', &mut bytes)
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        if n == 0 {
            break;
        }
        if n as u64 > LIMIT {
            stats.rejected += 1;
            while n > 0 && !bytes.ends_with(b"\n") {
                bytes.clear();
                n = input
                    .by_ref()
                    .take(LIMIT)
                    .read_until(b'\n', &mut bytes)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?;
            }
            continue;
        }
        let obs = match A::parse(&bytes) {
            Ok(obs) => obs,
            Err(reason) => {
                eprintln!(
                    "line {}: {reason}",
                    stats.inserted + stats.duplicates + stats.rejected + 1
                );
                stats.rejected += 1;
                continue;
            }
        };
        stats.ignored_fields += obs.ignored_fields;
        let json = serde_json::to_string(&obs).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let count = db.execute(
            "INSERT INTO hd_incident_v1(investigation,provider,incident,observation)
             VALUES(?1,?2,?3,?4) ON CONFLICT DO NOTHING",
            params![case_id, A::PROVIDER, obs.incident, json],
        )?;
        stats.inserted += count;
        stats.duplicates += 1 - count;
    }
    Ok(stats)
}

pub fn import(id: &str) -> Result<(), String> {
    let id = id.parse::<i64>().map_err(|_| "invalid investigation")?;
    let stats = with_db(true, |db| ingest::<Hibp>(db, id, io::stdin().lock()))
        .map_err(|e| e.to_string())?;
    println!("{}", serde_json::json!(stats));
    if stats.rejected > 0 {
        return Err("partial import: rejected records".into());
    }
    Ok(())
}

pub fn recent() -> io::Result<String> {
    with_db(false, |db| {
        let mut stmt = db.prepare(
            "SELECT investigation,provider,acquired,observation FROM hd_incident_v1
             ORDER BY seq DESC LIMIT 50",
        )?;
        let rows = stmt.query_map([], |r| {
            let record: serde_json::Value = serde_json::from_str(&r.get::<_, String>(3)?)
                .map_err(|_| rusqlite::Error::InvalidQuery)?;
            Ok(serde_json::json!({
                "investigation": r.get::<_, i64>(0)?,
                "provider": r.get::<_, String>(1)?,
                "acquired": r.get::<_, i64>(2)?,
                "record": record
            }))
        })?;
        Ok(serde_json::Value::Array(rows.collect::<rusqlite::Result<Vec<_>>>()?).to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_and_isolation() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE investigations(id INTEGER PRIMARY KEY); INSERT INTO investigations VALUES(1),(2);")?;
        let row = r#"{"Name":"Example","BreachDate":"2024-02-29","IsVerified":true,"DataClasses":["Passwords","Names"],"Token":"never-store"}"#;
        let input = format!("{}\n{row}\nbad\n{row}\n", "a".repeat(70000));
        let s = ingest::<Hibp>(&db, 1, input.as_bytes())?;
        assert_eq!(
            (s.inserted, s.duplicates, s.rejected, s.ignored_fields),
            (1, 1, 2, 2)
        );
        assert_eq!(ingest::<Hibp>(&db, 1, row.as_bytes())?.duplicates, 1);
        assert_eq!(ingest::<Hibp>(&db, 2, row.as_bytes())?.inserted, 1);
        assert!(ingest::<Hibp>(&db, 3, row.as_bytes()).is_err());
        let json: String =
            db.query_row("SELECT observation FROM hd_incident_v1", [], |r| r.get(0))?;
        assert!(!json.contains("never-store"));
        assert!(!valid_date("2023-02-29"));
        assert!(Hibp::parse(row.replace("Names", "unknown").as_bytes()).is_err());
        Ok(())
    }
}
