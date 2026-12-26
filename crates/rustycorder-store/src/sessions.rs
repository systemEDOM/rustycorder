//! Crash-recovery journal for in-flight recordings (`recording_sessions`).

use rusqlite::{OptionalExtension, Row, params};

use crate::db::Db;
use crate::error::StoreError;
use crate::models::{RecordingSessionRow, validate_rel_path};

const SESSION_COLUMNS: &str = "id, asset_id, plan_json, work_dir_rel, segments_json, status, error, \
started_at_ms, ended_at_ms";

/// Every status accepted by the `recording_sessions.status` CHECK constraint.
const SESSION_STATUSES: [&str; 8] = [
    "arming",
    "recording",
    "paused",
    "stopping",
    "finalizing",
    "completed",
    "failed",
    "recovered",
];

fn map_session_row(row: &Row<'_>) -> rusqlite::Result<RecordingSessionRow> {
    Ok(RecordingSessionRow {
        id: row.get(0)?,
        asset_id: row.get(1)?,
        plan_json: row.get(2)?,
        work_dir_rel: row.get(3)?,
        segments_json: row.get(4)?,
        status: row.get(5)?,
        error: row.get(6)?,
        started_at_ms: row.get(7)?,
        ended_at_ms: row.get(8)?,
    })
}

fn validate_status(status: &str) -> Result<(), StoreError> {
    if SESSION_STATUSES.contains(&status) {
        Ok(())
    } else {
        Err(StoreError::InvalidInput(format!(
            "invalid recording session status '{status}'"
        )))
    }
}

fn validate_segments_json(segments_json: &str) -> Result<(), StoreError> {
    let value: serde_json::Value = serde_json::from_str(segments_json).map_err(|err| {
        StoreError::InvalidInput(format!("segments_json is not valid JSON: {err}"))
    })?;
    if value.is_array() {
        Ok(())
    } else {
        Err(StoreError::InvalidInput(
            "segments_json must be a JSON array".to_owned(),
        ))
    }
}

impl Db {
    /// Inserts a journal row before recording work begins.
    ///
    /// The status must be a schema status, `work_dir_rel` a valid library-relative
    /// path, `segments_json` a JSON array, and the ids and `plan_json` non-blank.
    pub fn start_session(&mut self, row: &RecordingSessionRow) -> Result<(), StoreError> {
        if row.id.trim().is_empty() {
            return Err(StoreError::InvalidInput(
                "session id must not be empty".to_owned(),
            ));
        }
        if row.asset_id.trim().is_empty() {
            return Err(StoreError::InvalidInput(
                "session asset_id must not be empty".to_owned(),
            ));
        }
        if row.plan_json.trim().is_empty() {
            return Err(StoreError::InvalidInput(
                "plan_json must not be empty".to_owned(),
            ));
        }
        validate_rel_path(&row.work_dir_rel)?;
        validate_segments_json(&row.segments_json)?;
        validate_status(&row.status)?;
        self.conn.execute(
            "INSERT INTO recording_sessions \
             (id, asset_id, plan_json, work_dir_rel, segments_json, status, error, started_at_ms, ended_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                row.id,
                row.asset_id,
                row.plan_json,
                row.work_dir_rel,
                row.segments_json,
                row.status,
                row.error,
                row.started_at_ms,
                row.ended_at_ms,
            ],
        )?;
        Ok(())
    }

    /// Fetches any journal row by session id.
    pub fn get_session(&self, id: &str) -> Result<Option<RecordingSessionRow>, StoreError> {
        let sql = format!("SELECT {SESSION_COLUMNS} FROM recording_sessions WHERE id = ?1");
        let row = self
            .conn
            .query_row(&sql, [id], map_session_row)
            .optional()?;
        Ok(row)
    }

    /// Lists unfinished sessions (`arming`, `recording`, `paused`, `stopping`,
    /// `finalizing`) ordered by `started_at_ms ASC, id ASC` for the reconciler.
    pub fn list_open_sessions(&self) -> Result<Vec<RecordingSessionRow>, StoreError> {
        let sql = format!(
            "SELECT {SESSION_COLUMNS} FROM recording_sessions \
             WHERE status NOT IN ('completed', 'failed', 'recovered') \
             ORDER BY started_at_ms ASC, id ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], map_session_row)?;
        let sessions = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(sessions)
    }

    /// Replaces the sealed-segment list and status of a journal row.
    ///
    /// `status` must be a schema status and `segments_json` must be a JSON array;
    /// otherwise nothing is written and [`StoreError::InvalidInput`] is returned.
    /// `_now` is accepted for caller symmetry; `recording_sessions` has no
    /// updated-at column (segments carry their own metadata).
    pub fn update_session_segments(
        &mut self,
        id: &str,
        segments_json: &str,
        status: &str,
        _now: i64,
    ) -> Result<(), StoreError> {
        validate_segments_json(segments_json)?;
        validate_status(status)?;
        let changed = self.conn.execute(
            "UPDATE recording_sessions SET segments_json = ?1, status = ?2 WHERE id = ?3",
            params![segments_json, status, id],
        )?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("recording session {id}")));
        }
        Ok(())
    }

    /// Closes a journal row with a terminal (or any schema) status, optional error
    /// text and the end timestamp.
    pub fn finish_session(
        &mut self,
        id: &str,
        status: &str,
        error: Option<&str>,
        ended_at_ms: i64,
    ) -> Result<(), StoreError> {
        validate_status(status)?;
        let changed = self.conn.execute(
            "UPDATE recording_sessions SET status = ?1, error = ?2, ended_at_ms = ?3 WHERE id = ?4",
            params![status, error, ended_at_ms, id],
        )?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("recording session {id}")));
        }
        Ok(())
    }
}
