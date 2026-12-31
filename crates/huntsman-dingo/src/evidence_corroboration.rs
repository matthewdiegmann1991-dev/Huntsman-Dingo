//! Offline, bounded evidence-source comparison. Never infers authenticity from a URL.
use std::collections::BTreeMap;

/// One externally supplied claim about a public observation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Claim<'a> {
    pub subject: &'a str,
    pub predicate: &'a str,
    pub value: &'a str,
    /// Stable identifier of the *underlying origin*, not its mirror or hostname.
    pub origin: &'a str,
    /// Caller-verified provenance, e.g. an inspected signed record.
    pub verified: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Assessment {
    pub subject: String,
    pub predicate: String,
    pub value: String,
    pub distinct_origins: usize,
    pub verified_origins: usize,
    pub conflicts: bool,
    pub status: &'static str,
}

/// Bound memory and work independently of attacker-controlled input length.
pub const MAX_CLAIMS: usize = 256;
pub const MAX_FIELD_BYTES: usize = 512;

/// Deterministic grouping. Repeated mirrors of one origin never count twice.
/// Ignore surrounding whitespace in origin IDs only. Keep claim text verbatim.
/// A conflicting value makes every candidate for that subject/predicate CONFLICTED.
/// A verified origin is not an authentication of the underlying claim.
pub fn assess(claims: &[Claim<'_>]) -> Result<Vec<Assessment>, &'static str> {
    if claims.len() > MAX_CLAIMS {
        return Err("too many claims");
    }
    type Origins<'a> = BTreeMap<&'a str, bool>;
    type Values<'a> = BTreeMap<&'a str, Origins<'a>>;
    let mut groups: BTreeMap<(&str, &str), Values<'_>> = BTreeMap::new();
    for claim in claims {
        if [claim.subject, claim.predicate, claim.value, claim.origin]
            .iter()
            .any(|field| field.len() > MAX_FIELD_BYTES || field.trim().is_empty())
        {
            return Err("invalid claim field");
        }
        let origins = groups
            .entry((claim.subject, claim.predicate))
            .or_default()
            .entry(claim.value)
            .or_default();
        let verified = origins.entry(claim.origin.trim()).or_default();
        *verified |= claim.verified;
    }
    let mut output = Vec::new();
    for ((subject, predicate), values) in groups {
        let conflicts = values.len() > 1;
        for (value, origins) in values {
            let distinct_origins = origins.len();
            let verified_origins = origins.values().filter(|verified| **verified).count();
            let status = if conflicts {
                "CONFLICTED"
            } else if verified_origins >= 2 {
                "CORROBORATED"
            } else if verified_origins == 1 {
                "SINGLE_VERIFIED_ORIGIN"
            } else {
                "UNVERIFIED"
            };
            output.push(Assessment {
                subject: subject.to_owned(),
                predicate: predicate.to_owned(),
                value: value.to_owned(),
                distinct_origins,
                verified_origins,
                conflicts,
                status,
            });
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim<'a>(value: &'a str, origin: &'a str, verified: bool) -> Claim<'a> {
        Claim {
            subject: "public-contract",
            predicate: "reported-payment",
            value,
            origin,
            verified,
        }
    }

    #[test]
    fn mirrored_claims_are_not_independent() {
        let result = assess(&[
            claim("100", "government-ledger", true),
            claim("100", "government-ledger", true),
            claim("100", "government-ledger", false),
        ])
        .expect("bounded input");
        assert_eq!(result[0].distinct_origins, 1);
        assert_eq!(result[0].status, "SINGLE_VERIFIED_ORIGIN");
    }

    #[test]
    fn padded_origins_cannot_inflate_corroboration() {
        let claims = [
            claim("100", "ledger", true),
            claim("100", "\u{a0}ledger\t", true),
        ];
        let result = assess(&claims).expect("bounded input");
        assert_eq!(result[0].distinct_origins, 1);
        assert_eq!(result[0].verified_origins, 1);
        assert_eq!(result[0].status, "SINGLE_VERIFIED_ORIGIN");
        assert_eq!(claims[1].origin, "\u{a0}ledger\t");
    }

    #[test]
    fn blank_fields_and_oversized_padding_are_rejected() {
        let padding = " ".repeat(MAX_FIELD_BYTES) + "a";
        for input in [
            claim("100", " \t", true),
            claim("\u{a0}", "ledger", true),
            claim("100", &padding, true),
        ] {
            assert_eq!(assess(&[input]), Err("invalid claim field"));
        }
    }

    #[test]
    fn independent_verified_origins_correlate() {
        let result = assess(&[
            claim("100", "government-ledger", true),
            claim("100", "supplier-receipt", true),
        ])
        .expect("bounded input");
        assert_eq!(result[0].status, "CORROBORATED");
    }

    #[test]
    fn contradictions_override_corroboration() {
        let result = assess(&[
            claim("100", "government-ledger", true),
            claim("100", "supplier-receipt", true),
            claim("200", "supplier-invoice", true),
        ])
        .expect("bounded input");
        assert_eq!(result.len(), 2);
        assert!(
            result
                .iter()
                .all(|item| item.conflicts && item.status == "CONFLICTED")
        );
    }

    #[test]
    fn unverified_sources_do_not_become_verified() {
        let result = assess(&[
            claim("100", "mirror-a", false),
            claim("100", "mirror-b", false),
        ])
        .expect("bounded input");
        assert_eq!(result[0].status, "UNVERIFIED");
    }

    #[test]
    fn malformed_and_excessive_input_is_rejected() {
        assert!(assess(&[claim("", "source", true)]).is_err());
        assert!(assess(&[claim("100", "", true)]).is_err());
        assert!(assess(&[claim("100", &"x".repeat(MAX_FIELD_BYTES + 1), true)]).is_err());
        assert!(assess(&vec![claim("100", "source", true); MAX_CLAIMS + 1]).is_err());
    }

    #[test]
    fn stable_order_independent_of_input_order() {
        let mut claims = vec![claim("200", "b", true), claim("100", "a", true)];
        let first = assess(&claims).expect("valid");
        claims.reverse();
        assert_eq!(first, assess(&claims).expect("valid"));
    }
}
