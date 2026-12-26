//! Worker job runner and the UI bridge to `AppService` (events in, jobs out).
//!
//! Every blocking call (SQLite, Win32 enumeration, screenshot capture, timestamps) runs on a
//! named worker thread spawned by [`crate::jobs`]. Results come back over one `mpsc` channel
//! and are applied on the UI thread inside [`poll`]. Workers clone Rune's waker and wake the
//! loop after sending, so `poll` runs even when no input arrives. Handlers never call any of
//! these blocking service methods.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use rune::{ClipboardContent, ClipboardImage, CopyError, LiveRegion, TextEdit, Tx, Waker};
use rustycorder_app::{
    AppEvent, Asset, AudioDevice, BundleSummary, EditorDocument, ExportedAsset, ImportPlan,
    ImportReport, MonitorRef, Project, RecordDefaults, RecordingState, ScreenImage, ToastLevel,
};

use crate::bundles::{self, ExportKind};
use crate::editor::EditSave;
use crate::jobs::spawn_boot;
use crate::region::RegionIntent;
use crate::state::AppState;

// Spawners live in `jobs.rs`; re-exported so callers keep using one `bridge::spawn_*` surface.
pub use crate::jobs::{
    refresh_assets, spawn_create_project, spawn_defaults_save, spawn_delete_asset,
    spawn_delete_project, spawn_editor_export, spawn_editor_preview, spawn_editor_save,
    spawn_export_library_bundle, spawn_export_project_bundle, spawn_import_bundle,
    spawn_open_editor, spawn_probe_bundle, spawn_region_frame, spawn_region_screenshot,
    spawn_reveal, spawn_screenshot,
};

/// Rune's waker shape is `Arc<dyn Fn() + Send + Sync>`; alias for clarity in job closures.
type Wake = Arc<dyn Fn() + Send + Sync>;

/// One worker job channel: workers clone the sender and waker; the UI drains the receiver.
pub struct Jobs {
    tx: Sender<JobDone>,
    rx: Receiver<JobDone>,
    waker: Option<Wake>,
}

impl Jobs {
    #[must_use]
    pub fn new(waker: Option<Waker>) -> Self {
        let (tx, rx) = mpsc::channel();
        let waker: Option<Wake> = waker.map(|w| Arc::new(move || w()) as Wake);
        Self { tx, rx, waker }
    }

    /// Spawns a named worker thread; returns false when the thread could not be started.
    #[must_use]
    pub fn spawn<F>(&self, name: &str, job: F) -> bool
    where
        F: FnOnce() -> JobDone + Send + 'static,
    {
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                let done = job();
                let _ = tx.send(done);
                if let Some(wake) = waker {
                    wake();
                }
            })
            .is_ok()
    }

    /// Non-blocking drain of finished jobs.
    fn drain(&self) -> Vec<JobDone> {
        let mut done = Vec::new();
        while let Ok(job) = self.rx.try_recv() {
            done.push(job);
        }
        done
    }
}

/// Startup data gathered on the boot worker.
pub struct BootData {
    pub library_root: String,
    pub data_root: String,
    pub monitors: Result<Vec<MonitorRef>, String>,
    pub microphones: Result<Vec<AudioDevice>, String>,
    pub defaults: Result<RecordDefaults, String>,
    pub assets: Result<Vec<Asset>, String>,
    pub projects: Result<Vec<Project>, String>,
}

/// Result of one worker job, applied on the UI thread in `poll`.
pub enum JobDone {
    Boot(Box<BootData>),
    Assets(Result<Vec<Asset>, String>),
    Deleted(Result<bool, String>),
    DefaultsSaved(Result<(), String>),
    ProjectCreated(Result<Vec<Project>, String>),
    ProjectDeleted(Result<Vec<Project>, String>),
    Revealed(Result<(), String>),
    /// Screenshot saved (`Ok`): `Some(image)` is the clipboard payload prepared on the worker
    /// thread, `None` means the file was saved but no clipboard image could be prepared.
    Screenshot(Result<Option<ClipboardImage>, String>),
    /// Frozen monitor frame captured for the region picker.
    RegionPicker {
        image: ScreenImage,
        monitor: MonitorRef,
        intent: RegionIntent,
    },
    /// Freezing the monitor for the region picker failed.
    RegionFailed(String),
    /// `open_editor` finished: the editor opens on success.
    EditorOpened {
        asset_id: String,
        result: Result<Box<EditorDocument>, String>,
    },
    /// Frame-at-playhead preview for the editor.
    EditorPreview {
        asset_id: String,
        at_ms: u64,
        result: Result<ScreenImage, String>,
    },
    /// Background edit save (`ed-back`).
    EditorSaved {
        asset_id: String,
        result: EditSave,
    },
    /// Export finished (the save step's outcome travels in `saved`).
    EditorExported {
        asset_id: String,
        result: Result<Box<ExportedAsset>, String>,
        saved: EditSave,
    },
    /// `.rcproj` export (project or library backup) finished.
    BundleExported {
        kind: ExportKind,
        result: Result<BundleSummary, String>,
    },
    /// Import probe finished: `Ok(plan)` opens the preview panel.
    BundleProbed {
        path: PathBuf,
        result: Result<ImportPlan, String>,
    },
    /// Bundle import finished; `projects` carries the refreshed list on success.
    BundleImported {
        result: Result<ImportReport, String>,
        projects: Option<Result<Vec<Project>, String>>,
    },
}

/// Captures Rune's waker in live mode, installs it on the service event queue and starts the
/// boot job. Demo mode only stores the waker (no service, no threads).
pub fn setup(s: &mut AppState, waker: Waker) {
    s.waker = Some(waker.clone());
    let Some(svc) = s.service.clone() else {
        return;
    };
    let wake = waker.clone();
    svc.events().set_waker(Some(Arc::new(move || wake())));
    s.jobs = Some(Jobs::new(Some(waker)));
    s.library_busy = true;
    if !spawn_boot(s) {
        s.library_busy = false;
        s.push_toast(ToastLevel::Error, "Couldn't start the startup worker");
    }
}

/// Per-frame UI pump: drains service events, applies finished jobs and expires toasts.
/// Returns true only when the state changed. Schedules a coarse wake-up while toasts show.
pub fn poll(s: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    s.now = now;
    let mut changed = false;

    // 1. Service events (bounded queue, drained once per frame).
    if let Some(svc) = &s.service {
        let mut events = Vec::new();
        svc.events().try_drain(&mut events);
        for event in events {
            apply_event(s, event, tx);
            changed = true;
        }
    }

    // 2. Worker job results.
    let jobs = s.jobs.as_ref().map(Jobs::drain).unwrap_or_default();
    if !jobs.is_empty() {
        for job in jobs {
            apply_job(s, job, tx);
        }
        changed = true;
    }

    // 2b. Debounced preview scheduler: spawns the next frame job once it is due.
    s.editor_tick(tx);

    // 3. Toast expiry; poll is woken every 500 ms only while something is showing.
    if !s.toasts.is_empty() {
        let before = s.toasts.len();
        s.toasts.retain(|toast| toast.expires_at > now);
        if s.toasts.len() != before {
            changed = true;
        }
        if !s.toasts.is_empty() {
            tx.wake_after(Duration::from_millis(500));
        }
    }
    changed
}

fn apply_event(s: &mut AppState, event: AppEvent, tx: &mut Tx) {
    match event {
        AppEvent::StateChanged(snapshot) => {
            let settled = snapshot.state == RecordingState::Idle || snapshot.state.is_terminal();
            if settled {
                s.progress = None;
            }
            s.snapshot = snapshot;
        }
        AppEvent::RecordingProgress(progress) => {
            // The recording timer reads `snapshot.elapsed_ms`; progress events advance it locally
            // so the supervisor no longer emits a full-snapshot `StateChanged` on every tick.
            s.snapshot.elapsed_ms = progress.elapsed_ms;
            s.progress = Some(progress);
        }
        AppEvent::RecordingFinalized { path, .. } => {
            // The supervisor already emits the "Recording saved: …" toast; Home only records
            // the file name for the "Last saved" strip.
            s.last_saved = Some(file_name(&path));
            s.progress = None;
        }
        AppEvent::ScreenshotSaved { path, .. } => {
            // The worker job that saved the screenshot reports the clipboard outcome, which
            // emits the single combined "saved · copied" toast.
            s.last_saved = Some(file_name(&path));
        }
        AppEvent::LibraryChanged => {
            refresh_assets(s);
        }
        AppEvent::Toast { level, message } => {
            let region = if level == ToastLevel::Error {
                LiveRegion::Assertive
            } else {
                LiveRegion::Polite
            };
            s.push_toast(level, message.clone());
            tx.announce(message, region);
        }
    }
}

fn apply_job(s: &mut AppState, job: JobDone, tx: &mut Tx) {
    match job {
        JobDone::Boot(data) => {
            let BootData {
                library_root,
                data_root,
                monitors,
                microphones,
                defaults,
                assets,
                projects,
            } = *data;
            s.library_root = library_root;
            s.data_root = data_root;
            match defaults {
                Ok(loaded) => s.defaults = loaded,
                Err(err) => s.push_toast(
                    ToastLevel::Error,
                    format!("Couldn't load recording defaults: {err}"),
                ),
            }
            match monitors {
                Ok(list) => {
                    s.monitors = list;
                    if s.selected_monitor >= s.monitors.len() {
                        s.selected_monitor = 0;
                    }
                }
                Err(err) => {
                    s.push_toast(ToastLevel::Error, format!("Couldn't list monitors: {err}"))
                }
            }
            match microphones {
                Ok(list) => s.microphones = list,
                Err(err) => s.push_toast(
                    ToastLevel::Warning,
                    format!("Couldn't list microphones: {err}"),
                ),
            }
            match assets {
                Ok(list) => {
                    s.library = list;
                    s.library_loaded = true;
                }
                Err(err) => {
                    s.library_loaded = true;
                    s.push_toast(
                        ToastLevel::Error,
                        format!("Couldn't load the library: {err}"),
                    );
                }
            }
            match projects {
                Ok(list) => s.projects = list,
                Err(err) => s.push_toast(
                    ToastLevel::Warning,
                    format!("Couldn't load projects: {err}"),
                ),
            }
            s.library_busy = false;
            if s.library_dirty {
                s.library_dirty = false;
                refresh_assets(s);
            }
        }
        JobDone::Assets(result) => {
            s.library_busy = false;
            match result {
                Ok(list) => {
                    s.library = list;
                    s.library_loaded = true;
                }
                Err(err) => {
                    s.library_loaded = true;
                    s.push_toast(
                        ToastLevel::Error,
                        format!("Couldn't load the library: {err}"),
                    );
                }
            }
            if s.library_dirty {
                s.library_dirty = false;
                refresh_assets(s);
            }
        }
        JobDone::Deleted(result) => match result {
            Ok(true) => {
                s.push_toast(ToastLevel::Success, "Moved to trash");
                tx.announce("Moved to trash", LiveRegion::Polite);
            }
            Ok(false) => s.push_toast(ToastLevel::Info, "That capture was already removed"),
            Err(err) => s.push_toast(ToastLevel::Error, format!("Couldn't move to trash: {err}")),
        },
        JobDone::DefaultsSaved(result) => {
            if let Err(err) = result {
                s.push_toast(
                    ToastLevel::Warning,
                    format!("Couldn't save recording defaults: {err}"),
                );
            }
            s.defaults_busy = false;
            if s.defaults_dirty {
                s.defaults_dirty = false;
                spawn_defaults_save(s);
            }
        }
        JobDone::ProjectCreated(result) => match result {
            Ok(list) => {
                s.projects = list;
                s.project_name = TextEdit::new("");
                s.project_desc = TextEdit::new("");
                s.push_toast(ToastLevel::Success, "Project created");
            }
            Err(err) => s.push_toast(
                ToastLevel::Error,
                format!("Couldn't create the project: {err}"),
            ),
        },
        JobDone::ProjectDeleted(result) => match result {
            Ok(list) => {
                s.projects = list;
                let message = "Project deleted; its captures returned to Quick captures";
                s.push_toast(ToastLevel::Success, message);
                tx.announce(message, LiveRegion::Polite);
                refresh_assets(s);
            }
            Err(err) => s.push_toast(
                ToastLevel::Error,
                format!("Couldn't delete the project: {err}"),
            ),
        },
        JobDone::Revealed(Err(err)) => s.push_toast(ToastLevel::Error, err),
        // Explorer was asked to open; nothing else to apply on the UI thread.
        JobDone::Revealed(Ok(())) => {}
        JobDone::Screenshot(Err(err)) => {
            let message = format!("Screenshot failed: {err}");
            s.push_toast(ToastLevel::Error, message.clone());
            tx.announce(message, LiveRegion::Assertive);
        }
        JobDone::Screenshot(Ok(Some(image))) => {
            // The PNG bytes are already encoded; Rune's clipboard worker writes them and reports
            // back on a later frame, where the combined saved + copied toast is shown.
            tx.copy_rich_then(
                ClipboardContent::default().with_image(image),
                |s: &mut AppState, result: Result<(), CopyError>, tx: &mut Tx| {
                    s.screenshot_saved_toast(result.is_ok(), tx);
                },
            );
        }
        // Saved, but the clipboard image could not be prepared: warn and keep the file.
        JobDone::Screenshot(Ok(None)) => s.screenshot_saved_toast(false, tx),
        JobDone::RegionPicker {
            image,
            monitor,
            intent,
        } => s.open_region_picker(image, monitor, intent),
        JobDone::RegionFailed(reason) => s.region_picker_failed(&reason, tx),
        JobDone::EditorOpened { asset_id, result } => s.finish_open_editor(&asset_id, result, tx),
        JobDone::EditorPreview {
            asset_id,
            at_ms,
            result,
        } => s.finish_editor_preview(&asset_id, at_ms, result),
        JobDone::EditorSaved { asset_id, result } => s.finish_editor_saved(&asset_id, result, tx),
        JobDone::EditorExported {
            asset_id,
            result,
            saved,
        } => s.finish_editor_export(asset_id, result, saved, tx),
        JobDone::BundleExported { kind, result } => {
            bundles::apply_bundle_exported(s, kind, result, tx);
        }
        JobDone::BundleProbed { path, result } => {
            bundles::apply_bundle_probed(s, path, result, tx);
        }
        JobDone::BundleImported { result, projects } => {
            bundles::apply_bundle_imported(s, result, projects, tx);
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}
