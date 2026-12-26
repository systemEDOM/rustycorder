//! Logical validation and normalization of `data/export.json`.
//!
//! Everything here is pure data validation: no database or filesystem access.
//! Errors are [`StoreError::Bundle`] with code `bad_export`, except semantic
//! hash/size inconsistencies which keep their dedicated codes.

use std::collections::{HashMap, HashSet};

use rustycorder_core::{AssetKind, Edl};
use uuid::Uuid;

use crate::bundle::manifest::{
    BundleAsset, BundleEdit, BundlePreset, BundleProject, EXPORT_DOC_VERSION, ExportDoc, Manifest,
    SCOPE_PROJECT,
};
use crate::bundle::names::{
    ext_matches_kind, is_lower_hex_64, parse_media_path, parse_thumbnail_path,
};
use crate::bundle::validate::StagedEntry;
use crate::error::StoreError;
use crate::models::{normalize_asset_name, normalize_project_name, validate_description};

fn bad_export(detail: impl Into<String>) -> StoreError {
    StoreError::bundle("bad_export", detail)
}

fn is_valid_uuid(value: &str) -> bool {
    Uuid::parse_str(value).is_ok()
}

/// Validates every logical row and normalizes recording EDLs in place.
///
/// Returns non-fatal warnings (for example manifest counts that disagree with
/// the actual rows: counts are informational and never trusted for allocation).
pub(crate) fn validate_and_normalize_export(
    manifest: &Manifest,
    doc: &mut ExportDoc,
    media: &HashMap<String, StagedEntry>,
) -> Result<Vec<String>, StoreError> {
    if doc.v > EXPORT_DOC_VERSION {
        return Err(StoreError::bundle(
            "unsupported_version",
            format!(
                "export document v{} is newer than supported v{EXPORT_DOC_VERSION}",
                doc.v
            ),
        ));
    }
    if doc.v != EXPORT_DOC_VERSION {
        return Err(bad_export(format!(
            "invalid export document version {}",
            doc.v
        )));
    }

    let project_ids = validate_projects(manifest, &mut doc.projects)?;
    validate_assets(manifest, &mut doc.assets, &project_ids, media)?;
    validate_edits(&mut doc.edits, &doc.assets)?;
    validate_presets(&mut doc.presets)?;

    let mut warnings = Vec::new();
    let mismatches = [
        ("projects", manifest.counts.projects, doc.projects.len()),
        ("assets", manifest.counts.assets, doc.assets.len()),
        ("edits", manifest.counts.edits, doc.edits.len()),
        ("presets", manifest.counts.presets, doc.presets.len()),
    ];
    for (name, declared, actual) in mismatches {
        if u64::from(declared) != actual as u64 {
            warnings.push(format!(
                "manifest counts.{name} declares {declared} but data/export.json has {actual}"
            ));
        }
    }
    Ok(warnings)
}

fn validate_projects(
    manifest: &Manifest,
    projects: &mut [BundleProject],
) -> Result<HashSet<String>, StoreError> {
    let mut ids = HashSet::with_capacity(projects.len());
    for project in projects.iter_mut() {
        if !is_valid_uuid(&project.id) {
            return Err(bad_export(format!(
                "project id '{}' is not a valid UUID",
                project.id
            )));
        }
        if !ids.insert(project.id.clone()) {
            return Err(bad_export(format!("duplicate project id '{}'", project.id)));
        }
        let name = normalize_project_name(&project.name)
            .map_err(|err| bad_export(format!("project '{}' name: {err}", project.id)))?;
        project.name = name.to_owned();
        validate_description(&project.description)
            .map_err(|err| bad_export(format!("project '{}' description: {err}", project.id)))?;
    }
    if manifest.scope == SCOPE_PROJECT && projects.len() != 1 {
        return Err(bad_export(format!(
            "project bundle must contain exactly one project, found {}",
            projects.len()
        )));
    }
    Ok(ids)
}

fn validate_assets(
    manifest: &Manifest,
    assets: &mut [BundleAsset],
    project_ids: &HashSet<String>,
    media: &HashMap<String, StagedEntry>,
) -> Result<(), StoreError> {
    let mut ids: HashSet<String> = HashSet::with_capacity(assets.len());
    for asset in assets.iter_mut() {
        if !is_valid_uuid(&asset.id) {
            return Err(bad_export(format!(
                "asset id '{}' is not a valid UUID",
                asset.id
            )));
        }
        if !ids.insert(asset.id.clone()) {
            return Err(bad_export(format!("duplicate asset id '{}'", asset.id)));
        }
        let name = normalize_asset_name(&asset.name)
            .map_err(|err| bad_export(format!("asset '{}' name: {err}", asset.id)))?;
        asset.name = name.to_owned();

        match &asset.project_id {
            Some(project_id) if !project_ids.contains(project_id) => {
                return Err(bad_export(format!(
                    "asset '{}' references project '{project_id}' that is not in the bundle",
                    asset.id
                )));
            }
            None if manifest.scope == SCOPE_PROJECT => {
                return Err(bad_export(format!(
                    "asset '{}' in a project bundle must belong to the project",
                    asset.id
                )));
            }
            _ => {}
        }

        let (Some((file_hash, ext)), Some(staged)) =
            (parse_media_path(&asset.media), media.get(&asset.media))
        else {
            return Err(bad_export(format!(
                "asset '{}' references media '{}' that is not a valid staged media entry",
                asset.id, asset.media
            )));
        };
        if !ext_matches_kind(asset.kind, ext) {
            return Err(bad_export(format!(
                "asset '{}' kind {:?} does not match media extension '{}'",
                asset.id, asset.kind, ext
            )));
        }
        if staged.sha256 != file_hash {
            return Err(bad_export(format!(
                "asset '{}' media hash disagrees with its file name",
                asset.id
            )));
        }
        if let Some(declared) = &asset.sha256 {
            if !is_lower_hex_64(declared) {
                return Err(bad_export(format!(
                    "asset '{}' sha256 is not 64 lowercase hex characters",
                    asset.id
                )));
            }
            if declared != file_hash {
                return Err(StoreError::bundle(
                    "hash_mismatch",
                    format!(
                        "asset '{}' declares sha256 {declared} but its media entry is {file_hash}",
                        asset.id
                    ),
                ));
            }
        }
        if asset.bytes != staged.bytes {
            return Err(StoreError::bundle(
                "size_mismatch",
                format!(
                    "asset '{}' declares {} bytes but its media entry has {}",
                    asset.id, asset.bytes, staged.bytes
                ),
            ));
        }
        if let Some(thumbnail) = &asset.thumbnail
            && parse_thumbnail_path(thumbnail).is_none()
        {
            return Err(bad_export(format!(
                "asset '{}' thumbnail '{}' is not a thumbnails/<sha256>.jpg reference",
                asset.id, thumbnail
            )));
        }
        validate_asset_facts(asset)?;
    }
    Ok(())
}

fn validate_asset_facts(asset: &BundleAsset) -> Result<(), StoreError> {
    if matches!(asset.duration_ms, Some(value) if value < 0) {
        return Err(bad_export(format!(
            "asset '{}' has a negative duration_ms",
            asset.id
        )));
    }
    if asset.width == Some(0) || asset.height == Some(0) {
        return Err(bad_export(format!(
            "asset '{}' has a zero width or height",
            asset.id
        )));
    }
    if matches!(asset.fps, Some(fps) if !fps.is_finite() || fps < 0.0) {
        return Err(bad_export(format!(
            "asset '{}' has an invalid fps",
            asset.id
        )));
    }
    Ok(())
}

fn validate_edits(edits: &mut [BundleEdit], assets: &[BundleAsset]) -> Result<(), StoreError> {
    let kinds: HashMap<&str, AssetKind> = assets
        .iter()
        .map(|asset| (asset.id.as_str(), asset.kind))
        .collect();
    let mut seen: HashSet<String> = HashSet::with_capacity(edits.len());
    for edit in edits.iter_mut() {
        let Some(kind) = kinds.get(edit.asset_id.as_str()) else {
            return Err(bad_export(format!(
                "edit references asset '{}' that is not in the bundle",
                edit.asset_id
            )));
        };
        if !seen.insert(edit.asset_id.clone()) {
            return Err(bad_export(format!(
                "duplicate edit for asset '{}'",
                edit.asset_id
            )));
        }
        if edit.revision == 0 {
            return Err(bad_export(format!(
                "edit for asset '{}' has revision 0",
                edit.asset_id
            )));
        }
        if i64::try_from(edit.revision).is_err() {
            return Err(bad_export(format!(
                "edit for asset '{}' has an out-of-range revision",
                edit.asset_id
            )));
        }
        match kind {
            AssetKind::Recording => {
                let edl: Edl = serde_json::from_str(&edit.edl_json).map_err(|err| {
                    bad_export(format!(
                        "edit for asset '{}' is not a valid EDL: {err}",
                        edit.asset_id
                    ))
                })?;
                let normalized = edl.normalize().map_err(|err| {
                    bad_export(format!(
                        "edit for asset '{}' failed EDL validation: {err}",
                        edit.asset_id
                    ))
                })?;
                edit.edl_json = serde_json::to_string(&normalized).map_err(|err| {
                    bad_export(format!(
                        "edit for asset '{}' could not be re-encoded: {err}",
                        edit.asset_id
                    ))
                })?;
            }
            AssetKind::Screenshot => {
                serde_json::from_str::<serde_json::Value>(&edit.edl_json).map_err(|err| {
                    bad_export(format!(
                        "edit for screenshot asset '{}' is not valid JSON: {err}",
                        edit.asset_id
                    ))
                })?;
            }
        }
    }
    Ok(())
}

fn validate_presets(presets: &mut [BundlePreset]) -> Result<(), StoreError> {
    let mut ids: HashSet<String> = HashSet::with_capacity(presets.len());
    for preset in presets.iter_mut() {
        if !is_valid_uuid(&preset.id) {
            return Err(bad_export(format!(
                "preset id '{}' is not a valid UUID",
                preset.id
            )));
        }
        if !ids.insert(preset.id.clone()) {
            return Err(bad_export(format!("duplicate preset id '{}'", preset.id)));
        }
        if preset.kind != "record" && preset.kind != "export" {
            return Err(bad_export(format!(
                "preset '{}' has unknown kind '{}'",
                preset.id, preset.kind
            )));
        }
        let name = preset.name.trim();
        let name_len = name.chars().count();
        if !(1..=80).contains(&name_len) {
            return Err(bad_export(format!(
                "preset '{}' name must be 1..=80 characters",
                preset.id
            )));
        }
        preset.name = name.to_owned();
        serde_json::from_str::<serde_json::Value>(&preset.payload_json).map_err(|err| {
            bad_export(format!(
                "preset '{}' payload_json is not valid JSON: {err}",
                preset.id
            ))
        })?;
    }
    Ok(())
}
