//! Editor use cases: open/save EDLs, export a recording to a new library
//! asset, query export history and drive `.rcproj` bundles through
//! [`AppService`].
//!
//! Every method here is blocking (SQLite, FFmpeg, file I/O): the UI must call
//! them from a worker thread / job queue, never from the frame loop. The
//! headless CLI calls them directly. Exports render to a private
//! `work/export.part.mp4`, probe it, then atomically rename it into
//! `recordings/<new-id>/<stem>.mp4` before inserting the asset + `exports` rows
//! and emitting [`AppEvent::LibraryChanged`].
//!
//! Alpha behaviors:
//! - A visible camera overlay whose file is missing (or escapes the library
//!   root) is ignored for that export: the effective EDL renders with camera
//!   overlays hidden instead of failing. The stored edit is not modified.
//! - If the second database insert (the `exports` history row) fails after the
//!   result asset row was inserted, the asset row and its MP4 stay in the
//!   library and the error is returned (a subsequent manual delete can clean
//!   it up; no partial temp file remains).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rustycorder_capture::ScreenImage;
use rustycorder_core::{
    AssetKind, CameraSource, Edl, EdlError, EdlSource, EncoderPreference, OverlayKind, Quality,
    new_id, now_ms,
};
use rustycorder_media::{
    ExportSpec, FfmpegTools, preview_frame_args, resolve_encoder, run_capture, run_export,
    run_probe,
};
use rustycorder_store::{
    Asset, BundleSummary, Db, ExportRow, ImportPlan, ImportReport, MAX_ASSET_NAME_CHARS, StoredEdit,
};

use crate::error::AppError;
use crate::events::AppEvent;
use crate::library::{
    CAMERA_TRACK_NAME, RECORDINGS_DIR, WORK_DIR, is_safe_rel_path, is_within, recording_final_rel,
    recording_work_dir_rel, resolve_in_library, sha256_file, sha256_hex,
};
use crate::service::{AppService, lock};
use crate::supervisor::probe_facts;

/// App version recorded in bundle manifests.
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Time budget for one full export render.
const EXPORT_TIMEOUT: Duration = Duration::from_secs(600);
/// Time budget for probing the exported file.
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
/// Time budget for decoding one preview frame.
const PREVIEW_TIMEOUT: Duration = Duration::from_secs(15);
/// Temporary output written inside the new asset's `work/` folder.
const EXPORT_TEMP_NAME: &str = "export.part.mp4";
/// Suffix appended to the source asset name when no explicit output name is given.
const EDITED_SUFFIX: &str = " (edited)";

/// Editor view of one recording: its current (normalized) EDL, revision and
/// the source facts needed to render inspector controls.
#[derive(Debug, Clone, PartialEq)]
pub struct EditorDocument {
    /// Source recording asset id.
    pub asset_id: String,
    /// Source recording display name.
    pub asset_name: String,
    /// Stored edit revision (`None` until the first save).
    pub revision: Option<u64>,
    /// Normalized edit list (default edit when nothing was saved yet).
    pub edl: Edl,
    /// True when `recordings/<asset-id>/work/cam.mkv` exists.
    pub has_camera: bool,
    /// Actual audio tracks in the source file (0 or 1 for library recordings).
    pub audio_tracks: u8,
}

/// Result of [`AppService::export_edit`]: the new library asset row, the
/// `exports` history row id and the absolute path of the rendered MP4.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportedAsset {
    /// Newly inserted library asset (recording).
    pub asset: Asset,
    /// `exports.id` row recording the export event.
    pub export_id: String,
    /// Absolute path of the rendered MP4 inside the library.
    pub path: PathBuf,
}

fn audio_tracks_for(asset: &Asset) -> u8 {
    u8::from(asset.acodec.is_some())
}

/// Loads a live recording asset; missing, soft-deleted or non-recording rows
/// are rejected before any edit/export work starts.
fn load_live_recording(db: &Db, asset_id: &str) -> Result<Asset, AppError> {
    let asset = db
        .get_asset(asset_id)?
        .ok_or_else(|| AppError::InvalidInput(format!("asset {asset_id} not found")))?;
    if asset.deleted_at_ms.is_some() {
        return Err(AppError::InvalidInput(format!(
            "asset {asset_id} is deleted"
        )));
    }
    if asset.kind != AssetKind::Recording {
        return Err(AppError::InvalidInput(format!(
            "asset {asset_id} is not a recording"
        )));
    }
    Ok(asset)
}

/// Library-relative camera track path of an asset (`recordings/<id>/work/cam.mkv`).
fn camera_track_rel(asset_id: &str) -> String {
    format!("{RECORDINGS_DIR}/{asset_id}/{WORK_DIR}/{CAMERA_TRACK_NAME}")
}

/// Picks the output asset name: explicit non-blank name (trimmed, capped at
/// 200 chars) or `<source name> (edited)` within the same limit.
fn export_output_name(source_name: &str, output_name: Option<&str>) -> String {
    let capped = |text: &str| -> String {
        text.chars()
            .take(MAX_ASSET_NAME_CHARS)
            .collect::<String>()
            .trim_end()
            .to_owned()
    };
    match output_name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(custom) => capped(custom),
        None => {
            let suffix_len = EDITED_SUFFIX.chars().count();
            let base_budget = MAX_ASSET_NAME_CHARS.saturating_sub(suffix_len);
            let base: String = source_name.chars().take(base_budget).collect();
            capped(&format!("{base}{EDITED_SUFFIX}"))
        }
    }
}

impl AppService {
    /// Opens the editor document for a live recording asset.
    ///
    /// Returns the stored (normalized) EDL when one exists, otherwise the
    /// default edit for the asset (`keep` = whole clip, volumes 1.0, no crop or
    /// overlays, `mp4-high` preset). A camera track is detected at
    /// `recordings/<asset-id>/work/cam.mkv` and surfaced through `has_camera`,
    /// `edl.source.camera` (only for default edits) and `audio_tracks`.
    ///
    /// Errors: [`AppError::InvalidInput`] for unknown/deleted/non-recording
    /// assets or missing duration/size metadata; [`AppError::Edl`] when a
    /// stored edit is corrupt, unsupported or fails normalization.
    pub fn open_editor(&self, asset_id: &str) -> Result<EditorDocument, AppError> {
        let root = self.inner.library_root();
        let (asset, stored) = {
            let db = lock(&self.inner.db);
            let asset = load_live_recording(&db, asset_id)?;
            let stored = db.get_edit(asset_id)?;
            (asset, stored)
        };
        let audio_tracks = audio_tracks_for(&asset);
        let duration_ms = asset
            .duration_ms
            .filter(|duration| *duration > 0)
            .ok_or_else(|| {
                AppError::InvalidInput(format!("asset {asset_id} has no valid duration"))
            })?;
        let width = asset
            .width
            .ok_or_else(|| AppError::InvalidInput(format!("asset {asset_id} has no width")))?;
        let height = asset
            .height
            .ok_or_else(|| AppError::InvalidInput(format!("asset {asset_id} has no height")))?;

        let camera_rel = camera_track_rel(asset_id);
        let has_camera = is_safe_rel_path(&camera_rel)
            && resolve_in_library(&root, &camera_rel)
                .map(|path| path.is_file())
                .unwrap_or(false);

        let source = EdlSource {
            asset_id: asset.id.clone(),
            duration_ms,
            width,
            height,
            fps: asset
                .fps
                .filter(|fps| fps.is_finite() && *fps > 0.0)
                .unwrap_or(30.0),
            audio: if audio_tracks == 1 {
                vec!["mic".to_owned()]
            } else {
                Vec::new()
            },
            camera: has_camera.then(|| CameraSource {
                file: format!("{WORK_DIR}/{CAMERA_TRACK_NAME}"),
                duration_ms,
            }),
        };

        let (edl, revision) = match stored {
            Some(edit) => {
                let parsed: Edl = serde_json::from_str(&edit.edl_json)
                    .map_err(|_| AppError::Edl(EdlError::InvalidSource))?;
                let normalized = parsed.normalize()?;
                (normalized, Some(edit.revision))
            }
            None => (Edl::default_for(source), None),
        };

        Ok(EditorDocument {
            asset_id: asset.id,
            asset_name: asset.name,
            revision,
            edl,
            has_camera,
            audio_tracks,
        })
    }

    /// Normalizes and persists an edit with optimistic revision checking.
    ///
    /// The compact JSON of the normalized EDL is written through the store;
    /// stale `expected_revision` values surface as
    /// [`AppError::Store`]`(StoreError::RevisionConflict { .. })`. Invalid EDLs
    /// return [`AppError::Edl`] before touching the database.
    pub fn save_edit(
        &self,
        asset_id: &str,
        expected_revision: Option<u64>,
        edl: &Edl,
    ) -> Result<StoredEdit, AppError> {
        let normalized = edl.normalize()?;
        let json = serde_json::to_string(&normalized)?;
        let mut db = lock(&self.inner.db);
        let _asset = load_live_recording(&db, asset_id)?;
        Ok(db.save_edit(asset_id, expected_revision, &json, now_ms())?)
    }

    /// Renders `edl` for the recording `asset_id` into a new library asset.
    ///
    /// Blocking: call from a worker thread. Steps:
    /// 1. Normalize the EDL; load the live recording and resolve its source
    ///    file inside the library (missing file → [`AppError::MissingFile`]).
    /// 2. Resolve the camera track relative to the source asset folder when the
    ///    normalized EDL has a visible camera overlay. A missing/unsafe camera
    ///    file downgrades camera overlays to `visible = false` for this export.
    /// 3. Resolve FFmpeg/FFprobe and the working encoder from the cached ladder.
    /// 4. Render into `recordings/<new-id>/work/export.part.mp4`, probe it,
    ///    hash it and rename it to `recordings/<new-id>/<stem>.mp4`.
    /// 5. Insert the result `Asset` (inheriting the source's `project_id`) and
    ///    the `ExportRow` (`edl_sha256` of the normalized EDL JSON, preset,
    ///    FFmpeg version) and emit [`AppEvent::LibraryChanged`] (no toast; the
    ///    UI job owns user messaging). Failures remove the temp file and empty
    ///    work folder; the `Finalize` error carries the FFmpeg reason.
    pub fn export_edit(
        &self,
        asset_id: &str,
        edl: &Edl,
        output_name: Option<&str>,
    ) -> Result<ExportedAsset, AppError> {
        let normalized = edl.normalize()?;
        let normalized_json = serde_json::to_string(&normalized)?;
        let root = self.inner.library_root();

        let source_asset = {
            let db = lock(&self.inner.db);
            let asset = load_live_recording(&db, asset_id)?;
            if asset.duration_ms.is_none_or(|duration| duration <= 0)
                || asset.width.is_none()
                || asset.height.is_none()
            {
                return Err(AppError::InvalidInput(format!(
                    "asset {asset_id} is missing recording metadata"
                )));
            }
            asset
        };
        let audio_tracks = audio_tracks_for(&source_asset);
        let source_path = resolve_in_library(&root, &source_asset.rel_path)?;
        if !source_path.is_file() {
            return Err(AppError::MissingFile(asset_id.to_owned()));
        }

        // Resolve the camera track beside the source recording. Missing or
        // out-of-library camera files hide camera overlays for this export.
        let mut effective_edl = normalized.clone();
        let mut camera_path: Option<PathBuf> = None;
        if let Some(overlay) = normalized
            .overlays
            .iter()
            .find(|overlay| overlay.kind == OverlayKind::Camera && overlay.visible)
        {
            let candidate = source_path
                .parent()
                .map(|folder| folder.join(&overlay.file));
            let usable = candidate.filter(|path| is_within(&root, path) && path.is_file());
            match usable {
                Some(path) => camera_path = Some(path),
                None => {
                    for item in &mut effective_edl.overlays {
                        if item.kind == OverlayKind::Camera {
                            item.visible = false;
                        }
                    }
                }
            }
        }

        let tools: FfmpegTools = self.inner.tools()?;
        let matrix = self.inner.encoder_matrix()?;
        let encoder = resolve_encoder(EncoderPreference::Auto, &matrix)?;
        let quality = Quality::Balanced;
        let preset = normalized.output.preset.clone();

        let result_asset_id = new_id();
        let export_id = new_id();
        let name = export_output_name(&source_asset.name, output_name);
        let final_rel = recording_final_rel(&result_asset_id, &name);
        let final_abs = resolve_in_library(&root, &final_rel)?;
        let work_dir = resolve_in_library(&root, &recording_work_dir_rel(&result_asset_id))?;
        let asset_dir = work_dir
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| work_dir.clone());
        let temp_output = work_dir.join(EXPORT_TEMP_NAME);
        fs::create_dir_all(&work_dir)?;
        let _ = fs::remove_file(&temp_output);

        let result = (|| -> Result<ExportedAsset, AppError> {
            let spec = ExportSpec {
                edl: &effective_edl,
                source: &source_path,
                camera: camera_path.as_deref(),
                output: &temp_output,
                encoder,
                quality,
                audio_tracks,
            };
            run_export(&tools, &spec, EXPORT_TIMEOUT)
                .map_err(|err| AppError::Finalize(format!("export failed: {err}")))?;

            let probe = run_probe(&tools, &temp_output, PROBE_TIMEOUT)
                .map_err(|err| AppError::Finalize(format!("probe exported file: {err}")))?;
            let bytes = fs::metadata(&temp_output)?.len();
            let sha = sha256_file(&temp_output)?;
            if let Some(parent) = final_abs.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::rename(&temp_output, &final_abs)?;

            let facts = probe_facts(&probe);
            let now = now_ms();
            let asset = Asset {
                id: result_asset_id.clone(),
                project_id: source_asset.project_id.clone(),
                kind: AssetKind::Recording,
                name: name.clone(),
                rel_path: final_rel.clone(),
                thumb_rel_path: None,
                bytes,
                sha256: Some(sha),
                duration_ms: Some(probe.duration_ms.max(0)),
                width: facts.width,
                height: facts.height,
                // Exports run at the source EDL frame rate (already normalized/validated).
                fps: Some(normalized.source.fps),
                vcodec: facts.vcodec,
                acodec: facts.acodec,
                created_at_ms: now,
                updated_at_ms: now,
                deleted_at_ms: None,
            };
            let export_row = ExportRow {
                id: export_id.clone(),
                asset_id: asset_id.to_owned(),
                result_asset_id: Some(result_asset_id.clone()),
                edl_sha256: sha256_hex(normalized_json.as_bytes()),
                preset,
                ffmpeg_version: tools.version.clone(),
                created_at_ms: now,
            };
            {
                let mut db = lock(&self.inner.db);
                if let Err(err) = db.insert_asset(&asset) {
                    drop(db);
                    let _ = fs::remove_file(&final_abs);
                    return Err(err.into());
                }
                // Rare alpha edge (documented in the module docs): on failure the
                // new asset row/file remain, only export history is missing.
                db.insert_export(&export_row)?;
            }
            Ok(ExportedAsset {
                asset,
                export_id,
                path: final_abs.clone(),
            })
        })();

        if result.is_err() {
            let _ = fs::remove_file(&temp_output);
            let _ = fs::remove_dir(&work_dir);
            let _ = fs::remove_dir(&asset_dir);
        }
        let exported = result?;
        self.inner.events.push(AppEvent::LibraryChanged);
        Ok(exported)
    }

    /// Renders one straight-RGBA8 frame of a live recording's source at `at_ms`, clamped to
    /// `[0, max(0, duration_ms - 100)]` so seeking never lands past the last decodable frame,
    /// by decoding a single `rawvideo` frame through FFmpeg. Blocking (worker thread / CLI
    /// only); the editor UI uses it for the frame-at-playhead preview.
    pub fn preview_frame(&self, asset_id: &str, at_ms: i64) -> Result<ScreenImage, AppError> {
        let (source, width, height, at_ms) = {
            let db = lock(&self.inner.db);
            let asset = load_live_recording(&db, asset_id)?;
            let width = asset.width.ok_or_else(|| {
                AppError::InvalidInput(format!("asset {asset_id} has no width metadata"))
            })?;
            let height = asset.height.ok_or_else(|| {
                AppError::InvalidInput(format!("asset {asset_id} has no height metadata"))
            })?;
            if width == 0 || height == 0 || width > 32_768 || height > 32_768 {
                return Err(AppError::InvalidInput(format!(
                    "asset {asset_id} has invalid dimensions {width}x{height}"
                )));
            }
            // Keep a 100 ms margin before the end: seeking to the very last millisecond can land
            // past the final decodable frame (30 fps frames are 33 ms apart, containers round).
            let duration = asset.duration_ms.unwrap_or(0).max(0);
            let max_at = duration.saturating_sub(100).max(0);
            let clamped = at_ms.clamp(0, max_at);
            let source = resolve_in_library(&self.inner.library_root(), &asset.rel_path)?;
            (source, width, height, clamped)
        };
        if !source.is_file() {
            return Err(AppError::MissingFile(asset_id.to_string()));
        }
        let tools = self.inner.tools()?;
        let expected = usize::try_from(u64::from(width) * u64::from(height) * 4)
            .map_err(|_| AppError::InvalidInput("preview frame size overflow".to_string()))?;
        // Containers can report a duration slightly past the last decodable video frame (audio
        // tail, pause/resume concat rounding), so a seek near the end may produce no frame.
        // Step back a bounded number of times; normal playhead positions still succeed on the
        // first attempt.
        const BACKOFF_MS: i64 = 250;
        const MAX_ATTEMPTS: u8 = 6;
        let mut seek_ms = at_ms;
        let mut last_error = String::new();
        for attempt in 0..MAX_ATTEMPTS {
            let args = preview_frame_args(&source, seek_ms);
            match run_capture(&tools.ffmpeg, &args, PREVIEW_TIMEOUT) {
                Ok(output) if output.stdout.len() == expected => {
                    return Ok(ScreenImage {
                        width,
                        height,
                        rgba: output.stdout,
                    });
                }
                Ok(output) => {
                    last_error = format!(
                        "preview frame for {asset_id} at {seek_ms} ms had {} bytes, expected {expected}",
                        output.stdout.len()
                    );
                }
                Err(err) => {
                    last_error =
                        format!("preview frame for {asset_id} at {seek_ms} ms failed: {err}");
                }
            }
            if seek_ms == 0 || attempt + 1 == MAX_ATTEMPTS {
                break;
            }
            seek_ms = (seek_ms - BACKOFF_MS).max(0);
        }
        Err(AppError::Finalize(last_error))
    }

    /// Lists export history rows of `asset_id`, newest first.
    pub fn list_exports(&self, asset_id: &str) -> Result<Vec<ExportRow>, AppError> {
        let db = lock(&self.inner.db);
        Ok(db.list_exports(asset_id)?)
    }

    /// Exports one live project with its live assets and edits as a `.rcproj`
    /// bundle at `out_path` (atomic temp → rename; no partial file on failure).
    pub fn export_project_bundle(
        &self,
        project_id: &str,
        out_path: &Path,
    ) -> Result<BundleSummary, AppError> {
        let root = self.inner.library_root();
        let db = lock(&self.inner.db);
        Ok(rustycorder_store::export_project_bundle(
            &db,
            &root,
            project_id,
            APP_VERSION,
            out_path,
            now_ms(),
        )?)
    }

    /// Exports the whole live library as a `.rcproj` bundle at `out_path`.
    pub fn export_library_bundle(&self, out_path: &Path) -> Result<BundleSummary, AppError> {
        let root = self.inner.library_root();
        let db = lock(&self.inner.db);
        Ok(rustycorder_store::export_library_bundle(
            &db,
            &root,
            APP_VERSION,
            out_path,
            now_ms(),
        )?)
    }

    /// Validates a bundle and returns what [`Self::import_bundle`] would do
    /// without writing to the database or library.
    pub fn probe_bundle(&self, bundle_path: &Path) -> Result<ImportPlan, AppError> {
        let root = self.inner.library_root();
        let db = lock(&self.inner.db);
        Ok(rustycorder_store::probe_bundle(&db, &root, bundle_path)?)
    }

    /// Imports a bundle (one transaction after staging/validation) and emits
    /// [`AppEvent::LibraryChanged`] on success.
    pub fn import_bundle(&self, bundle_path: &Path) -> Result<ImportReport, AppError> {
        let root = self.inner.library_root();
        let report = {
            let mut db = lock(&self.inner.db);
            rustycorder_store::import_bundle(&mut db, &root, bundle_path)?
        };
        self.inner.events.push(AppEvent::LibraryChanged);
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_output_name_defaults_trims_and_caps() {
        assert_eq!(export_output_name("Fuente", None), "Fuente (edited)");
        assert_eq!(
            export_output_name("Fuente", Some("  Cut clip  ")),
            "Cut clip"
        );
        assert_eq!(export_output_name("Fuente", Some("   ")), "Fuente (edited)");
        assert_eq!(export_output_name("Fuente", Some("")), "Fuente (edited)");

        let long_source = "s".repeat(MAX_ASSET_NAME_CHARS);
        let default_name = export_output_name(&long_source, None);
        assert_eq!(default_name.chars().count(), MAX_ASSET_NAME_CHARS);
        assert!(default_name.ends_with(EDITED_SUFFIX));

        let long_custom = "ñ".repeat(MAX_ASSET_NAME_CHARS + 50);
        let custom = export_output_name("Fuente", Some(&long_custom));
        assert_eq!(custom.chars().count(), MAX_ASSET_NAME_CHARS);
        assert!(custom.chars().all(|ch| ch == 'ñ'));

        let trailing = format!("{}   ", "a".repeat(MAX_ASSET_NAME_CHARS));
        let trimmed = export_output_name("Fuente", Some(&trailing));
        assert_eq!(trimmed.chars().count(), MAX_ASSET_NAME_CHARS);
    }
}
