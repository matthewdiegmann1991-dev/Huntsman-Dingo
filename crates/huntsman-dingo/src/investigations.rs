#![forbid(unsafe_code)]

use std::{env, fs, io, path::Path, time::Duration};

use rusqlite::{Connection, OpenFlags};
use serde::Serialize;

#[derive(Serialize)]
pub(crate) struct Investigation {
    id: i64,
    title: String,
}

pub(crate) fn with_db<T>(
    write: bool,
    action: impl FnOnce(&Connection) -> rusqlite::Result<T>,
) -> io::Result<T> {
    let value = env::var_os("HUNTSMAN_INVESTIGATIONS_DB").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "HUNTSMAN_INVESTIGATIONS_DB is not set",
        )
    })?;
    with_path(Path::new(&value), write, action)
}

fn validate_parent(path: &Path) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|_| path.is_absolute() && path.file_name().is_some())
        .ok_or_else(|| io::Error::other("expected an absolute database file path"))?;
    let meta = fs::symlink_metadata(parent)?;
    if !meta.is_dir() {
        return Err(io::Error::other("database parent must be a directory"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::other(
                "use a private database directory (mode 0700)",
            ));
        }
    }
    Ok(())
}

fn with_path<T>(
    path: &Path,
    write: bool,
    action: impl FnOnce(&Connection) -> rusqlite::Result<T>,
) -> io::Result<T> {
    validate_parent(path)?;
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => {
            return Err(io::Error::other("database must be a regular file"));
        }
        Ok(_) => (),
        Err(error) if write && error.kind() == io::ErrorKind::NotFound => (),
        Err(error) => return Err(error),
    }
    let flags = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let connection = Connection::open_with_flags(path, flags).map_err(io::Error::other)?;
    connection
        .busy_timeout(Duration::from_millis(250))
        .map_err(io::Error::other)?;
    action(&connection).map_err(io::Error::other)
}

pub(crate) fn title_is_valid(title: &str) -> bool {
    !title.is_empty() && title.len() <= 160 && !title.chars().any(char::is_control)
}

fn insert(connection: &Connection, title: &str) -> rusqlite::Result<i64> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS investigations (
            id INTEGER PRIMARY KEY,
            title TEXT NOT NULL CHECK(length(CAST(title AS BLOB)) BETWEEN 1 AND 160)
        );",
    )?;
    connection.execute("INSERT INTO investigations (title) VALUES (?1)", [title])?;
    Ok(connection.last_insert_rowid())
}

fn recent(connection: &Connection) -> rusqlite::Result<Vec<Investigation>> {
    let mut query =
        connection.prepare("SELECT id, title FROM investigations ORDER BY id DESC LIMIT 100")?;
    let rows = query.query_map([], |row| {
        let value = row.get_ref(1)?;
        let title = value.as_str().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(1, value.data_type(), Box::new(error))
        })?;
        if !title_is_valid(title) {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                Box::new(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "stored investigation title violates the 1–160 byte text contract",
                )),
            ));
        }
        Ok(Investigation {
            id: row.get(0)?,
            title: title.to_owned(),
        })
    })?;
    rows.collect()
}

pub(crate) fn create(input: &str) -> io::Result<i64> {
    let title = input.trim();
    if !title_is_valid(title) {
        return Err(io::Error::other(
            "title must be 1–160 bytes without control characters",
        ));
    }
    with_db(true, |connection| insert(connection, title))
}

fn list_at_path(path: &Path) -> io::Result<String> {
    validate_parent(path)?;
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok("[]".to_owned());
        }
        Err(error) => return Err(error),
        Ok(meta) if !meta.is_file() => {
            return Err(io::Error::other("database must be a regular file"));
        }
        Ok(_) => (),
    }
    let rows = with_path(path, false, recent)?;
    serde_json::to_string(&rows).map_err(io::Error::other)
}

pub(crate) fn list_json() -> io::Result<Option<String>> {
    let Some(path) = env::var_os("HUNTSMAN_INVESTIGATIONS_DB") else {
        return Ok(None);
    };
    list_at_path(Path::new(&path)).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_title_and_bounds_storage_input() {
        assert!(title_is_valid("Synthetic case"));
        assert!(!title_is_valid(""));
        assert!(!title_is_valid("Synthetic\ncase"));
        assert!(!title_is_valid(&"é".repeat(81)));
    }

    #[cfg(unix)]
    #[test]
    fn persists_a_case_after_reopening_the_database_read_only()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::{os::unix::fs::DirBuilderExt, time::SystemTime};

        let nonce = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let dir = env::temp_dir().join(format!("dingo-cases-{}-{nonce}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let path = dir.join("cases.sqlite3");
        let id = with_path(&path, true, |db| insert(db, "Synthetic restart fixture"))?;
        let rows = with_path(&path, false, recent)?;
        fs::remove_dir_all(dir)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, id);
        assert_eq!(rows[0].title, "Synthetic restart fixture");
        Ok(())
    }

    #[test]
    fn rejects_invalid_stored_titles_without_rewriting_rows() -> rusqlite::Result<()> {
        // A legacy or externally modified database need not have our CHECK constraint.
        for title in [String::new(), "x".repeat(161), "line\nbreak".to_owned()] {
            let db = Connection::open_in_memory()?;
            db.execute_batch("CREATE TABLE investigations (id INTEGER PRIMARY KEY, title);")?;
            db.execute("INSERT INTO investigations (title) VALUES (?1)", [&title])?;
            assert!(recent(&db).is_err(), "invalid stored title was accepted");
            let original: String =
                db.query_row("SELECT title FROM investigations", [], |row| row.get(0))?;
            assert_eq!(original, title);
        }

        let db = Connection::open_in_memory()?;
        let boundary = "é".repeat(80);
        let id = insert(&db, &boundary)?;
        let rows = recent(&db)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, id);
        assert_eq!(rows[0].title, boundary);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn missing_database_lists_empty_without_creating_a_file()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::{os::unix::fs::DirBuilderExt, time::SystemTime};

        let nonce = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let dir = env::temp_dir().join(format!("dingo-empty-{}-{nonce}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let path = dir.join("cases.sqlite3");
        assert_eq!(list_at_path(&path)?, "[]");
        assert!(!path.exists());
        let id = with_path(&path, true, |db| insert(db, "Fixture"))?;
        assert_eq!(id, 1);
        assert!(list_at_path(&path)?.contains("Fixture"));
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn returns_at_most_the_latest_100_cases() -> Result<(), Box<dyn std::error::Error>> {
        let first = Connection::open_in_memory()?;
        assert!(recent(&first).is_err());
        assert_eq!(insert(&first, "Synthetic case")?, 1);
        for _ in 0..100 {
            insert(&first, "Fixture")?;
        }
        let cases = recent(&first)?;
        assert_eq!(cases.len(), 100);
        assert_eq!(cases[0].id, 101);
        assert_eq!(cases[99].id, 2);
        Ok(())
    }
}
