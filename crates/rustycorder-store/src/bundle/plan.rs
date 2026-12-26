//! Pure import planning: classify bundle rows against the current database.
//!
//! [`build_plan`] only runs `SELECT`s. `probe_bundle` calls it on `&Db`, and
//! `import_bundle` calls it again inside the `BEGIN IMMEDIATE` transaction so
//! the plan it applies is computed from the locked, current database state.

use std::collections::HashSet;

use rusqlite::Connection;
use rustycorder_core::{AssetKind, new_id};

use crate::bundle::validate::PreparedBundle;
use crate::bundle::{ImportDisposition, ImportPlan, PlannedAsset, PlannedProject};
use crate::error::StoreError;
use crate::models::{MAX_ASSET_NAME_CHARS, MAX_PROJECT_NAME_CHARS};

/// Suffix appended to colliding names (English, part of the bundle UX).
pub(crate) const IMPORTED_SUFFIX: &str = " (imported)";

pub(crate) struct PlannedProjectInternal {
    pub source_id: String,
    pub target_id: String,
    pub name: String,
    pub disposition: ImportDisposition,
}

pub(crate) struct PlannedAssetInternal {
    pub source_id: String,
    /// `None` when the asset is `AlreadyPresent`: no row is created and no bytes are copied.
    pub target_id: Option<String>,
    pub name: String,
    pub kind: AssetKind,
    pub media: String,
    pub bytes: u64,
    pub sha256: String,
    pub disposition: ImportDisposition,
}

pub(crate) struct PlannedPresetInternal {
    /// Target preset id, or `None` when the preset is skipped by `(kind, name)` collision.
    pub target_id: Option<String>,
}

/// Result of classifying every bundle row against a database snapshot.
pub(crate) struct PlanInternal {
    pub projects: Vec<PlannedProjectInternal>,
    pub assets: Vec<PlannedAssetInternal>,
    pub presets: Vec<PlannedPresetInternal>,
    /// Edits whose asset will be inserted (edits of deduped assets are skipped).
    pub edits_planned: u32,
    /// Presets without a `(kind, name)` collision.
    pub presets_planned: u32,
}

impl PlanInternal {
    /// Projects the internal plan into the public preview returned by `probe_bundle`.
    pub(crate) fn to_import_plan(&self, prepared: &PreparedBundle) -> ImportPlan {
        ImportPlan {
            bundle_id: prepared.manifest.bundle_id.clone(),
            scope: prepared.manifest.scope.clone(),
            app_version: prepared.manifest.app_version.clone(),
            exported_at: prepared.manifest.exported_at.clone(),
            projects: self
                .projects
                .iter()
                .map(|project| PlannedProject {
                    source_id: project.source_id.clone(),
                    name: project.name.clone(),
                    disposition: project.disposition,
                })
                .collect(),
            assets: self
                .assets
                .iter()
                .map(|asset| PlannedAsset {
                    source_id: asset.source_id.clone(),
                    name: asset.name.clone(),
                    kind: asset.kind,
                    media: asset.media.clone(),
                    bytes: asset.bytes,
                    sha256: Some(asset.sha256.clone()),
                    disposition: asset.disposition,
                })
                .collect(),
            edits: self.edits_planned,
            presets: self.presets_planned,
            warnings: prepared.warnings.clone(),
        }
    }
}

fn project_id_exists(conn: &Connection, id: &str) -> Result<bool, StoreError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1)",
        [id],
        |row| row.get(0),
    )?)
}

fn asset_id_exists(conn: &Connection, id: &str) -> Result<bool, StoreError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM assets WHERE id = ?1)",
        [id],
        |row| row.get(0),
    )?)
}

fn preset_id_exists(conn: &Connection, id: &str) -> Result<bool, StoreError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM presets WHERE id = ?1)",
        [id],
        |row| row.get(0),
    )?)
}

fn live_sha_exists(conn: &Connection, sha256: &str) -> Result<bool, StoreError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM assets WHERE sha256 = ?1 AND deleted_at_ms IS NULL)",
        [sha256],
        |row| row.get(0),
    )?)
}

fn preset_pair_exists(conn: &Connection, kind: &str, name: &str) -> Result<bool, StoreError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM presets WHERE kind = ?1 AND name = ?2)",
        [kind, name],
        |row| row.get(0),
    )?)
}

/// Appends `" (imported)"` within `max_chars` characters.
///
/// Projects always get the suffix on id conflict; assets keep a name that
/// already ends with the suffix (unless `always_append` is set).
fn with_imported_suffix(name: &str, max_chars: usize, always_append: bool) -> String {
    if !always_append && name.ends_with(IMPORTED_SUFFIX) {
        return name.to_owned();
    }
    let keep = max_chars.saturating_sub(IMPORTED_SUFFIX.chars().count());
    let mut out: String = name.chars().take(keep).collect();
    out.push_str(IMPORTED_SUFFIX);
    out
}

/// Classifies projects, assets, edits and presets against `conn` (read-only).
pub(crate) fn build_plan(
    conn: &Connection,
    prepared: &PreparedBundle,
) -> Result<PlanInternal, StoreError> {
    let doc = &prepared.doc;
    let mut projects = Vec::with_capacity(doc.projects.len());
    for project in &doc.projects {
        if project_id_exists(conn, &project.id)? {
            projects.push(PlannedProjectInternal {
                source_id: project.id.clone(),
                target_id: new_id(),
                name: with_imported_suffix(&project.name, MAX_PROJECT_NAME_CHARS, true),
                disposition: ImportDisposition::ConflictRenamed,
            });
        } else {
            projects.push(PlannedProjectInternal {
                source_id: project.id.clone(),
                target_id: project.id.clone(),
                name: project.name.clone(),
                disposition: ImportDisposition::New,
            });
        }
    }

    let mut imported_shas: HashSet<String> = HashSet::new();
    let mut assets = Vec::with_capacity(doc.assets.len());
    for asset in &doc.assets {
        let staged = prepared.media.get(&asset.media).ok_or_else(|| {
            StoreError::bundle(
                "bad_export",
                format!(
                    "asset '{}' references media '{}' that was not staged",
                    asset.id, asset.media
                ),
            )
        })?;
        let sha256 = staged.sha256.clone();
        if live_sha_exists(conn, &sha256)? || imported_shas.contains(&sha256) {
            assets.push(PlannedAssetInternal {
                source_id: asset.id.clone(),
                target_id: None,
                name: asset.name.clone(),
                kind: asset.kind,
                media: asset.media.clone(),
                bytes: staged.bytes,
                sha256,
                disposition: ImportDisposition::AlreadyPresent,
            });
            continue;
        }
        imported_shas.insert(sha256.clone());
        let (target_id, name, disposition) = if asset_id_exists(conn, &asset.id)? {
            (
                new_id(),
                with_imported_suffix(&asset.name, MAX_ASSET_NAME_CHARS, false),
                ImportDisposition::ConflictRenamed,
            )
        } else {
            (asset.id.clone(), asset.name.clone(), ImportDisposition::New)
        };
        assets.push(PlannedAssetInternal {
            source_id: asset.id.clone(),
            target_id: Some(target_id),
            name,
            kind: asset.kind,
            media: asset.media.clone(),
            bytes: staged.bytes,
            sha256,
            disposition,
        });
    }

    // Edits survive only for assets that get a row; an AlreadyPresent asset
    // already has its own (possibly absent) edit in the local library.
    let deduped_assets: HashSet<&str> = assets
        .iter()
        .filter(|asset| asset.disposition == ImportDisposition::AlreadyPresent)
        .map(|asset| asset.source_id.as_str())
        .collect();
    let edits_count = doc
        .edits
        .iter()
        .filter(|edit| !deduped_assets.contains(edit.asset_id.as_str()))
        .count();
    let edits_planned = u32::try_from(edits_count)
        .map_err(|_| StoreError::bundle("bad_export", "too many edits for one bundle"))?;

    let mut presets = Vec::with_capacity(doc.presets.len());
    let mut bundle_pairs: HashSet<(&str, &str)> = HashSet::new();
    for preset in &doc.presets {
        let pair = (preset.kind.as_str(), preset.name.as_str());
        let collides =
            bundle_pairs.contains(&pair) || preset_pair_exists(conn, &preset.kind, &preset.name)?;
        if collides {
            presets.push(PlannedPresetInternal { target_id: None });
            continue;
        }
        bundle_pairs.insert(pair);
        let target_id = if preset_id_exists(conn, &preset.id)? {
            new_id()
        } else {
            preset.id.clone()
        };
        presets.push(PlannedPresetInternal {
            target_id: Some(target_id),
        });
    }
    let presets_count = presets
        .iter()
        .filter(|preset| preset.target_id.is_some())
        .count();
    let presets_planned = u32::try_from(presets_count)
        .map_err(|_| StoreError::bundle("bad_export", "too many presets for one bundle"))?;

    Ok(PlanInternal {
        projects,
        assets,
        presets,
        edits_planned,
        presets_planned,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imported_suffix_respects_limits_and_existing_suffix() {
        assert_eq!(
            with_imported_suffix("Reunión", MAX_PROJECT_NAME_CHARS, true),
            "Reunión (imported)"
        );
        assert_eq!(
            with_imported_suffix("Clip (imported)", MAX_ASSET_NAME_CHARS, false),
            "Clip (imported)"
        );
        assert_eq!(
            with_imported_suffix("Clip (imported)", MAX_ASSET_NAME_CHARS, true),
            "Clip (imported) (imported)"
        );
        let project_name = "p".repeat(MAX_PROJECT_NAME_CHARS);
        let renamed = with_imported_suffix(&project_name, MAX_PROJECT_NAME_CHARS, true);
        assert_eq!(renamed.chars().count(), MAX_PROJECT_NAME_CHARS);
        assert!(renamed.ends_with(IMPORTED_SUFFIX));

        let asset_name = "á".repeat(MAX_ASSET_NAME_CHARS);
        let renamed = with_imported_suffix(&asset_name, MAX_ASSET_NAME_CHARS, false);
        assert_eq!(renamed.chars().count(), MAX_ASSET_NAME_CHARS);
        assert!(renamed.ends_with(IMPORTED_SUFFIX));
    }
}
