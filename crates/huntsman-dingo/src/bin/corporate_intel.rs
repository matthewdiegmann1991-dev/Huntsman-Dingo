#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used)]

//! Audit local corporate claims. Source hashes are supplied, not authenticated.
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read, Write};
use std::process::ExitCode;

const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_ROWS: usize = 10_000;

#[derive(Default)]
struct Group {
    observations: BTreeSet<(Option<u16>, String)>,
    known: BTreeSet<u16>,
}

#[derive(Default, Debug, PartialEq)]
struct Summary {
    rows: usize,
    groups: usize,
    repeats: usize,
    conflicts: usize,
}

fn valid_date(s: &str) -> bool {
    if s.len() != 10 || !s.is_ascii() || &s[4..5] != "-" || &s[7..8] != "-" {
        return false;
    }
    let number = |v: &str| {
        if v.bytes().all(|b| b.is_ascii_digit()) {
            v.parse::<u32>().unwrap_or(0)
        } else {
            0
        }
    };
    let year = number(&s[..4]);
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match number(&s[5..7]) {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return false,
    };
    year > 0 && (1..=days).contains(&number(&s[8..]))
}

fn valid_id(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b":_.-".contains(&b))
}

fn audit(input: impl Read) -> Result<Summary, &'static str> {
    let mut data = String::new();
    input
        .take(MAX_BYTES as u64 + 1)
        .read_to_string(&mut data)
        .map_err(|_| "cannot read bounded UTF-8 input")?;
    if data.is_empty() || data.len() > MAX_BYTES {
        return Err("empty or oversized input");
    }
    let mut groups: BTreeMap<_, Group> = BTreeMap::new();
    let mut summary = Summary::default();
    for line in data.lines() {
        if summary.rows == MAX_ROWS {
            return Err("row limit exceeded");
        }
        let mut fields = line.split('\t');
        let mut next = || fields.next().ok_or("missing field");
        let from = next()?;
        let to = next()?;
        let relation = next()?;
        let date = next()?;
        let stake = next()?;
        let hash = next()?;
        if fields.next().is_some() || !valid_id(from) || !valid_id(to) || from == to {
            return Err("invalid field count or entity ID");
        }
        if !matches!(relation, "equity" | "parent" | "subsidiary" | "bottler") || !valid_date(date)
        {
            return Err("invalid relation or effective date");
        }
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("expected a SHA-256 digest");
        }
        let bps = match stake {
            "-" => None,
            s if relation == "equity" && s.len() <= 5 && s.bytes().all(|b| b.is_ascii_digit()) => {
                let value = s.parse::<u16>().map_err(|_| "invalid basis points")?;
                if value > 10_000 {
                    return Err("stake exceeds 100 percent");
                }
                Some(value)
            }
            _ => return Err("invalid or inapplicable stake"),
        };
        let key = (from, to, relation, date);
        let group = groups.entry(key).or_default();
        summary.rows += 1;
        if !group.observations.insert((bps, hash.to_ascii_lowercase())) {
            summary.repeats += 1;
        }
        group.known.extend(bps);
    }
    summary.groups = groups.len();
    summary.conflicts = groups.values().filter(|g| g.known.len() > 1).count();
    Ok(summary)
}

fn run() -> Result<(), &'static str> {
    if std::env::args_os().len() != 1 {
        return Err("usage: corporate_intel < claims.tsv");
    }
    let s = audit(io::stdin().lock())?;
    writeln!(
        io::stdout().lock(),
        r#"{{"rows":{},"groups":{},"repeats":{},"conflicts":{}}}"#,
        s.rows,
        s.groups,
        s.repeats,
        s.conflicts
    )
    .map_err(|_| "output failed")
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("corporate_intel: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(stake: &str) -> String {
        format!("a\tb\tequity\t2024-02-29\t{stake}\t{}\n", "a".repeat(64))
    }

    #[test]
    fn distinguishes_unknown_zero_and_disagreement() {
        let mut data = row("-");
        data.push_str(&row("0"));
        assert_eq!(audit(data.as_bytes()).expect("valid").conflicts, 0);
        data.push_str(&row("10000"));
        data.push_str(&row("0").replace(&"a".repeat(64), &"A".repeat(64)));
        data.push_str(&row("0").replace(&"a".repeat(64), &"b".repeat(64)));
        let s = audit(data.as_bytes()).expect("valid");
        assert_eq!((s.rows, s.groups, s.repeats, s.conflicts), (5, 1, 1, 1));
    }

    #[test]
    fn separates_dates_direction_and_relationships() {
        let a = row("5000");
        let b = row("6000").replace("2024", "2000");
        let c = row("7000").replace("a\tb", "b\ta");
        let d = row("-").replace("equity", "bottler");
        let first = audit(format!("{a}{b}{c}{d}").as_bytes()).expect("valid");
        let second = audit(format!("{d}{c}{b}{a}").as_bytes()).expect("valid");
        assert_eq!(first, second);
        assert_eq!((first.groups, first.conflicts), (4, 0));
    }

    #[test]
    fn malformed_claims_fail_closed() {
        for bad in [
            String::new(),
            row("10001"),
            row("+1"),
            row(""),
            row("2").replace("equity", "parent"),
            row("-").replace("2024", "1900"),
            row("-").replace("2024", "שש"),
            row("-").replace("a\tb", "b\tb"),
            row("-").replace(&"a".repeat(64), "missing"),
            row("-").replace('\n', "\textra\n"),
        ] {
            assert!(audit(bad.as_bytes()).is_err());
        }
    }

    #[test]
    fn limits_apply_even_to_duplicates() {
        let mut data = row("-").repeat(MAX_ROWS);
        assert_eq!(audit(data.as_bytes()).expect("limit").rows, MAX_ROWS);
        data.push_str(&row("-"));
        assert!(audit(data.as_bytes()).is_err());
        assert!(audit(io::repeat(b'x')).is_err());
    }
}
