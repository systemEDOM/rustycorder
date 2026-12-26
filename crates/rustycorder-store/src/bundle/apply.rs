//! Transactional import apply: insert rows and copy staged media into the library.
//!
//! Runs inside the single `BEGIN IMMEDIATE` transaction opened by
//! [`crate::bundle::import_bundle`]. Files copied before a failure are tracked
//! in [`CreatedPaths`] so the caller can remove them after the rollback.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};
use rustycorder_core::AssetKind;

use crate::bundle::ImportReport;
use crate::bundle::manifest::ExportDoc;
use crate::bundle::names::sanitize_stem;
use crate::bundle::plan::{PlanInternal, PlannedAssetInternal};
use crate::bundle::validate::PreparedBundle;
use crate::error::StoreError;

/// Files and directories created by an apply in progress, removed best-effort on rollback.
#[derive(Default)]
pub(crate) struct CreatedPaths {
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}

impl CreatedPaths {
    /// Removes every file copied and every directory created by the failed apply.
    pub(crate) fn cleanup(&self) {
        for file in self.files.iter().rev() {
            let _ = fs::remove_file(file);
        }
        for dir in self.dirs.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
    }
}

/// Creates `dir` (and missing parents), remembering only the directories this
/// call actually created so cleanup never removes pre-existing library folders.
fn ensure_dir(dir: &Path, created: &mut CreatedPaths) -> Result<(), StoreError> {
    if dir.is_dir() {
        return Ok(());
    }
    let mut missing = Vec::new();
    let mut cursor = Some(dir);
    while let Some(current) = cursor {
        if current.as_os_str().is_empty() || current.exists() {
            break;
        }
        missing.push(current.to_path_buf());
        cursor = current.parent();
    }
    fs::create_dir_all(dir)?;
    // Push parents first so reverse-order cleanup removes the deepest dir first.
    for path in missing.into_iter().rev() {
        created.dirs.push(path);
    }
    Ok(())
}

fn next_suffix(current: u32, rel_path: &str) -> Result<u32, StoreError> {
    current.checked_add(1).ok_or_else(|| {
        StoreError::bundle(
            "name_exhausted",
            format!("no free file name left for '{rel_path}'"),
        )
    })
}

struct ApplyContext<'a> {
    conn: &'a Connection,
    library_root: &'a Path,
    prepared: &'a PreparedBundle,
    created: &'a mut CreatedPaths,
}

impl ApplyContext<'_> {
    fn insert_projects<'d, 'p>(
        &self,
        doc: &'d ExportDoc,
        plan: &'p PlanInternal,
        now_ms: i64,
    ) -> Result<HashMap<&'d str, &'p str>, StoreError> {
        let mut map = HashMap::with_capacity(doc.projects.len());
        for (project, planned) in doc.projects.iter().zip(&plan.projects) {
            self.conn.execute(
                "INSERT INTO projects (id, name, description, created_at_ms, updated_at_ms, deleted_at_ms) \
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
                params![
                    planned.target_id.as_str(),
                    planned.name.as_str(),
                    project.description.as_str(),
                    project.created_at_ms,
                    now_ms,
                ],
            )?;
            map.insert(project.id.as_str(), planned.target_id.as_str());
        }
        Ok(map)
    }

    fn insert_assets<'d, 'p>(
        &mut self,
        doc: &'d ExportDoc,
        plan: &'p PlanInternal,
        project_map: &HashMap<&str, &str>,
        now_ms: i64,
    ) -> Result<HashMap<&'d str, &'p str>, StoreError> {
        let mut map = HashMap::with_capacity(doc.assets.len());
        for (asset, planned) in doc.assets.iter().zip(&plan.assets) {
            // AlreadyPresent: the content already lives in the library; no row
            // (assets.rel_path is UNIQUE and a shared path would break trash
            // semantics) and no bytes are written.
            let Some(target_id) = planned.target_id.as_deref() else {
                continue;
            };
            let staged = self.prepared.media.get(&asset.media).ok_or_else(|| {
                StoreError::bundle(
                    "bad_export",
                    format!("asset '{}' has no staged media", asset.id),
                )
            })?;
            let project_id = match &asset.project_id {
                Some(source_project) => {
                    Some(*project_map.get(source_project.as_str()).ok_or_else(|| {
                        StoreError::bundle(
                            "bad_export",
                            format!(
                                "asset '{}' references project '{}' that is not in the bundle",
                                asset.id, source_project
                            ),
                        )
                    })?)
                }
                None => None,
            };
            let rel_path =
                self.copy_asset_file(planned, &staged.ext, &staged.path, staged.bytes)?;
            let bytes = i64::try_from(staged.bytes).map_err(|_| {
                StoreError::bundle(
                    "bad_export",
                    format!("asset '{}' is too large for SQLite", asset.id),
                )
            })?;
            self.conn.execute(
                "INSERT INTO assets (id, project_id, kind, name, rel_path, thumb_rel_path, bytes, sha256, \
                 duration_ms, width, height, fps, vcodec, acodec, created_at_ms, updated_at_ms, deleted_at_ms) \
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, NULL)",
                params![
                    target_id,
                    project_id,
                    asset.kind.as_str(),
                    planned.name.as_str(),
                    rel_path.as_str(),
                    bytes,
                    planned.sha256.as_str(),
                    asset.duration_ms,
                    asset.width.map(i64::from),
                    asset.height.map(i64::from),
                    asset.fps,
                    asset.vcodec.as_deref(),
                    asset.acodec.as_deref(),
                    asset.created_at_ms,
                    now_ms,
                ],
            )?;
            map.insert(asset.id.as_str(), target_id);
        }
        Ok(map)
    }

    /// Copies one staged media file into the library under a fresh, sanitized,
    /// collision-free library-relative path (`create_new`, then fsync).
    fn copy_asset_file(
        &mut self,
        planned: &PlannedAssetInternal,
        ext: &str,
        staged_path: &Path,
        expected_bytes: u64,
    ) -> Result<String, StoreError> {
        let target_id = planned.target_id.as_deref().ok_or_else(|| {
            StoreError::bundle("bad_export", "asset row has no target id assigned")
        })?;
        let (dir_rel, fallback) = match planned.kind {
            AssetKind::Recording => (format!("recordings/{target_id}"), "recording"),
            AssetKind::Screenshot => ("screenshots".to_owned(), "screenshot"),
        };
        let stem = sanitize_stem(&planned.name, fallback);
        let dir_abs = self.library_root.join(&dir_rel);
        ensure_dir(&dir_abs, self.created)?;
        let mut suffix: u32 = 1;
        loop {
            let file_name = if suffix == 1 {
                format!("{stem}.{ext}")
            } else {
                format!("{stem}-{suffix}.{ext}")
            };
            let rel_path = format!("{dir_rel}/{file_name}");
            let in_db: bool = self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM assets WHERE rel_path = ?1)",
                [rel_path.as_str()],
                |row| row.get(0),
            )?;
            if in_db {
                suffix = next_suffix(suffix, &rel_path)?;
                continue;
            }
            let abs_path = dir_abs.join(&file_name);
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&abs_path)
            {
                Ok(mut dest) => {
                    self.created.files.push(abs_path);
                    let mut source = File::open(staged_path)?;
                    let copied = io::copy(&mut source, &mut dest)?;
                    dest.sync_all()?;
                    drop(dest);
                    if copied != expected_bytes {
                        return Err(StoreError::bundle(
                            "size_mismatch",
                            format!(
                                "staged media for '{rel_path}' had {copied} bytes, expected {expected_bytes}"
                            ),
                        ));
                    }
                    return Ok(rel_path);
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                    suffix = next_suffix(suffix, &rel_path)?;
                }
                Err(err) => return Err(err.into()),
            }
        }
    }
}

fn insert_edits(
    conn: &Connection,
    doc: &ExportDoc,
    asset_map: &HashMap<&str, &str>,
    now_ms: i64,
) -> Result<u32, StoreError> {
    let mut imported: u32 = 0;
    for edit in &doc.edits {
        // Edits of AlreadyPresent assets are skipped along with the asset row.
        let Some(target_asset_id) = asset_map.get(edit.asset_id.as_str()) else {
            continue;
        };
        let revision = i64::try_from(edit.revision).map_err(|_| {
            StoreError::bundle(
                "bad_export",
                format!("edit for '{}' has an out-of-range revision", edit.asset_id),
            )
        })?;
        conn.execute(
            "INSERT INTO edits (asset_id, revision, edl_json, updated_at_ms) VALUES (?1, ?2, ?3, ?4)",
            params![*target_asset_id, revision, edit.edl_json.as_str(), now_ms],
        )?;
        imported = imported
            .checked_add(1)
            .ok_or_else(|| StoreError::bundle("bad_export", "too many edits for one bundle"))?;
    }
    Ok(imported)
}

fn insert_presets(
    conn: &Connection,
    doc: &ExportDoc,
    plan: &PlanInternal,
    now_ms: i64,
) -> Result<(u32, u32), StoreError> {
    let mut imported: u32 = 0;
    let mut skipped: u32 = 0;
    for (preset, planned) in doc.presets.iter().zip(&plan.presets) {
        let Some(target_id) = planned.target_id.as_deref() else {
            skipped = skipped.checked_add(1).ok_or_else(|| {
                StoreError::bundle("bad_export", "too many presets for one bundle")
            })?;
            continue;
        };
        conn.execute(
            "INSERT INTO presets (id, kind, name, payload_json, builtin, created_at_ms, updated_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                target_id,
                preset.kind.as_str(),
                preset.name.as_str(),
                preset.payload_json.as_str(),
                i64::from(preset.builtin),
                preset.created_at_ms,
                now_ms,
            ],
        )?;
        imported = imported
            .checked_add(1)
            .ok_or_else(|| StoreError::bundle("bad_export", "too many presets for one bundle"))?;
    }
    Ok((imported, skipped))
}

fn count_rows(len: usize, what: &str) -> Result<u32, StoreError> {
    u32::try_from(len).map_err(|_| StoreError::bundle("bad_export", format!("too many {what}")))
}

/// Inserts the planned rows inside the caller's open transaction.
pub(crate) fn apply_in_tx(
    conn: &Connection,
    prepared: &PreparedBundle,
    plan: &PlanInternal,
    library_root: &Path,
    now_ms: i64,
    created: &mut CreatedPaths,
) -> Result<ImportReport, StoreError> {
    let doc = &prepared.doc;
    if doc.projects.len() != plan.projects.len()
        || doc.assets.len() != plan.assets.len()
        || doc.presets.len() != plan.presets.len()
    {
        return Err(StoreError::bundle(
            "bad_export",
            "import plan does not match the bundle rows",
        ));
    }
    let mut ctx = ApplyContext {
        conn,
        library_root,
        prepared,
        created,
    };
    let project_map = ctx.insert_projects(doc, plan, now_ms)?;
    let asset_map = ctx.insert_assets(doc, plan, &project_map, now_ms)?;
    let edits_imported = insert_edits(conn, doc, &asset_map, now_ms)?;
    let (presets_imported, presets_skipped) = insert_presets(conn, doc, plan, now_ms)?;
    debug_assert_eq!(edits_imported, plan.edits_planned);
    debug_assert_eq!(presets_imported, plan.presets_planned);

    let mut assets_added = 0usize;
    let mut assets_deduped = 0usize;
    let mut assets_renamed = 0usize;
    for asset in &plan.assets {
        if asset.target_id.is_some() {
            assets_added += 1;
        } else {
            assets_deduped += 1;
        }
        if asset.disposition == crate::bundle::ImportDisposition::ConflictRenamed {
            assets_renamed += 1;
        }
    }
    Ok(ImportReport {
        bundle_id: prepared.manifest.bundle_id.clone(),
        scope: prepared.manifest.scope.clone(),
        projects_added: count_rows(plan.projects.len(), "projects")?,
        assets_added: count_rows(assets_added, "assets")?,
        assets_deduped: count_rows(assets_deduped, "assets")?,
        assets_renamed: count_rows(assets_renamed, "assets")?,
        edits_imported,
        presets_imported,
        presets_skipped,
    })
}
