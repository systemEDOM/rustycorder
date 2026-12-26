//! Read-only row snapshot for bundle export (projects, assets, edits, presets).
//!
//! Runs on a single read transaction so the manifest, `data/export.json` and
//! media file list all describe the same database state.

use rusqlite::{Connection, OptionalExtension};

use crate::assets::{ASSET_COLUMNS, decode_asset, map_raw_asset};
use crate::bundle::manifest::BundlePreset;
use crate::error::StoreError;
use crate::models::{Asset, Project, StoredEdit};

/// Rows captured in one read transaction before any media file is touched.
pub(crate) struct Snapshot {
    pub projects: Vec<Project>,
    pub assets: Vec<Asset>,
    pub edits: Vec<StoredEdit>,
    pub presets: Vec<BundlePreset>,
}

/// Loads one live project with its live assets and edits (no presets).
pub(crate) fn load_project_snapshot(
    conn: &Connection,
    project_id: &str,
) -> Result<Snapshot, StoreError> {
    let project = conn
        .query_row(
            "SELECT id, name, description, created_at_ms, updated_at_ms, deleted_at_ms \
             FROM projects WHERE id = ?1",
            [project_id],
            map_project_row,
        )
        .optional()?
        .ok_or_else(|| StoreError::NotFound(format!("project {project_id}")))?;
    if project.deleted_at_ms.is_some() {
        return Err(StoreError::InvalidInput(format!(
            "project {project_id} is deleted"
        )));
    }
    let assets = load_assets(conn, Some(project_id))?;
    let edits = load_edits(conn, Some(project_id))?;
    Ok(Snapshot {
        projects: vec![project],
        assets,
        edits,
        presets: Vec::new(),
    })
}

/// Loads the whole live library (projects, assets, edits and every preset).
pub(crate) fn load_library_snapshot(conn: &Connection) -> Result<Snapshot, StoreError> {
    let mut stmt = conn.prepare(
        "SELECT id, name, description, created_at_ms, updated_at_ms, deleted_at_ms \
         FROM projects WHERE deleted_at_ms IS NULL ORDER BY id ASC",
    )?;
    let projects = stmt
        .query_map([], map_project_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let assets = load_assets(conn, None)?;
    let edits = load_edits(conn, None)?;

    let mut stmt = conn.prepare(
        "SELECT id, kind, name, payload_json, builtin, created_at_ms, updated_at_ms \
         FROM presets ORDER BY id ASC",
    )?;
    let presets = stmt
        .query_map([], |row| {
            let builtin: i64 = row.get(4)?;
            Ok(BundlePreset {
                id: row.get(0)?,
                kind: row.get(1)?,
                name: row.get(2)?,
                payload_json: row.get(3)?,
                builtin: builtin != 0,
                created_at_ms: row.get(5)?,
                updated_at_ms: row.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Snapshot {
        projects,
        assets,
        edits,
        presets,
    })
}

fn map_project_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        created_at_ms: row.get(3)?,
        updated_at_ms: row.get(4)?,
        deleted_at_ms: row.get(5)?,
    })
}

fn load_assets(conn: &Connection, project_id: Option<&str>) -> Result<Vec<Asset>, StoreError> {
    let raws = match project_id {
        Some(pid) => {
            let sql = format!(
                "SELECT {ASSET_COLUMNS} FROM assets \
                 WHERE deleted_at_ms IS NULL AND project_id = ?1 ORDER BY id ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([pid], map_raw_asset)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        }
        None => {
            let sql = format!(
                "SELECT {ASSET_COLUMNS} FROM assets WHERE deleted_at_ms IS NULL ORDER BY id ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], map_raw_asset)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        }
    };
    raws.into_iter().map(decode_asset).collect()
}

fn load_edits(conn: &Connection, project_id: Option<&str>) -> Result<Vec<StoredEdit>, StoreError> {
    let base = "SELECT e.asset_id, e.revision, e.edl_json, e.updated_at_ms \
                FROM edits e JOIN assets a ON a.id = e.asset_id \
                WHERE a.deleted_at_ms IS NULL";
    let sql = match project_id {
        Some(_) => format!("{base} AND a.project_id = ?1 ORDER BY e.asset_id ASC"),
        None => format!("{base} ORDER BY e.asset_id ASC"),
    };
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = match project_id {
        Some(pid) => stmt.query([pid])?,
        None => stmt.query([])?,
    };
    let mut edits = Vec::new();
    while let Some(row) = rows.next()? {
        let asset_id: String = row.get(0)?;
        let revision: i64 = row.get(1)?;
        let revision = u64::try_from(revision)
            .ok()
            .filter(|value| *value >= 1)
            .ok_or_else(|| StoreError::Corrupt {
                table: "edits",
                id: asset_id.clone(),
                detail: format!("invalid revision {revision}"),
            })?;
        edits.push(StoredEdit {
            asset_id,
            revision,
            edl_json: row.get(2)?,
            updated_at_ms: row.get(3)?,
        });
    }
    Ok(edits)
}
