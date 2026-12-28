//! Local, bounded comparison of two evidence snapshots. No implicit network,
//! clock, jurisdiction, exchange rate or assertion of source completeness.
use ring::digest::{SHA256, digest};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{Read, Write};
use std::iter::Peekable;
use std::str::Chars;

type Result<T> = std::result::Result<T, &'static str>;
type Rows = BTreeMap<String, Vec<String>>;
const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ROWS: usize = 20_000;
const MAX_CELLS: usize = 200_000;
const MONEY: [&str; 3] = ["authorised", "executed", "currency"];

fn day(raw: &str) -> Result<String> {
    let value = if raw.len() == 8 && raw.bytes().all(|c| c.is_ascii_digit()) {
        format!("{}-{}-{}", &raw[..4], &raw[4..6], &raw[6..])
    } else {
        raw.to_owned()
    };
    if !crate::incident::valid_date(&value) {
        return Err("invalid calendar day");
    }
    Ok(value)
}

// Fixed-width, non-negative digit strings compare exactly in lexical order.
// 56 digits need no floating point or conversion to machine-size integers.
fn amount(raw: &str) -> Result<String> {
    let (whole, fraction) = raw.split_once('.').unwrap_or((raw, ""));
    if whole.is_empty()
        || whole.len() > 38
        || fraction.len() > 18
        || raw.ends_with('.')
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err("invalid non-negative decimal");
    }
    Ok(format!("{whole:0>38}{fraction:0<18}"))
}

// Strict UTF-8 CSV with escaped quotes, multiline fields and CR/LF/CRLF.
// Enforce field count while scanning, before allocating an unbounded row.
fn record(input: &mut Peekable<Chars<'_>>) -> Result<Vec<String>> {
    let mut fields = Vec::new();
    loop {
        if fields.len() == 64 {
            return Err("too many columns");
        }
        let mut value = String::new();
        if input.next_if_eq(&'"').is_some() {
            loop {
                match input.next() {
                    Some('"') if input.next_if_eq(&'"').is_none() => break,
                    Some(ch) => value.push(ch),
                    None => return Err("unterminated quote"),
                }
            }
        } else {
            while let Some(ch) = input.next_if(|ch| !matches!(ch, ',' | '\r' | '\n')) {
                if ch == '"' {
                    return Err("unexpected quote");
                }
                value.push(ch);
            }
        }
        if value.len() > 131_072 {
            return Err("field too long");
        }
        fields.push(value);
        match input.next() {
            Some(',') => continue,
            Some('\r') => {
                input.next_if_eq(&'\n');
                break;
            }
            Some('\n') | None => break,
            _ => return Err("unexpected text after quote"),
        }
    }
    Ok(fields)
}

#[derive(Serialize)]
struct Receipt {
    path: String,
    sha256: String,
    rows: usize,
    unique: usize,
    duplicates: usize,
}

struct Snapshot {
    fields: Vec<String>,
    key: String,
    rows: Rows,
    receipt: Receipt,
}

fn normalize(name: &str, value: &mut String, financial: bool) -> Result<()> {
    match name {
        "valid_from" | "expiry_date" if !value.is_empty() => *value = day(value)?,
        "expiry_date" if financial => return Err("missing financial expiry"),
        "authorised" | "executed" if financial => *value = amount(value)?,
        "currency" if financial => {
            if value.len() != 3 || !value.bytes().all(|b| b.is_ascii_alphabetic()) {
                return Err("invalid currency");
            }
            value.make_ascii_uppercase();
        }
        "group" if value.trim().is_empty() => return Err("empty group"),
        _ => {}
    }
    Ok(())
}

fn read(path: &str, key: Option<&str>, financial: bool) -> Result<Snapshot> {
    let mut bytes = Vec::new();
    // Reject named pipes before open, then recheck the actual file handle.
    if !std::path::Path::new(path).is_file() {
        return Err("expected regular file");
    }
    let file = File::open(path).map_err(|_| "cannot open snapshot")?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err("expected regular file");
    }
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read snapshot")?;
    if bytes.len() as u64 > MAX_BYTES || bytes.contains(&0) {
        return Err("oversize snapshot or NUL");
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| "invalid UTF-8")?;
    let mut input = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .chars()
        .peekable();
    let mut names = BTreeMap::new();
    for (i, field) in record(&mut input)?.into_iter().enumerate() {
        let name = field.trim().to_lowercase();
        if name.is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
            return Err("invalid column");
        }
        if names.insert(name, i).is_some() {
            return Err("duplicate column");
        }
    }
    let key = if let Some(key) = key {
        key.trim().to_lowercase()
    } else {
        let mut choices = ["id", "record_id", "order_id"]
            .into_iter()
            .filter(|k| names.contains_key(*k));
        let name = choices.next().ok_or("missing ID column")?;
        if choices.next().is_some() {
            return Err("specify --id-column");
        }
        name.to_owned()
    };
    if matches!(key.as_str(), "valid_from" | "expiry_date")
        || (financial && MONEY.contains(&key.as_str()))
    {
        return Err("invalid ID column");
    }
    if financial && !MONEY.iter().all(|k| names.contains_key(*k)) {
        return Err("missing financial columns");
    }
    let id = *names.get(&key).ok_or("unknown ID column")?;
    let mut rows = Rows::new();
    let mut count = 0;
    while input.peek().is_some() {
        count += 1;
        if count > MAX_ROWS || count * names.len() > MAX_CELLS {
            return Err("row or cell limit");
        }
        let mut values = record(&mut input)?;
        if values.len() != names.len() {
            return Err("incorrect column count");
        }
        let identity = &values[id];
        if identity.is_empty()
            || identity != identity.trim()
            || identity.chars().any(char::is_control)
        {
            return Err("invalid ID");
        }
        let identity = identity.clone();
        for (name, &i) in &names {
            normalize(name, &mut values[i], financial)?;
        }
        if let (Some(&start), Some(&end)) = (names.get("valid_from"), names.get("expiry_date")) {
            if !values[end].is_empty() && values[start] > values[end] {
                return Err("reversed validity interval");
            }
        }
        let ordered: Vec<_> = names
            .values()
            .map(|&i| std::mem::take(&mut values[i]))
            .collect();
        if let Some(previous) = rows.get(&identity) {
            if *previous != ordered {
                return Err("conflicting duplicate ID");
            }
        } else {
            rows.insert(identity, ordered);
        }
    }
    if rows.is_empty() {
        return Err("empty snapshot");
    }
    let mut sha256 = String::with_capacity(64);
    for b in digest(&SHA256, &bytes).as_ref() {
        write!(&mut sha256, "{b:02x}").map_err(|_| "digest formatting")?;
    }
    let receipt = Receipt {
        path: path.to_owned(),
        sha256,
        rows: count,
        unique: rows.len(),
        duplicates: count - rows.len(),
    };
    Ok(Snapshot {
        fields: names.into_keys().collect(),
        key,
        rows,
        receipt,
    })
}

#[derive(Default, Serialize)]
struct Stats<'a> {
    group: Option<&'a str>,
    currency: Option<&'a str>,
    total: usize,
    eligible: usize,
    reappeared: usize,
    same_cohort_reappeared: usize,
    all_eligible_absent: bool,
    absent: usize,
    absent_ids: Vec<&'a str>,
}

// The summary deliberately contains no source paths, user-defined headers,
// group labels, record identifiers or values. Counts can overlap.
#[derive(Serialize)]
struct Summary {
    schema: u8,
    status: &'static str,
    coverage: &'static str,
    cutoff: String,
    financial: bool,
    input_relation: &'static str,
    shared: usize,
    unchanged: usize,
    changed: usize,
    added: usize,
    missing: usize,
    eligible: usize,
    eligible_absent: usize,
    cohorts_with_eligible: usize,
    cohorts_all_eligible_absent: usize,
    moved: usize,
    retained_expired: usize,
    expiry_removed: usize,
    expired_to_current_window: usize,
    comparable_balances: usize,
    executed_decreases: usize,
}

#[derive(Default, Serialize)]
struct Review<'a> {
    moved_ids: Vec<&'a str>,
    expiry_removed_ids: Vec<&'a str>,
    expired_to_current_window_ids: Vec<&'a str>,
    executed_decrease_ids: Vec<&'a str>,
    comparable_balances: usize,
}

type Counts = BTreeMap<&'static str, usize>;

#[derive(Serialize)]
struct Report<'a> {
    schema: u8,
    status: &'static str,
    cutoff: &'a str,
    id_column: &'a str,
    financial: bool,
    sources: [&'a Receipt; 2],
    scope: &'static str,
    coverage: &'static str,
    validity: [Counts; 2],
    added_ids: Vec<&'a str>,
    missing_ids: Vec<&'a str>,
    changed_fields: BTreeMap<&'a str, Vec<&'a str>>,
    excluded_from_prior_cohorts: BTreeMap<&'a str, &'static str>,
    retained_expired_ids: Vec<&'a str>,
    cohorts: Vec<Stats<'a>>,
    review: Review<'a>,
}

impl Report<'_> {
    fn summary(&self) -> Summary {
        let [first, second] = self.sources;
        let shared = first.unique - self.missing_ids.len();
        let changed = self.changed_fields.len();
        let input_relation = if first.sha256 == second.sha256 {
            "identical_bytes"
        } else if shared == 0 {
            "disjoint_ids"
        } else if changed == 0 && shared == first.unique && shared == second.unique {
            "equivalent_records"
        } else {
            "overlapping_ids"
        };
        let active = self.cohorts.iter().filter(|c| c.eligible > 0);
        let lost = self.cohorts.iter().filter(|c| c.all_eligible_absent);
        Summary {
            schema: 1,
            status: self.status,
            coverage: self.coverage,
            cutoff: self.cutoff.to_owned(),
            financial: self.financial,
            input_relation,
            shared,
            unchanged: shared - changed,
            changed,
            added: self.added_ids.len(),
            missing: self.missing_ids.len(),
            eligible: self.cohorts.iter().map(|c| c.eligible).sum(),
            eligible_absent: self.cohorts.iter().map(|c| c.absent).sum(),
            cohorts_with_eligible: active.count(),
            cohorts_all_eligible_absent: lost.count(),
            moved: self.review.moved_ids.len(),
            retained_expired: self.retained_expired_ids.len(),
            expiry_removed: self.review.expiry_removed_ids.len(),
            expired_to_current_window: self.review.expired_to_current_window_ids.len(),
            comparable_balances: self.review.comparable_balances,
            executed_decreases: self.review.executed_decrease_ids.len(),
        }
    }
}

fn field<'a>(fields: &[String], row: &'a [String], name: &str) -> Option<&'a str> {
    let pos = fields.binary_search_by(|s| s.as_str().cmp(name)).ok()?;
    Some(&row[pos])
}

fn validity(fields: &[String], row: &[String], cutoff: &str) -> &'static str {
    if field(fields, row, "valid_from").is_some_and(|start| start > cutoff) {
        return "not_yet_valid";
    }
    match field(fields, row, "expiry_date") {
        None | Some("") => "unknown",
        Some(end) if end < cutoff => "expired",
        _ => "within_expiry",
    }
}

fn compare<'a>(
    prior: &'a Snapshot,
    later: &'a Snapshot,
    cutoff: &'a str,
    financial: bool,
) -> Result<Report<'a>> {
    let fields = &prior.fields;
    if fields != &later.fields {
        return Err("snapshot schemas differ");
    }
    let mut result = Report {
        schema: 1,
        status: "PASS",
        cutoff,
        id_column: &prior.key,
        financial,
        sources: [&prior.receipt, &later.receipt],
        scope: "ID continuity in supplied snapshots only; completeness and cause unknown",
        coverage: "UNKNOWN",
        validity: Default::default(),
        added_ids: Vec::new(),
        missing_ids: Vec::new(),
        changed_fields: BTreeMap::new(),
        excluded_from_prior_cohorts: BTreeMap::new(),
        retained_expired_ids: Vec::new(),
        cohorts: Vec::new(),
        review: Review::default(),
    };
    let mut cohorts = BTreeMap::new();
    for (id, row) in &prior.rows {
        let current = later.rows.get(id);
        if let Some(new) = current {
            if new != row {
                let changes = fields
                    .iter()
                    .zip(row.iter().zip(new))
                    .filter(|(_, (old, new))| old != new)
                    .map(|(name, _)| name.as_str())
                    .collect();
                result.changed_fields.insert(id, changes);
            }
        } else {
            result.missing_ids.push(id);
        }
        let group = field(fields, row, "group");
        let currency = field(fields, row, "currency");
        let stats = cohorts.entry((group, currency)).or_insert_with(|| Stats {
            group,
            currency,
            ..Stats::default()
        });
        stats.total += 1;
        let state = validity(fields, row, cutoff);
        *result.validity[0].entry(state).or_default() += 1;
        // Review every matched ID before filtering eligibility. A balance may
        // fall even after an order was previously recorded as fully executed.
        let mut moved = false;
        if let Some(new) = current {
            let now = validity(fields, new, cutoff);
            if field(fields, row, "expiry_date").is_some_and(|v| !v.is_empty())
                && field(fields, new, "expiry_date") == Some("")
            {
                result.review.expiry_removed_ids.push(id);
            }
            if state == "expired" && now == "within_expiry" {
                result.review.expired_to_current_window_ids.push(id);
            }
            moved =
                group != field(fields, new, "group") || currency != field(fields, new, "currency");
            if moved {
                result.review.moved_ids.push(id);
            } else if financial {
                result.review.comparable_balances += 1;
                if field(fields, new, "executed") < field(fields, row, "executed") {
                    result.review.executed_decrease_ids.push(id);
                }
            }
        }
        let settled =
            financial && field(fields, row, "authorised") <= field(fields, row, "executed");
        let reason = match state {
            "expired" | "not_yet_valid" => Some(state),
            "unknown" if field(fields, row, "expiry_date").is_some() => Some(state),
            _ if settled => Some("no_positive_balance"),
            _ => None,
        };
        if let Some(reason) = reason {
            result.excluded_from_prior_cohorts.insert(id, reason);
            continue;
        }
        stats.eligible += 1;
        if current.is_some() {
            stats.reappeared += 1;
            stats.same_cohort_reappeared += usize::from(!moved);
        } else {
            stats.absent += 1;
            stats.absent_ids.push(id);
        }
    }
    for stats in cohorts.values_mut() {
        stats.all_eligible_absent = stats.eligible > 0 && stats.absent == stats.eligible;
    }
    result.cohorts = cohorts.into_values().collect();
    for (id, row) in &later.rows {
        let state = validity(fields, row, cutoff);
        *result.validity[1].entry(state).or_default() += 1;
        if !prior.rows.contains_key(id) {
            result.added_ids.push(id);
        } else if state == "expired" {
            result.retained_expired_ids.push(id);
        }
    }
    Ok(result)
}

fn execute(args: &[String]) -> Result<()> {
    let [first, second, rest @ ..] = args else {
        return Err("expected prior.csv later.csv --cutoff YYYY-MM-DD");
    };
    let mut cutoff = None;
    let mut key = None;
    let mut financial = false;
    let mut summary = false;
    let mut prior_hash = None;
    let mut options = rest.iter();
    while let Some(flag) = options.next() {
        match flag.as_str() {
            "--financial" if !financial => financial = true,
            "--summary" if !summary => summary = true,
            "--prior-sha256" if prior_hash.is_none() => {
                let hash = options.next().ok_or("missing prior digest")?;
                if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err("invalid prior digest");
                }
                prior_hash = Some(hash.to_ascii_lowercase());
            }
            "--cutoff" if cutoff.is_none() => {
                cutoff = Some(day(options.next().ok_or("missing cutoff")?)?);
            }
            "--id-column" if key.is_none() => {
                key = Some(options.next().ok_or("missing ID column")?.as_str());
            }
            _ => return Err("unknown or repeated option"),
        }
    }
    let cutoff = cutoff.ok_or("missing --cutoff")?;
    let before = read(first, key, financial)?;
    if prior_hash.is_some_and(|hash| hash != before.receipt.sha256) {
        return Err("prior snapshot digest mismatch");
    }
    let after = read(second, Some(&before.key), financial)?;
    let report = compare(&before, &after, &cutoff, financial)?;
    let mut out = std::io::stdout().lock();
    let counts = report.summary();
    if summary {
        serde_json::to_writer(&mut out, &counts)
    } else {
        #[derive(Serialize)]
        struct Detailed<'a> {
            summary: Summary,
            #[serde(flatten)]
            report: Report<'a>,
        }
        let detail = Detailed {
            summary: counts,
            report,
        };
        serde_json::to_writer(&mut out, &detail)
    }
    .map_err(|_| "cannot write report")?;
    writeln!(out)
        .and_then(|_| out.flush())
        .map_err(|_| "cannot flush report")
}

pub(crate) fn command(args: &[String]) -> std::result::Result<(), String> {
    execute(args).map_err(|error| serde_json::json!({"status":"BLOCKED","error":error}).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_exact_amounts() -> Result<()> {
        assert_eq!(day("20240229")?, day("2024-02-29")?);
        assert!(day("21000229").is_err());
        assert!(day("00000000").is_err());
        assert_eq!(amount("001.10")?, amount("1.1")?);
        assert!(amount("1.000000000000000001")? > amount("1")?);
        for bad in ["", ".5", "-1", "3.", "1.0.0", "NaN", "1e10"] {
            assert!(amount(bad).is_err());
        }
        Ok(())
    }

    #[test]
    fn csv_boundaries() -> Result<()> {
        let mut input = "a,\"b,c\",\"d\"\"e\nf\"\r\n1,2,".chars().peekable();
        assert_eq!(record(&mut input)?, ["a", "b,c", "d\"e\nf"]);
        assert_eq!(record(&mut input)?, ["1", "2", ""]);
        assert!(input.peek().is_none());
        for bad in ["\"x", "x\"y", "\"x\"y"] {
            assert!(record(&mut bad.chars().peekable()).is_err());
        }
        Ok(())
    }
}
