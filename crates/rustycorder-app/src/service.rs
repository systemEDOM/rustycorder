//! `AppService`: the single facade the Rune UI, the headless CLI and tests use to drive
//! recording, capture, settings and the library.
//!
//! Blocking work never runs on a caller's UI thread. Recording lives on the dedicated supervisor
//! thread (commands go over a channel). FFmpeg probe/locate caches, DB writes and file operations
//! only happen inside worker threads or CLI/background callers of this facade. UI code reads
//! [`AppService::snapshot`] and drains [`AppService::events`]; anything heavier (library queries,
//! screenshots, settings writes) is invoked from a worker thread and reported back through events.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};

use rustycorder_capture::{
    AudioDevice, LocalStamp, MonitorRef, ScreenImage, encode_png, list_microphones, list_monitors,
};
use rustycorder_core::{
    AssetKind, CapturePlan, MonitorRef as CoreMonitorRef, RecordingState, new_id, now_ms,
};
use rustycorder_media::{EncoderMatrix, FfmpegSearch, FfmpegTools, probe_all};
use rustycorder_store::{Asset, AssetFilter, Db, Project, atomic_write};

use crate::error::AppError;
use crate::events::{AppEvent, EventQueue, RecordingSnapshot, ToastLevel};
use crate::library::*;
use crate::paths::AppPaths;
use crate::reconciler::reconcile;
use crate::settings::{self, GeneralSettings, RecordDefaults};
use crate::supervisor::{StartRequest, SupervisorCommand, TestSource, run as run_supervisor};

/// Locks a mutex, recovering the guard if a worker panicked (state stays usable).
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// State shared by the service, the supervisor thread and worker closures.
pub(crate) struct Inner {
    pub paths: AppPaths,
    pub db: Mutex<Db>,
    pub tools: Mutex<Option<FfmpegTools>>,
    pub encoder_matrix: Mutex<Option<EncoderMatrix>>,
    pub events: EventQueue,
    pub snapshot: Mutex<RecordingSnapshot>,
    pub library_root: Mutex<PathBuf>,
    pub cmd_tx: Mutex<Option<Sender<SupervisorCommand>>>,
    pub supervisor: Mutex<Option<JoinHandle<()>>>,
}

impl Inner {
    pub(crate) fn library_root(&self) -> PathBuf {
        lock(&self.library_root).clone()
    }

    /// Lazily locates FFmpeg/FFprobe (bundled → setting override → PATH) and caches the result.
    pub(crate) fn tools(&self) -> Result<FfmpegTools, AppError> {
        if let Some(tools) = lock(&self.tools).as_ref() {
            return Ok(tools.clone());
        }
        let override_path = {
            let db = lock(&self.db);
            settings::ffmpeg_path_override(&db)?
        };
        let bundled_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("ffmpeg")));
        let search = FfmpegSearch {
            bundled_dir,
            override_path,
        };
        let found = FfmpegTools::locate(&search)?;
        *lock(&self.tools) = Some(found.clone());
        Ok(found)
    }

    /// Lazily probes the encoder ladder once per process and caches the working matrix.
    pub(crate) fn encoder_matrix(&self) -> Result<EncoderMatrix, AppError> {
        if let Some(matrix) = lock(&self.encoder_matrix).as_ref() {
            return Ok(matrix.clone());
        }
        let tools = self.tools()?;
        let matrix = probe_all(&tools);
        *lock(&self.encoder_matrix) = Some(matrix.clone());
        Ok(matrix)
    }
}

/// Identifiers of a just-started recording session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingHandle {
    pub asset_id: String,
    pub session_id: String,
}

/// Result of saving a screenshot into the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedScreenshot {
    pub asset_id: String,
    pub rel_path: String,
    /// Absolute path of the saved PNG.
    pub path: PathBuf,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
}

/// Application facade. Cheap to wrap in `Arc` and share between the UI and worker threads.
pub struct AppService {
    pub(crate) inner: Arc<Inner>,
}

impl AppService {
    /// Opens the data directory (migrations), starts the supervisor thread, resolves the library
    /// root, and reconciles interrupted recordings from the journal. Recovery results are emitted
    /// as events (`LibraryChanged` / toasts) for the first frame to drain.
    pub fn open(paths: AppPaths) -> Result<Arc<Self>, AppError> {
        paths.ensure_dirs()?;
        let db = Db::open(&paths.db_path)?;
        let library_root = settings::resolve_library_root(&db, &paths)?;
        fs::create_dir_all(&library_root)?;
        for sub in [RECORDINGS_DIR, SCREENSHOTS_DIR, TRASH_DIR] {
            fs::create_dir_all(library_root.join(sub))?;
        }
        let inner = Arc::new(Inner {
            paths,
            db: Mutex::new(db),
            tools: Mutex::new(None),
            encoder_matrix: Mutex::new(None),
            events: EventQueue::new(),
            snapshot: Mutex::new(RecordingSnapshot::idle()),
            library_root: Mutex::new(library_root),
            cmd_tx: Mutex::new(None),
            supervisor: Mutex::new(None),
        });
        let (tx, rx) = mpsc::channel::<SupervisorCommand>();
        *lock(&inner.cmd_tx) = Some(tx);
        let worker_inner = Arc::clone(&inner);
        let handle = thread::Builder::new()
            .name("recording-supervisor".to_string())
            .spawn(move || run_supervisor(worker_inner, rx))
            .map_err(|e| AppError::Worker(format!("could not start recording supervisor: {e}")))?;
        *lock(&inner.supervisor) = Some(handle);

        let report = reconcile(&inner);
        for asset in &report.recovered {
            inner.events.push(AppEvent::LibraryChanged);
            inner.events.push(AppEvent::Toast {
                level: ToastLevel::Success,
                message: format!("Recovered an interrupted recording: {}", asset.name),
            });
        }
        for (_session_id, reason) in &report.failed {
            inner.events.push(AppEvent::Toast {
                level: ToastLevel::Warning,
                message: format!("Could not recover an interrupted recording: {reason}"),
            });
        }
        Ok(Arc::new(Self { inner }))
    }

    /// Event queue drained by the UI frame loop / headless loops.
    pub fn events(&self) -> &EventQueue {
        &self.inner.events
    }

    /// Resolved runtime paths.
    pub fn paths(&self) -> &AppPaths {
        &self.inner.paths
    }

    /// Current recording snapshot (cheap lock + clone; safe on the UI thread).
    pub fn snapshot(&self) -> RecordingSnapshot {
        lock(&self.inner.snapshot).clone()
    }

    /// Resolved, existing library root.
    pub fn library_root(&self) -> PathBuf {
        self.inner.library_root()
    }

    fn send(&self, command: SupervisorCommand) -> Result<(), AppError> {
        let guard = lock(&self.inner.cmd_tx);
        let Some(tx) = guard.as_ref() else {
            return Err(AppError::Worker("service is shut down".to_string()));
        };
        tx.send(command)
            .map_err(|_| AppError::Worker("recording supervisor is not running".to_string()))
    }

    // ----- Recording ---------------------------------------------------------------------

    /// Validates `plan` and queues a recording start. Returns immediately; progress arrives via
    /// events (`StateChanged`, `RecordingProgress`, `RecordingFinalized`, `Toast`).
    /// `test_source` replaces real capture with a paced synthetic `lavfi` source (tests/CLI).
    pub fn start_recording(
        &self,
        plan: CapturePlan,
        test_source: Option<TestSource>,
    ) -> Result<RecordingHandle, AppError> {
        plan.validate()?;
        if self.snapshot().state.is_active() {
            return Err(AppError::RecordingActive);
        }
        let asset_id = new_id();
        let session_id = new_id();
        let asset_name = plan
            .output_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| default_recording_name(&rustycorder_capture::local_now()));
        let request = StartRequest {
            plan,
            asset_id: asset_id.clone(),
            asset_name,
            session_id: session_id.clone(),
            now_ms: now_ms(),
            test_source,
        };
        self.send(SupervisorCommand::Start(Box::new(request)))?;
        Ok(RecordingHandle {
            asset_id,
            session_id,
        })
    }

    /// Pauses an active recording (seals the current segment and ends the FFmpeg process).
    pub fn pause_recording(&self) -> Result<(), AppError> {
        let snapshot = self.snapshot();
        if !snapshot.state.is_active() {
            return Err(AppError::NoRecording);
        }
        if snapshot.state != RecordingState::Recording {
            return Err(AppError::InvalidState(format!(
                "cannot pause while {}",
                snapshot.state.as_str()
            )));
        }
        self.send(SupervisorCommand::Pause)
    }

    /// Resumes a paused recording in a new segment.
    pub fn resume_recording(&self) -> Result<(), AppError> {
        let snapshot = self.snapshot();
        if snapshot.state != RecordingState::Paused {
            return Err(AppError::InvalidState(format!(
                "cannot resume while {}",
                snapshot.state.as_str()
            )));
        }
        self.send(SupervisorCommand::Resume)
    }

    /// Stops the recording; the supervisor seals, finalizes the MP4 and writes the library row.
    pub fn stop_recording(&self) -> Result<(), AppError> {
        if !self.snapshot().state.is_active() {
            return Err(AppError::NoRecording);
        }
        self.send(SupervisorCommand::Stop)
    }

    /// Cancels the recording, discarding its working files and journal session.
    pub fn cancel_recording(&self) -> Result<(), AppError> {
        if !self.snapshot().state.is_active() {
            return Err(AppError::NoRecording);
        }
        self.send(SupervisorCommand::Cancel)
    }

    /// Stops any active recording (finalizing it), joins the supervisor thread and closes the
    /// command channel. Call on app exit from a non-UI thread or after the UI has stopped.
    pub fn shutdown(&self) {
        let _ = self.send(SupervisorCommand::Shutdown);
        if let Some(handle) = lock(&self.inner.supervisor).take() {
            let _ = handle.join();
        }
        let _ = lock(&self.inner.cmd_tx).take();
    }

    // ----- Capture helpers ----------------------------------------------------------------

    /// Enumerates monitors in `EnumDisplayMonitors` order (worker thread / CLI; touches Win32).
    pub fn monitors(&self) -> Result<Vec<MonitorRef>, AppError> {
        Ok(list_monitors()?)
    }

    /// Lists active WASAPI capture (microphone) endpoints (worker thread / CLI; touches COM).
    pub fn microphones(&self) -> Result<Vec<AudioDevice>, AppError> {
        Ok(list_microphones()?)
    }

    /// Monitors as core references (same values, re-exported for convenience).
    pub fn core_monitors(&self) -> Result<Vec<CoreMonitorRef>, AppError> {
        self.monitors()
    }

    /// Encodes `image` to PNG, writes it atomically into the library (`screenshots/`), inserts
    /// the asset row and emits `ScreenshotSaved` + `LibraryChanged`. Worker thread / CLI only.
    pub fn save_screenshot(
        &self,
        image: &ScreenImage,
        stamp: &LocalStamp,
    ) -> Result<SavedScreenshot, AppError> {
        let root = self.inner.library_root();
        let png = encode_png(image)?;
        let rel = unique_screenshot_rel(stamp, |candidate| {
            resolve_in_library(&root, candidate)
                .map(|path| path.exists())
                .unwrap_or(true)
        });
        let abs = resolve_in_library(&root, &rel)?;
        if let Some(parent) = abs.parent() {
            fs::create_dir_all(parent)?;
        }
        atomic_write(&abs, &png)?;
        let bytes = png.len() as u64;
        let sha = sha256_hex(&png);
        let now = now_ms();
        let asset = Asset {
            id: new_id(),
            project_id: None,
            kind: AssetKind::Screenshot,
            name: default_screenshot_name(stamp),
            rel_path: rel.clone(),
            thumb_rel_path: None,
            bytes,
            sha256: Some(sha),
            duration_ms: None,
            width: Some(image.width),
            height: Some(image.height),
            fps: None,
            vcodec: None,
            acodec: None,
            created_at_ms: now,
            updated_at_ms: now,
            deleted_at_ms: None,
        };
        let asset_id = asset.id.clone();
        {
            let mut db = lock(&self.inner.db);
            db.insert_asset(&asset)?;
        }
        let abs = resolve_in_library(&root, &rel)?;
        self.inner.events.push(AppEvent::ScreenshotSaved {
            asset_id: asset_id.clone(),
            path: abs.clone(),
        });
        self.inner.events.push(AppEvent::LibraryChanged);
        Ok(SavedScreenshot {
            asset_id,
            rel_path: rel,
            path: abs,
            bytes,
            width: image.width,
            height: image.height,
        })
    }

    // ----- Settings -----------------------------------------------------------------------

    /// Loads record defaults (fallbacks for missing/corrupt values).
    pub fn record_defaults(&self) -> Result<RecordDefaults, AppError> {
        let db = lock(&self.inner.db);
        Ok(settings::load_record_defaults(&db)?)
    }

    /// Saves record defaults (clamped to valid ranges).
    pub fn save_record_defaults(&self, defaults: &RecordDefaults) -> Result<(), AppError> {
        let mut db = lock(&self.inner.db);
        settings::save_record_defaults(&mut db, defaults, now_ms())?;
        Ok(())
    }

    /// Loads general settings.
    pub fn general(&self) -> Result<GeneralSettings, AppError> {
        let db = lock(&self.inner.db);
        Ok(settings::load_general(&db)?)
    }

    /// Saves general settings.
    pub fn save_general(&self, general: &GeneralSettings) -> Result<(), AppError> {
        let mut db = lock(&self.inner.db);
        settings::save_general(&mut db, general, now_ms())?;
        Ok(())
    }

    /// Stores a new absolute library root and creates its folders.
    pub fn set_library_root(&self, root: &Path) -> Result<(), AppError> {
        {
            let mut db = lock(&self.inner.db);
            settings::set_library_root(&mut db, root, now_ms())?;
        }
        fs::create_dir_all(root)?;
        for sub in [RECORDINGS_DIR, SCREENSHOTS_DIR, TRASH_DIR] {
            fs::create_dir_all(root.join(sub))?;
        }
        *lock(&self.inner.library_root) = root.to_path_buf();
        self.inner.events.push(AppEvent::LibraryChanged);
        Ok(())
    }

    // ----- Library ------------------------------------------------------------------------

    /// Lists library assets (blocking DB read; call from a worker thread / CLI).
    pub fn list_assets(&self, filter: &AssetFilter) -> Result<Vec<Asset>, AppError> {
        let db = lock(&self.inner.db);
        Ok(db.list_assets(filter)?)
    }

    /// Counts assets matching `filter`.
    pub fn count_assets(&self, filter: &AssetFilter) -> Result<u64, AppError> {
        let db = lock(&self.inner.db);
        Ok(db.count_assets(filter)?)
    }

    /// Fetches a single asset row (may be soft-deleted; check `deleted_at_ms`).
    pub fn get_asset(&self, id: &str) -> Result<Option<Asset>, AppError> {
        let db = lock(&self.inner.db);
        Ok(db.get_asset(id)?)
    }

    /// Absolute path of an asset's media file (confined to the library root).
    pub fn asset_abs_path(&self, asset: &Asset) -> Result<PathBuf, AppError> {
        resolve_in_library(&self.inner.library_root(), &asset.rel_path)
    }

    /// Renames an asset (display name only; the file keeps its id-based folder).
    pub fn rename_asset(&self, id: &str, name: &str) -> Result<Asset, AppError> {
        let asset = {
            let mut db = lock(&self.inner.db);
            db.rename_asset(id, name, now_ms())?
        };
        self.inner.events.push(AppEvent::LibraryChanged);
        Ok(asset)
    }

    /// Moves an asset into a project (`None` = quick captures).
    pub fn move_asset_to_project(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> Result<Asset, AppError> {
        let asset = {
            let mut db = lock(&self.inner.db);
            db.move_asset_to_project(id, project_id, now_ms())?
        };
        self.inner.events.push(AppEvent::LibraryChanged);
        Ok(asset)
    }

    /// Soft-deletes an asset and moves its files to `trash/` (best effort). Returns `false` when
    /// the asset was already deleted or missing.
    pub fn delete_asset(&self, id: &str) -> Result<bool, AppError> {
        let root = self.inner.library_root();
        let existing = {
            let db = lock(&self.inner.db);
            db.get_asset(id)?
        };
        let Some(asset) = existing else {
            return Ok(false);
        };
        let removed = {
            let mut db = lock(&self.inner.db);
            db.soft_delete_asset(id, now_ms())?
        };
        if removed.is_none() {
            return Ok(false);
        }
        move_to_trash(&root, &asset);
        self.inner.events.push(AppEvent::LibraryChanged);
        Ok(true)
    }

    /// Creates a project.
    pub fn create_project(&self, name: &str, description: &str) -> Result<Project, AppError> {
        let mut db = lock(&self.inner.db);
        Ok(db.create_project(name, description, now_ms())?)
    }

    /// Lists projects (optionally including soft-deleted ones).
    pub fn list_projects(&self, include_deleted: bool) -> Result<Vec<Project>, AppError> {
        let db = lock(&self.inner.db);
        Ok(db.list_projects(include_deleted)?)
    }

    /// Gets a project row by id.
    pub fn get_project(&self, id: &str) -> Result<Option<Project>, AppError> {
        let db = lock(&self.inner.db);
        Ok(db.get_project(id)?)
    }

    /// Updates a project's name/description.
    pub fn update_project(
        &self,
        id: &str,
        name: &str,
        description: &str,
    ) -> Result<Project, AppError> {
        let mut db = lock(&self.inner.db);
        Ok(db.update_project(id, name, description, now_ms())?)
    }

    /// Soft-deletes a project; its assets return to quick captures (never deleted).
    pub fn soft_delete_project(&self, id: &str) -> Result<bool, AppError> {
        let mut db = lock(&self.inner.db);
        let removed = db.soft_delete_project(id, now_ms())?;
        if removed {
            self.inner.events.push(AppEvent::LibraryChanged);
        }
        Ok(removed)
    }
}

impl Drop for AppService {
    fn drop(&mut self) {
        // Closing the command channel makes the supervisor finish and exit even when the caller
        // forgot shutdown(); never join here (Drop may run on a UI thread).
        let _ = lock(&self.inner.cmd_tx).take();
    }
}

/// Moves an asset's files into `trash/` best effort (recordings move their whole asset folder).
fn move_to_trash(root: &Path, asset: &Asset) {
    let parts: Vec<&str> = asset.rel_path.split('/').collect();
    if asset.kind == AssetKind::Recording
        && parts.first() == Some(&RECORDINGS_DIR)
        && parts.len() >= 2
        && is_safe_rel_path(&asset.rel_path)
    {
        let src = root.join(RECORDINGS_DIR).join(parts[1]);
        let dst = root.join(TRASH_DIR).join(parts[1]);
        if src.exists() {
            let _ = fs::create_dir_all(root.join(TRASH_DIR));
            let _ = fs::rename(&src, &dst);
        }
        return;
    }
    if let Ok(src) = resolve_in_library(root, &asset.rel_path)
        && src.exists()
    {
        let dst_dir = root.join(TRASH_DIR).join(&asset.id);
        let _ = fs::create_dir_all(&dst_dir);
        if let Some(name) = src.file_name() {
            let _ = fs::rename(&src, dst_dir.join(name));
        }
    }
}
