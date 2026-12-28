//! Strictly offline normalization of caller-provided defensive notice metadata.
//! No account identifiers, credentials, arbitrary text, remote authentication,
//! live collection, or persistence. An input digest is not verified evidence.
use serde::{Deserialize, Serialize};

pub const MAX_NOTICE_BYTES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStatus {
    Pass,
    Fail,
    Unknown,
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExposureKind {
    BreachMetadata,
    PasswordExposureIndicator,
    AuthenticationObservation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExposureScope {
    OwnAccount,
    ManagedOrganisation,
    SyntheticFixture,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExposureSource {
    OwnerProvidedNotice,
    ApprovedInternalReport,
    SyntheticFixture,
}

/// Caller-reported metadata only. The digest refers to an approved notice,
/// never to a password, token, account identifier or credential dump.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExposureRecord {
    pub scope: ExposureScope,
    pub source: ExposureSource,
    pub observed_at: String,
    pub kind: ExposureKind,
    pub reported_status: EvidenceStatus,
    pub notice_digest_sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptAssurance {
    ReportedUnverified,
}

/// Cannot be deserialized from a caller assertion of verified authenticity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NormalizedExposureRecord {
    record: ExposureRecord,
    assurance: ReceiptAssurance,
}

impl NormalizedExposureRecord {
    pub fn record(&self) -> &ExposureRecord {
        &self.record
    }

    pub fn assurance(&self) -> ReceiptAssurance {
        self.assurance
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidationError {
    InputTooLarge,
    InvalidJson,
    InvalidDigest,
    InvalidTimestamp,
    ScopeSourceMismatch,
    UnsupportedAuthenticationClaim,
}

fn valid_utc(timestamp: &str) -> bool {
    if timestamp.len() != 20 || !timestamp.is_ascii() {
        return false;
    }
    let b = timestamp.as_bytes();
    if b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'Z'
        || b.iter()
            .enumerate()
            .any(|(i, c)| !matches!(i, 4 | 7 | 10 | 13 | 16 | 19) && !c.is_ascii_digit())
    {
        return false;
    }

    let number = |start, end| timestamp.get(start..end)?.parse::<u32>().ok();
    let (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second)) = (
        number(0, 4),
        number(5, 7),
        number(8, 10),
        number(11, 13),
        number(14, 16),
        number(17, 19),
    ) else {
        return false;
    };
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    year > 0 && day > 0 && day <= days && hour < 24 && minute < 60 && second < 60
}

/// Normalize a reported notice, not a credential or a verified identity.
/// Receipt authenticity and authorisation are outside this module.
pub fn normalize(mut record: ExposureRecord) -> Result<NormalizedExposureRecord, ValidationError> {
    if !valid_utc(&record.observed_at) {
        return Err(ValidationError::InvalidTimestamp);
    }
    if record.notice_digest_sha256.len() != 64
        || !record
            .notice_digest_sha256
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        return Err(ValidationError::InvalidDigest);
    }
    if (record.scope == ExposureScope::SyntheticFixture)
        != (record.source == ExposureSource::SyntheticFixture)
    {
        return Err(ValidationError::ScopeSourceMismatch);
    }
    if record.kind == ExposureKind::AuthenticationObservation {
        match record.reported_status {
            EvidenceStatus::Pass => return Err(ValidationError::UnsupportedAuthenticationClaim),
            EvidenceStatus::Fail => record.reported_status = EvidenceStatus::Unknown,
            EvidenceStatus::Unknown | EvidenceStatus::Blocked => {}
        }
    }
    record.notice_digest_sha256.make_ascii_lowercase();
    Ok(NormalizedExposureRecord {
        record,
        assurance: ReceiptAssurance::ReportedUnverified,
    })
}

/// Bounded entry point for a single caller-provided notice envelope.
/// Parse errors are intentionally redacted, including unknown-field names.
pub fn normalize_json(input: &[u8]) -> Result<NormalizedExposureRecord, ValidationError> {
    if input.len() > MAX_NOTICE_BYTES {
        return Err(ValidationError::InputTooLarge);
    }
    let record = serde_json::from_slice(input).map_err(|_| ValidationError::InvalidJson)?;
    normalize(record)
}

/// Notice-only correlation key; does not identify an account or prove validity.
pub fn evidence_key(record: &NormalizedExposureRecord) -> (ExposureSource, &str) {
    (record.record.source, &record.record.notice_digest_sha256)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(kind: ExposureKind, reported_status: EvidenceStatus) -> ExposureRecord {
        ExposureRecord {
            scope: ExposureScope::SyntheticFixture,
            source: ExposureSource::SyntheticFixture,
            observed_at: "2026-12-29T00:00:00Z".into(),
            kind,
            reported_status,
            notice_digest_sha256: "A".repeat(64),
        }
    }

    #[test]
    fn notice_status_remains_unverified_and_digest_is_canonical() {
        let input = fixture(ExposureKind::BreachMetadata, EvidenceStatus::Pass);
        let output = normalize(input).expect("synthetic notice");
        assert_eq!(output.record().reported_status, EvidenceStatus::Pass);
        assert_eq!(output.assurance(), ReceiptAssurance::ReportedUnverified);
        assert_eq!(evidence_key(&output).1, "a".repeat(64));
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
        ))
        .expect("synthetic notice");
        assert_eq!(record.record().reported_status, EvidenceStatus::Unknown);
    }

    #[test]
    fn blocked_authentication_observation_stays_blocked() {
        let record = normalize(fixture(
            ExposureKind::AuthenticationObservation,
            EvidenceStatus::Blocked,
        ))
        .expect("synthetic notice");
        assert_eq!(record.record().reported_status, EvidenceStatus::Blocked);
    }

    #[test]
    fn invalid_digest_is_rejected() {
        let mut input = fixture(ExposureKind::BreachMetadata, EvidenceStatus::Pass);
        input.notice_digest_sha256 = "invalid".into();
        assert_eq!(normalize(input), Err(ValidationError::InvalidDigest));
    }

    #[test]
    fn strict_timestamp_rejects_invalid_calendar_and_free_text() {
        for timestamp in [
            "2026-02-29T00:00:00Z",
            "2026-01-01T24:00:00Z",
            "2026-01-01T00:60:00Z",
            "2026-00-01T00:00:00Z",
            "not a timestamp",
        ] {
            let mut input = fixture(ExposureKind::BreachMetadata, EvidenceStatus::Unknown);
            input.observed_at = timestamp.into();
            assert_eq!(normalize(input), Err(ValidationError::InvalidTimestamp));
        }
        assert!(valid_utc("2024-02-29T23:59:59Z"));
    }

    #[test]
    fn rejects_unknown_or_sensitive_fields_without_retaining_them() {
        let input = fixture(ExposureKind::BreachMetadata, EvidenceStatus::Unknown);
        for field in [
            "subject",
            "source_reference",
            "description",
            "password",
            "token",
            "cookie",
        ] {
            let mut value = serde_json::to_value(&input).expect("synthetic fixture");
            value[field] = serde_json::json!("synthetic sentinel");
            assert!(serde_json::from_value::<ExposureRecord>(value).is_err());
        }
    }

    #[test]
    fn bounded_json_entry_point_rejects_malformed_and_unapproved_input() {
        assert_eq!(
            normalize_json(&[b' '; MAX_NOTICE_BYTES + 1]),
            Err(ValidationError::InputTooLarge)
        );
        assert_eq!(normalize_json(b"{"), Err(ValidationError::InvalidJson));
        let input = fixture(ExposureKind::BreachMetadata, EvidenceStatus::Unknown);
        let mut value = serde_json::to_value(input).expect("synthetic fixture");
        value["source"] = serde_json::json!("unapproved_source");
        let encoded = serde_json::to_vec(&value).expect("synthetic fixture");
        assert_eq!(normalize_json(&encoded), Err(ValidationError::InvalidJson));
    }

    #[test]
    fn synthetic_scope_must_match_synthetic_source() {
        let mut input = fixture(ExposureKind::BreachMetadata, EvidenceStatus::Unknown);
        input.source = ExposureSource::ApprovedInternalReport;
        assert_eq!(normalize(input), Err(ValidationError::ScopeSourceMismatch));
    }

    #[test]
    fn input_round_trip_never_promotes_notice_to_verified() {
        let input = fixture(
            ExposureKind::PasswordExposureIndicator,
            EvidenceStatus::Unknown,
        );
        let encoded = serde_json::to_string(&input).expect("fixture serialization");
        let decoded: ExposureRecord = serde_json::from_str(&encoded).expect("fixture parsing");
        assert_eq!(input, decoded);
        let normalized = normalize(decoded).expect("synthetic notice");
        let result = serde_json::to_value(normalized).expect("serialize normalized");
        assert_eq!(result["assurance"], "reported_unverified");
    }
}
