//! Offline, defensive normalization of credential-exposure evidence.
//! No credential collection, plaintext password storage, or remote authentication.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStatus {
    Pass,
    Fail,
    Unknown,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExposureKind {
    BreachMetadata,
    PasswordExposureIndicator,
    AuthenticationObservation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExposureRecord {
    pub subject: String,
    pub source: String,
    pub source_reference: String,
    pub observed_at: String,
    pub kind: ExposureKind,
    pub status: EvidenceStatus,
    pub evidence_digest_sha256: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationError {
    EmptyField(&'static str),
    InvalidDigest,
    SensitiveDescription,
    UnsupportedAuthenticationClaim,
}

fn has_sensitive_material(s: &str) -> bool {
    let lowered = s.to_ascii_lowercase();
    [
        "password=",
        "passwd=",
        "pwd=",
        "authorization:",
        "bearer ",
        "cookie:",
    ]
    .iter()
    .any(|pattern| lowered.contains(pattern))
}

/// Validate externally supplied evidence without making network requests.
/// A reported login result is never accepted as a verified authentication fact.
pub fn normalize(mut record: ExposureRecord) -> Result<ExposureRecord, ValidationError> {
    for (name, value) in [
        ("subject", record.subject.as_str()),
        ("source", record.source.as_str()),
        ("source_reference", record.source_reference.as_str()),
        ("observed_at", record.observed_at.as_str()),
        ("description", record.description.as_str()),
    ] {
        if value.trim().is_empty() {
            return Err(ValidationError::EmptyField(name));
        }
    }
    if record.evidence_digest_sha256.len() != 64
        || !record
            .evidence_digest_sha256
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        return Err(ValidationError::InvalidDigest);
    }
    if has_sensitive_material(&record.description) || has_sensitive_material(&record.subject) {
        return Err(ValidationError::SensitiveDescription);
    }
    if record.kind == ExposureKind::AuthenticationObservation {
        // Legacy Cr3dOv3r heuristics cannot establish authenticated sessions.
        if record.status == EvidenceStatus::Pass {
            return Err(ValidationError::UnsupportedAuthenticationClaim);
        }
        record.status = EvidenceStatus::Unknown;
    }
    record.subject = record.subject.trim().to_owned();
    record.source = record.source.trim().to_owned();
    record.evidence_digest_sha256.make_ascii_lowercase();
    Ok(record)
}

/// Stable evidence identity. SHA-256 is supplied by the evidence-vault layer,
/// not calculated from sensitive plaintext by this module.
pub fn evidence_key(record: &ExposureRecord) -> (&str, &str, &str) {
    (
        &record.source,
        &record.source_reference,
        &record.evidence_digest_sha256,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(kind: ExposureKind, status: EvidenceStatus) -> ExposureRecord {
        ExposureRecord {
            subject: "test@example.invalid".into(),
            source: "offline-fixture".into(),
            source_reference: "fixture:1".into(),
            observed_at: "2026-12-29T00:00:00Z".into(),
            kind,
            status,
            evidence_digest_sha256: "a".repeat(64),
            description: "synthetic breach metadata".into(),
        }
    }
    #[test]
    fn breach_metadata_is_preserved() {
        let input = fixture(ExposureKind::BreachMetadata, EvidenceStatus::Pass);
        assert_eq!(normalize(input.clone()), Ok(input));
    }
    #[test]
    fn authentication_success_cannot_be_inferred() {
        assert_eq!(
            normalize(fixture(
                ExposureKind::AuthenticationObservation,
                EvidenceStatus::Pass
            )),
            Err(ValidationError::UnsupportedAuthenticationClaim)
        );
    }
    #[test]
    fn authentication_failure_is_not_proof_either() {
        let record = normalize(fixture(
            ExposureKind::AuthenticationObservation,
            EvidenceStatus::Fail,
        ));
        assert_eq!(record.map(|r| r.status), Ok(EvidenceStatus::Unknown));
    }
    #[test]
    fn invalid_digest_is_rejected() {
        let mut input = fixture(ExposureKind::BreachMetadata, EvidenceStatus::Pass);
        input.evidence_digest_sha256 = "invalid".into();
        assert_eq!(normalize(input), Err(ValidationError::InvalidDigest));
    }
    #[test]
    fn credential_strings_are_rejected() {
        let mut input = fixture(ExposureKind::BreachMetadata, EvidenceStatus::Pass);
        input.description = "password=secret".into();
        assert_eq!(normalize(input), Err(ValidationError::SensitiveDescription));
    }
    #[test]
    fn serde_round_trip() {
        let input = fixture(
            ExposureKind::PasswordExposureIndicator,
            EvidenceStatus::Unknown,
        );
        let encoded = serde_json::to_string(&input).expect("fixture serialization");
        let decoded: ExposureRecord = serde_json::from_str(&encoded).expect("fixture parsing");
        assert_eq!(input, decoded);
    }
}
