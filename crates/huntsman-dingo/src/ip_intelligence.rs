//! Offline, deterministic IP intelligence. No external lookups or telemetry.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub fn inspect(raw: &str) -> Result<String, String> {
    let ip: IpAddr = raw.parse().map_err(|_| "invalid IP address".to_string())?;
    let (scope, routable) = match ip {
        IpAddr::V4(ip) => classify_v4(ip),
        IpAddr::V6(ip) => classify_v6(ip),
    };
    let family = if ip.is_ipv4() { "ipv4" } else { "ipv6" };
    // RFC 4291 §2.5.5.2. Preserve the outer scope and classify the embedded address separately.
    let mapped_ipv4 = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped(),
        IpAddr::V4(_) => None,
    };
    Ok(serde_json::json!({
        "mapped_ipv4": mapped_ipv4.map(|v4| serde_json::json!({
            "address": v4.to_string(),
            "scope": classify_v4(v4).0
        })),
        "address": ip.to_string(),
        "family": family,
        "scope": scope,
        "globally_routable_candidate": routable,
        "reachability_verified": false,
        "source": "local-iana-special-purpose-classification",
        "geolocation": null,
        "external_lookup_performed": false
    })
    .to_string())
}

fn classify_v4(ip: Ipv4Addr) -> (&'static str, bool) {
    let a = ip.octets();
    if ip.is_unspecified() {
        return ("unspecified", false);
    }
    if ip.is_loopback() {
        return ("loopback", false);
    }
    if ip.is_private() {
        return ("private", false);
    }
    if ip.is_link_local() {
        return ("link_local", false);
    }
    if ip.is_multicast() {
        return ("multicast", false);
    }
    // IANA limited broadcast /32 takes precedence over reserved 240/4.
    if ip.is_broadcast() {
        return ("limited_broadcast", false);
    }
    if a[0] == 0 || a[0] >= 240 {
        return ("reserved", false);
    }
    if a[0] == 100 && (64..=127).contains(&a[1]) {
        return ("shared_address_space", false);
    }
    if a[0] == 192 && a[1] == 0 && a[2] == 2
        || a[0] == 198 && a[1] == 51 && a[2] == 100
        || a[0] == 203 && a[1] == 0 && a[2] == 113
    {
        return ("documentation", false);
    }
    if a[0] == 198 && (a[1] == 18 || a[1] == 19) {
        return ("benchmarking", false);
    }
    if (a[0] == 192 && a[1] == 0 && a[2] == 0) || (a[0] == 192 && a[1] == 88 && a[2] == 99) {
        return ("special_purpose", false);
    }
    ("public_candidate", true)
}

fn classify_v6(ip: Ipv6Addr) -> (&'static str, bool) {
    let a = ip.octets();
    if ip.is_unspecified() {
        return ("unspecified", false);
    }
    if ip.is_loopback() {
        return ("loopback", false);
    }
    if ip.is_multicast() {
        return ("multicast", false);
    }
    if a[0] & 0xfe == 0xfc {
        return ("unique_local", false);
    }
    if a[0] == 0xfe && a[1] & 0xc0 == 0x80 {
        return ("link_local", false);
    }
    // IANA IPv6 Special-Purpose Address Space. Translation prefixes do
    // not establish reachability of the underlying IPv4 destination.
    match ip.segments() {
        [0x64, 0xff9b, 0, 0, 0, 0, ..] => return ("translation_well_known", false),
        [0x64, 0xff9b, 1, ..] => return ("translation_local", false),
        [0x100, 0, 0, 0, ..] => return ("discard_only", false),
        [0x100, 0, 0, 1, ..] => return ("dummy", false),
        _ => {}
    }
    let [first, second, third, ..] = ip.segments();
    // IANA/RFC 3849 and RFC 9637 documentation ranges.
    if (first == 0x2001 && second == 0x0db8) || (first == 0x3fff && second & 0xf000 == 0) {
        return ("documentation", false);
    }
    if first == 0x2001 && second == 2 && third == 0 {
        return ("benchmarking", false);
    }
    // IETF protocol assignments and SRv6 SIDs are not ordinary unicast
    // candidates. Some specific assignments can be globally reachable;
    // this deliberately conservative offline label is not a routing test.
    if (first == 0x2001 && second < 0x0200) || first == 0x5f00 {
        return ("special_purpose", false);
    }
    // IANA's 6to4 reachability entry is conditional, rather than true.
    if first == 0x2002 {
        return ("transition", false);
    }
    if ip.to_ipv4_mapped().is_some() {
        return ("ipv4_mapped", false);
    }
    if a[0] & 0xe0 != 0x20 {
        return ("reserved", false);
    }
    ("public_candidate", true)
}

#[cfg(test)]
mod tests {
    use super::inspect;
    #[test]
    fn known_scopes() {
        for (ip, scope) in [
            ("127.0.0.1", "loopback"),
            ("10.0.0.1", "private"),
            ("100.64.1.2", "shared_address_space"),
            ("192.0.2.4", "documentation"),
            ("198.18.0.1", "benchmarking"),
            ("8.8.8.8", "public_candidate"),
            ("::1", "loopback"),
            ("fc00::1", "unique_local"),
            ("fe80::1", "link_local"),
            ("2001:db8::1", "documentation"),
        ] {
            let parsed: serde_json::Value = serde_json::from_str(&inspect(ip).unwrap()).unwrap();
            assert_eq!(parsed["scope"], scope, "{ip}");
            assert_eq!(parsed["external_lookup_performed"], false);
        }
    }
    #[test]
    fn additional_special_purpose_ranges_are_not_public_candidates() {
        for (ip, scope) in [
            ("255.255.255.254", "reserved"),
            ("255.255.255.255", "limited_broadcast"),
            ("64:ff9b::", "translation_well_known"),
            ("64:ff9b::ffff:ffff", "translation_well_known"),
            ("64:ff9b::1:0:0", "reserved"),
            ("64:ff9b:1::", "translation_local"),
            ("64:ff9b:1:ffff:ffff:ffff:ffff:ffff", "translation_local"),
            ("64:ff9b:2::", "reserved"),
            ("100::", "discard_only"),
            ("100::ffff:ffff:ffff:ffff", "discard_only"),
            ("100:0:0:1::", "dummy"),
            ("100:0:0:1:ffff:ffff:ffff:ffff", "dummy"),
            ("100:0:0:2::", "reserved"),
            ("2001:2::1", "benchmarking"),
            ("2001:2:0:ffff::1", "benchmarking"),
            ("2001:10::1", "special_purpose"),
            ("2001:2:1::1", "special_purpose"),
            ("2002::1", "transition"),
            ("3fff::1", "documentation"),
            ("3fff:fff:ffff:ffff:ffff:ffff:ffff:ffff", "documentation"),
            ("5f00::1", "special_purpose"),
        ] {
            let value: serde_json::Value = serde_json::from_str(&inspect(ip).unwrap()).unwrap();
            assert_eq!(value["scope"], scope, "{ip}");
            assert_eq!(value["globally_routable_candidate"], false, "{ip}");
            assert_eq!(value["external_lookup_performed"], false);
            assert_eq!(value["reachability_verified"], false);
        }
        for ip in ["2001:200::1", "3fff:1000::1"] {
            let value: serde_json::Value = serde_json::from_str(&inspect(ip).unwrap()).unwrap();
            assert_eq!(value["scope"], "public_candidate", "{ip}");
        }
    }

    #[test]
    fn mapped_addresses_keep_both_scopes() {
        for (ip, address, scope) in [
            ("::ffff:ffff:ffff", "255.255.255.255", "limited_broadcast"),
            ("::ffff:c000:201", "192.0.2.1", "documentation"),
            ("::ffff:10.0.0.1", "10.0.0.1", "private"),
            ("::ffff:127.0.0.1", "127.0.0.1", "loopback"),
        ] {
            let value: serde_json::Value = serde_json::from_str(&inspect(ip).unwrap()).unwrap();
            assert_eq!(value["scope"], "ipv4_mapped");
            assert_eq!(value["mapped_ipv4"]["address"], address);
            assert_eq!(value["mapped_ipv4"]["scope"], scope);
            assert_eq!(value["globally_routable_candidate"], false);
            assert_eq!(value["external_lookup_performed"], false);
        }
        for ip in ["::1", "192.0.2.1", "64:ff9b::c000:201"] {
            let value: serde_json::Value = serde_json::from_str(&inspect(ip).unwrap()).unwrap();
            assert!(value["mapped_ipv4"].is_null());
        }
    }

    #[test]
    fn rejects_non_ip_targets() {
        for input in ["", "example.com", "127.0.0.1/path", " 8.8.8.8", "999.1.1.1"] {
            assert!(inspect(input).is_err(), "{input}");
        }
    }
}
