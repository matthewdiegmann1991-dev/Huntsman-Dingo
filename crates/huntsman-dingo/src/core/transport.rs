#![forbid(unsafe_code)]

use std::net::IpAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyMode {
    Socks5h,
    HttpConnect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyPolicy {
    pub mode: ProxyMode,
    pub endpoint: String,
    pub fail_closed: bool,
}

impl ProxyPolicy {
    pub fn validated(mode: ProxyMode, endpoint: &str) -> Result<Self, &'static str> {
        let trimmed = endpoint.trim();
        if trimmed.is_empty() {
            return Err("proxy endpoint must not be empty");
        }
        let expected_prefix = match mode {
            ProxyMode::Socks5h => "socks5h://",
            ProxyMode::HttpConnect => "http://",
        };
        if !trimmed.starts_with(expected_prefix) {
            return Err("proxy endpoint scheme does not match mode");
        }
        Ok(Self {
            mode,
            endpoint: trimmed.to_string(),
            fail_closed: true,
        })
    }

    pub fn allows_direct_fallback(&self) -> bool {
        !self.fail_closed
    }
}

pub fn is_blocked_public_target(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || v4.is_multicast()
                // Special-use ranges are not generally reachable public targets.
                // Use explicit CIDR masks for compatibility with the Android toolchain.
                || {
                    let addr = u32::from(v4);
                    [
                        (0x0000_0000_u32, 8),  // 0.0.0.0/8
                        (0x6440_0000, 10),     // shared address space (CGNAT)
                        (0xc000_0000, 24),     // IETF protocol assignments
                        (0xc000_0200, 24),     // TEST-NET-1
                        (0xc612_0000, 15),     // benchmarking
                        (0xc633_6400, 24),     // TEST-NET-2
                        (0xcb00_7100, 24),     // TEST-NET-3
                        (0xf000_0000, 4),      // reserved
                    ]
                    .iter()
                    .any(|&(prefix, bits)| {
                        let mask = u32::MAX << (32 - bits);
                        addr & mask == prefix
                    })
                }
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_blocked_public_target(IpAddr::V4(mapped));
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
                // RFC 3849 documentation prefix is not a public destination.
                || (u128::from(v6) >> 96) == 0x2001_0db8
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn proxy_policy_fails_closed_by_default() {
        let p = ProxyPolicy::validated(ProxyMode::Socks5h, "socks5h://127.0.0.1:9050").ok();
        assert!(p.is_some());
        if let Some(policy) = p {
            assert!(policy.fail_closed);
            assert!(!policy.allows_direct_fallback());
        }
        assert!(ProxyPolicy::validated(ProxyMode::Socks5h, "http://127.0.0.1:8080").is_err());
        assert!(ProxyPolicy::validated(ProxyMode::HttpConnect, " ").is_err());
    }

    #[test]
    fn mapped_ipv4_addresses_cannot_bypass_existing_deny_rules() {
        for addr in [
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::new(10, 0, 0, 1),
            Ipv4Addr::new(172, 16, 0, 1),
            Ipv4Addr::new(192, 168, 0, 1),
            Ipv4Addr::new(169, 254, 0, 1),
            Ipv4Addr::UNSPECIFIED,
            Ipv4Addr::BROADCAST,
            Ipv4Addr::new(224, 0, 0, 1),
        ] {
            assert!(is_blocked_public_target(IpAddr::V4(addr)));
            assert!(is_blocked_public_target(IpAddr::V6(addr.to_ipv6_mapped())));
        }
        let addr = Ipv4Addr::new(1, 1, 1, 1);
        assert_eq!(
            is_blocked_public_target(IpAddr::V6(addr.to_ipv6_mapped())),
            is_blocked_public_target(IpAddr::V4(addr))
        );
    }

    #[test]
    fn rejects_special_use_ipv4_and_mapped_ipv6() {
        for addr in [
            Ipv4Addr::new(0, 1, 2, 3),
            Ipv4Addr::new(100, 64, 0, 1),
            Ipv4Addr::new(100, 127, 255, 254),
            Ipv4Addr::new(192, 0, 0, 9),
            Ipv4Addr::new(192, 0, 2, 1),
            Ipv4Addr::new(198, 18, 0, 1),
            Ipv4Addr::new(198, 19, 255, 254),
            Ipv4Addr::new(198, 51, 100, 1),
            Ipv4Addr::new(203, 0, 113, 1),
            Ipv4Addr::new(240, 0, 0, 1),
        ] {
            assert!(is_blocked_public_target(IpAddr::V4(addr)), "{addr}");
            assert!(
                is_blocked_public_target(IpAddr::V6(addr.to_ipv6_mapped())),
                "{addr}"
            );
        }
        assert!(is_blocked_public_target(IpAddr::V6(
            "2001:db8::1".parse().expect("valid documentation IPv6"),
        )));
        assert!(!is_blocked_public_target(IpAddr::V6(
            "2606:4700:4700::1111".parse().expect("valid public IPv6"),
        )));
        for addr in [
            Ipv4Addr::new(100, 63, 255, 255),
            Ipv4Addr::new(100, 128, 0, 1),
            Ipv4Addr::new(198, 17, 255, 255),
            Ipv4Addr::new(198, 20, 0, 1),
            Ipv4Addr::new(1, 1, 1, 1),
        ] {
            assert!(!is_blocked_public_target(IpAddr::V4(addr)), "{addr}");
        }
    }

    #[test]
    fn blocks_non_public_targets_against_ssrf() {
        assert!(is_blocked_public_target(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert!(is_blocked_public_target(IpAddr::V4(Ipv4Addr::new(
            10, 0, 0, 1
        ))));
        assert!(is_blocked_public_target(IpAddr::V4(Ipv4Addr::new(
            169, 254, 169, 254
        ))));
        assert!(is_blocked_public_target(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        assert!(!is_blocked_public_target(IpAddr::V4(Ipv4Addr::new(
            1, 1, 1, 1
        ))));
    }
}
