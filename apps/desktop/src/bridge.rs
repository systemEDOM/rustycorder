//! Worker job runner and the UI bridge to `AppService` (events in, jobs out).
//!
//! Every blocking call (SQLite, Win32 enumeration, screenshot capture, timestamps) runs on a
//! named worker thread. Results come back over one `mpsc` channel and are applied on the UI
//! thread inside [`poll`]. Workers clone Rune's waker and wake the loop after sending, so `poll`
//! runs even when no input arrives. Handlers never call any of these blocking service methods.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use rune::{LiveRegion, TextEdit, Tx, Waker};
use rustycorder_app::{
    AppEvent, Asset, AssetFilter, AudioDevice, MonitorRef, Project, ProjectFilter, RecordDefaults,
    RecordingState, ToastLevel, capture_monitor, local_now,
};

use crate::state::{AppState, LIBRARY_LIMIT};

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
    Screenshot(Result<(), String>),
}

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
        AppEvent::RecordingProgress(progress) => s.progress = Some(progress),
        AppEvent::RecordingFinalized { path, .. } => {
            // The supervisor already emits the "Recording saved: …" toast; Home only records
            // the file name for the "Last saved" strip.
            s.last_saved = Some(file_name(&path));
            s.progress = None;
        }
        AppEvent::ScreenshotSaved { path, .. } => {
            s.last_saved = Some(file_name(&path));
            s.push_toast(ToastLevel::Success, "Screenshot saved");
            tx.announce("Screenshot saved", LiveRegion::Polite);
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
            s.push_toast(ToastLevel::Error, format!("Screenshot failed: {err}"));
            tx.announce(format!("Screenshot failed: {err}"), LiveRegion::Assertive);
        }
        // `ScreenshotSaved` + `LibraryChanged` events carry the success result.
        JobDone::Screenshot(Ok(())) => {}
    }
}

// ----- Spawners (worker-thread only calls into AppService) ----------------------------------

fn spawn_boot(s: &mut AppState) -> bool {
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
        let result = (|| -> Result<(), String> {
            let image = capture_monitor(&monitor).map_err(|e| e.to_string())?;
            let stamp = local_now();
            svc.save_screenshot(&image, &stamp)
                .map(|_| ())
                .map_err(|e| e.to_string())
        })();
        JobDone::Screenshot(result)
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

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}
