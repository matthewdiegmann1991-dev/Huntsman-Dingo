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
#[serde(deny_unknown_fields)]
pub struct RetrievalOutcome {
    pub status: RetrievalStatus,
    pub bytes_received: Option<u64>,
    pub readable_chars: usize,
    pub extraction_complete: bool,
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

    #[must_use]
    pub fn supports_content_claims(&self) -> bool {
        self.status
            == Self::classify(
                self.bytes_received,
                self.readable_chars,
                self.extraction_complete,
            )
            .status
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
    fn inconsistent_evidence_never_supports_claims() -> Result<(), serde_json::Error> {
        for input in [
            r#"{"status":"readable","bytes_received":null,"readable_chars":4,"extraction_complete":true}"#,
            r#"{"status":"readable","bytes_received":10,"readable_chars":0,"extraction_complete":true}"#,
            r#"{"status":"readable","bytes_received":0,"readable_chars":4,"extraction_complete":true}"#,
            r#"{"status":"readable","bytes_received":10,"readable_chars":4,"extraction_complete":false}"#,
        ] {
            let outcome: RetrievalOutcome = serde_json::from_str(input)?;
            assert!(!outcome.supports_content_claims());
        }
        assert!(!RetrievalOutcome::classify(Some(0), 4, true).supports_content_claims());
        assert!(RetrievalOutcome::classify(Some(10), 4, true).supports_content_claims());
        Ok(())
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let input = r#"{"status":"readable","bytes_received":10,"readable_chars":4,"extraction_complete":true,"unexpected":1}"#;
        assert!(serde_json::from_str::<RetrievalOutcome>(input).is_err());
    }
}
