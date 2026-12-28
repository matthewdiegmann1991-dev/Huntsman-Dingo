//! Provider-neutral extraction outcome classification for public-source evidence.
//! Pure, offline classification; no network requests or persistence.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetrievalStatus {
    Readable,
    Partial,
    NoReadableContent,
    FetchFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RetrievalOutcomeWire")]
pub struct RetrievalOutcome {
    pub status: RetrievalStatus,
    pub bytes_received: Option<u64>,
    pub readable_chars: usize,
    pub extraction_complete: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetrievalOutcomeWire {
    status: RetrievalStatus,
    bytes_received: Option<u64>,
    readable_chars: usize,
    extraction_complete: bool,
}

impl TryFrom<RetrievalOutcomeWire> for RetrievalOutcome {
    type Error = &'static str;

    fn try_from(wire: RetrievalOutcomeWire) -> Result<Self, Self::Error> {
        let expected = Self::classify(
            wire.bytes_received,
            wire.readable_chars,
            wire.extraction_complete,
        );
        if wire.status != expected.status {
            return Err("retrieval status contradicts recorded observations");
        }
        Ok(expected)
    }
}

impl RetrievalOutcome {
    /// Classify a completed fetch. None means fetch failure, not an empty page.
    /// A successful fetch with no extracted text remains indeterminate.
    #[must_use]
    pub fn classify(
        bytes_received: Option<u64>,
        readable_chars: usize,
        extraction_complete: bool,
    ) -> Self {
        let status = match bytes_received {
            None => RetrievalStatus::FetchFailed,
            Some(0) => RetrievalStatus::NoReadableContent,
            Some(_) if readable_chars == 0 => RetrievalStatus::NoReadableContent,
            Some(_) if !extraction_complete => RetrievalStatus::Partial,
            Some(_) => RetrievalStatus::Readable,
        };
        Self {
            status,
            bytes_received,
            readable_chars,
            extraction_complete,
        }
    }

    /// Indicates only that nonempty extracted content is available, not that
    /// any particular claim is true or that the source is complete.
    #[must_use]
    pub fn supports_content_claims(&self) -> bool {
        let expected = Self::classify(
            self.bytes_received,
            self.readable_chars,
            self.extraction_complete,
        );
        self.status == expected.status
            && matches!(
                self.status,
                RetrievalStatus::Readable | RetrievalStatus::Partial
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_all_extraction_states() {
        assert_eq!(
            RetrievalOutcome::classify(Some(10), 5, true).status,
            RetrievalStatus::Readable
        );
        assert_eq!(
            RetrievalOutcome::classify(Some(10), 5, false).status,
            RetrievalStatus::Partial
        );
        assert_eq!(
            RetrievalOutcome::classify(Some(10), 0, true).status,
            RetrievalStatus::NoReadableContent
        );
        assert_eq!(
            RetrievalOutcome::classify(Some(0), 0, true).status,
            RetrievalStatus::NoReadableContent
        );
        assert_eq!(
            RetrievalOutcome::classify(None, 0, false).status,
            RetrievalStatus::FetchFailed
        );
    }

    #[test]
    fn missing_text_never_supports_content_claims() {
        for outcome in [
            RetrievalOutcome::classify(None, 0, false),
            RetrievalOutcome::classify(Some(2048), 0, true),
        ] {
            assert!(!outcome.supports_content_claims());
        }
        assert!(RetrievalOutcome::classify(Some(2048), 8, false).supports_content_claims());
    }

    #[test]
    fn contradictory_serialized_status_is_rejected() {
        for input in [
            r#"{"status":"readable","bytes_received":null,"readable_chars":0,"extraction_complete":false}"#,
            r#"{"status":"readable","bytes_received":10,"readable_chars":0,"extraction_complete":true}"#,
            r#"{"status":"readable","bytes_received":10,"readable_chars":4,"extraction_complete":false}"#,
            r#"{"status":"partial","bytes_received":10,"readable_chars":4,"extraction_complete":true}"#,
        ] {
            assert!(
                serde_json::from_str::<RetrievalOutcome>(input).is_err(),
                "{input}"
            );
        }
    }

    #[test]
    fn contradictory_fields_never_support_content_claims() {
        let mut record = RetrievalOutcome::classify(Some(10), 4, true);
        record.readable_chars = 0;
        assert!(!record.supports_content_claims());
        assert!(!RetrievalOutcome::classify(Some(0), 4, true).supports_content_claims());
    }

    #[test]
    fn canonical_records_round_trip() -> Result<(), serde_json::Error> {
        for bytes in [None, Some(0), Some(10)] {
            for chars in [0, 4] {
                for complete in [false, true] {
                    let record = RetrievalOutcome::classify(bytes, chars, complete);
                    let json = serde_json::to_string(&record)?;
                    assert_eq!(serde_json::from_str::<RetrievalOutcome>(&json)?, record);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let input = r#"{"status":"readable","bytes_received":10,"readable_chars":4,"extraction_complete":true,"unexpected":1}"#;
        assert!(serde_json::from_str::<RetrievalOutcome>(input).is_err());
    }
}
