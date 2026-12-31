//! Offline resolver for the IANA RDAP bootstrap registries.
//!
//! Datasets (public domain, no registration, no key):
//! - <https://data.iana.org/rdap/dns.json> — domain name space, keyed by top-level domain.
//! - <https://data.iana.org/rdap/ipv4.json> — IPv4 allocations, keyed by CIDR.
//! - <https://data.iana.org/rdap/ipv6.json> — IPv6 allocations, keyed by CIDR.
//!
//! Given a target this module reports which RDAP base URLs are authoritative so
//! the caller can make one explicit, opt-in request. It never opens a network
//! connection itself. Where several prefixes match, the longest wins; where that
//! prefix is listed by several services, every service is reported.
use serde::Deserialize;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub const MAX_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_SERVICES: usize = 20_000;
const MAX_URL: usize = 512;

#[derive(Deserialize)]
pub struct Bootstrap {
    pub publication: String,
    pub services: Vec<(Vec<String>, Vec<String>)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    Domain { tld: String },
    Ipv4(Ipv4Addr),
    Ipv6(Ipv6Addr),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Service {
    /// The registry key that matched: a top-level domain or a CIDR string.
    pub key: String,
    pub base_urls: Vec<String>,
}

pub struct Resolution {
    pub target: String,
    pub target_type: &'static str,
    pub registry: &'static str,
    pub publication: String,
    /// Empty when no service is registered for the target.
    pub services: Vec<Service>,
}

impl Target {
    /// Classify an ASCII domain name (≤ 253 bytes) or IP literal. IP literals are
    /// classified as addresses even when they could also parse as names.
    pub fn parse(raw: &str) -> Result<Target, String> {
        let raw = raw.trim();
        if raw.is_empty() || raw.len() > 253 || !raw.is_ascii() {
            return Err("invalid target".into());
        }
        if let Ok(ip) = raw.parse::<IpAddr>() {
            return Ok(match ip {
                IpAddr::V4(addr) => Target::Ipv4(addr),
                IpAddr::V6(addr) => Target::Ipv6(addr),
            });
        }
        let lower = raw.to_ascii_lowercase();
        if raw
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return Err("invalid target".into());
        }
        // A single label is itself the top-level domain, which is a valid
        // bootstrap query for a zone such as `org`.
        let tld = lower
            .rsplit_once('.')
            .map_or(lower.as_str(), |(_, tld)| tld);
        // RFC 1123 label syntax; the final label must not be entirely numeric.
        let valid_label = |label: &str| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        };
        if !lower.split('.').all(valid_label) || tld.bytes().all(|b| b.is_ascii_digit()) {
            return Err("invalid target".into());
        }
        Ok(Target::Domain {
            tld: tld.to_owned(),
        })
    }
}

/// Validate a bootstrap registry file. Invalid CIDR keys are skipped during
/// resolution rather than failing the whole registry.
pub fn parse(bytes: &[u8]) -> Result<Bootstrap, String> {
    if bytes.len() > MAX_BYTES {
        return Err("bootstrap exceeds size limit".into());
    }
    let parsed: Bootstrap = serde_json::from_slice(bytes).map_err(|_| "malformed bootstrap")?;
    if parsed.services.len() > MAX_SERVICES {
        return Err("bootstrap exceeds service limit".into());
    }
    if parsed.publication.is_empty() || parsed.publication.len() > 64 {
        return Err("invalid publication".into());
    }
    for (keys, urls) in &parsed.services {
        if keys.is_empty() || urls.is_empty() {
            return Err("empty bootstrap service".into());
        }
        for url in urls {
            let rest = url
                .strip_prefix("https://")
                .or_else(|| url.strip_prefix("http://"));
            if rest.is_none_or(str::is_empty)
                || url.len() > MAX_URL
                || url.chars().any(char::is_whitespace)
            {
                return Err("invalid bootstrap URL".into());
            }
        }
    }
    Ok(parsed)
}

/// Address bits and prefix length. Both families are aligned to the most
/// significant bit of a u128 (IPv4 shifted up by 96) so one masking path serves
/// both; the family flag keeps them apart.
struct Prefix {
    bits: u128,
    len: u32,
    v6: bool,
}

fn bits_of(addr: IpAddr) -> (u128, bool) {
    match addr {
        IpAddr::V4(v) => (u128::from(u32::from(v)) << 96, false),
        IpAddr::V6(v) => (u128::from(v), true),
    }
}

fn cidr(raw: &str) -> Option<Prefix> {
    let (addr, len) = raw.split_once('/')?;
    let (bits, v6) = bits_of(addr.parse().ok()?);
    let len: u32 = len.parse().ok()?;
    let max = if v6 { 128 } else { 32 };
    if len > max {
        return None;
    }
    Some(Prefix { bits, len, v6 })
}

impl Prefix {
    fn contains(&self, bits: u128, v6: bool) -> bool {
        if self.v6 != v6 {
            return false;
        }
        let shift = 128 - self.len;
        let mask = if shift == 128 { 0 } else { u128::MAX << shift };
        self.bits & mask == bits & mask
    }
}

pub fn resolve_domain(bootstrap: &Bootstrap, tld: &str) -> Result<Resolution, String> {
    let mut services: Vec<Service> = bootstrap
        .services
        .iter()
        .filter(|(keys, _)| keys.iter().any(|key| key == tld))
        .map(|(keys, urls)| Service {
            key: keys.iter().find(|k| *k == tld).cloned().unwrap_or_default(),
            base_urls: urls.clone(),
        })
        .collect();
    services.dedup_by(|a, b| a.base_urls == b.base_urls);
    Ok(Resolution {
        target: tld.to_owned(),
        target_type: "domain",
        registry: "iana-rdap-dns-bootstrap",
        publication: bootstrap.publication.clone(),
        services,
    })
}

pub fn resolve_ip(bootstrap: &Bootstrap, addr: IpAddr) -> Result<Resolution, String> {
    let (bits, v6) = bits_of(addr);
    let mut best_len: Option<u32> = None;
    let mut services: Vec<Service> = Vec::new();
    for (keys, urls) in &bootstrap.services {
        let matching: Vec<(u32, &str)> = keys
            .iter()
            .filter_map(|key| {
                cidr(key)
                    .filter(|prefix| prefix.contains(bits, v6))
                    .map(|prefix| (prefix.len, key.as_str()))
            })
            .collect();
        let Some(len) = matching.iter().map(|(len, _)| *len).max() else {
            continue;
        };
        match best_len {
            Some(best) if best > len => continue,
            Some(best) if best == len => {}
            _ => {
                best_len = Some(len);
                services.clear();
            }
        }
        let key = matching
            .iter()
            .filter(|(matched, _)| *matched == len)
            .map(|(_, key)| *key)
            .collect::<Vec<_>>()
            .join(" ");
        services.push(Service {
            key,
            base_urls: urls.clone(),
        });
    }
    Ok(Resolution {
        target: addr.to_string(),
        target_type: if v6 { "ipv6" } else { "ipv4" },
        registry: if v6 {
            "iana-rdap-ipv6-bootstrap"
        } else {
            "iana-rdap-ipv4-bootstrap"
        },
        publication: bootstrap.publication.clone(),
        services,
    })
}

impl Resolution {
    /// The single authoritative base URL when exactly one service matches and
    /// it offers HTTPS. Callers decide whether to make the network request.
    pub fn https_base(&self) -> Option<&str> {
        if self.services.len() != 1 {
            return None;
        }
        self.services[0]
            .base_urls
            .iter()
            .find(|url| url.starts_with("https://"))
            .map(String::as_str)
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "schema": "huntsman-rdap-bootstrap-v1",
            "target": self.target,
            "target_type": self.target_type,
            "registry": self.registry,
            "publication": self.publication,
            "matched": !self.services.is_empty(),
            "services": self.services.iter().map(|service| serde_json::json!({
                "registry_key": service.key,
                "base_urls": service.base_urls,
                "https": service.base_urls.iter().any(|url| url.starts_with("https://")),
            })).collect::<Vec<_>>(),
            "https_base": self.https_base(),
            "network_performed": false,
            "note": "Bootstrap resolution only. Registration data must be fetched explicitly from the listed RDAP base URL.",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DNS: &str = r#"{"description":"RDAP bootstrap file for Domain Name System registrations","publication":"2026-12-02T20:00:03Z","services":[[["kg"],["http://rdap.cctld.kg/"]],[["tw"],["https://rdap.twnic.tw/","http://rdap.twnic.tw/"]],[["com","net"],["https://rdap.verisign.com/com/v1/"]],[["xn--kpry57d"],["https://ccrdap.twnic.tw/taiwan/"]]]}"#;
    const IPV4: &str = r#"{"description":"RDAP bootstrap file for IPv4 address allocations","publication":"2019-06-07T19:00:02Z","services":[[["41.0.0.0/8"],["https://rdap.afrinic.net/rdap/"]],[["1.0.0.0/8","43.0.0.0/8"],["https://rdap.apnic.net/"]],[["43.0.0.0/10"],["https://rdap.example/apnic-special/"]],[["8.8.0.0/16"],["http://rdap.arin.net/"]]]}"#;
    const IPV6: &str = r#"{"description":"RDAP bootstrap file for IPv6 address allocations","publication":"2024-11-01T22:00:01Z","services":[[["2001:4200::/23","2c00::/12"],["https://rdap.afrinic.net/rdap/"]],[["2001:200::/23"],["https://rdap.apnic.net/"]],[["2001:200::/32"],["https://rdap.apnic.net/apnic-special/"]]]}"#;

    #[test]
    fn classifies_targets() {
        assert_eq!(
            Target::parse(" Example.COM ").expect("test value"),
            Target::Domain { tld: "com".into() }
        );
        assert_eq!(
            Target::parse("a.b.xn--kpry57d").expect("test value"),
            Target::Domain {
                tld: "xn--kpry57d".into()
            }
        );
        assert_eq!(
            Target::parse("8.8.8.8").expect("test value"),
            Target::Ipv4(Ipv4Addr::new(8, 8, 8, 8))
        );
        assert_eq!(
            Target::parse("::1").expect("test value"),
            Target::Ipv6(Ipv6Addr::LOCALHOST)
        );
        assert_eq!(
            Target::parse("2001:4860:4860::8888").expect("test value"),
            Target::Ipv6("2001:4860:4860::8888".parse().expect("test value"))
        );
        for bad in [
            "",
            " ",
            ".com",
            "123",
            "a.",
            "a..com",
            "a .com",
            "example.com\nx",
            "exa mple.com",
            "example.c_m",
            "example.-com",
            "example.com-",
            "münchen.de",
            "example.com/",
            "999.1.1.1",
        ] {
            assert!(Target::parse(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            Target::parse("ORG").expect("test value"),
            Target::Domain {
                tld: "org".to_owned()
            }
        );
        assert!(Target::parse(&format!("{}.com", "a".repeat(300))).is_err());
    }

    #[test]
    fn domain_resolution_matches_exact_tld_only() {
        let resolution =
            resolve_domain(&parse(DNS.as_bytes()).expect("test value"), "tw").expect("test value");
        assert_eq!(resolution.services.len(), 1);
        assert_eq!(resolution.services[0].key, "tw");
        assert_eq!(resolution.https_base(), Some("https://rdap.twnic.tw/"));
        let json = resolution.to_json();
        assert_eq!(json["schema"], "huntsman-rdap-bootstrap-v1");
        assert_eq!(json["matched"], true);
        assert_eq!(json["network_performed"], false);
        assert_eq!(json["registry"], "iana-rdap-dns-bootstrap");
        assert_eq!(json["publication"], "2026-12-02T20:00:03Z");

        let shared =
            resolve_domain(&parse(DNS.as_bytes()).expect("test value"), "net").expect("test value");
        assert_eq!(shared.services[0].key, "net");
        assert_eq!(
            shared.https_base(),
            Some("https://rdap.verisign.com/com/v1/")
        );

        let http_only =
            resolve_domain(&parse(DNS.as_bytes()).expect("test value"), "kg").expect("test value");
        assert_eq!(http_only.services.len(), 1);
        assert_eq!(http_only.https_base(), None);
        assert_eq!(http_only.to_json()["services"][0]["https"], false);

        let punycode = resolve_domain(&parse(DNS.as_bytes()).expect("test value"), "xn--kpry57d")
            .expect("test value");
        assert_eq!(
            punycode.https_base(),
            Some("https://ccrdap.twnic.tw/taiwan/")
        );

        let absent =
            resolve_domain(&parse(DNS.as_bytes()).expect("test value"), "org").expect("test value");
        assert!(absent.services.is_empty());
        assert_eq!(absent.to_json()["matched"], false);
        assert!(absent.https_base().is_none());
    }

    #[test]
    fn ipv4_longest_prefix_wins() {
        let plain = resolve_ip(
            &parse(IPV4.as_bytes()).expect("test value"),
            "1.2.3.4".parse().expect("test value"),
        )
        .expect("test value");
        assert_eq!(plain.https_base(), Some("https://rdap.apnic.net/"));
        assert_eq!(plain.services[0].key, "1.0.0.0/8");
        assert_eq!(plain.target_type, "ipv4");
        assert_eq!(plain.registry, "iana-rdap-ipv4-bootstrap");

        let specific = resolve_ip(
            &parse(IPV4.as_bytes()).expect("test value"),
            "43.1.2.3".parse().expect("test value"),
        )
        .expect("test value");
        assert_eq!(
            specific.https_base(),
            Some("https://rdap.example/apnic-special/")
        );
        assert_eq!(specific.services.len(), 1);
        assert_eq!(specific.services[0].key, "43.0.0.0/10");

        let http_only = resolve_ip(
            &parse(IPV4.as_bytes()).expect("test value"),
            "8.8.4.4".parse().expect("test value"),
        )
        .expect("test value");
        assert_eq!(http_only.https_base(), None);
        assert_eq!(http_only.services[0].base_urls, ["http://rdap.arin.net/"]);

        let boundary = resolve_ip(
            &parse(IPV4.as_bytes()).expect("test value"),
            "43.63.255.255".parse().expect("test value"),
        )
        .expect("test value");
        assert_eq!(boundary.services[0].key, "43.0.0.0/10");
        let outside = resolve_ip(
            &parse(IPV4.as_bytes()).expect("test value"),
            "43.64.0.0".parse().expect("test value"),
        )
        .expect("test value");
        assert_eq!(outside.services[0].key, "43.0.0.0/8");
        assert_eq!(outside.https_base(), Some("https://rdap.apnic.net/"));

        let unmapped = resolve_ip(
            &parse(IPV4.as_bytes()).expect("test value"),
            "9.9.9.9".parse().expect("test value"),
        )
        .expect("test value");
        assert!(unmapped.services.is_empty());
        let v6_into_v4 = resolve_ip(
            &parse(IPV4.as_bytes()).expect("test value"),
            "::1".parse().expect("test value"),
        )
        .expect("test value");
        assert!(v6_into_v4.services.is_empty());
    }

    #[test]
    fn ipv6_longest_prefix_wins() {
        let wide = resolve_ip(
            &parse(IPV6.as_bytes()).expect("test value"),
            "2001:200::1".parse().expect("test value"),
        )
        .expect("test value");
        assert_eq!(
            wide.https_base(),
            Some("https://rdap.apnic.net/apnic-special/")
        );
        assert_eq!(wide.services[0].key, "2001:200::/32");
        let narrow = resolve_ip(
            &parse(IPV6.as_bytes()).expect("test value"),
            "2001:201::1".parse().expect("test value"),
        )
        .expect("test value");
        assert_eq!(narrow.https_base(), Some("https://rdap.apnic.net/"));
        assert_eq!(narrow.services[0].key, "2001:200::/23");
        let afrinic = resolve_ip(
            &parse(IPV6.as_bytes()).expect("test value"),
            "2c00::1".parse().expect("test value"),
        )
        .expect("test value");
        assert_eq!(afrinic.https_base(), Some("https://rdap.afrinic.net/rdap/"));
        let family = resolve_ip(
            &parse(IPV6.as_bytes()).expect("test value"),
            "8.8.8.8".parse().expect("test value"),
        )
        .expect("test value");
        assert!(family.services.is_empty());
    }

    #[test]
    fn reports_all_services_sharing_the_longest_prefix() {
        let tied = r#"{"publication":"2026-01-01T00:00:00Z","services":[[["10.0.0.0/8"],["https://a.example/"]],[["10.0.0.0/8"],["https://b.example/"]]]}"#;
        let resolution = resolve_ip(
            &parse(tied.as_bytes()).expect("test value"),
            "10.1.2.3".parse().expect("test value"),
        )
        .expect("test value");
        assert_eq!(resolution.services.len(), 2);
        assert!(resolution.https_base().is_none(), "ambiguous");
        let keys: Vec<&str> = resolution
            .services
            .iter()
            .map(|s| s.base_urls[0].as_str())
            .collect();
        assert_eq!(keys, ["https://a.example/", "https://b.example/"]);
    }

    #[test]
    fn joins_multiple_matching_keys_of_one_service() {
        let both = r#"{"publication":"2026-01-01T00:00:00Z","services":[[["10.0.0.0/8","10.0.0.0/8"],["https://a.example/"]]]}"#;
        let resolution = resolve_ip(
            &parse(both.as_bytes()).expect("test value"),
            "10.1.2.3".parse().expect("test value"),
        )
        .expect("test value");
        assert_eq!(resolution.services[0].key, "10.0.0.0/8 10.0.0.0/8");
    }

    #[test]
    fn rejects_malformed_bootstraps() {
        for bad in [
            "",
            "not json",
            r#"{"services":[]}"#,
            r#"{"publication":"","services":[]}"#,
            r#"{"publication":"x","services":[[],["https://a/"]]}",
            r#"{"publication":"x","services":[["com"],[]]}"#,
            r#"{"publication":"x","services":[["com"],["ftp://a/"]]}",
            r#"{"publication":"x","services":[["com"],["https://"]]}"#,
            r#"{"publication":"x","services":[["com"],["https://a b/"]]}",
        ] {
            assert!(parse(bad.as_bytes()).is_err(), "{bad}");
        }
        assert!(parse(&vec![b' '; MAX_BYTES + 1]).is_err());
        let many: String = (0..=MAX_SERVICES)
            .map(|i| format!(r#"[["t{i}"],["https://a/"]]"#))
            .collect::<Vec<_>>()
            .join(",");
        let huge = format!(r#"{{"publication":"x","services":[{many}]}}"#);
        assert!(parse(huge.as_bytes()).is_err());
        // Malformed CIDR keys are skipped rather than failing the whole registry.
        let lenient =
            r#"{"publication":"x","services":[[["bad/33","10.0.0.0/8"],["https://a/"]]]}"#;
        let resolution = resolve_ip(
            &parse(lenient.as_bytes()).expect("test value"),
            "10.1.1.1".parse().expect("test value"),
        )
        .expect("test value");
        assert_eq!(resolution.services[0].key, "10.0.0.0/8");
    }
}
