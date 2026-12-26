//! Export history repository (`exports` table).
//!
//! Each successful export inserts one row linking the source asset, the
//! resulting library asset, the SHA-256 of the normalized EDL JSON, the output
//! preset label and the FFmpeg version that produced the file. The table is
//! append-only history: rows are read with [`Db::get_export`] and
//! [`Db::list_exports`], and disappear automatically when their source asset is
//! hard-deleted (soft-deleted result assets only clear `result_asset_id`).

use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::error::StoreError;

/// Maximum length of the preset label stored with an export, in chars.
pub const MAX_PRESET_CHARS: usize = 80;

/// One row of the `exports` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportRow {
    /// UUIDv7 identifier of the export event.
    pub id: String,
    /// Source asset that was rendered.
    pub asset_id: String,
    /// Library asset produced by the export, when it still exists.
    pub result_asset_id: Option<String>,
    /// Lowercase SHA-256 (64 hex chars) of the normalized EDL JSON bytes.
    pub edl_sha256: String,
    /// Output preset label (trimmed, 1..=80 chars).
    pub preset: String,
    /// FFmpeg version string that rendered the file (non-empty).
    pub ffmpeg_version: String,
    /// Export time, UTC milliseconds.
    pub created_at_ms: i64,
}

const EXPORT_COLUMNS: &str =
    "id, asset_id, result_asset_id, edl_sha256, preset, ffmpeg_version, created_at_ms";

fn map_export_row(row: &Row<'_>) -> rusqlite::Result<ExportRow> {
    Ok(ExportRow {
        id: row.get(0)?,
        asset_id: row.get(1)?,
        result_asset_id: row.get(2)?,
        edl_sha256: row.get(3)?,
        preset: row.get(4)?,
        ffmpeg_version: row.get(5)?,
        created_at_ms: row.get(6)?,
    })
}

fn is_lower_hex_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Validates the caller-supplied fields and returns the normalized
/// `(preset, ffmpeg_version)` pair that is stored.
fn validate_export_row(row: &ExportRow) -> Result<(String, String), StoreError> {
    if row.id.trim().is_empty() {
        return Err(StoreError::InvalidInput(
            "export id must not be empty".to_owned(),
        ));
    }
    if row.asset_id.trim().is_empty() {
        return Err(StoreError::InvalidInput(
            "export asset_id must not be empty".to_owned(),
        ));
    }
    if row
        .result_asset_id
        .as_deref()
        .is_some_and(|id| id.trim().is_empty())
    {
        return Err(StoreError::InvalidInput(
            "export result_asset_id must not be blank".to_owned(),
        ));
    }
    if !is_lower_hex_sha256(&row.edl_sha256) {
        return Err(StoreError::InvalidInput(
            "edl_sha256 must be 64 lowercase hex characters".to_owned(),
        ));
    }
    let preset = row.preset.trim();
    if preset.is_empty() {
        return Err(StoreError::InvalidInput(
            "export preset must not be empty".to_owned(),
        ));
    }
    if preset.chars().count() > MAX_PRESET_CHARS {
        return Err(StoreError::InvalidInput(format!(
            "export preset must be at most {MAX_PRESET_CHARS} characters"
        )));
    }
    let ffmpeg_version = row.ffmpeg_version.trim();
    if ffmpeg_version.is_empty() {
        return Err(StoreError::InvalidInput(
            "export ffmpeg_version must not be empty".to_owned(),
        ));
    }
    Ok((preset.to_owned(), ffmpeg_version.to_owned()))
}

fn asset_exists(conn: &rusqlite::Connection, id: &str) -> Result<bool, StoreError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM assets WHERE id = ?1)",
        [id],
        |row| row.get(0),
    )?)
}

impl Db {
    /// Inserts an export history row.
    ///
    /// Validates: `id` and `asset_id` non-blank, `result_asset_id` non-blank
    /// when `Some`, `edl_sha256` 64 lowercase hex characters, `preset`
    /// non-empty and at most 80 chars (stored trimmed) and `ffmpeg_version`
    /// non-empty (stored trimmed). The source asset must exist, and the result
    /// asset must exist when `result_asset_id` is `Some`; otherwise
    /// [`StoreError::NotFound`] is returned and nothing is written.
    pub fn insert_export(&mut self, row: &ExportRow) -> Result<(), StoreError> {
        let (preset, ffmpeg_version) = validate_export_row(row)?;
        let tx = self.conn.transaction()?;
        if !asset_exists(&tx, &row.asset_id)? {
            return Err(StoreError::NotFound(format!("asset {}", row.asset_id)));
        }
        if let Some(result_id) = &row.result_asset_id
            && !asset_exists(&tx, result_id)?
        {
            return Err(StoreError::NotFound(format!("result asset {result_id}")));
        }
        tx.execute(
            "INSERT INTO exports (id, asset_id, result_asset_id, edl_sha256, preset, ffmpeg_version, created_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                row.id,
                row.asset_id,
                row.result_asset_id,
                row.edl_sha256,
                preset,
                ffmpeg_version,
                row.created_at_ms
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Fetches an export row by id, or `None` when it does not exist.
    pub fn get_export(&self, id: &str) -> Result<Option<ExportRow>, StoreError> {
        let sql = format!("SELECT {EXPORT_COLUMNS} FROM exports WHERE id = ?1");
        Ok(self.conn.query_row(&sql, [id], map_export_row).optional()?)
    }

    /// Lists export rows for `asset_id`, newest first (`created_at_ms DESC, id DESC`).
    pub fn list_exports(&self, asset_id: &str) -> Result<Vec<ExportRow>, StoreError> {
        let sql = format!(
            "SELECT {EXPORT_COLUMNS} FROM exports WHERE asset_id = ?1 \
             ORDER BY created_at_ms DESC, id DESC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt
            .query_map([asset_id], map_export_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Asset;
    use rustycorder_core::AssetKind;

    fn sha(ch: char) -> String {
        std::iter::repeat_n(ch, 64).collect()
    }

    fn asset(id: &str, created_at_ms: i64) -> Asset {
        Asset {
            id: id.to_owned(),
            project_id: None,
            kind: AssetKind::Recording,
            name: format!("Asset {id}"),
            rel_path: format!("recordings/{id}/clip.mp4"),
            thumb_rel_path: None,
            bytes: 1024,
            sha256: None,
            duration_ms: Some(4_000),
            width: Some(320),
            height: Some(180),
            fps: Some(30.0),
            vcodec: Some("h264".to_owned()),
            acodec: Some("aac".to_owned()),
            created_at_ms,
            updated_at_ms: created_at_ms,
            deleted_at_ms: None,
        }
    }

    fn setup() -> Db {
        let mut db = Db::open_in_memory().expect("memory db");
        db.insert_asset(&asset("src", 10)).expect("insert src");
        db.insert_asset(&asset("out", 20)).expect("insert out");
        db
    }

    fn row(id: &str, asset_id: &str, result: Option<&str>, created_at_ms: i64) -> ExportRow {
        ExportRow {
            id: id.to_owned(),
            asset_id: asset_id.to_owned(),
            result_asset_id: result.map(str::to_owned),
            edl_sha256: sha('a'),
            preset: "mp4-high".to_owned(),
            ffmpeg_version: "9.0.2".to_owned(),
            created_at_ms,
        }
    }

    #[test]
    fn insert_get_list_round_trip_and_ordering() {
        let mut db = setup();
        let first = row("row-a", "src", Some("out"), 100);
        db.insert_export(&first).expect("insert first");
        assert_eq!(
            db.get_export("row-a").expect("get first"),
            Some(first.clone())
        );

        // Equal timestamps fall back to id DESC; newer timestamps come first.
        let second = row("row-b", "src", None, 200);
        let third = row("row-c", "src", Some("out"), 200);
        db.insert_export(&second).expect("insert second");
        db.insert_export(&third).expect("insert third");
        assert_eq!(
            db.list_exports("src").expect("list src"),
            vec![third.clone(), second.clone(), first.clone()]
        );
        // Rows are scoped by source asset id.
        let mut other = row("row-d", "out", None, 50);
        other.preset = "  mp4-small  ".to_owned();
        other.ffmpeg_version = "  9.1.0  ".to_owned();
        db.insert_export(&other).expect("insert for out");
        assert_eq!(
            db.get_export("row-d").expect("get trim").expect("row d"),
            ExportRow {
                preset: "mp4-small".to_owned(),
                ffmpeg_version: "9.1.0".to_owned(),
                ..other
            }
        );
        assert_eq!(db.list_exports("src").expect("list src again").len(), 3);
        assert_eq!(db.list_exports("out").expect("list out").len(), 1);
        assert!(db.list_exports("missing").expect("list missing").is_empty());
        assert_eq!(db.get_export("missing").expect("get missing"), None);
    }

    #[test]
    fn insert_rejects_invalid_fields_without_writing() {
        let mut db = setup();
        let base = row("bad", "src", Some("out"), 100);

        let mut bad = base.clone();
        bad.id = "   ".to_owned();
        assert!(matches!(
            db.insert_export(&bad),
            Err(StoreError::InvalidInput(_))
        ));
        let mut bad = base.clone();
        bad.asset_id = "".to_owned();
        assert!(matches!(
            db.insert_export(&bad),
            Err(StoreError::InvalidInput(_))
        ));
        let mut bad = base.clone();
        bad.result_asset_id = Some("  ".to_owned());
        assert!(matches!(
            db.insert_export(&bad),
            Err(StoreError::InvalidInput(_))
        ));

        for digest in [
            String::new(),
            sha('a')[..63].to_owned(),
            format!("{}a", sha('a')),
            sha('A'),
            sha('g'),
            format!("{}z", sha('0')[..63].to_owned()),
        ] {
            let mut bad = base.clone();
            bad.edl_sha256 = digest;
            assert!(
                matches!(db.insert_export(&bad), Err(StoreError::InvalidInput(_))),
                "digest should be rejected: {:?}",
                bad.edl_sha256
            );
        }

        for preset in [
            String::new(),
            "   ".to_owned(),
            "p".repeat(81),
            "ñ".repeat(81),
        ] {
            let mut bad = base.clone();
            bad.preset = preset;
            assert!(matches!(
                db.insert_export(&bad),
                Err(StoreError::InvalidInput(_))
            ));
        }
        // Exactly 80 chars (ASCII or Unicode) is accepted and later trimmed.
        let mut max_preset = base.clone();
        max_preset.id = "max-preset".to_owned();
        max_preset.preset = format!("  {}  ", "ñ".repeat(80));
        db.insert_export(&max_preset).expect("80-char preset fits");
        assert_eq!(
            db.get_export("max-preset")
                .expect("get")
                .expect("row")
                .preset,
            "ñ".repeat(80)
        );

        for version in [String::new(), " \t\n ".to_owned()] {
            let mut bad = base.clone();
            bad.ffmpeg_version = version;
            assert!(matches!(
                db.insert_export(&bad),
                Err(StoreError::InvalidInput(_))
            ));
        }

        // Only the valid 80-char preset row was written.
        assert_eq!(db.list_exports("src").expect("list").len(), 1);
        assert_eq!(db.get_export("bad").expect("get bad"), None);
    }

    #[test]
    fn insert_requires_existing_source_and_result_assets() {
        let mut db = setup();
        let mut missing_source = row("row-missing-src", "nope", None, 100);
        missing_source.edl_sha256 = sha('b');
        assert!(matches!(
            db.insert_export(&missing_source),
            Err(StoreError::NotFound(_))
        ));
        let missing_result = row("row-missing-out", "src", Some("nope"), 100);
        assert!(matches!(
            db.insert_export(&missing_result),
            Err(StoreError::NotFound(_))
        ));
        assert_eq!(db.get_export("row-missing-src").expect("get"), None);
        assert_eq!(db.get_export("row-missing-out").expect("get"), None);

        // Inserting the same id twice fails with a SQLite constraint error.
        db.insert_export(&row("dup", "src", None, 100))
            .expect("first");
        assert!(matches!(
            db.insert_export(&row("dup", "src", None, 100)),
            Err(StoreError::Sqlite(_))
        ));
    }

    #[test]
    fn export_rows_follow_asset_delete_rules() {
        let mut db = setup();
        db.insert_export(&row("keep", "src", Some("out"), 100))
            .expect("insert first");
        db.insert_export(&row("no-result", "src", None, 110))
            .expect("insert second");

        // Hard-deleting the result asset keeps the history row but clears the link.
        db.conn
            .execute("DELETE FROM assets WHERE id = 'out'", [])
            .expect("delete result asset");
        let after_result_delete = db.get_export("keep").expect("get").expect("row");
        assert_eq!(after_result_delete.result_asset_id, None);
        assert_eq!(after_result_delete.asset_id, "src");

        // Hard-deleting the source asset cascades to all its export rows.
        db.conn
            .execute("DELETE FROM assets WHERE id = 'src'", [])
            .expect("delete source asset");
        assert!(db.list_exports("src").expect("list").is_empty());
        assert_eq!(db.get_export("keep").expect("get"), None);
        assert_eq!(db.get_export("no-result").expect("get"), None);
    }
}
