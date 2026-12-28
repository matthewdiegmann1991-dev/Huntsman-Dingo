-- Entirely synthetic fixture. No investigation data.
PRAGMA foreign_keys=ON;
CREATE TABLE evidence(name TEXT PRIMARY KEY,sha256 TEXT NOT NULL,bytes INTEGER NOT NULL,content BLOB NOT NULL);
CREATE TABLE local_artifact (
  sha256 TEXT PRIMARY KEY CHECK(length(sha256)=64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
  byte_count INTEGER NOT NULL CHECK(byte_count BETWEEN 1 AND 2097152),
  content BLOB NOT NULL CHECK(typeof(content)='blob' AND length(content)=byte_count),
  ingested_utc TEXT NOT NULL,
  authenticity TEXT NOT NULL DEFAULT 'UNKNOWN' CHECK(authenticity='UNKNOWN')
);
CREATE TABLE preservation_checkpoint (
  iteration INTEGER PRIMARY KEY CHECK(iteration>=1),
  parent_sha256 TEXT NOT NULL CHECK(length(parent_sha256)=64 AND parent_sha256 NOT GLOB '*[^0-9a-f]*'),
  archive_sha256 TEXT NOT NULL CHECK(length(archive_sha256)=64 AND archive_sha256 NOT GLOB '*[^0-9a-f]*'),
  script_sha256 TEXT NOT NULL CHECK(length(script_sha256)=64 AND script_sha256 NOT GLOB '*[^0-9a-f]*'),
  verified_utc TEXT NOT NULL,
  assurance TEXT NOT NULL CHECK(assurance='LOCAL_INTEGRITY_ONLY')
);
CREATE TABLE preservation_receipt (
  evidence_name TEXT NOT NULL REFERENCES evidence(name),
  checkpoint_iteration INTEGER NOT NULL REFERENCES preservation_checkpoint(iteration),
  sha256 TEXT NOT NULL CHECK(length(sha256)=64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
  byte_count INTEGER NOT NULL CHECK(byte_count>=0),
  archive_member TEXT NOT NULL,
  blob_match INTEGER NOT NULL CHECK(blob_match=1),
  manifest_match INTEGER NOT NULL CHECK(manifest_match=1),
  authenticity TEXT NOT NULL CHECK(authenticity='UNKNOWN'),
  PRIMARY KEY(evidence_name,checkpoint_iteration)
);
CREATE TABLE graph_generation (
  generation INTEGER PRIMARY KEY CHECK(generation=7),
  parent_sha256 TEXT NOT NULL CHECK(length(parent_sha256)=64 AND parent_sha256 NOT GLOB '*[^0-9a-f]*'),
  created_utc TEXT NOT NULL,
  assurance TEXT NOT NULL CHECK(assurance='LOCAL_INTEGRITY_ONLY')
);
CREATE TABLE snapshot_import_receipt (
  sequence INTEGER PRIMARY KEY,
  parent_sha256 TEXT NOT NULL CHECK(length(parent_sha256)=64 AND parent_sha256 NOT GLOB '*[^0-9a-f]*'),
  artifact_sha256 TEXT NOT NULL REFERENCES local_artifact(sha256),
  inserted INTEGER NOT NULL CHECK(inserted IN (0,1)),
  recorded_utc TEXT NOT NULL,
  assurance TEXT NOT NULL CHECK(assurance='LOCAL_INTEGRITY_ONLY')
);
INSERT INTO evidence VALUES('synthetic.txt','ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',3,X'616263');
INSERT INTO preservation_checkpoint VALUES(6,'0000000000000000000000000000000000000000000000000000000000000000','0000000000000000000000000000000000000000000000000000000000000000','0000000000000000000000000000000000000000000000000000000000000000','2000-01-01T00:00:00Z','LOCAL_INTEGRITY_ONLY');
INSERT INTO preservation_receipt VALUES('synthetic.txt',6,'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',3,'data/synthetic.txt',1,1,'UNKNOWN');
INSERT INTO graph_generation VALUES(7,'0000000000000000000000000000000000000000000000000000000000000000','2000-01-01T00:00:00Z','LOCAL_INTEGRITY_ONLY');
