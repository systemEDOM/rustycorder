//! Settings key/value repository. Values are JSON text validated on write.

use rusqlite::{OptionalExtension, params};

use crate::db::Db;
use crate::error::StoreError;
use crate::models::validate_setting_key;

impl Db {
    /// Returns the stored JSON text for `key`, or `None` when unset.
    pub fn get_setting(&self, key: &str) -> Result<Option<String>, StoreError> {
        let value = self
            .conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = ?1",
                [key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value)
    }

    /// Inserts or overwrites a setting.
    ///
    /// `key` must be non-blank and at most 100 chars; `value_json` must parse as
    /// a complete JSON value (stored verbatim).
    pub fn set_setting(
        &mut self,
        key: &str,
        value_json: &str,
        now_ms: i64,
    ) -> Result<(), StoreError> {
        validate_setting_key(key)?;
        serde_json::from_str::<serde_json::Value>(value_json).map_err(|err| {
            StoreError::InvalidInput(format!("setting '{key}' value is not valid JSON: {err}"))
        })?;
        self.conn.execute(
            "INSERT INTO settings (key, value_json, updated_at_ms) VALUES (?1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET \
             value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
            params![key, value_json, now_ms],
        )?;
        Ok(())
    }

    /// Lists all settings as `(key, value_json)` ordered by key.
    pub fn list_settings(&self) -> Result<Vec<(String, String)>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT key, value_json FROM settings ORDER BY key ASC")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let settings = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(settings)
    }

    /// Deletes a setting; returns `true` when a row was removed.
    pub fn delete_setting(&mut self, key: &str) -> Result<bool, StoreError> {
        let changed = self
            .conn
            .execute("DELETE FROM settings WHERE key = ?1", [key])?;
        Ok(changed > 0)
    }
}
