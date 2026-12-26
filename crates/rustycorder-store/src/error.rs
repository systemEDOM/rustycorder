//! Error type for the SQLite library store.

use thiserror::Error;

/// Errors returned by [`crate::Db`] operations and filesystem helpers.
#[derive(Debug, Error)]
pub enum StoreError {
    /// SQLite rejected a statement or constraint.
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// Migration or schema setup failed.
    #[error("migration error: {0}")]
    Migration(String),

    /// The database was written by a newer app version; it is refused untouched.
    #[error("database schema version {found} is newer than supported version {supported}")]
    SchemaTooNew {
        /// Schema version stored in the database (`PRAGMA user_version`).
        found: u32,
        /// Newest schema version this build knows how to open.
        supported: u32,
    },

    /// A caller-supplied value failed validation; nothing was written.
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// The requested row does not exist (or is soft-deleted where a live row is required).
    #[error("not found: {0}")]
    NotFound(String),

    /// An edit save was based on a stale (or missing/present) revision.
    #[error("edit revision conflict for asset {asset_id}: expected {expected}, found {actual}")]
    RevisionConflict {
        /// Asset whose edit row changed.
        asset_id: String,
        /// Revision the caller expected; `0` means "no edit row yet".
        expected: u64,
        /// Revision currently stored in the database.
        actual: u64,
    },

    /// A stored row could not be decoded into a model.
    #[error("corrupt {table} row {id}: {detail}")]
    Corrupt {
        /// Table the row came from.
        table: &'static str,
        /// Primary key of the offending row.
        id: String,
        /// What failed to decode.
        detail: String,
    },

    /// Filesystem failure (atomic writes, database directory creation).
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    /// JSON payload failure.
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    /// A bundle (`.rcproj`) was rejected during validation/import or could not be exported.
    ///
    /// `code` is a stable short identifier (for example `zip_slip`, `bad_manifest`,
    /// `hash_mismatch`, `too_large`, `unsupported_version`) so callers can map errors
    /// without parsing `detail`.
    #[error("bundle rejected ({code}): {detail}")]
    Bundle {
        /// Stable short machine-readable code.
        code: &'static str,
        /// Human-readable explanation (not part of the stable contract).
        detail: String,
    },
}

impl StoreError {
    /// Builds a [`StoreError::Bundle`] with a stable short `code`.
    pub fn bundle(code: &'static str, detail: impl Into<String>) -> Self {
        Self::Bundle {
            code,
            detail: detail.into(),
        }
    }
}
