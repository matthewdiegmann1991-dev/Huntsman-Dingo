#![forbid(unsafe_code)]

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TypedId {
    kind: &'static str,
    value: String,
}

impl TypedId {
    pub fn new(kind: &'static str, value: &str) -> Result<Self, &'static str> {
        let trimmed = value.trim();
        if kind.is_empty() {
            return Err("id kind must not be empty");
        }
        // Display uses the first colon as the kind/value delimiter.
        if !kind
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err("id kind contains disallowed characters");
        }
        if trimmed.is_empty() || trimmed.len() > 128 {
            return Err("id value must be 1..=128 bytes");
        }
        if !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
        {
            return Err("id value contains disallowed characters");
        }
        Ok(Self {
            kind,
            value: trimmed.to_string(),
        })
    }

    pub fn kind(&self) -> &'static str {
        self.kind
    }

    pub fn as_str(&self) -> &str {
        &self.value
    }
}

impl fmt::Display for TypedId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.kind, self.value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimState {
    Verified,
    Corroborated,
    Inferred,
    Unresolved,
    Rejected,
}

impl ClaimState {
    /// Classify host-labelled observations, not independently verified evidence.
    /// Host diversity and a caller's primary-source assertion cannot establish
    /// authenticity or independence; retain them as evidence hints only.
    pub fn from_distinct_sources(
        distinct_source_hosts: usize,
        _has_reported_primary: bool,
        has_conflict: bool,
    ) -> Self {
        if has_conflict || distinct_source_hosts == 0 {
            Self::Unresolved
        } else {
            Self::Inferred
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceRecord {
    pub id: TypedId,
    pub investigation_id: TypedId,
    pub source_id: TypedId,
    pub observed_utc: u64,
    pub claim_state: ClaimState,
    pub digest_sha256: String,
}

impl EvidenceRecord {
    pub fn is_digest_valid(&self) -> bool {
        self.digest_sha256.len() == 64 && self.digest_sha256.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_id_validates_and_formats() {
        let id = TypedId::new("entity", "au_abn_123").ok();
        assert!(id.is_some());
        if let Some(v) = id {
            assert_eq!(v.to_string(), "entity:au_abn_123");
            assert_eq!(v.kind(), "entity");
        }
        assert!(TypedId::new("entity", "").is_err());
        assert!(TypedId::new("entity", "bad id!").is_err());
    }

    #[test]
    fn typed_id_kind_preserves_unambiguous_display() {
        // Colons remain legal in values, but a colon in a kind would
        // make distinct typed IDs display as the same graph key.
        assert!(TypedId::new("a:b", "c").is_err());
        assert_eq!(
            TypedId::new("a", "b:c").map(|id| id.to_string()),
            Ok("a:b:c".to_string())
        );
        for kind in ["", "a b", " a", "a\n", "é", "a/b"] {
            assert!(TypedId::new(kind, "value").is_err(), "{kind:?}");
        }
        for kind in ["source", "SOURCE", "source-v2", "source_v2", "source.v2"] {
            assert_eq!(
                TypedId::new(kind, " value ").map(|id| id.to_string()),
                Ok(format!("{kind}:value"))
            );
        }
    }

    #[test]
    fn host_only_claim_state_preserves_uncertainty_and_conflict() {
        assert_eq!(
            ClaimState::from_distinct_sources(0, false, false),
            ClaimState::Unresolved
        );
        assert_eq!(
            ClaimState::from_distinct_sources(1, false, false),
            ClaimState::Inferred
        );
        assert_eq!(
            ClaimState::from_distinct_sources(2, false, false),
            ClaimState::Inferred
        );
        assert_eq!(
            ClaimState::from_distinct_sources(1, true, false),
            ClaimState::Inferred
        );
        assert_eq!(
            ClaimState::from_distinct_sources(3, true, true),
            ClaimState::Unresolved
        );
    }

    #[test]
    fn evidence_digest_validation() {
        let Ok(id) = TypedId::new("ev", "1") else {
            return;
        };
        let Ok(inv) = TypedId::new("inv", "1") else {
            return;
        };
        let Ok(src) = TypedId::new("src", "1") else {
            return;
        };
        let good = EvidenceRecord {
            id: id.clone(),
            investigation_id: inv.clone(),
            source_id: src.clone(),
            observed_utc: 1,
            claim_state: ClaimState::Inferred,
            digest_sha256: "a".repeat(64),
        };
        let bad = EvidenceRecord {
            id,
            investigation_id: inv,
            source_id: src,
            observed_utc: 1,
            claim_state: ClaimState::Inferred,
            digest_sha256: "short".to_string(),
        };
        assert!(good.is_digest_valid());
        assert!(!bad.is_digest_valid());
    }
}
