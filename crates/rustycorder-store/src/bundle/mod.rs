//! `.rcproj` bundles: project and library export/import with validation.
//!
//! The on-disk format is documented in `docs/data-formats.md` §5. In short, a
//! bundle is a plain ZIP containing `data/export.json` (logical rows, no local
//! paths), content-addressed `media/<sha256>.<ext>` entries and a
//! `manifest.json` written last and validated first.
//!
//! Import is split in two phases so the UI can preview before writing:
//! [`probe_bundle`] validates, extracts into a temporary staging directory and
//! classifies each row against the database without writing anything;
//! [`import_bundle`] repeats validation outside the database, then re-plans and
//! applies everything inside one `BEGIN IMMEDIATE` transaction.

mod apply;
mod export;
mod export_doc;
mod export_rows;
mod manifest;
mod names;
mod plan;
mod scan;
mod validate;

pub use manifest::{BUNDLE_FORMAT, BUNDLE_FORMAT_VERSION};

use std::path::{Path, PathBuf};

use rusqlite::TransactionBehavior;
use rustycorder_core::AssetKind;
use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::error::StoreError;

/// Summary of a finished bundle export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleSummary {
    /// UUIDv7 identifier of the exported bundle (`manifest.bundle_id`).
    pub bundle_id: String,
    /// `"project"` or `"library"`.
    pub scope: String,
    /// Live projects exported.
    pub project_count: u32,
    /// Live assets exported.
    pub asset_count: u32,
    /// Edit rows exported (only for exported assets).
    pub edit_count: u32,
    /// Unique media files written into the ZIP.
    pub file_count: u32,
    /// Total bytes of the unique media files (`media_bytes` of the bundle, not inflated).
    pub media_bytes: u64,
    /// Final destination path of the bundle (after the atomic rename).
    pub path: PathBuf,
}

/// What an import will do with a project or asset from a bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportDisposition {
    /// No id or content conflict: inserted with its original id.
    New,
    /// An asset whose sha256 already exists as a live local asset (or earlier
    /// in the same bundle): no row is added and no bytes are copied.
    AlreadyPresent,
    /// The bundle id is already taken by a local row with different content:
    /// inserted under a fresh UUIDv7 with `" (imported)"` appended to its name.
    ConflictRenamed,
}

/// Planned import of one bundle project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedProject {
    /// Project id as stored in the bundle.
    pub source_id: String,
    /// Name the imported project will get (may include `" (imported)"`).
    pub name: String,
    /// `New` or `ConflictRenamed`.
    pub disposition: ImportDisposition,
}

/// Planned import of one bundle asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedAsset {
    /// Asset id as stored in the bundle.
    pub source_id: String,
    /// Name the imported asset will get (may include `" (imported)"`).
    pub name: String,
    /// Recording or screenshot.
    pub kind: AssetKind,
    /// Bundle-relative media path (`media/<sha256>.<ext>`).
    pub media: String,
    /// Verified media size in bytes.
    pub bytes: u64,
    /// Verified sha256 of the media (always `Some` after validation).
    pub sha256: Option<String>,
    /// Classification against the local database.
    pub disposition: ImportDisposition,
}

/// Preview of what [`import_bundle`] would do, returned by [`probe_bundle`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPlan {
    /// Bundle id from the manifest.
    pub bundle_id: String,
    /// `"project"` or `"library"`.
    pub scope: String,
    /// App version string recorded by the exporter.
    pub app_version: String,
    /// Export timestamp (`YYYY-MM-DDTHH:MM:SSZ`).
    pub exported_at: String,
    /// Projects that would be inserted, in bundle order (by id).
    pub projects: Vec<PlannedProject>,
    /// Assets that would be added or deduped, in bundle order (by id).
    pub assets: Vec<PlannedAsset>,
    /// Edits that would be imported (edits of deduped assets are skipped).
    pub edits: u32,
    /// Presets that would be imported (colliding `(kind, name)` are skipped).
    pub presets: u32,
    /// Non-fatal warnings (for example manifest counts that disagree with the rows).
    pub warnings: Vec<String>,
}

/// Outcome of [`import_bundle`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    /// Bundle id from the manifest.
    pub bundle_id: String,
    /// `"project"` or `"library"`.
    pub scope: String,
    /// Projects inserted (new or renamed).
    pub projects_added: u32,
    /// Asset rows inserted (new or renamed).
    pub assets_added: u32,
    /// Assets skipped because their sha256 was already present live.
    pub assets_deduped: u32,
    /// Assets inserted under a fresh id because their bundle id was taken.
    pub assets_renamed: u32,
    /// Edit rows inserted.
    pub edits_imported: u32,
    /// Preset rows inserted.
    pub presets_imported: u32,
    /// Presets skipped because `(kind, name)` already existed locally or earlier in the bundle.
    pub presets_skipped: u32,
}

/// Exports one live project with its live assets and edits as a `.rcproj` bundle.
///
/// `library_root` is where the project's media files live (resolved from each
/// asset's library-relative `rel_path`). Media is re-hashed on export and must
/// match any stored `sha256`; a missing media file fails with a `Bundle` error
/// coded `missing_media`. The ZIP is written to `<out_path>.part`, fsynced and
/// renamed over `out_path`; failures leave no partial output behind.
///
/// Errors: [`StoreError::NotFound`] if the project does not exist,
/// [`StoreError::InvalidInput`] if it is soft-deleted or `app_version` is blank.
pub fn export_project_bundle(
    db: &Db,
    library_root: &Path,
    project_id: &str,
    app_version: &str,
    out_path: &Path,
    now_unix_ms: i64,
) -> Result<BundleSummary, StoreError> {
    export::export_project_bundle(
        db,
        library_root,
        project_id,
        app_version,
        out_path,
        now_unix_ms,
    )
}

/// Exports the whole live library as a `.rcproj` bundle.
///
/// Includes every non-deleted project, every non-deleted asset (including
/// quick captures), their edits and all presets. Soft-deleted rows are
/// excluded. Atomicity and error codes match [`export_project_bundle`].
pub fn export_library_bundle(
    db: &Db,
    library_root: &Path,
    app_version: &str,
    out_path: &Path,
    now_unix_ms: i64,
) -> Result<BundleSummary, StoreError> {
    export::export_library_bundle(db, library_root, app_version, out_path, now_unix_ms)
}

/// Validates a bundle, extracts its media into a temporary staging directory
/// and classifies every row against `db` **without writing** to the database or
/// the library (the staging directory is removed before returning).
///
/// Every rejection is [`StoreError::Bundle`] with a stable `code` such as
/// `zip_slip`, `bad_manifest`, `bad_export`, `hash_mismatch`, `too_large`,
/// `zip_bomb`, `unsupported_version`, `unexpected_entry`, `unlisted_entry` or
/// `missing_entry`.
pub fn probe_bundle(
    db: &Db,
    library_root: &Path,
    bundle_path: &Path,
) -> Result<ImportPlan, StoreError> {
    let prepared = validate::prepare_bundle(library_root, bundle_path)?;
    let plan = plan::build_plan(&db.conn, &prepared)?;
    Ok(plan.to_import_plan(&prepared))
}

/// Imports a bundle: validates and stages media outside the database, then
/// re-plans and applies all rows inside one `BEGIN IMMEDIATE` transaction.
///
/// Projects are inserted first (remapping ids), then assets (copying media
/// into `recordings/<asset-id>/<stem>.<ext>` or `screenshots/<stem>.<ext>`
/// with sanitized stems and `-2`, `-3`… collision suffixes), edits with
/// remapped asset ids and finally non-colliding presets. Any failure rolls the
/// transaction back and best-effort removes files copied during the apply;
/// existing library files are never overwritten. Imported rows keep their
/// `created_at_ms` and get `updated_at_ms = now`.
pub fn import_bundle(
    db: &mut Db,
    library_root: &Path,
    bundle_path: &Path,
) -> Result<ImportReport, StoreError> {
    let prepared = validate::prepare_bundle(library_root, bundle_path)?;
    let now_ms = rustycorder_core::now_ms();
    let tx = db
        .conn
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Re-plan inside the lock: the preview may be stale if the library changed.
    let plan = plan::build_plan(&tx, &prepared)?;
    let mut created = apply::CreatedPaths::default();
    let result = apply::apply_in_tx(&tx, &prepared, &plan, library_root, now_ms, &mut created);
    match result {
        Ok(report) => match tx.commit() {
            Ok(()) => Ok(report),
            Err(err) => {
                created.cleanup();
                Err(err.into())
            }
        },
        Err(err) => {
            drop(tx);
            created.cleanup();
            Err(err)
        }
    }
}
