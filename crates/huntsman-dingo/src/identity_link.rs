//! Conservative, bounded identity-link gate for historical and consent-based records.
//! Similar names, shared locations and mirrors never establish identity.
use std::collections::BTreeMap;

pub const MAX_LINK_EVIDENCE: usize = 128;
pub const MAX_IDENTIFIER_BYTES: usize = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinkStatus {
    Unknown,
    Candidate,
    Verified,
    Conflicted,
}

#[derive(Clone, Copy, Debug)]
pub struct LinkEvidence<'a> {
    /// Identifier of the underlying document, not its hosting website.
    pub origin: &'a str,
    /// Caller-attested: independently verified, directly identifying evidence.
    pub direct_identifier: bool,
    /// Caller-attested: direct identifier applies to both records.
    pub connects_both: bool,
    /// Caller-attested: directly documented incompatible identity.
    pub excludes_match: bool,
}

/// Only evaluates caller-supplied provenance assertions; does not authenticate documents.
/// Callers must not derive `direct_identifier` from names or geographic coincidence.
pub fn assess_identity_link(
    left: &str,
    right: &str,
    evidence: &[LinkEvidence<'_>],
) -> Result<LinkStatus, &'static str> {
    if left.trim().is_empty()
        || right.trim().is_empty()
        || left.len() > MAX_IDENTIFIER_BYTES
        || right.len() > MAX_IDENTIFIER_BYTES
        || left.chars().any(char::is_control)
        || right.chars().any(char::is_control)
        || evidence.len() > MAX_LINK_EVIDENCE
    {
        return Err("invalid identity link input");
    }
    if left.trim() == right.trim() {
        return Err("identity records must be distinct");
    }
    let mut seen = BTreeMap::new();
    let mut linked = false;
    let mut excluded = false;
    for item in evidence {
        let origin = item.origin.trim();
        if origin.is_empty()
            || item.origin.len() > MAX_IDENTIFIER_BYTES
            || item.origin.chars().any(char::is_control)
        {
            return Err("invalid evidence origin");
        }
        // A source cannot assert a direct match or exclusion while denying direct evidence.
        if (!item.direct_identifier && (item.connects_both || item.excludes_match))
            || (item.connects_both && item.excludes_match)
        {
            return Err("inconsistent evidence flags");
        }
        let assertions = (
            item.direct_identifier,
            item.connects_both,
            item.excludes_match,
        );
        // Mirrors cannot vote independently; conflicting copies fail closed.
        if let Some(previous) = seen.insert(origin, assertions) {
            if previous != assertions {
                return Err("conflicting duplicate origin");
            }
            continue;
        }
        if item.direct_identifier {
            linked |= item.connects_both;
            excluded |= item.excludes_match;
        }
    }
    Ok(match (linked, excluded, seen.is_empty()) {
        (true, true, _) | (false, true, _) => LinkStatus::Conflicted,
        (true, false, _) => LinkStatus::Verified,
        (false, false, true) => LinkStatus::Unknown,
        (false, false, false) => LinkStatus::Candidate,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evidence(
        origin: &'static str,
        direct: bool,
        both: bool,
        excludes: bool,
    ) -> LinkEvidence<'static> {
        LinkEvidence {
            origin,
            direct_identifier: direct,
            connects_both: both,
            excludes_match: excludes,
        }
    }

    #[test]
    fn names_and_places_are_not_identity_proof() {
        assert_eq!(
            assess_identity_link("a", "b", &[evidence("name-match", false, false, false)]),
            Ok(LinkStatus::Candidate)
        );
    }

    #[test]
    fn no_evidence_is_unknown() {
        assert_eq!(assess_identity_link("a", "b", &[]), Ok(LinkStatus::Unknown));
    }

    #[test]
    fn verified_direct_link_is_required() {
        assert_eq!(
            assess_identity_link("a", "b", &[evidence("judgment", true, true, false)]),
            Ok(LinkStatus::Verified)
        );
    }

    #[test]
    fn contradictions_fail_closed() {
        assert_eq!(
            assess_identity_link(
                "a",
                "b",
                &[
                    evidence("record-a", true, true, false),
                    evidence("record-b", true, false, true),
                ],
            ),
            Ok(LinkStatus::Conflicted)
        );
    }

    #[test]
    fn duplicate_origins_reject_conflicting_assertions() {
        assert_eq!(
            assess_identity_link(
                "a",
                "b",
                &[
                    evidence("court", false, false, false),
                    evidence(" court ", true, true, false),
                ],
            ),
            Err("conflicting duplicate origin")
        );
    }

    #[test]
    fn identical_mirrors_do_not_change_result() {
        assert_eq!(
            assess_identity_link(
                "a",
                "b",
                &[
                    evidence("court", true, true, false),
                    evidence(" court ", true, true, false),
                ],
            ),
            Ok(LinkStatus::Verified)
        );
    }

    #[test]
    fn input_order_does_not_change_outcome() {
        let a = evidence("court", true, true, false);
        let b = evidence("registry", true, false, true);
        assert_eq!(
            assess_identity_link("a", "b", &[a, b]),
            assess_identity_link("a", "b", &[b, a])
        );
    }

    #[test]
    fn contradictory_flags_fail_closed() {
        assert_eq!(
            assess_identity_link("a", "b", &[evidence("name-only", false, true, false)]),
            Err("inconsistent evidence flags")
        );
        assert_eq!(
            assess_identity_link("a", "b", &[evidence("name-only", false, false, true)]),
            Err("inconsistent evidence flags")
        );
    }

    #[test]
    fn single_source_cannot_assert_both_match_and_exclusion() {
        assert_eq!(
            assess_identity_link("a", "b", &[evidence("court", true, true, true)]),
            Err("inconsistent evidence flags")
        );
    }

    #[test]
    fn control_characters_cannot_poison_identity_or_provenance() {
        assert_eq!(
            assess_identity_link("a\n", "b", &[]),
            Err("invalid identity link input")
        );
        assert_eq!(
            assess_identity_link("a", "b", &[evidence("court\nmirror", true, true, false)]),
            Err("invalid evidence origin")
        );
        assert_eq!(
            assess_identity_link("a", "b", &[evidence("court\t", true, true, false)]),
            Err("invalid evidence origin")
        );
    }

    #[test]
    fn invalid_inputs_are_rejected() {
        assert!(assess_identity_link("", "b", &[]).is_err());
        assert!(assess_identity_link("a", " a ", &[]).is_err());
        assert!(assess_identity_link("a", "b", &[evidence(" ", true, true, false)]).is_err());
        assert!(
            assess_identity_link(
                "a",
                "b",
                &vec![evidence("a", false, false, false); MAX_LINK_EVIDENCE + 1]
            )
            .is_err()
        );
    }
}
