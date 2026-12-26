//! Untrusted ZIP scanning: entry-count/name/size/ratio guards, manifest first.
//!
//! Nothing here touches the database or extracts media; see `validate.rs` for
//! staging extraction and `export_doc.rs` for logical row validation.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;

use uuid::Uuid;
use zip::ZipArchive;

use crate::bundle::manifest::{
    BUNDLE_FORMAT, BUNDLE_FORMAT_VERSION, MAX_APP_VERSION_CHARS, Manifest, is_valid_scope,
    is_valid_utc_stamp,
};
use crate::bundle::names::{EntryKind, check_entry_name, classify_entry_name, is_lower_hex_64};
use crate::error::StoreError;

/// Path of the logical rows document inside the ZIP.
pub(crate) const EXPORT_NAME: &str = "data/export.json";
/// Hard cap on the number of ZIP entries (counted before any filtering).
const MAX_ENTRIES: usize = 20_000;
/// `manifest.json` uncompressed size cap (4 MiB).
const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;
/// `data/export.json` uncompressed size cap (64 MiB).
pub(crate) const MAX_EXPORT_BYTES: u64 = 64 * 1024 * 1024;
/// Per-entry uncompressed size cap (16 GiB); streaming is bounded by it.
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024 * 1024;
/// Total uncompressed bytes of all manifest-listed media (128 GiB).
const MAX_TOTAL_MEDIA_BYTES: u64 = 128 * 1024 * 1024 * 1024;
/// Entries above 1 MiB declared uncompressed size are subject to the ratio guard.
const RATIO_GUARD_THRESHOLD: u64 = 1024 * 1024;
/// Maximum compression ratio (200:1) for entries above [`RATIO_GUARD_THRESHOLD`].
const RATIO_LIMIT: u128 = 200;

/// Validated view of the archive index and manifest (before extraction).
pub(crate) struct ZipScan {
    pub manifest: Manifest,
    pub export_index: usize,
    /// Bundle media path (`media/<sha256>.<ext>`) → ZIP entry index.
    pub media_index: HashMap<String, usize>,
}

struct ScannedEntry {
    index: usize,
    name: String,
    kind: EntryKind,
    size: u64,
}

/// Maps ZIP/read failures to the stable `bad_zip` bundle code.
pub(crate) fn bad_zip(detail: impl Into<String>) -> StoreError {
    StoreError::bundle("bad_zip", detail)
}

/// First pass: entry-count cap, name/path rules, no dirs/symlinks/encryption,
/// case-insensitive uniqueness, allowlist and size/ratio guards.
fn scan_entries(archive: &ZipArchive<File>) -> Result<Vec<ScannedEntry>, StoreError> {
    let total = archive.len();
    if total > MAX_ENTRIES {
        return Err(StoreError::bundle(
            "too_many_entries",
            format!("archive has {total} entries (limit {MAX_ENTRIES})"),
        ));
    }
    let mut entries = Vec::with_capacity(total);
    let mut seen_lower: HashSet<String> = HashSet::with_capacity(total);
    for index in 0..total {
        let entry = archive.by_index_data(index).map_err(|err| {
            bad_zip(format!(
                "cannot read central directory entry {index}: {err}"
            ))
        })?;
        let raw = entry.name_raw();
        let lossy = String::from_utf8_lossy(raw);
        // Directory entries are rejected outright: we never write them and a
        // directory in a bundle only exists to smuggle paths past naive readers.
        if raw.ends_with(b"/") || entry.is_dir() {
            return Err(StoreError::bundle(
                "unexpected_entry",
                format!("directory entry '{lossy}' is not allowed"),
            ));
        }
        if entry.is_symlink() {
            return Err(StoreError::bundle(
                "symlink_entry",
                format!("symlink entry '{lossy}' is not allowed"),
            ));
        }
        if let Some(mode) = entry.unix_mode() {
            let file_type = mode & 0o170000;
            if file_type == 0o120000 {
                return Err(StoreError::bundle(
                    "symlink_entry",
                    format!("symlink entry '{lossy}' is not allowed"),
                ));
            }
            if file_type == 0o040000 {
                return Err(StoreError::bundle(
                    "unexpected_entry",
                    format!("directory entry '{lossy}' is not allowed"),
                ));
            }
            if file_type != 0 && file_type != 0o100000 {
                return Err(StoreError::bundle(
                    "unexpected_entry",
                    format!("special file entry '{lossy}' is not allowed"),
                ));
            }
        }
        let name = check_entry_name(raw)?.to_owned();
        if entry.encrypted() {
            return Err(StoreError::bundle(
                "encrypted_entry",
                format!("encrypted entry '{name}' is not allowed"),
            ));
        }
        if !seen_lower.insert(name.to_lowercase()) {
            return Err(StoreError::bundle(
                "duplicate_entry",
                format!("duplicate entry name '{name}' (case-insensitive)"),
            ));
        }
        let Some(kind) = classify_entry_name(&name) else {
            return Err(StoreError::bundle(
                "unexpected_entry",
                format!("entry '{name}' is not part of the bundle format"),
            ));
        };
        let size = entry.size();
        let limit = match kind {
            EntryKind::Manifest => MAX_MANIFEST_BYTES,
            EntryKind::Export => MAX_EXPORT_BYTES,
            EntryKind::Media { .. } | EntryKind::Thumbnail => MAX_FILE_BYTES,
        };
        if size > limit {
            return Err(StoreError::bundle(
                "too_large",
                format!("entry '{name}' declares {size} bytes (limit {limit})"),
            ));
        }
        let compressed = entry.compressed_size();
        if size > RATIO_GUARD_THRESHOLD && u128::from(compressed) * RATIO_LIMIT < u128::from(size) {
            return Err(StoreError::bundle(
                "zip_bomb",
                format!(
                    "entry '{name}' expands {size} bytes from {compressed} compressed \
                     (ratio above {RATIO_LIMIT}:1)"
                ),
            ));
        }
        entries.push(ScannedEntry {
            index,
            name,
            kind,
            size,
        });
    }
    Ok(entries)
}

/// Scans entries, reads `manifest.json` first and cross-checks `manifest.files`
/// against the archive index.
pub(crate) fn scan_archive(archive: &mut ZipArchive<File>) -> Result<ZipScan, StoreError> {
    let entries = scan_entries(archive)?;
    let manifest_entry = entries
        .iter()
        .find(|entry| entry.kind == EntryKind::Manifest)
        .ok_or_else(|| {
            StoreError::bundle("bad_manifest", "manifest.json is missing from the bundle")
        })?;
    let manifest_bytes = read_entry_bytes(
        archive,
        manifest_entry.index,
        &manifest_entry.name,
        MAX_MANIFEST_BYTES,
    )?;
    let manifest: Manifest = serde_json::from_slice(&manifest_bytes).map_err(|err| {
        StoreError::bundle("bad_manifest", format!("manifest.json is invalid: {err}"))
    })?;
    validate_manifest_header(&manifest)?;

    // Manifest file list: only `media/<sha256>.<ext>` kind "media" in v1.
    let mut listed: HashSet<&str> = HashSet::with_capacity(manifest.files.len());
    let mut total_bytes: u128 = 0;
    for file in &manifest.files {
        check_entry_name(file.path.as_bytes())?;
        let Some(EntryKind::Media { hash, .. }) = classify_entry_name(&file.path) else {
            return Err(StoreError::bundle(
                "bad_manifest",
                format!("manifest file '{}' is not a media entry", file.path),
            ));
        };
        if file.kind != "media" {
            return Err(StoreError::bundle(
                "bad_manifest",
                format!(
                    "manifest file '{}' has unsupported kind '{}' (only 'media' in v1)",
                    file.path, file.kind
                ),
            ));
        }
        if file.sha256 != hash || !is_lower_hex_64(&file.sha256) {
            return Err(StoreError::bundle(
                "bad_manifest",
                format!(
                    "manifest file '{}' sha256 '{}' does not match its path",
                    file.path, file.sha256
                ),
            ));
        }
        if file.bytes > MAX_FILE_BYTES {
            return Err(StoreError::bundle(
                "too_large",
                format!(
                    "manifest file '{}' declares {} bytes (limit {MAX_FILE_BYTES})",
                    file.path, file.bytes
                ),
            ));
        }
        if !listed.insert(file.path.as_str()) {
            return Err(StoreError::bundle(
                "bad_manifest",
                format!("manifest lists '{}' more than once", file.path),
            ));
        }
        total_bytes += u128::from(file.bytes);
        if total_bytes > u128::from(MAX_TOTAL_MEDIA_BYTES) {
            return Err(StoreError::bundle(
                "too_large",
                format!("manifest media totals more than {MAX_TOTAL_MEDIA_BYTES} bytes"),
            ));
        }
    }

    // Every listed file must exist in the ZIP with the declared size; every
    // media entry in the ZIP must be listed. Thumbnails (`thumbnails/<sha>.jpg`)
    // may exist in foreign bundles: they are validated by name, never extracted
    // and never required to be listed (manifest.files only holds media in v1).
    let mut media_index: HashMap<String, usize> = HashMap::with_capacity(manifest.files.len());
    for file in &manifest.files {
        let Some(entry) = entries.iter().find(|entry| entry.name == file.path) else {
            return Err(StoreError::bundle(
                "missing_entry",
                format!(
                    "manifest lists '{}' but the archive does not contain it",
                    file.path
                ),
            ));
        };
        if entry.size != file.bytes {
            return Err(StoreError::bundle(
                "size_mismatch",
                format!(
                    "entry '{}' is {} bytes in the archive but {} in the manifest",
                    file.path, entry.size, file.bytes
                ),
            ));
        }
        media_index.insert(file.path.clone(), entry.index);
    }
    for entry in &entries {
        if matches!(entry.kind, EntryKind::Media { .. }) && !listed.contains(entry.name.as_str()) {
            return Err(StoreError::bundle(
                "unlisted_entry",
                format!(
                    "media entry '{}' is not listed in manifest.files",
                    entry.name
                ),
            ));
        }
    }
    let export_entry = entries
        .iter()
        .find(|entry| entry.kind == EntryKind::Export)
        .ok_or_else(|| {
            StoreError::bundle(
                "missing_entry",
                "data/export.json is missing from the bundle",
            )
        })?;
    Ok(ZipScan {
        manifest,
        export_index: export_entry.index,
        media_index,
    })
}

fn validate_manifest_header(manifest: &Manifest) -> Result<(), StoreError> {
    if manifest.format != BUNDLE_FORMAT {
        return Err(StoreError::bundle(
            "bad_manifest",
            format!("unsupported bundle format '{}'", manifest.format),
        ));
    }
    if manifest.format_version > BUNDLE_FORMAT_VERSION {
        return Err(StoreError::bundle(
            "unsupported_version",
            format!(
                "bundle format_version {} is newer than supported {BUNDLE_FORMAT_VERSION}",
                manifest.format_version
            ),
        ));
    }
    if manifest.format_version != BUNDLE_FORMAT_VERSION {
        return Err(StoreError::bundle(
            "bad_manifest",
            format!("invalid bundle format_version {}", manifest.format_version),
        ));
    }
    if !is_valid_scope(&manifest.scope) {
        return Err(StoreError::bundle(
            "bad_manifest",
            format!("unknown bundle scope '{}'", manifest.scope),
        ));
    }
    if Uuid::parse_str(&manifest.bundle_id).is_err() {
        return Err(StoreError::bundle(
            "bad_manifest",
            format!("bundle_id '{}' is not a valid UUID", manifest.bundle_id),
        ));
    }
    let app_version = manifest.app_version.trim();
    if app_version.is_empty()
        || app_version.chars().count() > MAX_APP_VERSION_CHARS
        || app_version.chars().any(char::is_control)
    {
        return Err(StoreError::bundle(
            "bad_manifest",
            "manifest app_version is empty or invalid",
        ));
    }
    if !is_valid_utc_stamp(&manifest.exported_at) {
        return Err(StoreError::bundle(
            "bad_manifest",
            format!(
                "manifest exported_at '{}' is not YYYY-MM-DDTHH:MM:SSZ",
                manifest.exported_at
            ),
        ));
    }
    Ok(())
}

/// Reads a ZIP entry fully with a hard cap on the number of bytes read.
pub(crate) fn read_entry_bytes(
    archive: &mut ZipArchive<File>,
    index: usize,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, StoreError> {
    let entry = archive
        .by_index(index)
        .map_err(|err| bad_zip(format!("cannot open entry '{name}': {err}")))?;
    let declared = entry.size();
    if declared > limit {
        return Err(StoreError::bundle(
            "too_large",
            format!("entry '{name}' is {declared} bytes (limit {limit})"),
        ));
    }
    let mut buf = Vec::new();
    entry
        .take(limit.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|err| bad_zip(format!("cannot read entry '{name}': {err}")))?;
    let read = buf.len() as u64;
    if read > limit {
        return Err(StoreError::bundle(
            "too_large",
            format!("entry '{name}' exceeds {limit} bytes"),
        ));
    }
    if read != declared {
        return Err(bad_zip(format!(
            "entry '{name}' yielded {read} bytes but declared {declared}"
        )));
    }
    Ok(buf)
}
