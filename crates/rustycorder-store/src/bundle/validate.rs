//! Bundle validation and staging extraction (no database access).
//!
//! Media is streamed into a staging directory created inside the library root
//! (same volume, so apply can copy without crossing drives) and the temporary
//! directory is removed on drop. Entry/manifest scanning lives in `scan.rs`,
//! logical row validation in `export_doc.rs`.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tempfile::TempDir;
use zip::ZipArchive;

use crate::bundle::export_doc::validate_and_normalize_export;
use crate::bundle::manifest::{ExportDoc, Manifest};
use crate::bundle::names::{hex_encode, parse_media_path};
use crate::bundle::scan::{EXPORT_NAME, MAX_EXPORT_BYTES, bad_zip, read_entry_bytes, scan_archive};
use crate::error::StoreError;

/// One media entry extracted into the staging directory and verified.
pub(crate) struct StagedEntry {
    pub sha256: String,
    pub bytes: u64,
    pub ext: String,
    pub path: PathBuf,
}

/// A fully validated bundle with its verified media extracted to `_staging`.
pub(crate) struct PreparedBundle {
    pub manifest: Manifest,
    pub doc: ExportDoc,
    /// Kept alive so the staging directory is removed when validation/import ends.
    pub _staging: TempDir,
    /// Staged media keyed by bundle path (`media/<sha256>.<ext>`).
    pub media: HashMap<String, StagedEntry>,
    pub warnings: Vec<String>,
}

/// Validates `bundle_path` as a bundle, extracts its media into a staging
/// directory under `library_root` and parses `data/export.json`. No database access.
pub(crate) fn prepare_bundle(
    library_root: &Path,
    bundle_path: &Path,
) -> Result<PreparedBundle, StoreError> {
    let file = File::open(bundle_path).map_err(|err| {
        bad_zip(format!(
            "cannot open bundle '{}': {err}",
            bundle_path.display()
        ))
    })?;
    let mut archive = ZipArchive::new(file).map_err(|err| {
        bad_zip(format!(
            "'{}' is not a readable ZIP archive: {err}",
            bundle_path.display()
        ))
    })?;
    let scan = scan_archive(&mut archive)?;
    fs::create_dir_all(library_root)?;
    let staging = tempfile::tempdir_in(library_root)?;
    let media = extract_media(
        &mut archive,
        &scan.manifest,
        &scan.media_index,
        staging.path(),
    )?;
    let export_bytes = read_entry_bytes(
        &mut archive,
        scan.export_index,
        EXPORT_NAME,
        MAX_EXPORT_BYTES,
    )?;
    drop(archive);

    let mut doc: ExportDoc = serde_json::from_slice(&export_bytes).map_err(|err| {
        StoreError::bundle("bad_export", format!("data/export.json is invalid: {err}"))
    })?;
    let warnings = validate_and_normalize_export(&scan.manifest, &mut doc, &media)?;
    Ok(PreparedBundle {
        manifest: scan.manifest,
        doc,
        _staging: staging,
        media,
        warnings,
    })
}

/// Streams every manifest-listed media entry into `staging`, hashing while
/// writing and verifying size + sha256 against the manifest *and* file name.
fn extract_media(
    archive: &mut ZipArchive<File>,
    manifest: &Manifest,
    media_index: &HashMap<String, usize>,
    staging: &Path,
) -> Result<HashMap<String, StagedEntry>, StoreError> {
    let mut staged = HashMap::with_capacity(manifest.files.len());
    for file in &manifest.files {
        let index = *media_index.get(&file.path).ok_or_else(|| {
            StoreError::bundle("missing_entry", format!("entry '{}' is missing", file.path))
        })?;
        let Some((file_hash, ext)) = parse_media_path(&file.path) else {
            return Err(StoreError::bundle(
                "bad_manifest",
                format!("'{}' is not a media entry", file.path),
            ));
        };
        // The staged file name comes from our own validated hash/ext pattern,
        // never from an arbitrary ZIP-provided name.
        let staged_path = staging.join(format!("{file_hash}.{ext}"));
        let mut entry = archive
            .by_index(index)
            .map_err(|err| bad_zip(format!("cannot open entry '{}': {err}", file.path)))?;
        if entry.encrypted() {
            return Err(StoreError::bundle(
                "encrypted_entry",
                format!("encrypted entry '{}' is not allowed", file.path),
            ));
        }
        let mut dest = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged_path)?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        let mut written: u64 = 0;
        loop {
            let read = entry
                .read(&mut buf)
                .map_err(|err| bad_zip(format!("cannot read entry '{}': {err}", file.path)))?;
            if read == 0 {
                break;
            }
            written = written.checked_add(read as u64).ok_or_else(|| {
                StoreError::bundle("too_large", format!("entry '{}' size overflows", file.path))
            })?;
            if written > file.bytes {
                return Err(StoreError::bundle(
                    "size_mismatch",
                    format!(
                        "entry '{}' streamed more than the declared {} bytes",
                        file.path, file.bytes
                    ),
                ));
            }
            hasher.update(&buf[..read]);
            dest.write_all(&buf[..read])?;
        }
        if written != file.bytes {
            return Err(StoreError::bundle(
                "size_mismatch",
                format!(
                    "entry '{}' streamed {written} bytes, expected {}",
                    file.path, file.bytes
                ),
            ));
        }
        let digest = hex_encode(&hasher.finalize());
        if digest != file.sha256 || digest != file_hash {
            return Err(StoreError::bundle(
                "hash_mismatch",
                format!(
                    "entry '{}' hashed to {digest}, expected {}",
                    file.path, file.sha256
                ),
            ));
        }
        dest.sync_all()?;
        drop(dest);
        staged.insert(
            file.path.clone(),
            StagedEntry {
                sha256: digest,
                bytes: written,
                ext: ext.to_owned(),
                path: staged_path,
            },
        );
    }
    Ok(staged)
}
