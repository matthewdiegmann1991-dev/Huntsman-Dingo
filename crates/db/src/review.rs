#![forbid(unsafe_code)]

use rusqlite::{Connection, Error, Result, params};

/// Each committed batch is a checkpoint. A crash rolls back the in-flight batch.
pub fn batch(db: &Connection, limit: usize) -> Result<usize> {
    if !(1..=64).contains(&limit) {
        return Err(Error::InvalidQuery);
    }
    let tx = db.unchecked_transaction()?;
    let sql = "SELECT seq FROM hd_review_v1 WHERE intact IS NULL ORDER BY seq LIMIT ?1";
    let ids = tx
        .prepare(sql)?
        .query_map([limit], |row| row.get::<_, i64>(0))?
        .collect::<Result<Vec<_>>>()?;
    for &id in &ids {
        let ok = match crate::verify(&tx, id) {
            Ok(value) => value,
            Err(Error::QueryReturnedNoRows | Error::InvalidQuery) => false,
            Err(err) => return Err(err),
        };
        tx.execute(
            "UPDATE hd_review_v1 SET intact=?2 WHERE seq=?1",
            params![id, ok],
        )?;
    }
    tx.commit()?;
    Ok(ids.len())
}

pub fn counts(db: &Connection) -> Result<[i64; 3]> {
    db.query_row(
        "SELECT count(*) FILTER(WHERE intact IS NULL),
         count(*) FILTER(WHERE intact=1),count(*) FILTER(WHERE intact=0)
         FROM hd_review_v1",
        [],
        |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?]),
    )
}

#[test]
fn resume_and_detect_change() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(
        "CREATE TABLE hd_incident_v1(seq INTEGER PRIMARY KEY, investigation INTEGER,
         provider TEXT, incident TEXT, acquired INTEGER, observation TEXT);",
    )?;
    crate::migrate(&db)?;
    for n in 1..=3 {
        let json = format!(
            r#"{{"scope":{{"report":"a","revision":{n}}},"version":{{"confidence":75}}}}"#
        );
        db.execute(
            "INSERT INTO hd_incident_v1 VALUES(?1,1,'local','id',?1,?2)",
            params![n, json],
        )?;
        crate::attest(&db, json.as_bytes(), &json)?;
    }
    assert!(batch(&db, 65).is_err());
    assert_eq!(batch(&db, 2)?, 2);
    crate::migrate(&db)?;
    assert_eq!(counts(&db)?, [1, 2, 0]);
    assert_eq!(batch(&db, 1)?, 1);
    let sql = "SELECT valid_to, confidence_score FROM hd_evidence_v1 WHERE seq=1";
    let snapshot: (i64, f64) = db.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?)))?;
    assert_eq!(snapshot, (2, 0.75));
    let change = "UPDATE hd_incident_v1 SET provider='changed' WHERE seq=2";
    db.execute(change, [])?;
    assert_eq!(counts(&db)?, [1, 2, 0]);
    batch(&db, 1)?;
    assert_eq!(counts(&db)?, [0, 2, 1]);
    Ok(())
}
