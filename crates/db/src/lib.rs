#![forbid(unsafe_code)]

pub mod investigations;

use evidence::Record;
use rusqlite::{Connection, Error, Result, params};

pub fn configure(db: &Connection) -> Result<()> {
    let mode: String = db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    if mode != "wal" {
        return Err(Error::InvalidQuery);
    }
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
         PRAGMA synchronous=FULL;
         PRAGMA cache_size=-2048;
         PRAGMA wal_autocheckpoint=512;",
    )
}

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(include_str!("../../../migrations/001_evidence.sql"))
}

/// Bind the parsed input to an independently read observation in the same transaction.
pub fn attest(db: &Connection, input: &[u8], json: &str) -> Result<()> {
    let seq = db.last_insert_rowid();
    let sql = "SELECT acquired, observation,
               json_array(seq,investigation,provider,incident,acquired)
               FROM hd_incident_v1 WHERE seq=?1";
    let (time, stored, metadata): (i64, String, String) =
        db.query_row(sql, [seq], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    let record = Record::new(input)
        .normalize(json)
        .and_then(|r| r.verify(&stored))
        .ok_or(Error::InvalidQuery)?
        .seal(metadata.as_bytes());
    let (raw, body, seal) = record.hashes();
    db.execute(
        "INSERT INTO hd_evidence_v1
         (seq,valid_from,input_sha256,observation_sha256,seal_sha256)
         VALUES(?1,?2,?3,?4,?5)",
        params![seq, time, raw, body, seal],
    )?;
    Ok(())
}

/// Recompute one seal from the persisted observation and recorded input hash.
/// This detects corruption, not a malicious rewrite of the entire database.
pub fn verify(db: &Connection, seq: i64) -> Result<bool> {
    let sql = "SELECT e.input_sha256,e.observation_sha256,e.seal_sha256,i.observation,
               json_array(i.seq,i.investigation,i.provider,i.incident,i.acquired)
               FROM hd_incident_v1 i JOIN hd_evidence_v1 e USING(seq)
               WHERE i.seq=?1 AND e.valid_from=i.acquired";
    db.query_row(sql, [seq], |r| {
        let raw: Vec<u8> = r.get(0)?;
        let body: Vec<u8> = r.get(1)?;
        let seal: Vec<u8> = r.get(2)?;
        let json: String = r.get(3)?;
        let metadata: String = r.get(4)?;
        let raw = raw.try_into().map_err(|_| Error::InvalidQuery)?;
        Ok(Record::matches(
            raw,
            &body,
            &seal,
            &json,
            metadata.as_bytes(),
        ))
    })
}

#[test]
fn migration_and_readback() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(
        "CREATE TABLE hd_incident_v1(seq INTEGER PRIMARY KEY, investigation INTEGER,
         provider TEXT, incident TEXT, acquired INTEGER, observation TEXT);
         INSERT INTO hd_incident_v1 VALUES(1,1,'fixture','id',100,'{}');",
    )?;
    migrate(&db)?;
    migrate(&db)?;
    assert!(attest(&db, b"fixture", "{\"changed\":1}").is_err());
    attest(&db, b"fixture", "{}")?;
    let size: i64 = db.query_row("SELECT length(seal_sha256) FROM hd_evidence_v1", [], |r| {
        r.get(0)
    })?;
    assert_eq!(size, 32);
    assert!(verify(&db, 1)?);
    db.execute("UPDATE hd_incident_v1 SET provider='changed'", [])?;
    assert!(!verify(&db, 1)?);
    Ok(())
}
