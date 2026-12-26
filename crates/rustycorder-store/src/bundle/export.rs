//! Bundle export: hash media while streaming and write the ZIP atomically.
//!
//! Layout (`docs/data-formats.md` §5): `data/export.json`, `media/<sha256>.<ext>`
//! (stored, never deflated) and `manifest.json` written last. Bytes go to
//! `<out>.part` in the destination directory, are fsynced and renamed into place.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use rustycorder_core::new_id;
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::bundle::BundleSummary;
use crate::bundle::export_rows::{Snapshot, load_library_snapshot, load_project_snapshot};
use crate::bundle::manifest::{
    BUNDLE_FORMAT, BUNDLE_FORMAT_VERSION, BundleAsset, BundleEdit, BundleProject,
    EXPORT_DOC_VERSION, ExportDoc, MAX_APP_VERSION_CHARS, Manifest, ManifestCounts, ManifestFile,
    SCOPE_LIBRARY, SCOPE_PROJECT, format_unix_utc,
};
use crate::bundle::names::{ext_matches_kind, hex_encode};
use crate::db::Db;
use crate::error::StoreError;
use crate::models::{Asset, validate_rel_path};

/// One unique content-addressed media entry to write into the ZIP.
struct MediaToWrite {
    media_path: String,
    source_path: PathBuf,
    sha256: String,
    bytes: u64,
}

/// Removes the `.part` file unless the export completed and renamed it.
struct PartGuard {
    path: PathBuf,
    keep: bool,
}

impl Drop for PartGuard {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Exports one live project, its live assets and their edits as a `.rcproj` bundle.
pub(crate) fn export_project_bundle(
    db: &Db,
    library_root: &Path,
    project_id: &str,
    app_version: &str,
    out_path: &Path,
    now_unix_ms: i64,
) -> Result<BundleSummary, StoreError> {
    let app_version = validate_app_version(app_version)?;
    let tx = db.conn.unchecked_transaction()?;
    let snapshot = load_project_snapshot(&tx, project_id)?;
    drop(tx);
    write_bundle(
        &snapshot,
        SCOPE_PROJECT,
        library_root,
        &app_version,
        out_path,
        now_unix_ms,
    )
}

/// Exports the whole live library (projects, assets including quick captures,
/// edits and all presets) as a `.rcproj` bundle.
pub(crate) fn export_library_bundle(
    db: &Db,
    library_root: &Path,
    app_version: &str,
    out_path: &Path,
    now_unix_ms: i64,
) -> Result<BundleSummary, StoreError> {
    let app_version = validate_app_version(app_version)?;
    let tx = db.conn.unchecked_transaction()?;
    let snapshot = load_library_snapshot(&tx)?;
    drop(tx);
    write_bundle(
        &snapshot,
        SCOPE_LIBRARY,
        library_root,
        &app_version,
        out_path,
        now_unix_ms,
    )
}

fn validate_app_version(app_version: &str) -> Result<String, StoreError> {
    let trimmed = app_version.trim();
    if trimmed.is_empty() {
        return Err(StoreError::InvalidInput(
            "app_version must not be empty".to_owned(),
        ));
    }
    if trimmed.chars().count() > MAX_APP_VERSION_CHARS {
        return Err(StoreError::InvalidInput(format!(
            "app_version must be at most {MAX_APP_VERSION_CHARS} characters"
        )));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(StoreError::InvalidInput(
            "app_version must not contain control characters".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Media extension of an asset (lowercased), validated against its kind.
fn asset_extension(asset: &Asset) -> Result<String, StoreError> {
    let ext = asset
        .rel_path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    if ext.is_empty() || !ext_matches_kind(asset.kind, &ext) {
        return Err(StoreError::bundle(
            "unsupported_media",
            format!(
                "asset '{}' ({}) has unsupported media file '{}'",
                asset.name, asset.id, asset.rel_path
            ),
        ));
    }
    Ok(ext)
}

fn missing_media(asset: &Asset, path: &Path, err: &io::Error) -> StoreError {
    StoreError::bundle(
        "missing_media",
        format!(
            "asset '{}' ({}) media file '{}' is missing or unreadable: {err}",
            asset.name,
            asset.id,
            path.display()
        ),
    )
}

/// First pass over a media file: stream-hash it and measure its real size.
fn hash_file(asset: &Asset, source_path: &Path) -> Result<(String, u64), StoreError> {
    let mut file =
        File::open(source_path).map_err(|err| missing_media(asset, source_path, &err))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let read = file
            .read(&mut buf)
            .map_err(|err| missing_media(asset, source_path, &err))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        total = total
            .checked_add(read as u64)
            .ok_or_else(|| StoreError::bundle("too_large", "media file size overflows u64"))?;
    }
    Ok((hex_encode(&hasher.finalize()), total))
}

/// Second pass: streams the file into the ZIP entry while re-hashing to detect
/// a file that changed between the hashing pass and the write pass.
fn stream_file_into_zip(
    zip: &mut ZipWriter<File>,
    entry: &MediaToWrite,
) -> Result<(u64, String), StoreError> {
    let mut file = File::open(&entry.source_path).map_err(|err| {
        StoreError::bundle(
            "missing_media",
            format!(
                "media file '{}' disappeared during export: {err}",
                entry.source_path.display()
            ),
        )
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let read = file.read(&mut buf).map_err(|err| {
            StoreError::bundle(
                "missing_media",
                format!(
                    "media file '{}' could not be read during export: {err}",
                    entry.source_path.display()
                ),
            )
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        zip.write_all(&buf[..read])?;
        total = total
            .checked_add(read as u64)
            .ok_or_else(|| StoreError::bundle("too_large", "media file size overflows u64"))?;
    }
    Ok((total, hex_encode(&hasher.finalize())))
}

fn json_zip_options() -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(1))
        .unix_permissions(0o644)
}

fn media_zip_options(bytes: u64) -> SimpleFileOptions {
    // ZIP64 is mandatory once an entry can reach 4 GiB.
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .unix_permissions(0o644)
        .large_file(bytes >= u64::from(u32::MAX))
}

fn zip_write_err(err: zip::result::ZipError) -> StoreError {
    match err {
        zip::result::ZipError::Io(io_err) => StoreError::Io(io_err),
        other => StoreError::bundle("zip_write", other.to_string()),
    }
}

fn count_u32(len: usize, what: &str) -> Result<u32, StoreError> {
    u32::try_from(len)
        .map_err(|_| StoreError::InvalidInput(format!("too many {what} to export in one bundle")))
}

/// Result of [`collect_media`]: logical asset rows plus what the ZIP must contain.
struct CollectedMedia {
    assets: Vec<BundleAsset>,
    media_entries: Vec<MediaToWrite>,
    manifest_files: Vec<ManifestFile>,
    media_bytes: u64,
}

/// Resolves every asset to its content-addressed media path (streaming hash),
/// deduplicating identical `(sha256, ext)` entries.
fn collect_media(snapshot: &Snapshot, library_root: &Path) -> Result<CollectedMedia, StoreError> {
    let mut bundle_assets = Vec::with_capacity(snapshot.assets.len());
    let mut seen_media: HashSet<(String, String)> = HashSet::new();
    let mut media_entries: Vec<MediaToWrite> = Vec::new();
    let mut manifest_files: Vec<ManifestFile> = Vec::new();
    let mut media_bytes: u64 = 0;
    for asset in &snapshot.assets {
        if validate_rel_path(&asset.rel_path).is_err() {
            return Err(StoreError::Corrupt {
                table: "assets",
                id: asset.id.clone(),
                detail: format!("invalid library-relative path '{}'", asset.rel_path),
            });
        }
        let ext = asset_extension(asset)?;
        let source_path = library_root.join(&asset.rel_path);
        let (sha256, bytes) = hash_file(asset, &source_path)?;
        if let Some(stored) = &asset.sha256
            && stored != &sha256
        {
            return Err(StoreError::bundle(
                "hash_mismatch",
                format!(
                    "asset '{}' ({}) sha256 differs from the stored hash ({stored} != {sha256})",
                    asset.name, asset.id
                ),
            ));
        }
        let media_path = format!("media/{sha256}.{ext}");
        if seen_media.insert((sha256.clone(), ext)) {
            manifest_files.push(ManifestFile {
                path: media_path.clone(),
                sha256: sha256.clone(),
                bytes,
                kind: "media".to_owned(),
            });
            media_bytes = media_bytes.checked_add(bytes).ok_or_else(|| {
                StoreError::bundle("too_large", "bundle media size overflows u64")
            })?;
            media_entries.push(MediaToWrite {
                media_path: media_path.clone(),
                source_path,
                sha256: sha256.clone(),
                bytes,
            });
        }
        bundle_assets.push(BundleAsset {
            id: asset.id.clone(),
            project_id: asset.project_id.clone(),
            kind: asset.kind,
            name: asset.name.clone(),
            media: media_path,
            thumbnail: None,
            bytes,
            sha256: Some(sha256),
            duration_ms: asset.duration_ms,
            width: asset.width,
            height: asset.height,
            fps: asset.fps,
            vcodec: asset.vcodec.clone(),
            acodec: asset.acodec.clone(),
            created_at_ms: asset.created_at_ms,
            updated_at_ms: asset.updated_at_ms,
        });
    }
    Ok(CollectedMedia {
        assets: bundle_assets,
        media_entries,
        manifest_files,
        media_bytes,
    })
}

fn write_bundle(
    snapshot: &Snapshot,
    scope: &'static str,
    library_root: &Path,
    app_version: &str,
    out_path: &Path,
    now_unix_ms: i64,
) -> Result<BundleSummary, StoreError> {
    let file_name = out_path.file_name().ok_or_else(|| {
        StoreError::InvalidInput(format!(
            "bundle destination has no file name: {}",
            out_path.display()
        ))
    })?;
    if let Some(parent) = out_path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let mut part_name = OsString::from(file_name);
    part_name.push(".part");
    let part_path = out_path.with_file_name(part_name);
    let mut guard = PartGuard {
        path: part_path.clone(),
        keep: false,
    };
    let part_file = File::create(&part_path)?;
    let mut zip = ZipWriter::new(part_file);

    let CollectedMedia {
        assets: bundle_assets,
        media_entries,
        manifest_files,
        media_bytes,
    } = collect_media(snapshot, library_root)?;
    let projects: Vec<BundleProject> = snapshot
        .projects
        .iter()
        .map(|project| BundleProject {
            id: project.id.clone(),
            name: project.name.clone(),
            description: project.description.clone(),
            created_at_ms: project.created_at_ms,
            updated_at_ms: project.updated_at_ms,
            deleted_at_ms: project.deleted_at_ms,
        })
        .collect();
    let edits: Vec<BundleEdit> = snapshot
        .edits
        .iter()
        .map(|edit| BundleEdit {
            asset_id: edit.asset_id.clone(),
            revision: edit.revision,
            edl_json: edit.edl_json.clone(),
            updated_at_ms: edit.updated_at_ms,
        })
        .collect();
    let doc = ExportDoc {
        v: EXPORT_DOC_VERSION,
        projects,
        assets: bundle_assets,
        edits,
        presets: snapshot.presets.clone(),
    };
    let export_bytes = serde_json::to_vec(&doc)?;
    let bundle_id = new_id();
    let manifest = Manifest {
        format: BUNDLE_FORMAT.to_owned(),
        format_version: BUNDLE_FORMAT_VERSION,
        bundle_id: bundle_id.clone(),
        scope: scope.to_owned(),
        app_version: app_version.to_owned(),
        exported_at: format_unix_utc(now_unix_ms),
        counts: ManifestCounts {
            projects: count_u32(doc.projects.len(), "projects")?,
            assets: count_u32(doc.assets.len(), "assets")?,
            edits: count_u32(doc.edits.len(), "edits")?,
            presets: count_u32(doc.presets.len(), "presets")?,
        },
        files: manifest_files,
    };
    let manifest_bytes = serde_json::to_vec(&manifest)?;

    zip.start_file("data/export.json", json_zip_options())
        .map_err(zip_write_err)?;
    zip.write_all(&export_bytes)?;
    for entry in &media_entries {
        zip.start_file(entry.media_path.as_str(), media_zip_options(entry.bytes))
            .map_err(zip_write_err)?;
        let (written, digest) = stream_file_into_zip(&mut zip, entry)?;
        if written != entry.bytes || digest != entry.sha256 {
            return Err(StoreError::bundle(
                "hash_mismatch",
                format!(
                    "media file '{}' changed while it was being exported",
                    entry.source_path.display()
                ),
            ));
        }
    }
    zip.start_file("manifest.json", json_zip_options())
        .map_err(zip_write_err)?;
    zip.write_all(&manifest_bytes)?;

    let part_file = zip.finish().map_err(zip_write_err)?;
    part_file.sync_all()?;
    drop(part_file);
    fs::rename(&part_path, out_path)?;
    guard.keep = true;

    Ok(BundleSummary {
        bundle_id,
        scope: manifest.scope.clone(),
        project_count: manifest.counts.projects,
        asset_count: manifest.counts.assets,
        edit_count: manifest.counts.edits,
        file_count: count_u32(manifest.files.len(), "files")?,
        media_bytes,
        path: out_path.to_path_buf(),
    })
}
