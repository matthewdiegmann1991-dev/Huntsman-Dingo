//! Offline reader for the FIRST Exploit Prediction Scoring System (EPSS) bulk CSV.
//!
//! Dataset: <https://epss.empiricalsecurity.com/epss_scores-current.csv.gz> (free, no
//! registration, no key; published daily by FIRST). Unzip before supplying the bytes.
//! The historical archive is <https://github.com/empiricalsec/epss_scores>.
//! Lines starting with `#` are metadata comments; since EPSS v2 the first carries
//! `model_version` and `score_date`. This module never opens a network connection.
//!
//! The live file holds roughly 436,000 rows. To stay inside the Termux memory
//! budget the snapshot is stored as one sorted `Vec` of packed keys and numeric
//! scores rather than a map of heap strings, and lookups binary-search it. Scores
//! are therefore reported as parsed numbers; the SHA-256 of the exact input
//! bytes is kept as the integrity receipt instead of the original text.
use ring::digest::{SHA256, digest};

pub const MAX_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_ROWS: usize = 500_000;
const MAX_LINE: usize = 256;

/// A CVE identifier packed for compact storage: `CVE-<year>-<serial>`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct CveKey {
    pub year: u16,
    pub serial: u64,
}

/// Parse an already normalised `CVE-YYYY-SSSS` identifier, enforcing the CISA
/// schema shape (four-digit year, four to nineteen digit serial) on the text
/// before converting, since leading zeroes would otherwise be lost.
pub fn key_of(normalised: &str) -> Option<CveKey> {
    let rest = normalised.strip_prefix("CVE-")?;
    let (year, serial) = rest.split_once('-')?;
    let shaped = |part: &str, min: usize, max: usize| {
        (min..=max).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit())
    };
    if !shaped(year, 4, 4) || !shaped(serial, 4, 19) {
        return None;
    }
    Some(CveKey {
        year: year.parse().ok()?,
        serial: serial.parse().ok()?,
    })
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Epss {
    pub epss: f64,
    pub percentile: f64,
}

pub struct Snapshot {
    pub model_version: Option<String>,
    pub score_date: Option<String>,
    pub input_sha256: String,
    /// Sorted ascending by key; duplicates are rejected during parsing.
    pub scores: Vec<(CveKey, Epss)>,
}

impl Snapshot {
    /// An empty snapshot for callers without EPSS annotation.
    pub fn empty() -> Snapshot {
        Snapshot {
            model_version: None,
            score_date: None,
            input_sha256: String::new(),
            scores: Vec::new(),
        }
    }

    pub fn get(&self, normalised_cve: &str) -> Option<Epss> {
        let key = key_of(normalised_cve)?;
        self.scores
            .binary_search_by_key(&key, |(k, _)| *k)
            .ok()
            .map(|i| self.scores[i].1)
    }

    pub fn len(&self) -> usize {
        self.scores.len()
    }

    pub fn is_empty(&self) -> bool {
        self.scores.is_empty()
    }
}

/// Strict decimal or scientific notation in [0, 1]. The grammar is checked before
/// parsing so `NaN`, `inf` and overflowing exponents are rejected rather than
/// accepted by the float parser. The live feed writes very small percentiles as
/// `9e-05`, so exponent forms must be supported.
fn ratio(value: &str) -> Option<f64> {
    let bytes = value.as_bytes();
    let mut i = 0;
    let digits = |i: &mut usize| {
        let start = *i;
        while *i < bytes.len() && bytes[*i].is_ascii_digit() {
            *i += 1;
        }
        *i > start
    };
    if !digits(&mut i) {
        return None;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        if !digits(&mut i) {
            return None;
        }
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        if !digits(&mut i) {
            return None;
        }
    }
    if i != bytes.len() {
        return None;
    }
    let parsed: f64 = value.parse().ok()?;
    (parsed.is_finite() && (0.0..=1.0).contains(&parsed)).then_some(parsed)
}

/// Parse the bulk CSV. Rejects malformed rows, out-of-range scores and duplicate
/// identifiers so a report can never silently pick one of two conflicting rows.
pub fn parse(bytes: &[u8]) -> Result<Snapshot, String> {
    if bytes.len() > MAX_BYTES {
        return Err("snapshot exceeds size limit".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "snapshot is not UTF-8")?;
    let input_sha256 = digest(&SHA256, bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut model_version = None;
    let mut score_date = None;
    let mut header_seen = false;
    let mut scores: Vec<(CveKey, Epss)> = Vec::new();
    for line in text.lines() {
        if line.len() > MAX_LINE {
            return Err("snapshot line exceeds limit".into());
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        if let Some(comment) = line.strip_prefix('#') {
            for field in comment.split(',') {
                if let Some((key, value)) = field.split_once(':') {
                    match key.trim() {
                        "model_version" => model_version = Some(value.trim().to_owned()),
                        "score_date" => score_date = Some(value.trim().to_owned()),
                        _ => {}
                    }
                }
            }
            continue;
        }
        if !header_seen {
            if line.split(',').map(str::trim).collect::<Vec<_>>() != ["cve", "epss", "percentile"] {
                return Err("missing column header".into());
            }
            header_seen = true;
            continue;
        }
        if scores.len() >= MAX_ROWS {
            return Err("snapshot exceeds row limit".into());
        }
        let mut fields = line.split(',');
        let cve = fields.next().ok_or("malformed row")?;
        let epss = fields.next().ok_or("malformed row")?;
        let percentile = fields.next().ok_or("malformed row")?;
        if fields.next().is_some() {
            return Err("malformed row".into());
        }
        let key = key_of(&cve.to_ascii_uppercase()).ok_or("invalid CVE identifier")?;
        let value = Epss {
            epss: ratio(epss).ok_or("score out of range")?,
            percentile: ratio(percentile).ok_or("percentile out of range")?,
        };
        scores.push((key, value));
    }
    if !header_seen {
        return Err("missing column header".into());
    }
    // The live feed is already sorted, so this is normally a single linear pass.
    scores.sort_unstable_by_key(|(key, _)| *key);
    if scores.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err("duplicate CVE identifier".into());
    }
    Ok(Snapshot {
        model_version,
        score_date,
        input_sha256,
        scores,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "#model_version:v2026.12.30,score_date:2026-12-30T00:00:00+0000\ncve,epss,percentile\nCVE-1999-0001,0.001,0.012\nCVE-2021-44228,0.974,0.99991\n";

    #[test]
    fn parses_header_metadata_and_rows() {
        let snapshot = parse(BASE.as_bytes()).expect("test value");
        assert_eq!(snapshot.model_version.as_deref(), Some("v2026.12.30"));
        assert_eq!(
            snapshot.score_date.as_deref(),
            Some("2026-12-30T00:00:00+0000")
        );
        assert_eq!(snapshot.len(), 2);
        assert_eq!(snapshot.input_sha256.len(), 64);
        let log4j = snapshot.get("CVE-2021-44228").expect("test value");
        assert!((log4j.epss - 0.974).abs() < 1e-12);
        assert!((log4j.percentile - 0.99991).abs() < 1e-12);
        assert!((snapshot.get("CVE-1999-0001").expect("test value").epss - 0.001).abs() < 1e-12);
        assert_eq!(snapshot.get("CVE-1999-0002"), None);
        assert_eq!(snapshot.get("not-a-cve"), None);
        assert!(!snapshot.is_empty());
    }

    #[test]
    fn accepts_v1_files_without_comment_and_crlf_and_blank_lines() {
        let v1 = "cve,epss,percentile\r\nCVE-1999-0001,0,1\r\n\r\nCVE-1999-0002,1.0,0.5\r\n";
        let snapshot = parse(v1.as_bytes()).expect("test value");
        assert_eq!(snapshot.model_version, None);
        assert_eq!(snapshot.score_date, None);
        assert_eq!(snapshot.len(), 2);
        assert_eq!(snapshot.get("CVE-1999-0001").expect("test value").epss, 0.0);
        assert_eq!(snapshot.get("CVE-1999-0002").expect("test value").epss, 1.0);
    }

    #[test]
    fn accepts_scientific_notation_from_the_live_feed() {
        let live = "#model_version:v2026.06.15,score_date:2026-12-30T12:00:20Z\ncve,epss,percentile\nCVE-2023-20914,0.0006,9e-05\nCVE-1999-0001,1E-2,5.0E-1\nCVE-1999-0002,0.5,1e+0\n";
        let snapshot = parse(live.as_bytes()).expect("test value");
        assert_eq!(snapshot.model_version.as_deref(), Some("v2026.06.15"));
        assert_eq!(snapshot.score_date.as_deref(), Some("2026-12-30T12:00:20Z"));
        assert!(
            (snapshot
                .get("CVE-2023-20914")
                .expect("test value")
                .percentile
                - 9e-5)
                .abs()
                < 1e-12
        );
        assert!((snapshot.get("CVE-1999-0001").expect("test value").epss - 0.01).abs() < 1e-12);
        assert_eq!(
            snapshot
                .get("CVE-1999-0002")
                .expect("test value")
                .percentile,
            1.0
        );
    }

    #[test]
    fn accepts_header_only_snapshot_as_zero_rows() {
        let snapshot = parse("cve,epss,percentile\n".as_bytes()).expect("test value");
        assert!(snapshot.is_empty());
    }

    #[test]
    fn accepts_unsorted_input_and_sorts_it() {
        let unsorted = "cve,epss,percentile\ncve-2021-00002,0.2,0.2\nCVE-1999-00001,0.1,0.1\nCVE-2021-00001,0.3,0.3\n";
        let snapshot = parse(unsorted.as_bytes()).expect("test value");
        assert!(
            snapshot.scores.windows(2).all(|w| w[0].0 < w[1].0),
            "sorted and free of duplicates"
        );
        assert_eq!(
            snapshot.get("CVE-2021-00001").expect("test value").epss,
            0.3
        );
        assert_eq!(
            snapshot.get("CVE-2021-00002").expect("test value").epss,
            0.2
        );
        assert_eq!(
            snapshot.get("CVE-1999-00001").expect("test value").epss,
            0.1
        );
    }

    #[test]
    fn rejects_malformed_snapshots() {
        for bad in [
            "",
            "no header",
            "cve,epss\nCVE-1999-0001,0.5\n",
            "cve,epss,percentile,extra\nCVE-1999-0001,0.5,0.5,1\n",
            "cve,epss,percentile\nCVE-1999-0001,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001,0.5,0.5,1\n",
            "cve,epss,percentile\nCVE-99-1,0.5,0.5\n",
            "cve,epss,percentile\nCVE-1999-1,0.5,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001x,0.5,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001,1.5,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001,-0.1,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001,NaN,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001,inf,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001,0.5,2\n",
            "cve,epss,percentile\nCVE-1999-0001,0.5,abc\n",
            "cve,epss,percentile\nCVE-1999-0001,0.5,\n",
            "cve,epss,percentile\nCVE-1999-0001,0.5,0.5\nCVE-1999-0001,0.6,0.6\n",
            "cve,epss,percentile\nCVE-1999-0001,1e,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001,1e+,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001,e5,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001,.5,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001,5.,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001,1.5e,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001,1e400,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001,0x1,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001,+0.5,0.5\n",
            "cve,epss,percentile\nCVE-1999-0001,-0.5,0.5\n",
            "cve,epss,percentile\nCVE-999-0001,0.5,0.5\n",
        ] {
            assert!(parse(bad.as_bytes()).is_err(), "{bad:?}");
        }
        assert!(parse(&[0xff, 0xfe]).is_err());
    }

    #[test]
    fn rejects_oversized_input() {
        assert!(parse(&vec![b'a'; MAX_BYTES + 1]).is_err());
        let mut huge = String::from("cve,epss,percentile\n");
        for i in 0..=MAX_ROWS {
            huge.push_str(&format!("CVE-2021-{:05},0.1,0.1\n", i + 1));
        }
        assert!(parse(huge.as_bytes()).is_err());
        let long = format!(
            "cve,epss,percentile\nCVE-2021-00001,{},0.1\n",
            "1".repeat(300)
        );
        assert!(parse(long.as_bytes()).is_err());
    }

    #[test]
    fn key_round_trips_every_schema_shape() {
        for (raw, year, serial) in [
            ("CVE-1999-0001", 1999, 1),
            ("CVE-2021-44228", 2021, 44228),
            ("CVE-2026-1234567890123456789", 2026, 1234567890123456789),
        ] {
            let key = key_of(raw).expect("test value");
            assert_eq!((key.year, key.serial), (year, serial));
            // The packed key is a lookup index, so lookups agree on the same text.
            assert_eq!(
                parse(format!("cve,epss,percentile\n{raw},0.5,0.5\n").as_bytes())
                    .expect("test value")
                    .get(raw),
                Some(Epss {
                    epss: 0.5,
                    percentile: 0.5
                })
            );
        }
        assert_eq!(key_of("cve-2021-44228"), None);
        assert_eq!(key_of("CVE-2021-44228 "), None);
        assert_eq!(key_of("CVE-21-1"), None);
        assert_eq!(key_of("CVE-2021-1-1"), None);
        assert_eq!(key_of("CVE-2021-99999999999999999999"), None);
    }

    #[test]
    fn row_footprint_is_packed() {
        // Two 16-byte records per row: this is what keeps a 436k-row feed small.
        assert_eq!(std::mem::size_of::<(CveKey, Epss)>(), 32);
        assert_eq!(std::mem::size_of::<CveKey>(), 16);
    }
}
