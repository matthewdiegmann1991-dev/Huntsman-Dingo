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
    #[serde(skip_serializing_if = "String::is_empty")]
    breach_date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<Version>,
    #[serde(skip_serializing_if = "Option::is_none")]
    event: Option<EventMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_event: Option<SourceEvent>,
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

#[derive(Serialize)]
struct Version {
    created: String,
    modified: String,
    confidence: Option<u8>,
    revoked: bool,
}

#[derive(Serialize)]
struct EventMetadata {
    schema: String,
    timestamp: String,
    severity: Option<i64>,
    syslog: Option<Transport>,
}

#[derive(Serialize)]
struct Transport {
    priority: u8,
    timestamp: String,
}

fn unwrap_log(bytes: &[u8]) -> Result<(&[u8], Option<Transport>), &'static str> {
    if !bytes.starts_with(b"<") {
        return Ok((bytes, None));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "non UTF-8 log")?;
    let mut parts = text.splitn(8, ' ');
    let digits = parts
        .next()
        .and_then(|s| s.strip_prefix('<'))
        .and_then(|s| s.strip_suffix(">1"))
        .ok_or("expected RFC5424 v1")?;
    let priority = digits.parse::<u8>().map_err(|_| "invalid priority")?;
    if priority > 191 || priority.to_string() != digits {
        return Err("invalid priority");
    }
    let timestamp = parts.next().ok_or("missing timestamp")?;
    if !utc_ms(timestamp) {
        return Err("expected UTC milliseconds");
    }
    for limit in [255, 48, 128, 32] {
        let value = parts.next().ok_or("short header")?;
        if value.is_empty() || value.len() > limit || !value.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("invalid header");
        }
    }
    if parts.next() != Some("-") {
        return Err("unsupported structured data");
    }
    let body = parts.next().ok_or("missing ECS message")?;
    Ok((
        body.trim_start_matches('\u{feff}').as_bytes(),
        Some(Transport {
            priority,
            timestamp: timestamp.into(),
        }),
    ))
}

type Omitted = std::collections::BTreeMap<String, serde::de::IgnoredAny>;

#[derive(Deserialize)]
struct EcsEntry {
    #[serde(rename = "@timestamp")]
    timestamp: String,
    ecs: EcsSchema,
    event: EventFields,
    #[serde(flatten)]
    other: Omitted,
}

#[derive(Deserialize)]
struct EcsSchema {
    version: String,
    #[serde(flatten)]
    other: Omitted,
}

#[derive(Deserialize)]
struct EventFields {
    kind: String,
    id: String,
    category: Vec<String>,
    severity: Option<i64>,
    #[serde(flatten)]
    other: Omitted,
}

struct Ecs;

impl Adapter for Ecs {
    const PROVIDER: &'static str = "ecs-alert";
    fn parse(bytes: &[u8]) -> Result<Observation, &'static str> {
        let (body, syslog) = unwrap_log(bytes)?;
        let v: EcsEntry = serde_json::from_slice(body).map_err(|_| "invalid ECS event")?;
        if !matches!(v.ecs.version.as_str(), "8.11.0" | "8.17.0" | "9.0.0")
            || v.event.kind != "alert"
            || !utc_ms(&v.timestamp)
        {
            return Err("unsupported ECS version, kind or timestamp");
        }
        if v.other
            .keys()
            .any(|k| k.starts_with("event.") || k.starts_with("ecs."))
        {
            return Err("ambiguous dotted fields");
        }
        let id = v.event.id;
        TypedId::new("event", &id)?;
        if id.trim() != id {
            return Err("invalid event ID");
        }
        let mut categories = v.event.category;
        if categories.is_empty()
            || categories.len() > 16
            || categories.iter().any(|c| {
                !matches!(
                    c.as_str(),
                    "authentication"
                        | "iam"
                        | "intrusion_detection"
                        | "malware"
                        | "network"
                        | "file"
                        | "process"
                        | "configuration"
                        | "web"
                )
            })
        {
            return Err("unsupported ECS category");
        }
        categories.sort();
        categories.dedup();
        Ok(Observation {
            incident: id,
            breach_date: String::new(),
            version: None,
            event: Some(EventMetadata {
                schema: v.ecs.version,
                timestamp: v.timestamp,
                severity: v.event.severity,
                syslog,
            }),
            source_event: None,
            provider_verified: false,
            categories,
            ignored_fields: v.other.len() + v.event.other.len() + v.ecs.other.len(),
            parser: "ecs-alert/1",
            scope: None,
        })
    }
}

#[derive(Serialize)]
#[serde(tag = "format")]
enum SourceEvent {
    Cef {
        vendor: String,
        product: String,
        release: String,
        class: String,
        severity: u8,
        receipt_ms: i64,
        syslog: Option<Transport>,
    },
    Ocsf {
        vendor: String,
        product: String,
        activity_id: u8,
        status_id: u8,
        severity_id: u8,
        time_ms: i64,
        suspected: Option<bool>,
        findings: Vec<String>,
    },
}

fn alias(s: &str) -> Result<String, &'static str> {
    TypedId::new("source", s)?;
    if s.trim() != s {
        return Err("invalid source alias");
    }
    Ok(s.into())
}

fn millis(n: i64) -> Result<i64, &'static str> {
    if !(1_000_000_000_000..=9_999_999_999_999).contains(&n) {
        return Err("expected 13-digit epoch milliseconds");
    }
    Ok(n)
}

struct Cef;

impl Adapter for Cef {
    const PROVIDER: &'static str = "cef-0";
    fn parse(bytes: &[u8]) -> Result<Observation, &'static str> {
        let (body, syslog) = unwrap_log(bytes)?;
        let line = std::str::from_utf8(body)
            .map_err(|_| "invalid UTF-8")?
            .trim_end_matches(['\r', '\n']);
        if line.contains('\\') || line.chars().any(char::is_control) {
            return Err("unsupported escape or control");
        }
        let mut fields = line.split('|');
        let (
            Some("CEF:0"),
            Some(vendor),
            Some(product),
            Some(release),
            Some(class),
            Some(name),
            Some(level),
            Some(ext),
            None,
        ) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        )
        else {
            return Err("invalid CEF header");
        };
        let severity = level.parse::<u8>().map_err(|_| "invalid severity")?;
        if severity > 10 || severity.to_string() != level || name.trim().is_empty() {
            return Err("invalid CEF name or severity");
        }
        let mut incident = None;
        let mut receipt = None;
        for pair in ext.split_ascii_whitespace() {
            match pair.split_once('=') {
                Some(("externalId", id)) if incident.is_none() => incident = Some(alias(id)?),
                Some(("rt", t)) if receipt.is_none() && t.len() == 13 => {
                    receipt = Some(millis(t.parse().map_err(|_| "invalid receipt")?)?);
                }
                _ => return Err("unsupported or repeated CEF field"),
            }
        }
        Ok(Observation {
            incident: incident.ok_or("missing externalId")?,
            source_event: Some(SourceEvent::Cef {
                vendor: alias(vendor)?,
                product: alias(product)?,
                release: alias(release)?,
                class: alias(class)?,
                severity,
                receipt_ms: receipt.ok_or("missing rt")?,
                syslog,
            }),
            breach_date: String::new(),
            version: None,
            event: None,
            provider_verified: false,
            categories: vec!["CEF event".into()],
            ignored_fields: 1,
            parser: "cef-0/1",
            scope: None,
        })
    }
}

#[derive(Deserialize)]
struct Product {
    vendor_name: String,
    name: String,
    #[serde(flatten)]
    other: Omitted,
}

#[derive(Deserialize)]
struct Metadata {
    version: String,
    uid: String,
    product: Product,
    #[serde(flatten)]
    other: Omitted,
}

#[derive(Deserialize)]
struct Finding {
    uid: String,
    title: String,
    #[serde(flatten)]
    other: Omitted,
}

#[derive(Deserialize)]
struct IncidentFinding {
    metadata: Metadata,
    category_uid: u32,
    class_uid: u32,
    type_uid: u32,
    time: i64,
    activity_id: u8,
    status_id: u8,
    severity_id: u8,
    is_suspected_breach: Option<bool>,
    finding_info_list: Vec<Finding>,
    #[serde(flatten)]
    other: Omitted,
}

struct Ocsf;

impl Adapter for Ocsf {
    const PROVIDER: &'static str = "ocsf-1.3.0";
    fn parse(bytes: &[u8]) -> Result<Observation, &'static str> {
        let v: IncidentFinding =
            serde_json::from_slice(bytes).map_err(|_| "invalid Incident Finding")?;
        if v.metadata.version != "1.3.0"
            || v.category_uid != 2
            || v.class_uid != 2005
            || !(1..=3).contains(&v.activity_id)
            || v.type_uid != 200500 + u32::from(v.activity_id)
            || !(1..=5).contains(&v.status_id)
            || v.severity_id > 6
            || !(1..=32).contains(&v.finding_info_list.len())
        {
            return Err("unsupported OCSF profile");
        }
        let product = v.metadata.product;
        let mut ignored = v.other.len() + v.metadata.other.len() + product.other.len();
        let mut findings = Vec::new();
        for item in v.finding_info_list {
            if item.title.trim().is_empty() {
                return Err("empty finding title");
            }
            ignored += 1 + item.other.len();
            findings.push(alias(&item.uid)?);
        }
        findings.sort();
        Ok(Observation {
            incident: alias(&v.metadata.uid)?,
            source_event: Some(SourceEvent::Ocsf {
                vendor: alias(&product.vendor_name)?,
                product: alias(&product.name)?,
                activity_id: v.activity_id,
                status_id: v.status_id,
                severity_id: v.severity_id,
                time_ms: millis(v.time)?,
                suspected: v.is_suspected_breach,
                findings,
            }),
            breach_date: String::new(),
            version: None,
            event: None,
            provider_verified: false,
            categories: vec!["Incident finding".into()],
            ignored_fields: ignored,
            parser: "ocsf-1.3.0/1",
            scope: None,
        })
    }
}

struct Stix;

fn utc_ms(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 24
        && s.is_ascii()
        && valid_date(&s[..10])
        && b[10] == b'T'
        && b[13] == b':'
        && b[16] == b':'
        && b[19] == b'.'
        && b[23] == b'Z'
        && [11, 12, 14, 15, 17, 18, 20, 21, 22]
            .iter()
            .all(|&i| b[i].is_ascii_digit())
        && &s[11..13] < "24"
        && &s[14..16] < "60"
        && &s[17..19] < "60"
}

impl Adapter for Stix {
    const PROVIDER: &'static str = "stix-2.1";

    fn parse(bytes: &[u8]) -> Result<Observation, &'static str> {
        #[derive(Deserialize)]
        struct Item {
            r#type: String,
            spec_version: String,
            id: String,
            name: String,
            created: String,
            modified: String,
            confidence: Option<u8>,
            #[serde(default)]
            revoked: bool,
            #[serde(flatten)]
            other: std::collections::BTreeMap<String, serde::de::IgnoredAny>,
        }
        let v: Item = serde_json::from_slice(bytes).map_err(|_| "invalid STIX object")?;
        if v.r#type != "incident" || v.spec_version != "2.1" || v.name.trim().is_empty() {
            return Err("unsupported STIX profile");
        }
        if v.other.contains_key("object_marking_refs") || v.other.contains_key("granular_markings")
        {
            return Err("marked content requires dedicated handling");
        }
        let id = v.id.strip_prefix("incident--").ok_or("invalid STIX id")?;
        if !uuid4(id) {
            return Err("expected lowercase UUIDv4");
        }
        if !utc_ms(&v.created)
            || !utc_ms(&v.modified)
            || v.modified < v.created
            || v.confidence.is_some_and(|n| n > 100)
        {
            return Err("invalid STIX timestamps or confidence");
        }
        Ok(Observation {
            incident: v.id,
            breach_date: String::new(),
            event: None,
            source_event: None,
            provider_verified: false,
            categories: vec!["Incident report".into()],
            ignored_fields: v.other.len() + 1,
            parser: "stix-2.1/1",
            scope: None,
            version: Some(Version {
                created: v.created,
                modified: v.modified,
                confidence: v.confidence,
                revoked: v.revoked,
            }),
        })
    }
}

type Json = serde_json::Value;

fn assessment(
    db: &Connection,
    case_id: i64,
    provider: &str,
    record: &Json,
) -> rusqlite::Result<&'static str> {
    if provider == Cef::PROVIDER {
        return Ok("Unverified event");
    }
    if provider == Ocsf::PROVIDER {
        return Ok("Reported incident");
    }
    if provider == Ecs::PROVIDER {
        return Ok("Unverified alert");
    }
    if provider == "hibp-v3" {
        return Ok(if record["provider_verified"] == true {
            "Reported incident"
        } else {
            "Unverified claim"
        });
    }
    let mut stmt = db.prepare_cached(
        "SELECT observation FROM hd_incident_v1 WHERE investigation=?1 AND provider=?2 AND incident=?3 LIMIT 129",
    )?;
    let mut rows = stmt.query(params![case_id, provider, record["incident"].as_str()])?;
    let mut current = std::collections::BTreeMap::<String, (u64, Vec<Json>)>::new();
    let mut count = 0;
    let mut newer = false;
    let mut conflict = false;
    while let Some(row) = rows.next()? {
        count += 1;
        if count > 128 {
            return Ok("Unknown (history limit)");
        }
        let item: Json = serde_json::from_str(&row.get::<_, String>(0)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        if provider == "stix-2.1" {
            let a = item["version"]["modified"].as_str();
            let b = record["version"]["modified"].as_str();
            newer |= a > b;
            conflict |= a == b && item["version"] != record["version"];
            continue;
        }
        let scope = &item["scope"];
        let report = scope["report"]
            .as_str()
            .ok_or(rusqlite::Error::InvalidQuery)?;
        let revision = scope["revision"]
            .as_u64()
            .ok_or(rusqlite::Error::InvalidQuery)?;
        let (latest, claims) = current.entry(report.to_owned()).or_default();
        if revision > *latest {
            *latest = revision;
            claims.clear();
        }
        if revision == *latest {
            claims.push(item);
        }
    }
    if provider == "stix-2.1" {
        return Ok(if newer {
            "Historical report"
        } else if conflict {
            "Conflicting evidence"
        } else if record["version"]["revoked"] == true {
            "Revoked report"
        } else {
            "Reported incident"
        });
    }
    let scope = &record["scope"];
    if scope["report"]
        .as_str()
        .and_then(|r| current.get(r))
        .is_some_and(|(latest, _)| Some(*latest) > scope["revision"].as_u64())
    {
        return Ok("Historical exposure");
    }
    for (_, claims) in current.values() {
        for other in claims {
            let s = &other["scope"];
            if s["report"] == scope["report"] && s != scope {
                return Ok("Conflicting evidence");
            }
            if s["organisation"] != scope["organisation"] || s["service"] != scope["service"] {
                continue;
            }
            if other["breach_date"] != record["breach_date"]
                || ["account", "domain", "remediation"].iter().any(|key| {
                    s[*key] != "unknown" && scope[*key] != "unknown" && s[*key] != scope[*key]
                })
            {
                return Ok("Conflicting evidence");
            }
        }
    }
    Ok(if scope["remediation"] == "resolved" {
        "Resolved exposure (reported)"
    } else if scope["account"] == "exposed" || scope["domain"] == "exposed" {
        "Reported incident"
    } else {
        "Unknown"
    })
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
            event: None,
            source_event: None,
            provider_verified: v.is_verified,
            categories: v.data_classes,
            ignored_fields: v.other.len(),
            parser: "hibp-v3/1",
            scope: None,
            version: None,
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
            event: None,
            source_event: None,
            provider_verified: false,
            categories: vec!["Owned exposure assessment".into()],
            ignored_fields: 0,
            parser: "owned-v1/1",
            scope: Some(r.scope),
            version: None,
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
    #[serde(skip)]
    ids: Vec<i64>,
    skipped: usize,
    sha256: Option<String>,
    more: bool,
    bundle: Option<String>,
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
        if !db.is_autocommit() {
            let seq = if count == 1 {
                db.last_insert_rowid()
            } else {
                db.query_row(
                    "SELECT seq FROM hd_incident_v1 WHERE investigation=? AND provider=? AND incident=? AND observation=?",
                    params![case_id, A::PROVIDER, obs.incident, json],
                    |r| r.get(0),
                )?
            };
            stats.ids.push(seq);
        }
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

fn uuid4(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            14 => b == b'4',
            19 => matches!(b, b'8' | b'9' | b'a' | b'b'),
            _ => b.is_ascii_hexdigit() && !b.is_ascii_uppercase(),
        })
}

pub const PAGE_LIMIT: usize = 262144;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Taxii<'a> {
    #[serde(default)]
    more: bool,
    #[serde(default)]
    next: Option<String>,
    #[serde(borrow)]
    objects: &'a serde_json::value::RawValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle<'a> {
    r#type: String,
    id: String,
    #[serde(borrow)]
    objects: &'a serde_json::value::RawValue,
}

fn page(db: &Connection, id: i64, bytes: &[u8]) -> rusqlite::Result<Stats> {
    use rusqlite::Error::InvalidQuery;
    if bytes.len() > PAGE_LIMIT {
        return Err(InvalidQuery);
    }
    let (objects, more, bundle) = if let Ok(v) = serde_json::from_slice::<Bundle<'_>>(bytes) {
        if v.r#type != "bundle" || !v.id.strip_prefix("bundle--").is_some_and(uuid4) {
            return Err(InvalidQuery);
        }
        (v.objects, false, Some(v.id))
    } else {
        let v: Taxii<'_> = serde_json::from_slice(bytes).map_err(|_| InvalidQuery)?;
        if v.next.is_some() && !v.more {
            return Err(InvalidQuery);
        }
        (v.objects, v.more, None)
    };
    let mut stats = stream::<Stix>(db, id, objects.get().as_bytes(), true)?;
    if stats.inserted + stats.duplicates + stats.rejected == 0 {
        return Err(InvalidQuery);
    }
    stats.more = more;
    stats.bundle = bundle;
    Ok(stats)
}

const RECEIPTS: &str = "
CREATE TABLE IF NOT EXISTS hd_import_v1(
 id INTEGER PRIMARY KEY, investigation INTEGER NOT NULL REFERENCES investigations(id),
 mode TEXT NOT NULL, sha256 TEXT NOT NULL, size INTEGER NOT NULL,
 offset INTEGER NOT NULL, length INTEGER NOT NULL, accepted INTEGER NOT NULL,
 rejected INTEGER NOT NULL, acquired INTEGER NOT NULL DEFAULT(unixepoch()),
 UNIQUE(investigation,mode,sha256,offset)
);
CREATE TABLE IF NOT EXISTS hd_lineage_v1(
 observation INTEGER NOT NULL REFERENCES hd_incident_v1(seq),
 receipt INTEGER NOT NULL REFERENCES hd_import_v1(id),
 PRIMARY KEY(observation,receipt)
);";

fn fingerprint(bytes: &[u8]) -> String {
    hex_digest(ring::digest::digest(&ring::digest::SHA256, bytes))
}

fn hex_digest(hash: ring::digest::Digest) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(64);
    for b in hash.as_ref() {
        let _ = write!(out, "{b:02x}");
    }
    out
}

struct Source<'a> {
    case_id: i64,
    mode: &'a str,
    hash: String,
    size: usize,
}

fn commit_batch(
    db: &Connection,
    source: &Source<'_>,
    bytes: &[u8],
    offset: usize,
    resume: bool,
) -> rusqlite::Result<Stats> {
    let id = source.case_id;
    let mode = if resume {
        format!("file-v1/{}", source.mode)
    } else {
        source.mode.to_owned()
    };
    if bytes.is_empty() || bytes.len() > PAGE_LIMIT {
        return Err(rusqlite::Error::InvalidQuery);
    }
    db.execute_batch("PRAGMA foreign_keys=ON;")?;
    let tx = db.unchecked_transaction()?;
    tx.execute_batch(RECEIPTS)?;
    if resume {
        use rusqlite::OptionalExtension;
        let previous = tx.query_row(
            "SELECT accepted,rejected FROM hd_import_v1 WHERE investigation=? AND mode=? AND sha256=? AND offset=? AND length=? AND size=?",
            params![id, mode, source.hash, offset, bytes.len(), source.size],
            |r| Ok((r.get::<_, usize>(0)?, r.get::<_, usize>(1)?)),
        ).optional()?;
        if let Some((accepted, rejected)) = previous {
            return Ok(Stats {
                skipped: accepted,
                rejected,
                ..Stats::default()
            });
        }
    }
    let mut stats = match source.mode {
        "import" => page(&tx, id, bytes),
        "cef" => ingest::<Cef>(&tx, id, bytes),
        "ocsf" => ingest::<Ocsf>(&tx, id, bytes),
        "ecs" => ingest::<Ecs>(&tx, id, bytes),
        "owned" => ingest::<Owned>(&tx, id, bytes),
        "hibp" => ingest::<Hibp>(&tx, id, bytes),
        "catalogue" => stream::<Hibp>(&tx, id, bytes, true),
        "stix" => ingest::<Stix>(&tx, id, bytes),
        _ => Err(rusqlite::Error::InvalidQuery),
    }?;
    tx.execute(
        "INSERT INTO hd_import_v1(investigation,mode,sha256,size,offset,length,accepted,rejected)
         VALUES(?,?,?,?,?,?,?,?) ON CONFLICT DO NOTHING",
        params![
            id,
            mode,
            source.hash,
            source.size,
            offset,
            bytes.len(),
            stats.inserted + stats.duplicates,
            stats.rejected
        ],
    )?;
    let receipt: i64 = tx.query_row(
        "SELECT id FROM hd_import_v1 WHERE investigation=? AND mode=? AND sha256=? AND offset=?",
        params![id, mode, source.hash, offset],
        |r| r.get(0),
    )?;
    {
        let mut link =
            tx.prepare("INSERT INTO hd_lineage_v1 VALUES(?,?) ON CONFLICT DO NOTHING")?;
        for seq in stats.ids.drain(..) {
            link.execute(params![seq, receipt])?;
        }
    }
    stats.sha256 = Some(source.hash.clone());
    tx.commit()?;
    Ok(stats)
}

fn upload_batch(db: &Connection, id: i64, bytes: &[u8], mode: &str) -> rusqlite::Result<Stats> {
    let source = Source {
        case_id: id,
        mode,
        hash: fingerprint(bytes),
        size: bytes.len(),
    };
    commit_batch(db, &source, bytes, 0, false)
}

fn atomic_page(db: &Connection, id: i64, bytes: &[u8]) -> rusqlite::Result<Stats> {
    upload_batch(db, id, bytes, "import")
}

type Manifest = (String, Vec<(usize, String)>);

fn read_manifest(input: &mut impl BufRead) -> io::Result<Manifest> {
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    let mut parts = Vec::new();
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        while bytes.len() < PAGE_LIMIT - LIMIT as usize {
            let start = bytes.len();
            let n = input
                .by_ref()
                .take(LIMIT + 1)
                .read_until(b'\n', &mut bytes)?;
            if n == 0 {
                break;
            }
            if bytes.len() - start > LIMIT as usize {
                return Err(io::Error::other("file record exceeds 64 KiB"));
            }
        }
        if bytes.is_empty() {
            break;
        }
        if parts.len() >= 4096 {
            return Err(io::Error::other("file exceeds 4096 batches"));
        }
        hash.update(&bytes);
        parts.push((bytes.len(), fingerprint(&bytes)));
    }
    if parts.is_empty() {
        return Err(io::Error::other("empty file"));
    }
    Ok((hex_digest(hash.finish()), parts))
}

fn resume_file(
    db: &Connection,
    id: i64,
    mode: &str,
    input: &mut (impl BufRead + std::io::Seek),
) -> rusqlite::Result<Stats> {
    use rusqlite::Error::InvalidQuery;
    if !matches!(mode, "owned" | "hibp" | "stix" | "cef" | "ecs" | "ocsf") {
        return Err(InvalidQuery);
    }
    input.rewind().map_err(|_| InvalidQuery)?;
    let (hash, parts) = read_manifest(input).map_err(|_| InvalidQuery)?;
    let size = parts.iter().map(|p| p.0).sum();
    let source = Source {
        case_id: id,
        mode,
        hash,
        size,
    };
    let mut total = Stats {
        sha256: Some(source.hash.clone()),
        ..Stats::default()
    };
    let mut offset = 0;
    let mut bytes = Vec::new();
    input.rewind().map_err(|_| InvalidQuery)?;
    for (len, expected) in parts {
        bytes.resize(len, 0);
        input.read_exact(&mut bytes).map_err(|_| InvalidQuery)?;
        if fingerprint(&bytes) != expected {
            return Err(InvalidQuery);
        }
        let stats = commit_batch(db, &source, &bytes, offset, true)?;
        offset += len;
        total.inserted += stats.inserted;
        total.duplicates += stats.duplicates;
        total.skipped += stats.skipped;
        total.rejected += stats.rejected;
        total.ignored_fields += stats.ignored_fields;
    }
    if !input.fill_buf().map_err(|_| InvalidQuery)?.is_empty() {
        return Err(InvalidQuery);
    }
    Ok(total)
}

pub fn file(id: &str, mode: &str, path: &str) -> Result<(), String> {
    let id = id.parse::<i64>().map_err(|_| "invalid investigation")?;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("regular file required".into());
    }
    let mut input = io::BufReader::new(file);
    let stats =
        with_db(true, |db| resume_file(db, id, mode, &mut input)).map_err(|e| e.to_string())?;
    println!("{}", serde_json::json!(stats));
    if stats.rejected > 0 {
        return Err("file contains rejected records".into());
    }
    Ok(())
}

pub fn upload(id: i64, bytes: &[u8], mode: &str) -> io::Result<String> {
    with_db(true, |db| {
        let stats = upload_batch(db, id, bytes, mode)?;
        Ok(serde_json::json!(stats).to_string())
    })
}

pub fn import(id: &str, mode: &str) -> Result<(), String> {
    let id = id.parse::<i64>().map_err(|_| "invalid investigation")?;
    if mode == "incident-import-page" {
        let mut bytes = Vec::new();
        io::stdin()
            .lock()
            .take(PAGE_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        let stats = with_db(true, |db| atomic_page(db, id, &bytes)).map_err(|e| e.to_string())?;
        println!("{}", serde_json::json!(stats));
        return if stats.rejected == 0 {
            Ok(())
        } else {
            Err("partial page: rejected objects".into())
        };
    }
    let stats = with_db(true, |db| match mode {
        "incident-import-cef" => ingest::<Cef>(db, id, io::stdin().lock()),
        "incident-import-ocsf" => ingest::<Ocsf>(db, id, io::stdin().lock()),
        "incident-import-ecs" => ingest::<Ecs>(db, id, io::stdin().lock()),
        "incident-import-stix" => ingest::<Stix>(db, id, io::stdin().lock()),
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

fn sources(db: &Connection, seq: i64) -> rusqlite::Result<Vec<Json>> {
    let mut stmt = db.prepare_cached(
        "SELECT sha256,mode,size,offset,length,acquired FROM hd_lineage_v1 JOIN hd_import_v1 ON receipt=id
         WHERE observation=? ORDER BY receipt DESC LIMIT 8",
    )?;
    let rows = stmt.query_map([seq], |row| {
        Ok(serde_json::json!({
            "sha256": row.get::<_, String>(0)?,
            "mode": row.get::<_, String>(1)?,
            "size": row.get::<_, i64>(2)?,
            "offset": row.get::<_, i64>(3)?,
            "length": row.get::<_, i64>(4)?,
            "acquired": row.get::<_, i64>(5)?
        }))
    })?;
    rows.collect()
}

pub fn recent() -> io::Result<String> {
    with_db(false, |db| {
        let linked = db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='hd_lineage_v1')", [], |r| r.get::<_, bool>(0))?;
        let mut stmt = db.prepare(
            "SELECT investigation,provider,acquired,observation,seq FROM hd_incident_v1
             ORDER BY seq DESC LIMIT 50",
        )?;
        let rows = stmt.query_map([], |r| {
            let record: serde_json::Value = serde_json::from_str(&r.get::<_, String>(3)?)
                .map_err(|_| rusqlite::Error::InvalidQuery)?;
            Ok(serde_json::json!({
                "investigation": r.get::<_, i64>(0)?,
                "provider": r.get::<_, String>(1)?,
                "acquired": r.get::<_, i64>(2)?,
                "sources": if linked { sources(db, r.get(4)?)? } else { Vec::new() },
                "assessment": assessment(db, r.get(0)?, &r.get::<_, String>(1)?, &record)?,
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

    #[test]
    fn revision_order_and_conflicts() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE investigations(id INTEGER PRIMARY KEY); INSERT INTO investigations VALUES(1),(2);")?;
        let old = "owned-v1,I1,2024-01-01,Org,Mail,exposed,unknown,open,R1,1";
        let new = old.replace("open,R1,1", "resolved,R1,2");
        let status = |row: &str| {
            let item = serde_json::json!(Owned::parse(row.as_bytes()).unwrap());
            assessment(&db, 1, Owned::PROVIDER, &item)
        };
        ingest::<Owned>(&db, 1, new.as_bytes())?;
        ingest::<Owned>(&db, 1, old.as_bytes())?;
        ingest::<Owned>(&db, 2, old.as_bytes())?;
        assert_eq!(status(old)?, "Historical exposure");
        assert_eq!(status(&new)?, "Resolved exposure (reported)");
        ingest::<Owned>(&db, 1, old.replace("R1", "R2").as_bytes())?;
        assert_eq!(status(&new)?, "Conflicting evidence");
        ingest::<Owned>(&db, 1, new.replace("R1", "R2").as_bytes())?;
        assert_eq!(status(&new)?, "Resolved exposure (reported)");
        Ok(())
    }

    #[test]
    fn stix_version_and_privacy() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE investigations(id INTEGER PRIMARY KEY); INSERT INTO investigations VALUES(1);")?;
        let row = r#"{"type":"incident","spec_version":"2.1","id":"incident--12345678-1234-4123-8123-123456789012","name":"private text","created":"2024-01-01T00:00:00.000Z","modified":"2024-01-02T00:00:00.000Z","confidence":72,"revoked":false}"#;
        let item = serde_json::json!(Stix::parse(row.as_bytes()).unwrap());
        assert!(item.get("breach_date").is_none());
        assert!(!item.to_string().contains("private text"));
        for invalid in [
            row.replace("2.1", "2.0"),
            row.replace("72", "101"),
            row.replace("01-02", "02-31"),
            row.replace("confidence", "object_marking_refs"),
        ] {
            assert!(Stix::parse(invalid.as_bytes()).is_err());
        }
        let next = row.replace("01-02", "01-03").replace("false", "true");
        ingest::<Stix>(&db, 1, row.as_bytes())?;
        ingest::<Stix>(&db, 1, next.as_bytes())?;
        assert_eq!(
            assessment(&db, 1, Stix::PROVIDER, &item)?,
            "Historical report"
        );
        let revoked = serde_json::json!(Stix::parse(next.as_bytes()).unwrap());
        assert_eq!(
            assessment(&db, 1, Stix::PROVIDER, &revoked)?,
            "Revoked report"
        );
        Ok(())
    }

    #[test]
    fn envelope_replay_and_isolation() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE investigations(id INTEGER PRIMARY KEY); INSERT INTO investigations VALUES(1);")?;
        let item = r#"{"type":"incident","spec_version":"2.1","id":"incident--12345678-1234-4123-8123-123456789012","name":"sample","created":"2024-01-01T00:00:00.000Z","modified":"2024-01-02T00:00:00.000Z"}"#;
        let page = format!(
            r#"{{"more":true,"next":"never-log","objects":[{item},{{"type":"indicator"}}]}}"#
        );
        let stats = atomic_page(&db, 1, page.as_bytes())?;
        assert_eq!((stats.inserted, stats.rejected, stats.more), (1, 1, true));
        assert!(!serde_json::json!(stats).to_string().contains("never-log"));
        let bundle = format!(
            r#"{{"type":"bundle","id":"bundle--12345678-1234-4123-8123-123456789012","objects":[{item}]}}"#
        );
        let replay = atomic_page(&db, 1, bundle.as_bytes())?;
        assert_eq!(replay.duplicates, 1);
        assert!(replay.bundle.is_some());
        for invalid in [
            page.replace("true", "false"),
            page.replace("objects", "items"),
            bundle.replace("bundle--", "bad--"),
            page.replace("true", "true,\"more\":true"),
            " ".repeat(PAGE_LIMIT + 1),
        ] {
            assert!(atomic_page(&db, 1, invalid.as_bytes()).is_err());
        }
        assert_eq!(
            db.query_row("SELECT count(*) FROM hd_incident_v1", [], |r| r
                .get::<_, i64>(0))?,
            1
        );
        Ok(())
    }

    #[test]
    fn ecs_and_syslog_profiles() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE investigations(id INTEGER PRIMARY KEY); INSERT INTO investigations VALUES(1);")?;
        let alert = r#"{"@timestamp":"2024-01-01T00:00:00.000Z","ecs":{"version":"8.11.0"},"event":{"id":"E1","kind":"alert","category":["authentication"],"severity":0},"user":{"email":"private@example.invalid"},"message":"SECRET"}"#;
        let log = format!("<34>1 2024-01-01T00:00:01.000Z host app - - - {alert}");
        let batch = format!("{alert}\ninvalid\n{log}\n{alert}\n");
        let stats = upload_batch(&db, 1, batch.as_bytes(), "ecs")?;
        assert_eq!(
            (stats.inserted, stats.rejected, stats.duplicates),
            (2, 1, 1)
        );
        for version in ["8.11.0", "8.17.0", "9.0.0"] {
            let record =
                serde_json::json!(Ecs::parse(log.replace("8.11.0", version).as_bytes()).unwrap());
            assert_eq!(record["event"]["syslog"]["priority"], 34);
            assert_eq!(record["event"]["severity"], 0);
            assert_eq!(record["ignored_fields"], 2);
            assert!(!record.to_string().contains("private"));
            assert!(!record.to_string().contains("SECRET"));
            assert_eq!(
                assessment(&db, 1, Ecs::PROVIDER, &record)?,
                "Unverified alert"
            );
        }
        for bad in [
            log.replace("<34>", "<192>"),
            log.replace("8.11.0", "10.0.0"),
            log.replace("alert", "metric"),
            log.replace("authentication", "other"),
            log.replace("E1", "a@b"),
        ] {
            assert!(Ecs::parse(bad.as_bytes()).is_err());
        }
        Ok(())
    }

    #[test]
    fn mobile_batch_rollback_and_replay() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE investigations(id INTEGER PRIMARY KEY); INSERT INTO investigations VALUES(1);")?;
        let item = r#"{"Name":"Example","BreachDate":"2024-02-29","IsVerified":true,"DataClasses":["Names"]}"#;
        let invalid = format!("[{item},");
        assert!(upload_batch(&db, 1, invalid.as_bytes(), "catalogue").is_err());
        assert_eq!(upload_batch(&db, 1, item.as_bytes(), "hibp")?.inserted, 1);
        let valid = format!("[{item}]");
        assert_eq!(
            upload_batch(&db, 1, valid.as_bytes(), "catalogue")?.duplicates,
            1
        );
        let owned = b"owned-v1,I1,2024-01-01,Org,Mail,exposed,unknown,open,R1,1";
        assert_eq!(upload_batch(&db, 1, owned, "owned")?.inserted, 1);
        assert!(upload_batch(&db, 1, owned, "unknown").is_err());
        Ok(())
    }

    #[test]
    fn cef_receipt_and_replay() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE investigations(id INTEGER PRIMARY KEY); INSERT INTO investigations VALUES(1);")?;
        let row = "CEF:0|Example|Agent|1.0|42|Private title|7|externalId=A1 rt=1704067200000";
        let other = row.replace(
            "externalId=A1 rt=1704067200000",
            "rt=1704067200000 externalId=A1",
        );
        let batch = format!("{row}\n{other}\n{row} externalId=B1\n");
        let stats = upload_batch(&db, 1, batch.as_bytes(), "cef")?;
        assert_eq!(
            (stats.inserted, stats.duplicates, stats.rejected),
            (1, 1, 1)
        );
        let log = format!("<34>1 2024-01-01T00:00:01.000Z host app - - - {row}");
        let item = serde_json::json!(Cef::parse(log.as_bytes()).unwrap());
        assert_eq!(item["source_event"]["receipt_ms"], 1704067200000_i64);
        assert_eq!(item["source_event"]["syslog"]["priority"], 34);
        assert!(!item.to_string().contains("Private"));
        assert!(item.get("breach_date").is_none());
        for bad in [
            row.replace("|7|", "|11|"),
            row.replace("A1", "a@b"),
            row.replace("CEF:0", "CEF:1"),
            format!("{row} msg=secret"),
        ] {
            assert!(Cef::parse(bad.as_bytes()).is_err());
        }
        Ok(())
    }

    #[test]
    fn ocsf_incident_profile() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE investigations(id INTEGER PRIMARY KEY); INSERT INTO investigations VALUES(1);")?;
        let row = r#"{"metadata":{"version":"1.3.0","uid":"I1","product":{"vendor_name":"Example","name":"Agent"}},"category_uid":2,"class_uid":2005,"type_uid":200503,"activity_id":3,"status_id":5,"severity_id":4,"time":1704067200000,"is_suspected_breach":true,"finding_info_list":[{"uid":"F1","title":"private"}],"comment":"secret"}"#;
        let stats = upload_batch(&db, 1, row.as_bytes(), "ocsf")?;
        assert_eq!((stats.inserted, stats.ignored_fields), (1, 2));
        let item = serde_json::json!(Ocsf::parse(row.as_bytes()).unwrap());
        assert_eq!(item["source_event"]["suspected"], true);
        assert_eq!(item["source_event"]["findings"][0], "F1");
        assert_eq!(
            assessment(&db, 1, Ocsf::PROVIDER, &item)?,
            "Reported incident"
        );
        assert!(!item.to_string().contains("private"));
        assert!(!item.to_string().contains("secret"));
        for bad in [
            row.replace("200503", "200501"),
            row.replace("1.3.0", "1.4.0"),
            row.replace("F1", "a@b"),
            row.replace("private", ""),
        ] {
            assert!(Ocsf::parse(bad.as_bytes()).is_err());
        }
        Ok(())
    }

    #[test]
    fn checkpoint_interruption_and_change() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE investigations(id INTEGER PRIMARY KEY); INSERT INTO investigations VALUES(1),(2);")?;
        let row = "owned-v1,I1,2024-01-01,Org,Mail,exposed,unknown,open,R1,1";
        let mut file = io::Cursor::new(
            format!(
                "{}{}\n",
                format!("{row}\n").repeat(3600),
                row.replace("I1", "I2")
            )
            .into_bytes(),
        );
        db.execute_batch(SCHEMA)?;
        db.execute_batch("CREATE TRIGGER stop_second BEFORE INSERT ON hd_incident_v1 WHEN NEW.incident='I2' BEGIN SELECT RAISE(ABORT,'stop'); END;")?;
        assert!(resume_file(&db, 1, "owned", &mut file).is_err());
        assert_eq!(
            db.query_row("SELECT count(*) FROM hd_import_v1", [], |r| r
                .get::<_, i64>(0))?,
            1
        );
        db.execute_batch("DROP TRIGGER stop_second;")?;
        let stats = resume_file(&db, 1, "owned", &mut file)?;
        assert!(stats.skipped > 0);
        assert_eq!(stats.inserted, 1);
        assert_eq!(stats.skipped + stats.inserted + stats.duplicates, 3601);
        assert_eq!(resume_file(&db, 1, "owned", &mut file)?.skipped, 3601);
        assert_eq!(resume_file(&db, 2, "owned", &mut file)?.inserted, 2);
        file.get_mut().extend_from_slice(b"bad\n");
        let changed = resume_file(&db, 1, "owned", &mut file)?;
        assert_ne!(changed.sha256, stats.sha256);
        assert_eq!((changed.skipped, changed.rejected), (0, 1));
        assert!(sources(&db, 1)?.len() >= 2);
        Ok(())
    }

    #[test]
    fn document_digest_and_lineage() -> rusqlite::Result<()> {
        assert_eq!(
            fingerprint(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE investigations(id INTEGER PRIMARY KEY); INSERT INTO investigations VALUES(1);")?;
        let row = b"owned-v1,I1,2024-01-01,Org,Mail,exposed,unknown,open,R1,1";
        for _ in 0..2 {
            upload_batch(&db, 1, row, "owned")?;
        }
        let links = sources(&db, 1)?;
        assert_eq!(links.len(), 1);
        assert_eq!(links[0]["sha256"], fingerprint(row));
        assert!(read_manifest(&mut vec![b'a'; LIMIT as usize + 1].as_slice()).is_err());
        Ok(())
    }
}
