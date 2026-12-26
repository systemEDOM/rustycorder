//! Asset repository: insert, fetch, filtered listing, search, pagination and mutations.

use rusqlite::types::Value;
use rusqlite::{OptionalExtension, Row, params, params_from_iter};
use rustycorder_core::AssetKind;

use crate::db::Db;
use crate::error::StoreError;
use crate::models::{
    Asset, AssetFilter, DEFAULT_ASSET_LIMIT, MAX_ASSET_LIMIT, ProjectFilter, normalize_asset_name,
    validate_rel_path, validate_sha256,
};

pub(crate) const ASSET_COLUMNS: &str = "id, project_id, kind, name, rel_path, thumb_rel_path, bytes, sha256, \
duration_ms, width, height, fps, vcodec, acodec, created_at_ms, updated_at_ms, deleted_at_ms";

const ASSET_ORDER: &str = "ORDER BY created_at_ms DESC, id DESC";

/// SQLite-shaped asset row before kind and integer range validation.
pub(crate) struct RawAsset {
    id: String,
    project_id: Option<String>,
    kind: String,
    name: String,
    rel_path: String,
    thumb_rel_path: Option<String>,
    bytes: i64,
    sha256: Option<String>,
    duration_ms: Option<i64>,
    width: Option<i64>,
    height: Option<i64>,
    fps: Option<f64>,
    vcodec: Option<String>,
    acodec: Option<String>,
    created_at_ms: i64,
    updated_at_ms: i64,
    deleted_at_ms: Option<i64>,
}

pub(crate) fn map_raw_asset(row: &Row<'_>) -> rusqlite::Result<RawAsset> {
    Ok(RawAsset {
        id: row.get(0)?,
        project_id: row.get(1)?,
        kind: row.get(2)?,
        name: row.get(3)?,
        rel_path: row.get(4)?,
        thumb_rel_path: row.get(5)?,
        bytes: row.get(6)?,
        sha256: row.get(7)?,
        duration_ms: row.get(8)?,
        width: row.get(9)?,
        height: row.get(10)?,
        fps: row.get(11)?,
        vcodec: row.get(12)?,
        acodec: row.get(13)?,
        created_at_ms: row.get(14)?,
        updated_at_ms: row.get(15)?,
        deleted_at_ms: row.get(16)?,
    })
}

fn corrupt(id: &str, detail: impl Into<String>) -> StoreError {
    StoreError::Corrupt {
        table: "assets",
        id: id.to_owned(),
        detail: detail.into(),
    }
}

pub(crate) fn decode_asset(raw: RawAsset) -> Result<Asset, StoreError> {
    let kind = AssetKind::from_db(&raw.kind)
        .ok_or_else(|| corrupt(&raw.id, format!("unknown asset kind '{}'", raw.kind)))?;
    let bytes = u64::try_from(raw.bytes)
        .map_err(|_| corrupt(&raw.id, format!("negative byte size {}", raw.bytes)))?;
    let duration_ms = match raw.duration_ms {
        Some(value) if value < 0 => {
            return Err(corrupt(&raw.id, format!("negative duration_ms {value}")));
        }
        other => other,
    };
    let width = decode_positive_u32(raw.width, &raw.id, "width")?;
    let height = decode_positive_u32(raw.height, &raw.id, "height")?;
    Ok(Asset {
        id: raw.id,
        project_id: raw.project_id,
        kind,
        name: raw.name,
        rel_path: raw.rel_path,
        thumb_rel_path: raw.thumb_rel_path,
        bytes,
        sha256: raw.sha256,
        duration_ms,
        width,
        height,
        fps: raw.fps,
        vcodec: raw.vcodec,
        acodec: raw.acodec,
        created_at_ms: raw.created_at_ms,
        updated_at_ms: raw.updated_at_ms,
        deleted_at_ms: raw.deleted_at_ms,
    })
}

fn decode_positive_u32(
    value: Option<i64>,
    id: &str,
    field: &str,
) -> Result<Option<u32>, StoreError> {
    match value {
        None => Ok(None),
        Some(number) => u32::try_from(number)
            .ok()
            .filter(|n| *n > 0)
            .map(Some)
            .ok_or_else(|| corrupt(id, format!("invalid {field} {number}"))),
    }
}

/// What a [`AssetFilter`] adds to the `WHERE` clause, as constant fragments plus bound values.
fn build_asset_filter(filter: &AssetFilter) -> (String, Vec<Value>) {
    let mut clauses: Vec<&'static str> = Vec::new();
    let mut values: Vec<Value> = Vec::new();
    if !filter.include_deleted {
        clauses.push("deleted_at_ms IS NULL");
    }
    match &filter.project {
        ProjectFilter::Any => {}
        ProjectFilter::QuickOnly => clauses.push("project_id IS NULL"),
        ProjectFilter::Project(project_id) => {
            clauses.push("project_id = ?");
            values.push(Value::Text(project_id.clone()));
        }
    }
    if let Some(kind) = filter.kind {
        clauses.push("kind = ?");
        values.push(Value::Text(kind.as_str().to_owned()));
    }
    if let Some(search) = &filter.search {
        clauses.push("name LIKE ? ESCAPE '\\' COLLATE NOCASE");
        values.push(Value::Text(like_pattern(search)));
    }
    if clauses.is_empty() {
        (String::new(), values)
    } else {
        (format!(" WHERE {}", clauses.join(" AND ")), values)
    }
}

/// Wraps `term` in `%...%`, escaping `\`, `%` and `_` for `LIKE ... ESCAPE '\'`.
fn like_pattern(term: &str) -> String {
    let mut pattern = String::with_capacity(term.len() + 2);
    pattern.push('%');
    for ch in term.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(ch);
    }
    pattern.push('%');
    pattern
}

fn effective_limit(limit: u32) -> u32 {
    if limit == 0 {
        DEFAULT_ASSET_LIMIT
    } else {
        limit.min(MAX_ASSET_LIMIT)
    }
}

fn validate_asset_fields(asset: &Asset) -> Result<String, StoreError> {
    if asset.id.trim().is_empty() {
        return Err(StoreError::InvalidInput(
            "asset id must not be empty".to_owned(),
        ));
    }
    let name = normalize_asset_name(&asset.name)?.to_owned();
    validate_rel_path(&asset.rel_path)?;
    if let Some(thumb) = &asset.thumb_rel_path {
        validate_rel_path(thumb)?;
    }
    validate_sha256(asset.sha256.as_deref())?;
    if matches!(asset.duration_ms, Some(value) if value < 0) {
        return Err(StoreError::InvalidInput(
            "duration_ms must not be negative".to_owned(),
        ));
    }
    if asset.width == Some(0) || asset.height == Some(0) {
        return Err(StoreError::InvalidInput(
            "width and height must be greater than zero".to_owned(),
        ));
    }
    Ok(name)
}

impl Db {
    /// Inserts a new asset row. The media file must already exist in the library;
    /// this call only writes metadata.
    pub fn insert_asset(&mut self, asset: &Asset) -> Result<(), StoreError> {
        let name = validate_asset_fields(asset)?;
        let bytes = i64::try_from(asset.bytes).map_err(|_| {
            StoreError::InvalidInput("asset bytes exceed the SQLite INTEGER range".to_owned())
        })?;
        self.conn.execute(
            "INSERT INTO assets (id, project_id, kind, name, rel_path, thumb_rel_path, bytes, sha256, \
             duration_ms, width, height, fps, vcodec, acodec, created_at_ms, updated_at_ms, deleted_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                asset.id,
                asset.project_id,
                asset.kind.as_str(),
                name,
                asset.rel_path,
                asset.thumb_rel_path,
                bytes,
                asset.sha256,
                asset.duration_ms,
                asset.width.map(i64::from),
                asset.height.map(i64::from),
                asset.fps,
                asset.vcodec,
                asset.acodec,
                asset.created_at_ms,
                asset.updated_at_ms,
                asset.deleted_at_ms,
            ],
        )?;
        Ok(())
    }

    /// Fetches an asset by id, including soft-deleted rows (check `deleted_at_ms`).
    ///
    /// An unknown `kind` value stored in the row maps to [`StoreError::Corrupt`].
    pub fn get_asset(&self, id: &str) -> Result<Option<Asset>, StoreError> {
        let sql = format!("SELECT {ASSET_COLUMNS} FROM assets WHERE id = ?1");
        let raw = self.conn.query_row(&sql, [id], map_raw_asset).optional()?;
        raw.map(decode_asset).transpose()
    }

    /// Lists assets matching `filter`, ordered by `created_at_ms DESC, id DESC`.
    ///
    /// `filter.limit == 0` uses [`DEFAULT_ASSET_LIMIT`] (200); values above
    /// [`MAX_ASSET_LIMIT`] (1000) are clamped. Soft-deleted rows are excluded
    /// unless `filter.include_deleted` is true.
    pub fn list_assets(&self, filter: &AssetFilter) -> Result<Vec<Asset>, StoreError> {
        let (where_sql, mut values) = build_asset_filter(filter);
        values.push(Value::Integer(i64::from(effective_limit(filter.limit))));
        values.push(Value::Integer(i64::from(filter.offset)));
        let sql =
            format!("SELECT {ASSET_COLUMNS} FROM assets{where_sql} {ASSET_ORDER} LIMIT ? OFFSET ?");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(values.iter()), map_raw_asset)?;
        let raws = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        raws.into_iter().map(decode_asset).collect()
    }

    /// Counts assets matching `filter`, ignoring `limit` and `offset`.
    pub fn count_assets(&self, filter: &AssetFilter) -> Result<u64, StoreError> {
        let (where_sql, values) = build_asset_filter(filter);
        let sql = format!("SELECT COUNT(*) FROM assets{where_sql}");
        let count: i64 = self
            .conn
            .query_row(&sql, params_from_iter(values.iter()), |row| row.get(0))?;
        u64::try_from(count).map_err(|_| corrupt("", format!("negative asset count {count}")))
    }

    /// Renames a live asset and bumps `updated_at_ms`.
    pub fn rename_asset(&mut self, id: &str, name: &str, now_ms: i64) -> Result<Asset, StoreError> {
        let name = normalize_asset_name(name)?;
        let changed = self.conn.execute(
            "UPDATE assets SET name = ?1, updated_at_ms = ?2 WHERE id = ?3 AND deleted_at_ms IS NULL",
            params![name, now_ms, id],
        )?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("asset {id}")));
        }
        self.get_asset(id)?
            .ok_or_else(|| StoreError::NotFound(format!("asset {id}")))
    }

    /// Moves a live asset into `project_id`, or back to quick captures with `None`.
    ///
    /// The target project must exist and not be soft-deleted; otherwise
    /// [`StoreError::InvalidInput`] is returned. A missing or deleted asset is
    /// [`StoreError::NotFound`].
    pub fn move_asset_to_project(
        &mut self,
        id: &str,
        project_id: Option<&str>,
        now_ms: i64,
    ) -> Result<Asset, StoreError> {
        if let Some(target) = project_id {
            let project_is_live: bool = self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1 AND deleted_at_ms IS NULL)",
                [target],
                |row| row.get(0),
            )?;
            if !project_is_live {
                return Err(StoreError::InvalidInput(format!(
                    "project {target} does not exist or is deleted"
                )));
            }
        }
        let changed = self.conn.execute(
            "UPDATE assets SET project_id = ?1, updated_at_ms = ?2 \
             WHERE id = ?3 AND deleted_at_ms IS NULL",
            params![project_id, now_ms, id],
        )?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("asset {id}")));
        }
        self.get_asset(id)?
            .ok_or_else(|| StoreError::NotFound(format!("asset {id}")))
    }

    /// Soft-deletes a live asset and returns the updated row (`deleted_at_ms` set).
    ///
    /// Returns `Ok(None)` when the asset does not exist or was already deleted.
    /// Moving files to `trash/` is the caller's job; this only updates metadata.
    pub fn soft_delete_asset(
        &mut self,
        id: &str,
        now_ms: i64,
    ) -> Result<Option<Asset>, StoreError> {
        let changed = self.conn.execute(
            "UPDATE assets SET deleted_at_ms = ?1, updated_at_ms = ?1 \
             WHERE id = ?2 AND deleted_at_ms IS NULL",
            params![now_ms, id],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        self.get_asset(id)
    }

    /// Returns the newest non-deleted asset whose stored SHA-256 equals `sha256`.
    pub fn find_asset_by_sha256(&self, sha256: &str) -> Result<Option<Asset>, StoreError> {
        let sql = format!(
            "SELECT {ASSET_COLUMNS} FROM assets WHERE sha256 = ?1 AND deleted_at_ms IS NULL \
             {ASSET_ORDER} LIMIT 1"
        );
        let raw = self
            .conn
            .query_row(&sql, [sha256], map_raw_asset)
            .optional()?;
        raw.map(decode_asset).transpose()
    }

    /// Sets or clears the cached thumbnail path of a live asset.
    pub fn set_asset_thumbnail(
        &mut self,
        id: &str,
        thumb_rel_path: Option<&str>,
        now_ms: i64,
    ) -> Result<(), StoreError> {
        if let Some(path) = thumb_rel_path {
            validate_rel_path(path)?;
        }
        let changed = self.conn.execute(
            "UPDATE assets SET thumb_rel_path = ?1, updated_at_ms = ?2 \
             WHERE id = ?3 AND deleted_at_ms IS NULL",
            params![thumb_rel_path, now_ms, id],
        )?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("asset {id}")));
        }
        Ok(())
    }
}
