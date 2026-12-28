//! Aggregate-only review of local publication metadata. No requests or link output.
use chrono::{DateTime, FixedOffset, NaiveDate};
use roxmltree::{Document, Node, ParsingOptions};
use serde::Serialize;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::io::Write;

type Result<T> = std::result::Result<T, &'static str>;
const NS: &str = "http://www.sitemaps.org/schemas/sitemap/0.9";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stamp {
    Missing,
    Invalid,
    Conflict,
    Day(NaiveDate),
    Instant(DateTime<FixedOffset>),
}

fn day(value: &str) -> Option<NaiveDate> {
    if crate::incident::valid_date(value) {
        value.parse().ok()
    } else {
        None
    }
}

fn stamp(raw: &str) -> Stamp {
    if let Some(date) = day(raw) {
        return Stamp::Day(date);
    }
    // Never silently truncate sub-nanosecond precision or infer an offset.
    if !raw.is_ascii() || raw.len() < 20 || raw.len() > 35 || !raw[10..].starts_with('T') {
        return Stamp::Invalid;
    }
    if day(&raw[..10]).is_none() || raw.ends_with("-00:00") {
        return Stamp::Invalid;
    }
    if let Some((_, digits)) = raw.split_once('.') {
        let n = digits.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=9).contains(&n) {
            return Stamp::Invalid;
        }
    }
    match DateTime::parse_from_rfc3339(raw) {
        Ok(time) => Stamp::Instant(time),
        Err(_) => Stamp::Invalid,
    }
}

#[derive(Default, Serialize)]
struct Quality {
    kind: &'static str,
    sha256: String,
    entries: usize,
    unique: usize,
    duplicates: usize,
    conflicting: usize,
    missing: usize,
    invalid: usize,
    date_only: usize,
    timestamp: usize,
    future: usize,
}

struct Inventory {
    quality: Quality,
    records: BTreeMap<String, Stamp>,
}

// Only direct protocol children count. Extension tags cannot supply a loc or date.
fn scalar(node: Node<'_, '_>) -> Result<String> {
    let mut value = String::new();
    for child in node.children() {
        if !child.is_text() {
            return Err("expected plain text");
        }
        if let Some(text) = child.text() {
            value.push_str(text);
        }
    }
    Ok(value.trim().to_owned())
}

fn location(value: &str) -> Result<()> {
    if value.chars().count() >= 2048
        || value.contains(['#', '\\'])
        || value.chars().any(|c| c.is_whitespace() || c.is_control())
        || !(value.starts_with("https://") || value.starts_with("http://"))
    {
        return Err("invalid location");
    }
    let authority = value.split_once("://").ok_or("invalid location")?.1;
    if authority.starts_with('/') {
        return Err("empty URL authority");
    }
    let url = url::Url::parse(value).map_err(|_| "invalid absolute URL")?;
    if !url.has_host() || !url.username().is_empty() || url.password().is_some() {
        return Err("invalid URL authority");
    }
    Ok(())
}

fn entry(node: Node<'_, '_>) -> Result<(String, Stamp)> {
    let mut loc = None;
    let mut modified = None;
    for child in node.children().filter(Node::is_element) {
        let tag = child.tag_name();
        if tag.namespace() != Some(NS) {
            continue;
        }
        match tag.name() {
            "loc" if loc.is_none() => loc = Some(scalar(child)?),
            "lastmod" if modified.is_none() => modified = Some(stamp(&scalar(child)?)),
            "loc" | "lastmod" => return Err("ambiguous metadata"),
            "changefreq" | "priority" => {}
            _ => return Err("unexpected protocol field"),
        }
    }
    let loc = loc.ok_or("missing location")?;
    location(&loc)?;
    Ok((loc, modified.unwrap_or(Stamp::Missing)))
}

fn parse(xml: &str, as_of: NaiveDate, sha256: String) -> Result<Inventory> {
    if xml.contains("<!DOCTYPE") {
        return Err("document types are disabled");
    }
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: 400_000,
    };
    let doc = Document::parse_with_options(xml, options).map_err(|_| "invalid or oversized XML")?;
    let root = doc.root_element();
    let (kind, tag) = match (root.tag_name().namespace(), root.tag_name().name()) {
        (Some(NS), "urlset") => ("urlset", "url"),
        (Some(NS), "sitemapindex") => ("sitemapindex", "sitemap"),
        _ => return Err("unsupported root or namespace"),
    };
    let mut q = Quality {
        kind,
        sha256,
        ..Quality::default()
    };
    let mut records = BTreeMap::new();
    for child in root.children().filter(Node::is_element) {
        if !child.has_tag_name((NS, tag)) {
            return Err("unexpected entry type");
        }
        q.entries += 1;
        if q.entries > 50_000 {
            return Err("entry limit exceeded");
        }
        let (key, value) = entry(child)?;
        let prior = records.entry(key).or_insert(value);
        if *prior != value {
            *prior = Stamp::Conflict;
        }
    }
    if records.is_empty() {
        return Err("empty inventory");
    }
    q.unique = records.len();
    q.duplicates = q.entries - q.unique;
    for value in records.values() {
        match value {
            Stamp::Day(d) => {
                q.date_only += 1;
                q.future += usize::from(*d > as_of);
            }
            Stamp::Instant(t) => {
                q.timestamp += 1;
                q.future += usize::from(t.naive_utc().date() > as_of);
            }
            Stamp::Invalid => q.invalid += 1,
            Stamp::Conflict => q.conflicting += 1,
            Stamp::Missing => q.missing += 1,
        }
    }
    Ok(Inventory {
        quality: q,
        records,
    })
}

#[derive(Default, Serialize)]
struct Changes {
    input_relation: &'static str,
    shared: usize,
    added: usize,
    omitted: usize,
    advanced: usize,
    regressed: usize,
    equal: usize,
    precision_changed: usize,
    date_added: usize,
    date_removed: usize,
    both_missing: usize,
    uncertain: usize,
}

fn compare(a: &Inventory, b: &Inventory) -> Result<Changes> {
    if a.quality.kind != b.quality.kind {
        return Err("cannot compare an index with a URL list");
    }
    let mut changes = Changes::default();
    for (key, before) in &a.records {
        let Some(after) = b.records.get(key) else {
            changes.omitted += 1;
            continue;
        };
        changes.shared += 1;
        let order = match (before, after) {
            (Stamp::Day(x), Stamp::Day(y)) => Some(y.cmp(x)),
            (Stamp::Instant(x), Stamp::Instant(y)) => Some(y.cmp(x)),
            _ => None,
        };
        if let Some(direction) = order {
            match direction {
                Ordering::Greater => changes.advanced += 1,
                Ordering::Less => changes.regressed += 1,
                Ordering::Equal => changes.equal += 1,
            }
        } else {
            use Stamp::{Conflict, Invalid, Missing};
            match (before, after) {
                (Conflict | Invalid, _) | (_, Conflict | Invalid) => changes.uncertain += 1,
                (Missing, Missing) => changes.both_missing += 1,
                (Missing, _) => changes.date_added += 1,
                (_, Missing) => changes.date_removed += 1,
                _ => changes.precision_changed += 1,
            }
        }
    }
    changes.added = b.records.len() - changes.shared;
    changes.input_relation = if a.quality.sha256 == b.quality.sha256 {
        "identical_bytes"
    } else if changes.shared == 0 {
        "disjoint_locations"
    } else if changes.uncertain == 0 && a.records == b.records {
        "equivalent_metadata"
    } else {
        "overlapping_locations"
    };
    Ok(changes)
}

fn read(path: &str, as_of: NaiveDate, pin: Option<&str>) -> Result<Inventory> {
    let (bytes, digest) = crate::local_evidence::read(path)?;
    if pin.is_some_and(|value| !value.eq_ignore_ascii_case(&digest)) {
        return Err("prior digest mismatch");
    }
    let xml = std::str::from_utf8(&bytes).map_err(|_| "expected UTF-8")?;
    parse(xml, as_of, digest)
}

fn execute(args: &[String]) -> Result<()> {
    let mut files = Vec::new();
    let mut as_of = None;
    let mut pin = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--as-of" if as_of.is_none() => {
                as_of = day(args.next().ok_or("missing day")?);
                if as_of.is_none() {
                    return Err("invalid day");
                }
            }
            "--prior-sha256" if pin.is_none() => {
                pin = Some(args.next().ok_or("missing digest")?.as_str());
            }
            name if !name.starts_with('-') && files.len() < 2 => files.push(name),
            _ => return Err("unknown option or extra argument"),
        }
    }
    let date = as_of.ok_or("expected --as-of YYYY-MM-DD")?;
    let prior = read(files.first().ok_or("missing local file")?, date, pin)?;
    let later = files.get(1).map(|p| read(p, date, None)).transpose()?;
    let delta = later.as_ref().map(|b| compare(&prior, b)).transpose()?;
    let report = serde_json::json!({
        "schema": 1, "status": "PASS", "coverage": "UNKNOWN",
        "as_of": date.to_string(), "prior": prior.quality,
        "later": later.map(|s| s.quality), "changes": delta
    });
    let mut out = std::io::stdout().lock();
    writeln!(out, "{report}")
        .and_then(|_| out.flush())
        .map_err(|_| "output error")
}

pub(crate) fn command(args: &[String]) -> std::result::Result<(), String> {
    execute(args).map_err(|error| serde_json::json!({"status":"BLOCKED","error":error}).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(entries: &str) -> Result<Inventory> {
        let xml = format!("<urlset xmlns='{NS}'>{entries}</urlset>");
        let date = day("2024-02-29").ok_or("invalid fixture")?;
        parse(&xml, date, String::new())
    }

    fn row(date: &str) -> String {
        format!("<url><loc>https://site.invalid/a</loc><lastmod>{date}</lastmod></url>")
    }

    #[test]
    fn order_independent_equivalent_offsets() -> Result<()> {
        let a = row("2024-03-01T01:00:00+02:00");
        let b = row("2024-02-29T23:00:00Z");
        for xml in [format!("{a}{b}"), format!("{b}{a}")] {
            let q = fixture(&xml)?.quality;
            assert_eq!(q.future, 0);
            assert_eq!(q.duplicates, 1);
            assert_eq!(q.timestamp, 1);
        }
        Ok(())
    }

    #[test]
    fn conflicting_duplicates_never_vote() -> Result<()> {
        let a = row("2024-02-29");
        let b = row("2024-01-01");
        let old = fixture(&a)?;
        for xml in [format!("{a}{b}{a}"), format!("{b}{a}{a}")] {
            let new = fixture(&xml)?;
            assert_eq!(new.quality.conflicting, 1);
            let change = compare(&old, &new)?;
            assert_eq!(change.uncertain, 1);
            assert_eq!(change.regressed + change.advanced + change.equal, 0);
        }
        Ok(())
    }

    #[test]
    fn precision_is_not_chronology() -> Result<()> {
        let a = fixture(&row("2024-02-29"))?;
        let b = fixture(&row("2024-02-29T00:00:00Z"))?;
        assert_eq!(compare(&a, &b)?.precision_changed, 1);
        for invalid in [
            "2023-02-29",
            "2024-01-01T00:00:00",
            "2024-01-01T00:00:00.1234567899Z",
            "2024-01-01T00:00:00-00:00",
        ] {
            assert_eq!(fixture(&row(invalid))?.quality.invalid, 1);
        }
        Ok(())
    }
}
