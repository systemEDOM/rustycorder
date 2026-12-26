//! Database handle: connection setup, pragmas, migrations and schema version.

use std::path::Path;
use std::time::Duration;

use rusqlite::Connection;

use crate::error::StoreError;
use crate::migrations::{SUPPORTED_SCHEMA_VERSION, migrations};

/// Owns the single SQLite connection for the library database.
///
/// Reads take `&self`, mutations take `&mut self`, so the compiler enforces one
/// writer on the connection (no concurrent statements, no `Sync` needed).
/// Dropping the handle attempts a best-effort `wal_checkpoint(TRUNCATE)` so a
/// clean shutdown leaves no backlog in the write-ahead log.
#[derive(Debug)]
pub struct Db {
    pub(crate) conn: Connection,
}

impl Db {
    /// Opens (creating if needed) the library database file at `path`.
    ///
    /// Parent directories are created. A database whose `PRAGMA user_version`
    /// is newer than [`SUPPORTED_SCHEMA_VERSION`] is refused with
    /// [`StoreError::SchemaTooNew`] before any pragma or migration writes to it.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::from_connection(conn, true)
    }

    /// Opens a private in-memory database with the same schema and pragmas
    /// (except WAL, which in-memory databases do not support).
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        Self::from_connection(conn, false)
    }

    fn from_connection(mut conn: Connection, file_backed: bool) -> Result<Self, StoreError> {
        // Read the version guard before touching the file: switching to WAL
        // rewrites the header, and a newer database must stay untouched.
        let found = read_user_version(&conn)?;
        if !(0..=i64::from(SUPPORTED_SCHEMA_VERSION)).contains(&found) {
            return Err(StoreError::SchemaTooNew {
                found: u32::try_from(found).unwrap_or(u32::MAX),
                supported: SUPPORTED_SCHEMA_VERSION,
            });
        }
        apply_pragmas(&conn, file_backed)?;
        migrations()
            .to_latest(&mut conn)
            .map_err(|err| StoreError::Migration(err.to_string()))?;
        Ok(Self { conn })
    }

    /// Returns the schema version stored in the database (`PRAGMA user_version`).
    pub fn schema_version(&self) -> Result<u32, StoreError> {
        let version = read_user_version(&self.conn)?;
        u32::try_from(version)
            .map_err(|_| StoreError::Migration(format!("invalid user_version {version}")))
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        // Best effort only: the journal stays crash-safe even if this fails.
        let _ = self
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    }
}

fn read_user_version(conn: &Connection) -> Result<i64, StoreError> {
    Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

fn apply_pragmas(conn: &Connection, file_backed: bool) -> Result<(), StoreError> {
    conn.busy_timeout(Duration::from_millis(5000))?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    if file_backed {
        let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(StoreError::Migration(format!(
                "could not enable WAL journal mode (got '{mode}')"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;

    fn pragma_i64(conn: &Connection, name: &str) -> i64 {
        conn.pragma_query_value(None, name, |row| row.get(0))
            .expect("pragma query")
    }

    fn pragma_string(conn: &Connection, name: &str) -> String {
        conn.pragma_query_value(None, name, |row| row.get(0))
            .expect("pragma query")
    }

    #[test]
    fn memory_db_sets_connection_pragmas_and_schema() {
        let db = Db::open_in_memory().expect("open memory db");
        assert_eq!(pragma_i64(&db.conn, "foreign_keys"), 1);
        assert_eq!(pragma_i64(&db.conn, "synchronous"), 1);
        assert_eq!(pragma_i64(&db.conn, "busy_timeout"), 5000);
        assert_eq!(pragma_string(&db.conn, "journal_mode"), "memory");
        assert_eq!(db.schema_version().expect("schema version"), 1);
    }

    #[test]
    fn file_db_sets_all_pragmas_and_is_idempotent_to_reopen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("nested").join("rustycorder.db");
        {
            let db = Db::open(&path).expect("open file db");
            assert_eq!(pragma_i64(&db.conn, "foreign_keys"), 1);
            assert_eq!(pragma_i64(&db.conn, "synchronous"), 1);
            assert_eq!(pragma_i64(&db.conn, "busy_timeout"), 5000);
            assert_eq!(pragma_string(&db.conn, "journal_mode"), "wal");
            assert_eq!(db.schema_version().expect("schema version"), 1);
            let tables: i64 = db
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'assets'",
                    [],
                    |row| row.get(0),
                )
                .expect("count assets table");
            assert_eq!(tables, 1);
        }
        let db = Db::open(&path).expect("reopen file db");
        assert_eq!(db.schema_version().expect("schema version"), 1);
        let rows: i64 = db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_sessions_open'",
                [],
                |row| row.get(0),
            )
            .expect("count index");
        assert_eq!(rows, 1);
    }

    #[test]
    fn newer_schema_is_refused_before_pragmas_touch_the_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("future.db");
        {
            let conn = Connection::open(&path).expect("raw create");
            conn.pragma_update(None, "user_version", 99)
                .expect("set user_version");
        }
        let before = std::fs::read(&path).expect("read bytes before");
        let err = Db::open(&path).expect_err("must refuse newer schema");
        assert!(
            matches!(
                err,
                StoreError::SchemaTooNew {
                    found: 99,
                    supported: 1
                }
            ),
            "unexpected error: {err:?}"
        );
        let after = std::fs::read(&path).expect("read bytes after");
        assert_eq!(before, after, "file bytes must stay untouched");
        assert!(!dir.path().join("future.db-wal").exists());
        let conn = Connection::open(&path).expect("raw reopen");
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("read user_version");
        assert_eq!(version, 99);
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .expect("journal_mode");
        assert_eq!(mode, "delete");
    }

    #[test]
    fn negative_user_version_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("odd.db");
        {
            let conn = Connection::open(&path).expect("raw create");
            conn.pragma_update(None, "user_version", -1)
                .expect("set user_version");
        }
        let err = Db::open(&path).expect_err("negative versions are newer than supported");
        assert!(
            matches!(
                err,
                StoreError::SchemaTooNew {
                    found: u32::MAX,
                    supported: 1
                }
            ),
            "unexpected error: {err:?}"
        );
    }
}
