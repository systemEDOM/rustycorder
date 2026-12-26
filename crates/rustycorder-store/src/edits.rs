//! Non-destructive edit list repository with optimistic revision checking.

use rusqlite::{Connection, OptionalExtension, params};

use crate::db::Db;
use crate::error::StoreError;
use crate::models::StoredEdit;

fn corrupt_edit(asset_id: &str, detail: impl Into<String>) -> StoreError {
    StoreError::Corrupt {
        table: "edits",
        id: asset_id.to_owned(),
        detail: detail.into(),
    }
}

/// Reads the current revision of an edit row, if it exists.
fn current_revision(conn: &Connection, asset_id: &str) -> Result<Option<u64>, StoreError> {
    let revision: Option<i64> = conn
        .query_row(
            "SELECT revision FROM edits WHERE asset_id = ?1",
            [asset_id],
            |row| row.get(0),
        )
        .optional()?;
    match revision {
        None => Ok(None),
        Some(value) => match u64::try_from(value) {
            Ok(revision) if revision >= 1 => Ok(Some(revision)),
            _ => Err(corrupt_edit(asset_id, format!("invalid revision {value}"))),
        },
    }
}

fn revision_to_i64(revision: u64) -> Result<i64, StoreError> {
    i64::try_from(revision)
        .map_err(|_| StoreError::InvalidInput("revision is out of range".to_owned()))
}

impl Db {
    /// Fetches the stored edit for `asset_id`, if one was saved.
    pub fn get_edit(&self, asset_id: &str) -> Result<Option<StoredEdit>, StoreError> {
        let row: Option<(String, i64, String, i64)> = self
            .conn
            .query_row(
                "SELECT asset_id, revision, edl_json, updated_at_ms FROM edits WHERE asset_id = ?1",
                [asset_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        row.map(|(asset_id, revision, edl_json, updated_at_ms)| {
            let revision = u64::try_from(revision)
                .ok()
                .filter(|value| *value >= 1)
                .ok_or_else(|| corrupt_edit(&asset_id, format!("invalid revision {revision}")))?;
            Ok(StoredEdit {
                asset_id,
                revision,
                edl_json,
                updated_at_ms,
            })
        })
        .transpose()
    }

    /// Saves an EDL with optimistic concurrency control.
    ///
    /// - `expected_revision = None` creates the first revision (1). If an edit
    ///   already exists, [`StoreError::RevisionConflict`] is returned with
    ///   `expected: 0` and the stored revision; nothing is overwritten.
    /// - `expected_revision = Some(r)` updates the row only when the stored
    ///   revision equals `r`, producing revision `r + 1`. When no row matches,
    ///   a missing edit/asset yields [`StoreError::NotFound`] and a stale
    ///   revision yields [`StoreError::RevisionConflict`] with the actual one.
    ///
    /// `edl_json` must be non-empty; EDL schema validation belongs to
    /// `rustycorder-core`, so the store persists the string opaquely.
    pub fn save_edit(
        &mut self,
        asset_id: &str,
        expected_revision: Option<u64>,
        edl_json: &str,
        now_ms: i64,
    ) -> Result<StoredEdit, StoreError> {
        if edl_json.trim().is_empty() {
            return Err(StoreError::InvalidInput(
                "edl_json must not be empty".to_owned(),
            ));
        }
        let tx = self.conn.transaction()?;
        let asset_exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM assets WHERE id = ?1)",
            [asset_id],
            |row| row.get(0),
        )?;
        if !asset_exists {
            return Err(StoreError::NotFound(format!("asset {asset_id}")));
        }

        let revision = match expected_revision {
            None => {
                if let Some(actual) = current_revision(&tx, asset_id)? {
                    return Err(StoreError::RevisionConflict {
                        asset_id: asset_id.to_owned(),
                        expected: 0,
                        actual,
                    });
                }
                tx.execute(
                    "INSERT INTO edits (asset_id, revision, edl_json, updated_at_ms) \
                     VALUES (?1, 1, ?2, ?3)",
                    params![asset_id, edl_json, now_ms],
                )?;
                1
            }
            Some(expected) => {
                let next = expected.checked_add(1).ok_or_else(|| {
                    StoreError::InvalidInput("revision is out of range".to_owned())
                })?;
                let changed = tx.execute(
                    "UPDATE edits SET revision = ?1, edl_json = ?2, updated_at_ms = ?3 \
                     WHERE asset_id = ?4 AND revision = ?5",
                    params![
                        revision_to_i64(next)?,
                        edl_json,
                        now_ms,
                        asset_id,
                        revision_to_i64(expected)?
                    ],
                )?;
                if changed == 0 {
                    return match current_revision(&tx, asset_id)? {
                        Some(actual) => Err(StoreError::RevisionConflict {
                            asset_id: asset_id.to_owned(),
                            expected,
                            actual,
                        }),
                        None => Err(StoreError::NotFound(format!("edit for asset {asset_id}"))),
                    };
                }
                next
            }
        };

        tx.commit()?;
        Ok(StoredEdit {
            asset_id: asset_id.to_owned(),
            revision,
            edl_json: edl_json.to_owned(),
            updated_at_ms: now_ms,
        })
    }
}
