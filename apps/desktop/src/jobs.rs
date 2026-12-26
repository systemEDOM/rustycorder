//! Worker job spawners: the only code in the UI that calls blocking `AppService`, capture or
//! shell functions, always on named worker threads. Each job returns one [`JobDone`] through the
//! [`crate::bridge::Jobs`] channel and wakes the frame loop; results are applied on the UI
//! thread inside [`crate::bridge::poll`]. Handlers never call any of these blocking methods.

use std::path::PathBuf;
use std::process::Command;

use rune::{ClipboardImage, Pixels};
use rustycorder_app::{
    AppService, AssetFilter, Edl, MonitorRef, Project, ProjectFilter, Rect, ScreenImage,
    ToastLevel, capture_monitor, local_now,
};

use crate::bridge::{BootData, JobDone};
use crate::bundles::ExportKind;
use crate::editor::{EditSave, is_revision_conflict};
use crate::region::RegionIntent;
use crate::state::{AppState, LIBRARY_LIMIT};

fn library_filter() -> AssetFilter {
    AssetFilter {
        project: ProjectFilter::Any,
        kind: None,
        search: None,
        include_deleted: false,
        limit: LIBRARY_LIMIT,
        offset: 0,
    }
}

/// Startup data job: library roots, monitors, microphones, defaults, assets and projects.
pub(crate) fn spawn_boot(s: &mut AppState) -> bool {
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-boot", move || {
        let library_root = svc.library_root().to_string_lossy().into_owned();
        let data_root = svc.paths().root.to_string_lossy().into_owned();
        let defaults = svc.record_defaults().map_err(|e| e.to_string());
        let assets = svc
            .list_assets(&library_filter())
            .map_err(|e| e.to_string());
        let projects = svc.list_projects(false).map_err(|e| e.to_string());
        let monitors = svc.monitors().map_err(|e| e.to_string());
        let microphones = svc.microphones().map_err(|e| e.to_string());
        JobDone::Boot(Box::new(BootData {
            library_root,
            data_root,
            monitors,
            microphones,
            defaults,
            assets,
            projects,
        }))
    })
}

/// Reloads library rows on a worker thread. While a load is in flight (including the boot job)
/// further requests coalesce into one follow-up run.
pub fn refresh_assets(s: &mut AppState) -> bool {
    if s.service.is_none() {
        return false;
    }
    if s.library_busy {
        s.library_dirty = true;
        return true;
    }
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    let spawned = jobs.spawn("rustycorder-assets", move || {
        JobDone::Assets(
            svc.list_assets(&library_filter())
                .map_err(|e| e.to_string()),
        )
    });
    if spawned {
        s.library_busy = true;
    } else {
        s.push_toast(
            ToastLevel::Error,
            "Couldn't start the library worker".to_string(),
        );
    }
    spawned
}

/// Saves the record defaults on a worker thread; at most one save is in flight and follow-up
/// changes coalesce, so writes reach SQLite in order.
pub fn spawn_defaults_save(s: &mut AppState) -> bool {
    if s.service.is_none() {
        return true;
    }
    if s.defaults_busy {
        s.defaults_dirty = true;
        return true;
    }
    let Some(svc) = s.service.clone() else {
        return true;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    let defaults = s.defaults.clone();
    let spawned = jobs.spawn("rustycorder-settings", move || {
        JobDone::DefaultsSaved(
            svc.save_record_defaults(&defaults)
                .map_err(|e| e.to_string()),
        )
    });
    if spawned {
        s.defaults_busy = true;
    }
    spawned
}

/// Saves `image` as a screenshot asset and prepares its clipboard payload, all on the calling
/// worker thread. The service has just written the PNG, so the worker re-reads those bytes for
/// Rune's clipboard image (no second encode); if the read fails it falls back to encoding the
/// RGBA buffer. `Ok(None)` means saved but not copyable (too large or unreadable).
fn save_and_copy(svc: &AppService, image: &ScreenImage) -> Result<Option<ClipboardImage>, String> {
    let saved = svc
        .save_screenshot(image, &local_now())
        .map_err(|e| e.to_string())?;
    let prepared = std::fs::read(&saved.path)
        .ok()
        .and_then(ClipboardImage::from_png)
        .or_else(|| ClipboardImage::from_rgba(image.width, image.height, &image.rgba));
    Ok(prepared)
}

/// Captures the selected monitor and saves it as a screenshot asset (worker thread only).
pub fn spawn_screenshot(s: &mut AppState) -> bool {
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(monitor) = s.selected_monitor().cloned() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-screenshot", move || {
        let result = (|| -> Result<Option<ClipboardImage>, String> {
            let image = capture_monitor(&monitor).map_err(|e| e.to_string())?;
            save_and_copy(&svc, &image)
        })();
        JobDone::Screenshot(result)
    })
}

/// Freezes the selected monitor for the region picker (worker thread only: `capture_monitor`
/// touches Win32). The frozen frame is the monitor at 1:1 physical pixels, so picker pixel
/// coordinates are already monitor-local physical pixels.
pub fn spawn_region_frame(s: &mut AppState, monitor: MonitorRef, intent: RegionIntent) -> bool {
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-region", move || {
        match capture_monitor(&monitor) {
            Ok(image) => JobDone::RegionPicker {
                image,
                monitor,
                intent,
            },
            Err(err) => JobDone::RegionFailed(err.to_string()),
        }
    })
}

/// Crops the confirmed region out of the frozen frame, then saves and copies it like any other
/// screenshot (worker thread only).
pub fn spawn_region_screenshot(
    s: &mut AppState,
    pixels: Pixels,
    width: u32,
    height: u32,
    rect: Rect,
) -> bool {
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-screenshot", move || {
        let result = (|| -> Result<Option<ClipboardImage>, String> {
            let cropped = crop_frozen(&pixels, width, height, rect)?;
            save_and_copy(&svc, &cropped)
        })();
        JobDone::Screenshot(result)
    })
}

/// Crops `rect` (image pixels) out of the frozen frame held by `pixels`; the crop runs on the
/// worker thread, never on the UI thread. Reads the frame through `Pixels::with_rgba` and crops
/// straight from the borrowed `&[u8]` instead of copying the whole frame into an owned
/// `ScreenImage` first (saves one full-frame RGBA copy per region screenshot, ~33 MB at 2560×1440).
fn crop_frozen(
    pixels: &Pixels,
    width: u32,
    height: u32,
    rect: Rect,
) -> Result<ScreenImage, String> {
    let invalid = || "invalid region".to_string();
    let x = u32::try_from(rect.x).map_err(|_| invalid())?;
    let y = u32::try_from(rect.y).map_err(|_| invalid())?;
    let cropped =
        pixels.with_rgba(|w, h, bytes| crop_rgba_slice(bytes, w, h, x, y, rect.w, rect.h));
    match cropped {
        Some(result) => result,
        None => Err(format!(
            "the frozen frame ({width}×{height}) is no longer available"
        )),
    }
}

/// Crops straight RGBA8 `bytes` (`width`×`height`) to `(x, y, w, h)` into a new tightly packed
/// buffer. Validation and error strings mirror `rustycorder_app::library::crop_rgba` (same
/// `AppError::InvalidInput` text) so the slice path is behavior-identical.
fn crop_rgba_slice(
    bytes: &[u8],
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) -> Result<ScreenImage, String> {
    if w == 0 || h == 0 || w > 32768 || h > 32768 {
        return Err(format!("invalid input: invalid crop size {w}x{h}"));
    }
    let right = u64::from(x) + u64::from(w);
    let bottom = u64::from(y) + u64::from(h);
    if right > u64::from(width) || bottom > u64::from(height) {
        return Err(format!(
            "invalid input: crop {w}x{h}+{x}+{y} exceeds image {width}x{height}"
        ));
    }
    let stride = usize::try_from(width)
        .ok()
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| "invalid input: image width overflow".to_string())?;
    let expected = stride
        .checked_mul(height as usize)
        .ok_or_else(|| "invalid input: image size overflow".to_string())?;
    if bytes.len() != expected {
        return Err("invalid input: image buffer size mismatch".to_string());
    }
    let row_bytes = w as usize * 4;
    let mut out = Vec::with_capacity(row_bytes * h as usize);
    for row in y..y + h {
        let start = row as usize * stride + x as usize * 4;
        out.extend_from_slice(&bytes[start..start + row_bytes]);
    }
    Ok(ScreenImage {
        width: w,
        height: h,
        rgba: out,
    })
}

/// Soft-deletes an asset on a worker thread (`LibraryChanged` triggers the reload).
pub fn spawn_delete_asset(s: &mut AppState, id: String) -> bool {
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-delete", move || {
        JobDone::Deleted(svc.delete_asset(&id).map_err(|e| e.to_string()))
    })
}

/// Opens Explorer with the asset selected.
///
/// Alpha note: spawning `explorer.exe /select,<abs path>` is a pragmatic stand-in until Rune
/// exposes a shell "reveal" call; it runs on a worker thread and the path is resolved and
/// confined to the library root by `AppService::asset_abs_path` first.
pub fn spawn_reveal(s: &mut AppState, id: String) -> bool {
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-reveal", move || {
        let result = (|| -> Result<(), String> {
            let asset = svc
                .get_asset(&id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "that capture no longer exists".to_string())?;
            let abs = svc.asset_abs_path(&asset).map_err(|e| e.to_string())?;
            Command::new("explorer.exe")
                .arg(format!("/select,{}", abs.display()))
                .spawn()
                .map_err(|e| e.to_string())?;
            Ok(())
        })();
        JobDone::Revealed(result.map_err(|e| format!("Couldn't show the file in Explorer: {e}")))
    })
}

/// Creates a project and returns the refreshed project list.
pub fn spawn_create_project(s: &mut AppState, name: String, description: String) -> bool {
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-project", move || {
        let result = (|| -> Result<Vec<Project>, String> {
            svc.create_project(&name, &description)
                .map_err(|e| e.to_string())?;
            svc.list_projects(false).map_err(|e| e.to_string())
        })();
        JobDone::ProjectCreated(result)
    })
}

/// Soft-deletes a project and returns the refreshed project list.
pub fn spawn_delete_project(s: &mut AppState, id: String) -> bool {
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-project", move || {
        let result = (|| -> Result<Vec<Project>, String> {
            svc.soft_delete_project(&id).map_err(|e| e.to_string())?;
            svc.list_projects(false).map_err(|e| e.to_string())
        })();
        JobDone::ProjectDeleted(result)
    })
}

// ----- Editor --------------------------------------------------------------------------------

/// Opens the editor document for a recording (worker thread: reads SQLite + detects camera).
pub fn spawn_open_editor(s: &AppState, asset_id: String) -> bool {
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-editor", move || {
        let result = svc
            .open_editor(&asset_id)
            .map(Box::new)
            .map_err(|err| err.to_string());
        JobDone::EditorOpened { asset_id, result }
    })
}

/// Decodes one preview frame of the source at `at_ms` (worker thread: runs FFmpeg).
pub fn spawn_editor_preview(s: &AppState, asset_id: String, at_ms: u64) -> bool {
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-preview", move || {
        let at = i64::try_from(at_ms).unwrap_or(i64::MAX);
        let result = svc
            .preview_frame(&asset_id, at)
            .map_err(|err| err.to_string());
        JobDone::EditorPreview {
            asset_id,
            at_ms,
            result,
        }
    })
}

fn save_edit_outcome(
    svc: &AppService,
    asset_id: &str,
    revision: Option<u64>,
    edl: Edl,
) -> EditSave {
    match svc.save_edit(asset_id, revision, &edl) {
        Ok(stored) => EditSave::Saved {
            revision: stored.revision,
            edl: Box::new(edl),
        },
        Err(err) if is_revision_conflict(&err) => EditSave::Conflict,
        Err(err) => EditSave::Failed(err.to_string()),
    }
}

/// Saves an edit on a worker thread (background save when leaving the editor).
pub fn spawn_editor_save(s: &AppState, asset_id: String, revision: Option<u64>, edl: Edl) -> bool {
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-editor-save", move || {
        let result = save_edit_outcome(&svc, &asset_id, revision, edl);
        JobDone::EditorSaved { asset_id, result }
    })
}

/// Saves the dirty edit first (a stale revision is reported but does not abort) and then
/// renders the export, both on the worker thread because the render can take seconds.
pub fn spawn_editor_export(
    s: &AppState,
    asset_id: String,
    revision: Option<u64>,
    edl: Edl,
    output_name: Option<String>,
    dirty: bool,
) -> bool {
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-export", move || {
        let saved = if dirty {
            match svc.save_edit(&asset_id, revision, &edl) {
                Ok(stored) => EditSave::Saved {
                    revision: stored.revision,
                    edl: Box::new(edl.clone()),
                },
                Err(err) if is_revision_conflict(&err) => EditSave::Conflict,
                Err(err) => {
                    return JobDone::EditorExported {
                        asset_id,
                        result: Err(format!("couldn't save the edit: {err}")),
                        saved: EditSave::Failed(err.to_string()),
                    };
                }
            }
        } else {
            EditSave::NotNeeded
        };
        let result = svc
            .export_edit(&asset_id, &edl, output_name.as_deref())
            .map(Box::new)
            .map_err(|err| err.to_string());
        JobDone::EditorExported {
            asset_id,
            result,
            saved,
        }
    })
}

// ----- Bundles (`.rcproj`) -------------------------------------------------------------------

/// Exports one project as a `.rcproj` bundle on a worker thread.
pub fn spawn_export_project_bundle(
    s: &AppState,
    project_id: String,
    project_name: String,
    path: PathBuf,
) -> bool {
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-bundle", move || {
        let result = svc
            .export_project_bundle(&project_id, &path)
            .map_err(|err| err.to_string());
        JobDone::BundleExported {
            kind: ExportKind::Project { name: project_name },
            result,
        }
    })
}

/// Exports the whole library as a backup bundle on a worker thread.
pub fn spawn_export_library_bundle(s: &AppState, path: PathBuf) -> bool {
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-bundle", move || {
        let result = svc
            .export_library_bundle(&path)
            .map_err(|err| err.to_string());
        JobDone::BundleExported {
            kind: ExportKind::Backup,
            result,
        }
    })
}

/// Validates a bundle and returns its import plan (worker thread: reads the whole ZIP).
pub fn spawn_probe_bundle(s: &AppState, path: PathBuf) -> bool {
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-bundle", move || {
        let result = svc.probe_bundle(&path).map_err(|err| err.to_string());
        JobDone::BundleProbed { path, result }
    })
}

/// Imports a probed bundle on a worker thread and reloads the project list afterwards.
pub fn spawn_import_bundle(s: &AppState, path: PathBuf) -> bool {
    let Some(svc) = s.service.clone() else {
        return false;
    };
    let Some(jobs) = s.jobs.as_ref() else {
        return false;
    };
    jobs.spawn("rustycorder-bundle", move || {
        let result = svc.import_bundle(&path).map_err(|err| err.to_string());
        let projects = result
            .as_ref()
            .ok()
            .map(|_| svc.list_projects(false).map_err(|err| err.to_string()));
        JobDone::BundleImported { result, projects }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycorder_app::library::crop_rgba;

    fn frame(width: u32, height: u32) -> ScreenImage {
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for i in 0..(width * height) {
            rgba.extend_from_slice(&[
                (i % 251) as u8,
                ((i * 3) % 253) as u8,
                ((i * 7) % 255) as u8,
                255,
            ]);
        }
        ScreenImage {
            width,
            height,
            rgba,
        }
    }

    #[test]
    fn crop_from_slice_matches_library_crop_for_valid_and_invalid_rects() {
        let image = frame(13, 7);
        for (x, y, w, h) in [
            (0, 0, 13, 7),
            (1, 1, 5, 3),
            (12, 6, 1, 1),
            (3, 4, 10, 3),
            (0, 0, 2, 7),
        ] {
            let expected = crop_rgba(&image, x, y, w, h).expect("library crop");
            let actual = crop_rgba_slice(&image.rgba, image.width, image.height, x, y, w, h)
                .expect("slice crop");
            assert_eq!((actual.width, actual.height), (w, h));
            assert_eq!(
                actual.rgba, expected.rgba,
                "pixels differ for {w}x{h}+{x}+{y}"
            );
        }
        for (x, y, w, h) in [
            (0, 0, 0, 2),
            (0, 0, 2, 0),
            (0, 0, 40_000, 1),
            (8, 0, 6, 1),
            (0, 5, 1, 3),
        ] {
            let expected = crop_rgba(&image, x, y, w, h)
                .expect_err("library rejects")
                .to_string();
            let actual = crop_rgba_slice(&image.rgba, image.width, image.height, x, y, w, h)
                .expect_err("slice path rejects");
            assert_eq!(actual, expected, "error differs for {w}x{h}+{x}+{y}");
        }
        let short = ScreenImage {
            width: 13,
            height: 7,
            rgba: vec![0; 10],
        };
        let expected = crop_rgba(&short, 0, 0, 1, 1)
            .expect_err("library rejects")
            .to_string();
        let actual =
            crop_rgba_slice(&short.rgba, 13, 7, 0, 0, 1, 1).expect_err("slice path rejects");
        assert_eq!(actual, expected);
    }
}
