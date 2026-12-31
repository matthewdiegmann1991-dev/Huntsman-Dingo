//! Offline audit against the CISA Known Exploited Vulnerabilities (KEV) catalog.
//!
//! Dataset: <https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json>
//! (public domain, no registration, no key). Mirror:
//! <https://raw.githubusercontent.com/cisagov/kev-data/develop/known_exploited_vulnerabilities.json>.
//! The caller supplies the bytes; this module never opens a network connection.
//! Unknown fields are tolerated so newer catalog revisions still parse.
use crate::epss;
use chrono::NaiveDate;
use ring::digest::{SHA256, digest};
use serde::Deserialize;
use std::collections::BTreeMap;

pub const MAX_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 20_000;
pub const MAX_QUERIES: usize = 256;

#[derive(Deserialize)]
pub struct Catalog {
    #[allow(non_snake_case)]
    pub catalogVersion: String,
    #[allow(non_snake_case)]
    pub dateReleased: String,
    pub count: u64,
    pub vulnerabilities: Vec<Entry>,
    /// SHA-256 of the exact bytes that produced this catalog; not read from input.
    #[serde(skip)]
    pub input_sha256: String,
}

#[derive(Deserialize, Clone)]
pub struct Entry {
    #[allow(non_snake_case)]
    pub cveID: String,
    #[allow(non_snake_case)]
    pub vendorProject: String,
    pub product: String,
    #[allow(non_snake_case)]
    pub vulnerabilityName: String,
    pub shortDescription: String,
    pub requiredAction: String,
    #[allow(non_snake_case)]
    pub dateAdded: String,
    #[allow(non_snake_case)]
    pub dueDate: String,
    #[allow(non_snake_case)]
    pub knownRansomwareCampaignUse: String,
    #[serde(default)]
    #[allow(non_snake_case)]
    pub forensicTriage: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub cwes: Vec<String>,
}

/// CISA JSON-schema pattern `^CVE-[0-9]{4}-[0-9]{4,19}$`, case-insensitive input.
pub fn normalise_cve(raw: &str) -> Option<String> {
    let upper = raw.trim().to_ascii_uppercase();
    let rest = upper.strip_prefix("CVE-")?;
    let (year, serial) = rest.split_once('-')?;
    if year.len() != 4
        || !(4..=19).contains(&serial.len())
        || !year
            .bytes()
            .chain(serial.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some(upper)
}

fn valid_date(value: &str) -> bool {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok()
}

fn valid_cwe(value: &str) -> bool {
    value
        .strip_prefix("CWE-")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

/// Parse and fully validate a catalog. Every entry's identifier, dates and
/// controlled vocabularies are checked, and `count` must match the array length.
pub fn parse(bytes: &[u8]) -> Result<Catalog, String> {
    if bytes.len() > MAX_BYTES {
        return Err("catalog exceeds size limit".into());
    }
    let catalog: Catalog = serde_json::from_slice(bytes).map_err(|_| "malformed catalog")?;
    if catalog.vulnerabilities.len() > MAX_ENTRIES {
        return Err("catalog exceeds entry limit".into());
    }
    if catalog.count != catalog.vulnerabilities.len() as u64 {
        return Err("catalog count does not match entries".into());
    }
    if catalog.catalogVersion.is_empty() || catalog.catalogVersion.len() > 64 {
        return Err("invalid catalog version".into());
    }
    let mut catalog = catalog;
    catalog.input_sha256 = input_sha256(bytes);
    let mut seen = std::collections::HashSet::new();
    for entry in &catalog.vulnerabilities {
        if normalise_cve(&entry.cveID).as_deref() != Some(entry.cveID.as_str()) {
            return Err("invalid CVE identifier".into());
        }
        if !seen.insert(entry.cveID.as_str()) {
            return Err("duplicate CVE identifier".into());
        }
        if !valid_date(&entry.dateAdded) || !valid_date(&entry.dueDate) {
            return Err("invalid entry date".into());
        }
        if !matches!(
            entry.knownRansomwareCampaignUse.as_str(),
            "Known" | "Unknown"
        ) {
            return Err("invalid ransomware field".into());
        }
        if entry
            .forensicTriage
            .as_deref()
            .is_some_and(|v| !matches!(v, "Yes" | "No"))
        {
            return Err("invalid forensic triage field".into());
        }
        if !entry.cwes.iter().all(|cwe| valid_cwe(cwe)) {
            return Err("invalid CWE".into());
        }
    }
    Ok(catalog)
}

pub struct Audit<'a> {
    pub catalog: &'a Catalog,
    pub input_sha256: String,
    pub as_of: Option<NaiveDate>,
    pub matches: Vec<Match<'a>>,
    pub unmatched: Vec<String>,
}

pub struct Match<'a> {
    pub entry: &'a Entry,
    /// `Some(true)` when `as_of` is later than the catalog due date.
    pub overdue: Option<bool>,
    pub epss: Option<epss::Epss>,
}

pub fn input_sha256(bytes: &[u8]) -> String {
    digest(&SHA256, bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Join validated queries against a parsed catalog. Output order follows the
/// deduplicated, sorted query list so repeated runs are byte-identical.
pub fn audit<'a>(
    catalog: &'a Catalog,
    queries: &[String],
    as_of: Option<NaiveDate>,
    epss: &epss::Snapshot,
) -> Result<Audit<'a>, String> {
    if queries.is_empty() || queries.len() > MAX_QUERIES {
        return Err("query count out of range".into());
    }
    let mut wanted: Vec<String> = Vec::new();
    for query in queries {
        let cve = normalise_cve(query).ok_or("invalid CVE identifier")?;
        if !wanted.contains(&cve) {
            wanted.push(cve);
        }
    }
    wanted.sort();
    let index: BTreeMap<&str, &Entry> = catalog
        .vulnerabilities
        .iter()
        .map(|entry| (entry.cveID.as_str(), entry))
        .collect();
    let mut matches = Vec::new();
    let mut unmatched = Vec::new();
    for cve in &wanted {
        match index.get(cve.as_str()) {
            Some(entry) => {
                let due = NaiveDate::parse_from_str(&entry.dueDate, "%Y-%m-%d")
                    .map_err(|_| "invalid entry date")?;
                let overdue = as_of.map(|as_of| as_of > due);
                matches.push(Match {
                    entry,
                    overdue,
                    epss: epss.get(cve),
                });
            }
            None => unmatched.push(cve.clone()),
        }
    }
    Ok(Audit {
        catalog,
        input_sha256: catalog.input_sha256.clone(),
        as_of,
        matches,
        unmatched,
    })
}

impl Audit<'_> {
    pub fn to_json(&self) -> serde_json::Value {
        let entries: Vec<serde_json::Value> = self
            .matches
            .iter()
            .map(|matched| {
                let entry = matched.entry;
                serde_json::json!({
                    "cve": entry.cveID,
                    "vendor_project": entry.vendorProject,
                    "product": entry.product,
                    "vulnerability_name": entry.vulnerabilityName,
                    "date_added": entry.dateAdded,
                    "due_date": entry.dueDate,
                    "known_ransomware_campaign_use": entry.knownRansomwareCampaignUse == "Known",
                    "ransomware_field": entry.knownRansomwareCampaignUse,
                    "forensic_triage": entry.forensicTriage,
                    "cwes": entry.cwes,
                    "required_action": entry.requiredAction,
                    "short_description": entry.shortDescription,
                    "overdue": matched.overdue,
                    "epss": matched.epss.map(|e| serde_json::json!({
                        "score": e.epss,
                        "percentile": e.percentile
                    })),
                })
            })
            .collect();
        serde_json::json!({
            "schema": "huntsman-kev-audit-v1",
            "source": "cisa-known-exploited-vulnerabilities",
            "catalog_version": self.catalog.catalogVersion,
            "date_released": self.catalog.dateReleased,
            "catalog_count": self.catalog.count,
            "input_sha256": self.input_sha256,
            "as_of": self.as_of.map(|d| d.to_string()),
            "network_performed": false,
            "note": "KEV membership records known exploitation; it is not a measurement of your exposure. Due dates are US BOD remediation deadlines.",
            "queried": self.matches.len() + self.unmatched.len(),
            "matched": self.matches.len(),
            "unmatched": self.unmatched,
            "overdue_count": self.matches.iter().filter(|m| m.overdue == Some(true)).count(),
            "ransomware_known_count": self.matches.iter().filter(|m| m.entry.knownRansomwareCampaignUse == "Known").count(),
            "entries": entries,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_epss() -> epss::Snapshot {
        epss::parse(b"cve,epss,percentile\n").expect("test value")
    }

    fn entry(cve: &str, due: &str, ransomware: &str) -> serde_json::Value {
        serde_json::json!({
            "cveID": cve, "vendorProject": "Vendor", "product": "Product",
            "vulnerabilityName": "Name", "shortDescription": "d",
            "requiredAction": "a", "dateAdded": "2021-11-03", "dueDate": due,
            "knownRansomwareCampaignUse": ransomware, "notes": "n", "cwes": ["CWE-78"]
        })
    }

    fn catalog(entries: &[serde_json::Value]) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "title": "CISA Catalog of Known Exploited Vulnerabilities",
            "catalogVersion": "2026.01.01", "dateReleased": "2026-01-01T00:00:00.000Z",
            "count": entries.len(), "vulnerabilities": entries
        }))
        .expect("test value")
    }

    const BASE: &[u8] = b"{\"title\":\"x\",\"catalogVersion\":\"1\",\"dateReleased\":\"2026-01-01T00:00:00.000Z\",\"count\":2,\"vulnerabilities\":[{\"cveID\":\"CVE-2021-44228\",\"vendorProject\":\"Apache\",\"product\":\"Log4j2\",\"vulnerabilityName\":\"n\",\"shortDescription\":\"d\",\"requiredAction\":\"a\",\"dateAdded\":\"2021-12-10\",\"dueDate\":\"2021-12-24\",\"knownRansomwareCampaignUse\":\"Known\",\"cwes\":[\"CWE-502\",\"CWE-918\"]},{\"cveID\":\"CVE-2026-107105\",\"vendorProject\":\"T\",\"product\":\"P\",\"vulnerabilityName\":\"n\",\"shortDescription\":\"d\",\"requiredAction\":\"a\",\"dateAdded\":\"2026-12-30\",\"dueDate\":\"2027-01-02\",\"knownRansomwareCampaignUse\":\"Unknown\",\"forensicTriage\":\"No\"}]}";

    #[test]
    fn parses_valid_catalog_with_optional_fields() {
        let parsed = parse(BASE).expect("valid");
        assert_eq!(parsed.vulnerabilities.len(), 2);
        assert_eq!(parsed.vulnerabilities[0].forensicTriage, None);
        assert_eq!(
            parsed.vulnerabilities[1].forensicTriage.as_deref(),
            Some("No")
        );
        assert_eq!(parsed.vulnerabilities[1].notes, None);
        assert!(parsed.vulnerabilities[1].cwes.is_empty());
    }

    #[test]
    fn tolerates_unknown_fields_for_forward_compatibility() {
        let mut value: serde_json::Value = serde_json::from_slice(BASE).expect("test value");
        value["vulnerabilities"][0]["futureField"] = serde_json::json!({"x": 1});
        assert!(parse(&serde_json::to_vec(&value).expect("test value")).is_ok());
    }

    #[test]
    fn rejects_structural_and_count_violations() {
        for mutate in [
            |v: &mut serde_json::Value| v["count"] = serde_json::json!(3),
            |v: &mut serde_json::Value| v["count"] = serde_json::json!(-1),
            |v: &mut serde_json::Value| {
                v.as_object_mut()
                    .expect("test value")
                    .remove("catalogVersion");
            },
            |v: &mut serde_json::Value| v["catalogVersion"] = serde_json::json!(""),
        ] {
            let mut value: serde_json::Value = serde_json::from_slice(BASE).expect("test value");
            mutate(&mut value);
            assert!(parse(&serde_json::to_vec(&value).expect("test value")).is_err());
        }
        assert!(parse(b"not json").is_err());
        assert!(parse(b"").is_err());
    }

    #[test]
    fn rejects_invalid_entries() {
        for mutate in [
            |v: &mut serde_json::Value| {
                v["vulnerabilities"][0]["cveID"] = serde_json::json!("CVE-21-1")
            },
            |v: &mut serde_json::Value| {
                v["vulnerabilities"][0]["cveID"] = serde_json::json!("cve-2021-44228")
            },
            |v: &mut serde_json::Value| {
                v["vulnerabilities"][0]["cveID"] =
                    serde_json::json!("CVE-2021-44228123456789012345")
            },
            |v: &mut serde_json::Value| {
                v["vulnerabilities"][0]["dateAdded"] = serde_json::json!("2021-13-40")
            },
            |v: &mut serde_json::Value| {
                v["vulnerabilities"][0]["dueDate"] = serde_json::json!("2021-02-30")
            },
            |v: &mut serde_json::Value| {
                v["vulnerabilities"][0]["dueDate"] = serde_json::json!("20211224")
            },
            |v: &mut serde_json::Value| {
                v["vulnerabilities"][0]["knownRansomwareCampaignUse"] = serde_json::json!("known")
            },
            |v: &mut serde_json::Value| {
                v["vulnerabilities"][0]["knownRansomwareCampaignUse"] = serde_json::json!("Maybe")
            },
            |v: &mut serde_json::Value| {
                v["vulnerabilities"][1]["forensicTriage"] = serde_json::json!("yes")
            },
            |v: &mut serde_json::Value| {
                v["vulnerabilities"][0]["cwes"] = serde_json::json!(["CWE-"])
            },
            |v: &mut serde_json::Value| {
                v["vulnerabilities"][0]["cwes"] = serde_json::json!(["CWE-7A"])
            },
            |v: &mut serde_json::Value| {
                v["vulnerabilities"][1]["cveID"] = serde_json::json!("CVE-2021-44228")
            },
        ] {
            let mut value: serde_json::Value = serde_json::from_slice(BASE).expect("test value");
            mutate(&mut value);
            assert!(
                parse(&serde_json::to_vec(&value).expect("test value")).is_err(),
                "{value}"
            );
        }
    }

    #[test]
    fn rejects_oversized_input() {
        assert!(parse(&vec![b' '; MAX_BYTES + 1]).is_err());
        let entries: Vec<serde_json::Value> = (0..=MAX_ENTRIES)
            .map(|i| entry(&format!("CVE-2021-{:05}", i + 1), "2022-01-01", "Unknown"))
            .collect();
        assert!(parse(&catalog(&entries)).is_err());
    }

    #[test]
    fn normalises_and_validates_identifiers() {
        for (raw, expected) in [
            ("CVE-2021-44228", Some("CVE-2021-44228")),
            (" cve-2021-44228 ", Some("CVE-2021-44228")),
            ("CVE-1999-0001", Some("CVE-1999-0001")),
            (
                "CVE-2026-1234567890123456789",
                Some("CVE-2026-1234567890123456789"),
            ),
        ] {
            assert_eq!(normalise_cve(raw), expected.map(str::to_owned), "{raw}");
        }
        for raw in [
            "CVE-2021-442",
            "CVE-2021-44228123456789012345",
            "CVE-21-44228",
            "CVE-2021-44A28",
            "CVE-2021-44228;",
            "CVE-2021-44228\u{7f}",
            "",
            "GHSA-xxxx-xxxx-xxxx",
        ] {
            assert_eq!(normalise_cve(raw), None, "{raw}");
        }
    }

    #[test]
    fn audit_joins_sorts_and_deduplicates() {
        let parsed = parse(BASE).expect("test value");
        let result = audit(
            &parsed,
            &[
                "cve-2026-107105".into(),
                "CVE-2021-44228".into(),
                "CVE-2021-44228".into(),
                "CVE-1999-0001".into(),
            ],
            None,
            &no_epss(),
        )
        .expect("test value");
        let json = result.to_json();
        assert_eq!(json["schema"], "huntsman-kev-audit-v1");
        assert_eq!(json["catalog_version"], "1");
        assert_eq!(json["network_performed"], false);
        assert_eq!(json["matched"], 2);
        assert_eq!(json["unmatched"], serde_json::json!(["CVE-1999-0001"]));
        assert_eq!(json["overdue_count"], 0);
        assert_eq!(json["ransomware_known_count"], 1);
        let cves: Vec<&str> = json["entries"]
            .as_array()
            .expect("test value")
            .iter()
            .map(|e| e["cve"].as_str().expect("test value"))
            .collect();
        assert_eq!(cves, ["CVE-2021-44228", "CVE-2026-107105"]);
        assert_eq!(json["entries"][0]["known_ransomware_campaign_use"], true);
        assert_eq!(json["entries"][1]["known_ransomware_campaign_use"], false);
        assert!(json["entries"][0]["overdue"].is_null());
        assert!(json["entries"][0]["epss"].is_null());
        assert_eq!(json["input_sha256"].as_str().expect("test value").len(), 64);
    }

    #[test]
    fn overdue_is_computed_only_against_explicit_as_of() {
        let parsed = parse(BASE).expect("test value");
        let result = audit(
            &parsed,
            &["CVE-2021-44228".into(), "CVE-2026-107105".into()],
            NaiveDate::from_ymd_opt(2026, 12, 31),
            &no_epss(),
        )
        .expect("test value");
        let json = result.to_json();
        assert_eq!(json["as_of"], "2026-12-31");
        assert_eq!(json["entries"][0]["overdue"], true);
        assert_eq!(json["entries"][1]["overdue"], false);
        assert_eq!(json["overdue_count"], 1);
        // Due date itself is not overdue; one day later is.
        let boundary = audit(
            &parsed,
            &["CVE-2021-44228".into()],
            NaiveDate::from_ymd_opt(2021, 12, 24),
            &no_epss(),
        )
        .expect("test value");
        assert_eq!(boundary.to_json()["entries"][0]["overdue"], false);
    }

    #[test]
    fn audit_rejects_bad_queries() {
        let parsed = parse(BASE).expect("test value");
        for queries in [
            vec![],
            vec!["nope".to_string()],
            vec!["CVE-2021-44228".to_string(), "x".to_string()],
        ] {
            assert!(audit(&parsed, &queries, None, &no_epss()).is_err());
        }
        let many: Vec<String> = (0..=MAX_QUERIES)
            .map(|i| format!("CVE-2021-{:05}", i + 1))
            .collect();
        assert!(audit(&parsed, &many, None, &no_epss()).is_err());
    }

    #[test]
    fn audit_joins_epss_scores_from_a_snapshot() {
        let parsed = parse(BASE).expect("test value");
        let scores = epss::parse(
            b"#model_version:v2026.01.01,score_date:2026-01-01T00:00:00+0000\ncve,epss,percentile\nCVE-2021-44228,0.974,9e-05\n",
        )
        .expect("test value");
        let json = audit(
            &parsed,
            &["CVE-2021-44228".into(), "CVE-2026-107105".into()],
            None,
            &scores,
        )
        .expect("test value")
        .to_json();
        assert_eq!(json["entries"][0]["epss"]["score"], 0.974);
        assert_eq!(json["entries"][0]["epss"]["percentile"], 9e-5);
        assert!(
            json["entries"][1]["epss"].is_null(),
            "absent scores stay null"
        );
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            input_sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
