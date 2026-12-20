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
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<Scope>,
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
            scope: None,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Exposure {
    Unknown,
    Exposed,
    Clear,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Remediation {
    Unknown,
    Open,
    Resolved,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    organisation: String,
    service: String,
    account: Exposure,
    domain: Exposure,
    remediation: Remediation,
    report: String,
    revision: u32,
}

struct Owned;

impl Adapter for Owned {
    const PROVIDER: &'static str = "owned-v1";

    fn parse(bytes: &[u8]) -> Result<Observation, &'static str> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Report {
            schema: String,
            incident: String,
            date: String,
            scope: Scope,
        }
        let text = std::str::from_utf8(bytes)
            .map_err(|_| "invalid UTF-8")?
            .trim_end_matches(['\r', '\n']);
        let r = if text.trim_start().starts_with('{') {
            serde_json::from_str::<Report>(text).map_err(|_| "invalid owned JSON")?
        } else {
            if text.contains(['"', '\r', '\n']) {
                return Err("unsupported quoting");
            }
            let sep = if text.starts_with("owned-v1\t") {
                '\t'
            } else {
                ','
            };
            let mut fields = text.split(sep);
            let mut next = || fields.next().ok_or("missing column");
            let report = Report {
                schema: next()?.into(),
                incident: next()?.into(),
                date: next()?.into(),
                scope: Scope {
                    organisation: next()?.into(),
                    service: next()?.into(),
                    account: exposure(next()?)?,
                    domain: exposure(next()?)?,
                    remediation: match next()? {
                        "open" => Remediation::Open,
                        "resolved" => Remediation::Resolved,
                        "unknown" => Remediation::Unknown,
                        _ => return Err("invalid remediation"),
                    },
                    report: next()?.into(),
                    revision: next()?.parse().map_err(|_| "invalid revision")?,
                },
            };
            if fields.next().is_some() {
                return Err("extra column");
            }
            report
        };
        if r.schema != "owned-v1" || !valid_date(&r.date) || r.scope.revision == 0 {
            return Err("invalid schema, date or revision");
        }
        for id in [
            &r.incident,
            &r.scope.organisation,
            &r.scope.service,
            &r.scope.report,
        ] {
            TypedId::new("alias", id)?;
            if id.trim() != id {
                return Err("invalid alias");
            }
        }
        Ok(Observation {
            incident: r.incident,
            breach_date: r.date,
            provider_verified: false,
            categories: vec!["Owned exposure assessment".into()],
            ignored_fields: 0,
            parser: "owned-v1/1",
            scope: Some(r.scope),
        })
    }
}

fn exposure(s: &str) -> Result<Exposure, &'static str> {
    match s {
        "unknown" => Ok(Exposure::Unknown),
        "exposed" => Ok(Exposure::Exposed),
        "clear" => Ok(Exposure::Clear),
        _ => Err("invalid exposure"),
    }
}

fn relationships(record: &serde_json::Value) -> Option<Vec<String>> {
    let scope = record.get("scope")?;
    let seed = TypedId::new("incident", record["incident"].as_str()?).ok()?;
    let mut graph = huntsman_dingo::core::graph::EntityGraph::new();
    for kind in ["organisation", "service", "report"] {
        let target = TypedId::new(kind, scope[kind].as_str()?).ok()?;
        graph.add_observation(seed.clone(), target, "reported_for", "", false, false);
    }
    Some(graph.expand_bfs(&seed, 1, 4).visited)
}

// Frame a JSON catalogue without materialising the array. Only commit a
// completed element after seeing its delimiter. Schema errors are per item.
fn catalogue(
    input: impl BufRead,
    mut consume: impl FnMut(&[u8]) -> rusqlite::Result<()>,
) -> rusqlite::Result<()> {
    let mut bytes = Vec::new();
    let mut started = false;
    let mut done = false;
    let mut empty = true;
    let mut quoted = false;
    let mut escaped = false;
    let mut stack = Vec::new();
    for byte in input.bytes() {
        let b = byte.map_err(|_| rusqlite::Error::InvalidQuery)?;
        if !quoted && bytes.is_empty() && matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
            continue;
        }
        if done {
            return Err(rusqlite::Error::InvalidQuery);
        }
        if !started {
            if b != b'[' {
                return Err(rusqlite::Error::InvalidQuery);
            }
            started = true;
            continue;
        }
        if !quoted && stack.is_empty() && matches!(b, b',' | b']') {
            if !bytes.is_empty() {
                consume(&bytes)?;
                bytes.clear();
            } else if !empty || b != b']' {
                return Err(rusqlite::Error::InvalidQuery);
            }
            empty = false;
            done = b == b']';
            continue;
        }
        if quoted {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                quoted = false;
            }
        } else {
            match b {
                b'"' => quoted = true,
                b'[' => stack.push(b']'),
                b'{' => stack.push(b'}'),
                b']' | b'}' if stack.pop() != Some(b) => return Err(rusqlite::Error::InvalidQuery),
                _ => {}
            }
        }
        if stack.len() > 96 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        if bytes.len() <= LIMIT as usize {
            bytes.push(b);
        }
    }
    if !done {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(())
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
    input: impl BufRead,
) -> rusqlite::Result<Stats> {
    stream::<A>(db, case_id, input, false)
}

fn stream<A: Adapter>(
    db: &Connection,
    case_id: i64,
    mut input: impl BufRead,
    array: bool,
) -> rusqlite::Result<Stats> {
    db.execute_batch("PRAGMA foreign_keys=ON;")?;
    db.query_row(
        "SELECT id FROM investigations WHERE id=?1",
        [case_id],
        |_| Ok(()),
    )?;
    db.execute_batch(SCHEMA)?;
    let mut stats = Stats::default();
    let mut accept = |bytes: &[u8]| -> rusqlite::Result<()> {
        if bytes.len() > LIMIT as usize {
            stats.rejected += 1;
            return Ok(());
        }
        let obs = match A::parse(bytes) {
            Ok(obs) => obs,
            Err(reason) => {
                eprintln!(
                    "record {}: {reason}",
                    stats.inserted + stats.duplicates + stats.rejected + 1
                );
                stats.rejected += 1;
                return Ok(());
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
        Ok(())
    };
    if array {
        catalogue(input, &mut accept)?;
        return Ok(stats);
    }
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
            accept(&bytes)?;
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
        accept(&bytes)?;
    }
    Ok(stats)
}

pub fn import(id: &str, mode: &str) -> Result<(), String> {
    let id = id.parse::<i64>().map_err(|_| "invalid investigation")?;
    let stats = with_db(true, |db| match mode {
        "incident-import-owned" => ingest::<Owned>(db, id, io::stdin().lock()),
        "incident-import-catalogue" => stream::<Hibp>(db, id, io::stdin().lock(), true),
        "incident-import-hibp" => ingest::<Hibp>(db, id, io::stdin().lock()),
        _ => Err(rusqlite::Error::InvalidQuery),
    })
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
                "relationships": relationships(&record),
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

    #[test]
    fn owned_formats_share_identity() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE investigations(id INTEGER PRIMARY KEY); INSERT INTO investigations VALUES(1);")?;
        let row = "owned-v1,I1,2024-01-01,Org,Mail,exposed,unknown,open,R1,1";
        let json = r#"{"schema":"owned-v1","incident":"I1","date":"2024-01-01","scope":{"organisation":"Org","service":"Mail","account":"exposed","domain":"unknown","remediation":"open","report":"R1","revision":1}}"#;
        let input = format!("{row}\n{}\n{json}\n{row},extra\n", row.replace(',', "\t"));
        let stats = ingest::<Owned>(&db, 1, input.as_bytes())?;
        assert_eq!(
            (stats.inserted, stats.duplicates, stats.rejected),
            (1, 2, 1)
        );
        let record = serde_json::json!(Owned::parse(json.as_bytes()).unwrap());
        assert!(
            relationships(&record)
                .unwrap()
                .contains(&"service:Mail".to_owned())
        );
        assert!(Owned::parse(row.replace("Org", "a@b").as_bytes()).is_err());
        Ok(())
    }

    #[test]
    fn catalogue_boundaries() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE investigations(id INTEGER PRIMARY KEY); INSERT INTO investigations VALUES(1);")?;
        let item = r#"{"Name":"Example","BreachDate":"2024-02-29","IsVerified":true,"DataClasses":["Names"],"Extra":[{"x":"],\""}]}"#;
        let input = format!("[\n{item}, null, \"{}\", {item}\n]", "x".repeat(70000));
        let stats = stream::<Hibp>(
            &db,
            1,
            io::BufReader::with_capacity(3, input.as_bytes()),
            true,
        )?;
        assert_eq!(
            (stats.inserted, stats.duplicates, stats.rejected),
            (1, 1, 2)
        );
        for bad in ["[", "[{},]", "[{}]x", "[{]"] {
            assert!(catalogue(bad.as_bytes(), |_| Ok(())).is_err());
        }
        Ok(())
    }
}
