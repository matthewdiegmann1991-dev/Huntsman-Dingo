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
);
CREATE INDEX IF NOT EXISTS hd_incident_v1_history
 ON hd_incident_v1(investigation,provider,incident);
CREATE INDEX IF NOT EXISTS hd_incident_v1_recent
 ON hd_incident_v1(seq DESC);
CREATE INDEX IF NOT EXISTS hd_incident_v1_case_recent
 ON hd_incident_v1(investigation,seq DESC);";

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

pub(crate) fn valid_date(s: &str) -> bool {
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

#[derive(Serialize)]
struct SourceReceipt {
    sha256: String,
    bytes: usize,
    parser_schema: &'static str,
}

#[derive(Default, Serialize)]
struct Stats {
    #[serde(skip)]
    observation_ids: std::collections::BTreeSet<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_receipt: Option<SourceReceipt>,
    more: bool,
    bundle: Option<String>,
    inserted: usize,
    duplicates: usize,
    rejected: usize,
    rejected_oversize: usize,
    rejected_schema: usize,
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
    input: impl BufRead,
    array: bool,
) -> rusqlite::Result<Stats> {
    stream_with_lineage::<A>(db, case_id, input, array, false)
}

// Only the already bounded upload path requests observation IDs. The
// streaming CLI keeps its original bounded memory behaviour.
fn stream_with_lineage<A: Adapter>(
    db: &Connection,
    case_id: i64,
    mut input: impl BufRead,
    array: bool,
    collect_lineage: bool,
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
            stats.rejected_oversize += 1;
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
                stats.rejected_schema += 1;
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
        if collect_lineage {
            let seq = if count == 1 {
                db.last_insert_rowid()
            } else {
                db.query_row(
                    "SELECT seq FROM hd_incident_v1 WHERE investigation=?1 AND provider=?2 AND incident=?3 AND observation=?4",
                    params![case_id, A::PROVIDER, obs.incident, json],
                    |row| row.get::<_, i64>(0),
                )?
            };
            stats.observation_ids.insert(seq);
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
            .take(LIMIT + 2)
            .read_until(b'\n', &mut bytes)
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        if n == 0 {
            break;
        }
        if bytes.ends_with(b"\n") {
            bytes.pop();
            if bytes.ends_with(b"\r") {
                bytes.pop();
            }
            accept(&bytes)?;
            continue;
        }
        accept(&bytes)?;
        if n as u64 > LIMIT {
            while n > 0 && !bytes.ends_with(b"\n") {
                bytes.clear();
                n = input
                    .by_ref()
                    .take(LIMIT)
                    .read_until(b'\n', &mut bytes)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?;
            }
        }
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
    let mut stats = stream_with_lineage::<Stix>(db, id, objects.get().as_bytes(), true, true)?;
    if stats.inserted + stats.duplicates + stats.rejected == 0 {
        return Err(InvalidQuery);
    }
    stats.more = more;
    stats.bundle = bundle;
    Ok(stats)
}

const PAGE_RECEIPTS: &str = "
CREATE TABLE IF NOT EXISTS hd_page_receipt_v1(
 id INTEGER PRIMARY KEY,
 investigation INTEGER NOT NULL REFERENCES investigations(id),
 mode TEXT NOT NULL,
 parser_schema TEXT NOT NULL,
 sha256 TEXT NOT NULL CHECK(length(sha256)=64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
 bytes INTEGER NOT NULL CHECK(bytes BETWEEN 1 AND 262144),
 accepted INTEGER NOT NULL CHECK(accepted>=0),
 rejected INTEGER NOT NULL CHECK(rejected>=0),
 acquired INTEGER NOT NULL DEFAULT(unixepoch()),
 UNIQUE(investigation, mode, parser_schema, sha256)
);
CREATE TABLE IF NOT EXISTS hd_page_lineage_v1(
 observation INTEGER NOT NULL REFERENCES hd_incident_v1(seq),
 receipt INTEGER NOT NULL REFERENCES hd_page_receipt_v1(id),
 PRIMARY KEY(observation,receipt)
);";

const RECEIPT_SCHEMA: &str = "bounded-incident-upload-v1";

fn atomic_page(db: &Connection, id: i64, bytes: &[u8]) -> rusqlite::Result<Stats> {
    upload_batch(db, id, bytes, "import")
}

fn upload_batch(db: &Connection, id: i64, bytes: &[u8], mode: &str) -> rusqlite::Result<Stats> {
    if bytes.is_empty() || bytes.len() > PAGE_LIMIT {
        return Err(rusqlite::Error::InvalidQuery);
    }
    db.execute_batch("PRAGMA foreign_keys=ON;")?;
    let tx = db.unchecked_transaction()?;
    let mut stats = match mode {
        "import" => page(&tx, id, bytes),
        "cef" => stream_with_lineage::<Cef>(&tx, id, bytes, false, true),
        "ocsf" => stream_with_lineage::<Ocsf>(&tx, id, bytes, false, true),
        "ecs" => stream_with_lineage::<Ecs>(&tx, id, bytes, false, true),
        "owned" => stream_with_lineage::<Owned>(&tx, id, bytes, false, true),
        "hibp" => stream_with_lineage::<Hibp>(&tx, id, bytes, false, true),
        "catalogue" => stream_with_lineage::<Hibp>(&tx, id, bytes, true, true),
        "stix" => stream_with_lineage::<Stix>(&tx, id, bytes, false, true),
        _ => Err(rusqlite::Error::InvalidQuery),
    }?;
    use std::fmt::Write as _;
    let mut sha256 = String::with_capacity(64);
    for byte in ring::digest::digest(&ring::digest::SHA256, bytes).as_ref() {
        write!(&mut sha256, "{byte:02x}").map_err(|_| rusqlite::Error::InvalidQuery)?;
    }
    // No raw submitted bytes are stored. The receipt and the normalised
    // observations commit in a single transaction, or roll back together.
    tx.execute_batch(PAGE_RECEIPTS)?;
    tx.execute(
        "INSERT INTO hd_page_receipt_v1(investigation,mode,parser_schema,sha256,bytes,accepted,rejected)
         VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT DO NOTHING",
        params![id, mode, RECEIPT_SCHEMA, sha256, bytes.len(), stats.inserted + stats.duplicates, stats.rejected],
    )?;
    let receipt: i64 = tx.query_row(
        "SELECT id FROM hd_page_receipt_v1 WHERE investigation=?1 AND mode=?2 AND parser_schema=?3 AND sha256=?4",
        params![id, mode, RECEIPT_SCHEMA, sha256],
        |row| row.get(0),
    )?;
    {
        let mut link = tx.prepare(
            "INSERT INTO hd_page_lineage_v1(observation,receipt)
             SELECT seq,?1 FROM hd_incident_v1 WHERE seq=?2 AND investigation=?3 ON CONFLICT DO NOTHING",
        )?;
        for seq in std::mem::take(&mut stats.observation_ids) {
            link.execute(params![receipt, seq, id])?;
        }
    }
    stats.source_receipt = Some(SourceReceipt {
        sha256,
        bytes: bytes.len(),
        parser_schema: RECEIPT_SCHEMA,
    });
    tx.commit()?;
    Ok(stats)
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
    let stats = with_db(true, |db| {
        db.execute_batch("PRAGMA foreign_keys=ON;")?;
        let tx = db.unchecked_transaction()?;
        let stats = match mode {
            "incident-import-cef" => ingest::<Cef>(&tx, id, io::stdin().lock()),
            "incident-import-ocsf" => ingest::<Ocsf>(&tx, id, io::stdin().lock()),
            "incident-import-ecs" => ingest::<Ecs>(&tx, id, io::stdin().lock()),
            "incident-import-stix" => ingest::<Stix>(&tx, id, io::stdin().lock()),
            "incident-import-owned" => ingest::<Owned>(&tx, id, io::stdin().lock()),
            "incident-import-catalogue" => stream::<Hibp>(&tx, id, io::stdin().lock(), true),
            "incident-import-hibp" => ingest::<Hibp>(&tx, id, io::stdin().lock()),
            _ => Err(rusqlite::Error::InvalidQuery),
        }?;
        tx.commit()?;
        Ok(stats)
    })
    .map_err(|e| e.to_string())?;
    println!("{}", serde_json::json!(stats));
    if stats.rejected > 0 {
        return Err("partial import: rejected records".into());
    }
    Ok(())
}

fn page_sources(
    db: &Connection,
    seq: i64,
    investigation: i64,
) -> rusqlite::Result<Vec<serde_json::Value>> {
    let mut stmt = db.prepare_cached(
        "SELECT r.sha256,r.bytes,r.parser_schema,r.mode,r.acquired
         FROM hd_page_lineage_v1 l JOIN hd_page_receipt_v1 r ON r.id=l.receipt
         WHERE l.observation=?1 AND r.investigation=?2 ORDER BY r.id DESC LIMIT 8",
    )?;
    let rows = stmt.query_map(params![seq, investigation], |row| {
        Ok(serde_json::json!({
            "sha256":row.get::<_,String>(0)?,"bytes":row.get::<_,i64>(1)?,
            "parser_schema":row.get::<_,String>(2)?,"mode":row.get::<_,String>(3)?,
            "acquired":row.get::<_,i64>(4)?
        }))
    })?;
    rows.collect()
}

pub fn recent(case: Option<i64>, before: Option<i64>) -> io::Result<String> {
    with_db(false, |db| {
        let has_receipts = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='hd_page_lineage_v1')", [], |r|r.get::<_,bool>(0)
        )?;
        let ceiling = before.map_or(i64::MAX, |seq| seq - 1);
        let mut stmt = db.prepare(if case.is_some() {
            "SELECT seq,investigation,provider,acquired,observation FROM hd_incident_v1
             WHERE investigation=?2 AND seq<=?1 ORDER BY seq DESC LIMIT 50"
        } else {
            "SELECT seq,investigation,provider,acquired,observation FROM hd_incident_v1
             WHERE seq<=?1 ORDER BY seq DESC LIMIT 50"
        })?;
        let bounds = std::iter::once(ceiling).chain(case);
        let rows = stmt.query_map(rusqlite::params_from_iter(bounds), |r| {
            let record: serde_json::Value = serde_json::from_str(&r.get::<_, String>(4)?)
                .map_err(|_| rusqlite::Error::InvalidQuery)?;
            let investigation: i64 = r.get(1)?;
            let provider: String = r.get(2)?;
            Ok(serde_json::json!({
                "seq": r.get::<_, i64>(0)?,
                "investigation": investigation,
                "provider": provider,
                "acquired": r.get::<_, i64>(3)?,
                "parser": record.get("parser"),
                "sources": if has_receipts { page_sources(db,r.get(0)?,investigation)? } else { Vec::new() },
                "assessment": assessment(db, investigation, &provider, &record)?,
                "relationships": relationships(&record),
                "record": record
            }))
        })?;
        // Keep one decoded row alongside the response buffer. Publish only on success.
        let mut body = vec![b'['];
        for (index, row) in rows.enumerate() {
            if index != 0 {
                body.push(b',');
            }
            serde_json::to_writer(&mut body, &row?).map_err(|_| rusqlite::Error::InvalidQuery)?;
        }
        body.push(b']');
        String::from_utf8(body).map_err(|_| rusqlite::Error::InvalidQuery)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_upload_receipts_are_case_scoped_deduplicated_and_atomic() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE investigations(id INTEGER PRIMARY KEY); INSERT INTO investigations VALUES(1),(2);")?;
        let row = br#"{"Name":"Synthetic","BreachDate":"2024-02-29","IsVerified":true,"DataClasses":["Names"],"Unrecognised":"synthetic-ignored-marker"}"#;
        let expected = ring::digest::digest(&ring::digest::SHA256, row)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let first = upload_batch(&db, 1, row, "hibp")?;
        assert_eq!(first.inserted, 1);
        let json = serde_json::to_value(&first).map_err(|_| rusqlite::Error::InvalidQuery)?;
        assert_eq!(json["source_receipt"]["sha256"], expected);
        assert_eq!(json["source_receipt"]["bytes"], row.len());
        assert!(!json.to_string().contains("synthetic-ignored-marker"));
        assert_eq!(upload_batch(&db, 1, row, "hibp")?.duplicates, 1);
        assert_eq!(upload_batch(&db, 2, row, "hibp")?.inserted, 1);
        assert_eq!(
            db.query_row("SELECT count(*) FROM hd_page_receipt_v1", [], |r| r
                .get::<_, i64>(0))?,
            2
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM hd_page_lineage_v1", [], |r| r
                .get::<_, i64>(0))?,
            2
        );
        let cross_case: i64=db.query_row("SELECT count(*) FROM hd_page_lineage_v1 l JOIN hd_incident_v1 i ON i.seq=l.observation JOIN hd_page_receipt_v1 r ON r.id=l.receipt WHERE i.investigation<>r.investigation",[],|r|r.get(0))?;
        assert_eq!(cross_case, 0);
        let seq: i64 = db.query_row(
            "SELECT seq FROM hd_incident_v1 WHERE investigation=1",
            [],
            |row| row.get(0),
        )?;
        let sources = page_sources(&db, seq, 1)?;
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0]["sha256"], expected);
        assert!(page_sources(&db, seq, 2)?.is_empty());
        db.execute_batch("CREATE TRIGGER fixture_fail_receipt BEFORE INSERT ON hd_page_receipt_v1 WHEN NEW.investigation=1 BEGIN SELECT RAISE(ABORT,'synthetic receipt fault'); END;")?;
        let other=br#"{"Name":"Synthetic second","BreachDate":"2024-02-29","IsVerified":true,"DataClasses":["Names"]}"#;
        assert!(upload_batch(&db, 1, other, "hibp").is_err());
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM hd_incident_v1 WHERE investigation=1",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            1
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM hd_page_receipt_v1", [], |r| r
                .get::<_, i64>(0))?,
            2
        );
        Ok(())
    }

    #[test]
    fn cef_omits_free_text_and_counts_it() {
        let line = b"CEF:0|Vendor|Product|1|Class|Synthetic incident notice|5|externalId=example-1 rt=1700000000000";
        let parsed = Cef::parse(line).expect("valid bounded CEF fixture");
        let json = serde_json::to_value(&parsed).expect("serialize CEF observation");
        assert!(json["source_event"].get("name").is_none());
        assert_eq!(json["ignored_fields"], 1);
        assert!(!json.to_string().contains("Synthetic incident notice"));
    }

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
        assert_eq!((s.rejected_oversize, s.rejected_schema), (1, 1));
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
    fn oversized_record_recovers_at_next_line() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE investigations(id INTEGER PRIMARY KEY);
             INSERT INTO investigations VALUES(1);",
        )?;
        let valid = r#"{"Name":"Example","BreachDate":"2024-02-29","IsVerified":true,"DataClasses":["Passwords"]}"#;
        let oversized = "x".repeat(LIMIT as usize * 3 + 17);
        let input = format!("{oversized}\n{valid}\ninvalid-json\n{valid}\n");
        let stats = ingest::<Hibp>(&db, 1, input.as_bytes())?;
        assert_eq!(stats.inserted, 1);
        assert_eq!(stats.duplicates, 1);
        assert_eq!(stats.rejected, 2);
        assert_eq!(stats.rejected_oversize, 1);
        assert_eq!(stats.rejected_schema, 1);
        assert_eq!(
            stats.rejected,
            stats.rejected_oversize + stats.rejected_schema
        );
        let count: i64 = db.query_row("SELECT COUNT(*) FROM hd_incident_v1", [], |r| r.get(0))?;
        assert_eq!(count, 1);
        Ok(())
    }

    #[test]
    fn line_payload_limit_excludes_framing() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE investigations(id INTEGER PRIMARY KEY);
             INSERT INTO investigations VALUES(1);",
        )?;
        let valid = r#"{"Name":"Example","BreachDate":"2024-02-29","IsVerified":true,"DataClasses":["Passwords"]}"#;
        let exact = format!("{valid}{}", " ".repeat(LIMIT as usize - valid.len()));
        let input = format!("{exact}\n{exact}\r\n{exact} \r\n{exact}");
        let stats = ingest::<Hibp>(&db, 1, input.as_bytes())?;
        assert_eq!((stats.inserted, stats.duplicates), (1, 2));
        assert_eq!(stats.rejected, 1);
        assert_eq!(stats.rejected_oversize, 1);
        assert_eq!(stats.rejected_schema, 0);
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
    fn incident_indexes_are_idempotent_and_scoped() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE investigations(id INTEGER PRIMARY KEY);
             INSERT INTO investigations VALUES(1);",
        )?;
        db.execute_batch(SCHEMA)?;
        db.execute_batch(SCHEMA)?;
        let mut stmt = db.prepare("PRAGMA index_list('hd_incident_v1')")?;
        let names: Vec<String> = stmt
            .query_map([], |row| row.get(1))?
            .collect::<rusqlite::Result<_>>()?;
        assert!(names.iter().any(|name| name == "hd_incident_v1_history"));
        assert!(names.iter().any(|name| name == "hd_incident_v1_recent"));
        assert!(
            names
                .iter()
                .any(|name| name == "hd_incident_v1_case_recent")
        );
        Ok(())
    }

    #[test]
    fn incident_api_exposes_persisted_parser_provenance() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE investigations(id INTEGER PRIMARY KEY);
             INSERT INTO investigations VALUES(1);",
        )?;
        let source = r#"{"Name":"Example","BreachDate":"2024-02-29","IsVerified":true,"DataClasses":["Names"]}"#;
        assert_eq!(upload_batch(&db, 1, source.as_bytes(), "hibp")?.inserted, 1);
        let (seq, provider, acquired, observation): (i64, String, i64, String) = db.query_row(
            "SELECT seq,provider,acquired,observation FROM hd_incident_v1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let parsed: serde_json::Value =
            serde_json::from_str(&observation).map_err(|_| rusqlite::Error::InvalidQuery)?;
        assert!(seq > 0);
        assert!(acquired > 0);
        assert_eq!(provider, Hibp::PROVIDER);
        assert_eq!(parsed["parser"], "hibp-v3/1");
        assert_eq!(parsed["incident"], "Example");
        assert_eq!(parsed["ignored_fields"], 0);
        Ok(())
    }

    #[test]
    fn transactional_import_rolls_back_on_database_failure() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE investigations(id INTEGER PRIMARY KEY);
             INSERT INTO investigations VALUES(1);",
        )?;
        let first = r#"{"Name":"First","BreachDate":"2024-02-29","IsVerified":true,"DataClasses":["Names"]}"#;
        let second = r#"{"Name":"Second","BreachDate":"2024-02-29","IsVerified":true,"DataClasses":["Names"]}"#;
        db.execute_batch(SCHEMA)?;
        db.execute_batch(
            "CREATE TRIGGER reject_second_incident
             BEFORE INSERT ON hd_incident_v1
             WHEN NEW.incident = 'Second'
             BEGIN SELECT RAISE(ABORT, 'simulated storage failure'); END;",
        )?;
        let batch = format!("{first}\n{second}\n");
        assert!(upload_batch(&db, 1, batch.as_bytes(), "hibp").is_err());
        let count: i64 =
            db.query_row("SELECT COUNT(*) FROM hd_incident_v1", [], |row| row.get(0))?;
        assert_eq!(count, 0, "failed batch must not leave partial evidence");
        db.execute_batch("DROP TRIGGER reject_second_incident;")?;
        let result = upload_batch(&db, 1, batch.as_bytes(), "hibp")?;
        assert_eq!((result.inserted, result.rejected), (2, 0));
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
    fn sqlite_case_isolation_replay_and_integrity() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE investigations(id INTEGER PRIMARY KEY);
             INSERT INTO investigations VALUES(1),(2);",
        )?;
        let record = br#"{"Name":"IsolationExample","BreachDate":"2024-02-29","IsVerified":true,"DataClasses":["Names"]}"#;
        assert_eq!(upload_batch(&db, 1, record, "hibp")?.inserted, 1);
        assert_eq!(upload_batch(&db, 1, record, "hibp")?.duplicates, 1);
        assert_eq!(upload_batch(&db, 2, record, "hibp")?.inserted, 1);
        let count: i64 = db.query_row("SELECT COUNT(*) FROM hd_incident_v1", [], |r| r.get(0))?;
        assert_eq!(
            count, 2,
            "replay must not duplicate, cases must remain separate"
        );
        for id in [1_i64, 2] {
            let scoped: i64 = db.query_row(
                "SELECT COUNT(*) FROM hd_incident_v1 WHERE investigation=?1",
                [id],
                |r| r.get(0),
            )?;
            assert_eq!(scoped, 1, "each case retains its own observation");
        }
        let integrity: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        assert_eq!(integrity, "ok");
        let fk_violations: i64 =
            db.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
                r.get(0)
            })?;
        assert_eq!(fk_violations, 0);
        Ok(())
    }
}
