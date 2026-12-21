CREATE TABLE IF NOT EXISTS hd_evidence_v1 (
    seq INTEGER PRIMARY KEY REFERENCES hd_incident_v1(seq) ON DELETE CASCADE,
    valid_from INTEGER NOT NULL,
    valid_to INTEGER CHECK(valid_to IS NULL OR valid_to >= valid_from),
    confidence_score REAL CHECK(confidence_score BETWEEN 0 AND 1),
    input_sha256 BLOB NOT NULL CHECK(length(input_sha256)=32),
    observation_sha256 BLOB NOT NULL CHECK(length(observation_sha256)=32),
    seal_sha256 BLOB NOT NULL CHECK(length(seal_sha256)=32)
) STRICT;
