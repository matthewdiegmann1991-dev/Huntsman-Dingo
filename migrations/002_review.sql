CREATE TABLE IF NOT EXISTS hd_review_v1 (
    seq INTEGER PRIMARY KEY REFERENCES hd_evidence_v1(seq) ON DELETE CASCADE,
    intact INTEGER CHECK(intact IN (0,1))
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS hd_review_pending ON hd_review_v1(seq) WHERE intact IS NULL;
CREATE TRIGGER IF NOT EXISTS hd_queue_new AFTER INSERT ON hd_evidence_v1
BEGIN
    INSERT INTO hd_review_v1(seq) VALUES(NEW.seq);
END;
CREATE TRIGGER IF NOT EXISTS hd_queue_changed AFTER UPDATE ON hd_evidence_v1
BEGIN
    UPDATE hd_review_v1 SET intact=NULL WHERE seq=NEW.seq;
END;
CREATE TRIGGER IF NOT EXISTS hd_queue_input AFTER UPDATE ON hd_incident_v1
BEGIN
    UPDATE hd_review_v1 SET intact=NULL WHERE seq=NEW.seq;
END;
CREATE TABLE IF NOT EXISTS hd_migrations(version INTEGER PRIMARY KEY) STRICT, WITHOUT ROWID;
INSERT OR IGNORE INTO hd_review_v1(seq)
 SELECT seq FROM hd_evidence_v1 WHERE NOT EXISTS
 (SELECT 1 FROM hd_migrations WHERE version=2);
INSERT OR IGNORE INTO hd_migrations VALUES(2);
