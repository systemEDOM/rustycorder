//! `.rcproj` bundle flows (M3-06 UI): export a project, export a library backup, and the
//! import preview → confirm/cancel state machine, plus pure helpers for file names, disposition
//! counts and toast copy. Live work always runs on worker threads via `bridge`; demo mode
//! (§`demo`) simulates the flow without dialogs or jobs.

use std::path::{Path, PathBuf};

use rune::{FileDialogOptions, LiveRegion, Tx};
use rustycorder_app::{
    Asset, AssetKind, BundleSummary, ImportDisposition, ImportPlan, ImportReport, Project,
    ToastLevel,
};

use crate::bridge;
use crate::demo::DEMO_NOW_MS;
use crate::state::AppState;

/// File name offered by the "Export backup…" save dialog.
pub const LIBRARY_BACKUP_FILE: &str = "rustycorder-library.rcproj";
/// Name of the synthetic bundle shown in demo mode.
pub const DEMO_BUNDLE_FILE: &str = "demo-project.rcproj";

/// An import preview waiting for the user to confirm or cancel.
pub struct ImportFlow {
    /// Bundle file being imported (or the synthetic name in demo mode).
    pub path: PathBuf,
    /// What the import would do, from `probe_bundle` (or the synthetic demo plan).
    pub plan: ImportPlan,
    /// True while `import_bundle` runs; Confirm and Cancel are disabled meanwhile.
    pub busy: bool,
}

/// What a bundle export job was for; decides the success toast copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportKind {
    Project { name: String },
    Backup,
}

/// How many assets of an import plan fall into each disposition category.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct DispositionCounts {
    pub new: usize,
    pub present: usize,
    pub renamed: usize,
}

/// Counts of `plan.assets` by disposition.
#[must_use]
pub fn disposition_counts(plan: &ImportPlan) -> DispositionCounts {
    let mut counts = DispositionCounts::default();
    for asset in &plan.assets {
        match asset.disposition {
            ImportDisposition::New => counts.new += 1,
            ImportDisposition::AlreadyPresent => counts.present += 1,
            ImportDisposition::ConflictRenamed => counts.renamed += 1,
        }
    }
    counts
}

/// Human label of one disposition.
#[must_use]
pub fn disposition_label(disposition: ImportDisposition) -> &'static str {
    match disposition {
        ImportDisposition::New => "New",
        ImportDisposition::AlreadyPresent => "Already present",
        ImportDisposition::ConflictRenamed => "Conflict, will be renamed",
    }
}

/// Compact badge text of one disposition.
#[must_use]
pub fn disposition_badge(disposition: ImportDisposition) -> &'static str {
    match disposition {
        ImportDisposition::New => "NEW",
        ImportDisposition::AlreadyPresent => "PRESENT",
        ImportDisposition::ConflictRenamed => "RENAMED",
    }
}

/// `New: 2 · Already present: 1 · Conflicts renamed: 1`.
#[must_use]
pub fn disposition_summary(counts: DispositionCounts) -> String {
    format!(
        "New: {} · Already present: {} · Conflicts renamed: {}",
        counts.new, counts.present, counts.renamed
    )
}

/// First eight characters of a bundle id (the short id shown in the preview).
#[must_use]
pub fn short_bundle_id(bundle_id: &str) -> String {
    bundle_id.chars().take(8).collect()
}

/// `1 project` / `2 projects` (and likewise `1 asset` / `3 assets`).
#[must_use]
pub fn plural(count: u32, one: &str, many: &str) -> String {
    if count == 1 {
        format!("{count} {one}")
    } else {
        format!("{count} {many}")
    }
}

/// ASCII-safe Windows file stem for a project name (falls back to `project`).
#[must_use]
pub fn sanitize_stem(name: &str) -> String {
    let mut out = String::new();
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, ' ' | '.' | '_') {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
    let trimmed = out
        .trim_matches(|ch: char| ch == ' ' || ch == '-' || ch == '.')
        .to_string();
    if trimmed.is_empty() {
        "project".to_string()
    } else {
        trimmed
    }
}

/// Default file name of a project export: `<sanitized project name>.rcproj`.
#[must_use]
pub fn project_export_file_name(project_name: &str) -> String {
    format!("{}.rcproj", sanitize_stem(project_name))
}

/// File-name portion of a bundle path (for toast copy).
#[must_use]
pub fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// `Exported Client onboarding walkthrough: 1 asset, 0 edits → Client onboarding walkthrough.rcproj`.
#[must_use]
pub fn project_export_message(name: &str, asset_count: u32, edit_count: u32, file: &str) -> String {
    format!(
        "Exported {name}: {}, {} → {file}",
        plural(asset_count, "asset", "assets"),
        plural(edit_count, "edit", "edits")
    )
}

/// `Backup exported: 6 assets → rustycorder-library.rcproj`.
#[must_use]
pub fn backup_export_message(asset_count: u32, file: &str) -> String {
    format!(
        "Backup exported: {} → {file}",
        plural(asset_count, "asset", "assets")
    )
}

/// `Imported: 1 project, 2 assets added, 1 duplicate skipped` (plus skipped presets when any).
#[must_use]
pub fn import_done_message(report: &ImportReport) -> String {
    let mut message = format!(
        "Imported: {}, {} added, {} skipped",
        plural(report.projects_added, "project", "projects"),
        plural(report.assets_added, "asset", "assets"),
        plural(report.assets_deduped, "duplicate", "duplicates")
    );
    if report.presets_skipped > 0 {
        message.push_str(&format!(
            " · {}",
            plural(report.presets_skipped, "preset skipped", "presets skipped")
        ));
    }
    message
}

// ----- AppState transitions -----------------------------------------------------------------

impl AppState {
    // ----- Import ---------------------------------------------------------------------------

    /// Header "Import bundle…": live opens a file dialog then probes the chosen bundle; demo
    /// opens the synthetic preview directly.
    pub fn on_import_bundle(&mut self, tx: &mut Tx) {
        if self.service.is_some() {
            if self.bundle_busy || self.import_flow.is_some() {
                return;
            }
            let options = FileDialogOptions {
                title: "Import RustyCorder bundle".to_string(),
                ..FileDialogOptions::default()
            }
            .filter("RustyCorder bundle", &["rcproj"]);
            tx.open_file(options, |s: &mut AppState, result, tx| match result {
                Ok(Some(path)) => s.begin_import_probe(path, tx),
                Ok(None) => {}
                Err(err) => {
                    let message = format!("Couldn't open the import dialog: {err}");
                    s.error_toast(&message, tx);
                }
            });
            return;
        }
        if !self.demo {
            return;
        }
        self.import_flow = Some(crate::scenes::demo_import_flow());
    }

    /// Starts the probe worker for the bundle at `path` (live only).
    pub fn begin_import_probe(&mut self, path: PathBuf, tx: &mut Tx) {
        if self.service.is_none() || self.bundle_busy {
            return;
        }
        if bridge::spawn_probe_bundle(self, path) {
            self.bundle_busy = true;
        } else {
            self.error_toast("Couldn't start the bundle check worker", tx);
        }
    }

    /// Confirm in the import preview: worker job in live mode, local apply in demo mode.
    pub fn confirm_import(&mut self, tx: &mut Tx) {
        if self.service.is_some() {
            let Some(flow) = self.import_flow.as_mut() else {
                return;
            };
            if flow.busy {
                return;
            }
            let path = flow.path.clone();
            flow.busy = true;
            if !bridge::spawn_import_bundle(self, path) {
                if let Some(flow) = self.import_flow.as_mut() {
                    flow.busy = false;
                }
                self.error_toast("Couldn't start the bundle import worker", tx);
            }
            return;
        }
        if self.demo {
            self.confirm_import_demo(tx);
        }
    }

    /// Cancel in the import preview: closes it without touching the library.
    pub fn cancel_import(&mut self) {
        if self.import_flow.as_ref().is_some_and(|flow| flow.busy) {
            return;
        }
        self.import_flow = None;
    }

    /// Demo confirm: adds the planned project and its `New` assets locally, then toasts counts.
    fn confirm_import_demo(&mut self, tx: &mut Tx) {
        let Some(flow) = self.import_flow.take() else {
            return;
        };
        let plan = flow.plan;
        let base_ms = DEMO_NOW_MS + 10_000;
        let mut new_projects: Vec<String> = Vec::new();
        for project in &plan.projects {
            if matches!(
                project.disposition,
                ImportDisposition::New | ImportDisposition::ConflictRenamed
            ) {
                self.demo_seq += 1;
                let id = format!("demo-proj-import-{}", self.demo_seq);
                let stamp = base_ms + i64::from(self.demo_seq);
                self.projects.push(Project {
                    id: id.clone(),
                    name: project.name.clone(),
                    description: "Imported from a bundle (demo data).".to_string(),
                    created_at_ms: stamp,
                    updated_at_ms: stamp,
                    deleted_at_ms: None,
                });
                new_projects.push(id);
            }
        }
        let first_project = new_projects.first().cloned();
        let mut assets_added: u32 = 0;
        let mut deduped: u32 = 0;
        for planned in &plan.assets {
            match planned.disposition {
                ImportDisposition::New => {
                    self.demo_seq += 1;
                    let seq = self.demo_seq;
                    let id = format!("demo-import-asset-{seq}");
                    let (rel_path, duration_ms, fps, vcodec, acodec) =
                        if planned.kind == AssetKind::Recording {
                            (
                                format!("recordings/{id}/video.mp4"),
                                Some(24_000),
                                Some(30.0),
                                Some("h264"),
                                Some("aac"),
                            )
                        } else {
                            (format!("screenshots/{id}.png"), None, None, None, None)
                        };
                    let stamp = base_ms + i64::from(seq);
                    self.library.insert(
                        0,
                        Asset {
                            id,
                            project_id: first_project.clone(),
                            kind: planned.kind,
                            name: planned.name.clone(),
                            rel_path,
                            thumb_rel_path: None,
                            bytes: planned.bytes.max(1),
                            sha256: planned.sha256.clone(),
                            duration_ms,
                            width: Some(1920),
                            height: Some(1080),
                            fps,
                            vcodec: vcodec.map(str::to_string),
                            acodec: acodec.map(str::to_string),
                            created_at_ms: stamp,
                            updated_at_ms: stamp,
                            deleted_at_ms: None,
                        },
                    );
                    assets_added += 1;
                }
                ImportDisposition::AlreadyPresent => deduped += 1,
                // Demo keeps the synthetic flow deterministic and never renames: the
                // conflict-renamed row is previewed but only `New` assets are inserted.
                ImportDisposition::ConflictRenamed => {}
            }
        }
        let report = ImportReport {
            bundle_id: plan.bundle_id.clone(),
            scope: plan.scope,
            projects_added: new_projects.len() as u32,
            assets_added,
            assets_deduped: deduped,
            assets_renamed: 0,
            edits_imported: plan.edits,
            presets_imported: plan.presets,
            presets_skipped: 0,
        };
        let message = import_done_message(&report);
        self.push_toast(ToastLevel::Success, message.clone());
        tx.announce(message, LiveRegion::Polite);
        self.bump();
    }

    // ----- Export ---------------------------------------------------------------------------

    /// `project-export-<id>`: live shows a save dialog then exports on a worker; demo toasts.
    pub fn on_export_project(&mut self, project_id: String, project_name: String, tx: &mut Tx) {
        if self.bundle_busy {
            return;
        }
        if self.service.is_some() {
            let options = FileDialogOptions {
                title: "Export project bundle".to_string(),
                file_name: Some(project_export_file_name(&project_name)),
                ..FileDialogOptions::default()
            }
            .filter("RustyCorder bundle", &["rcproj"]);
            tx.save_file(options, move |s: &mut AppState, result, tx| match result {
                Ok(Some(path)) => {
                    s.begin_project_export(project_id.clone(), project_name.clone(), path, tx);
                }
                Ok(None) => {}
                Err(err) => {
                    let message = format!("Couldn't open the save dialog: {err}");
                    s.error_toast(&message, tx);
                }
            });
            return;
        }
        if !self.demo {
            return;
        }
        let asset_count = self
            .library
            .iter()
            .filter(|asset| asset.project_id.as_deref() == Some(project_id.as_str()))
            .count() as u32;
        let file = project_export_file_name(&project_name);
        let message = project_export_message(&project_name, asset_count, 0, &file);
        self.push_toast(ToastLevel::Success, message.clone());
        tx.announce(message, LiveRegion::Polite);
    }

    /// Starts the project-bundle export worker once the save dialog returned `path`.
    pub fn begin_project_export(
        &mut self,
        project_id: String,
        project_name: String,
        path: PathBuf,
        tx: &mut Tx,
    ) {
        if self.service.is_none() || self.bundle_busy {
            return;
        }
        if bridge::spawn_export_project_bundle(self, project_id, project_name, path) {
            self.bundle_busy = true;
        } else {
            self.error_toast("Couldn't start the bundle export worker", tx);
        }
    }

    /// Header "Export backup…": live shows a save dialog then exports the library; demo toasts.
    pub fn on_export_backup(&mut self, tx: &mut Tx) {
        if self.bundle_busy {
            return;
        }
        if self.service.is_some() {
            let options = FileDialogOptions {
                title: "Export library backup".to_string(),
                file_name: Some(LIBRARY_BACKUP_FILE.to_string()),
                ..FileDialogOptions::default()
            }
            .filter("RustyCorder bundle", &["rcproj"]);
            tx.save_file(options, |s: &mut AppState, result, tx| match result {
                Ok(Some(path)) => s.begin_backup_export(path, tx),
                Ok(None) => {}
                Err(err) => {
                    let message = format!("Couldn't open the save dialog: {err}");
                    s.error_toast(&message, tx);
                }
            });
            return;
        }
        if !self.demo {
            return;
        }
        let message = backup_export_message(self.library.len() as u32, LIBRARY_BACKUP_FILE);
        self.push_toast(ToastLevel::Success, message.clone());
        tx.announce(message, LiveRegion::Polite);
    }

    /// Starts the library-backup export worker once the save dialog returned `path`.
    pub fn begin_backup_export(&mut self, path: PathBuf, tx: &mut Tx) {
        if self.service.is_none() || self.bundle_busy {
            return;
        }
        if bridge::spawn_export_library_bundle(self, path) {
            self.bundle_busy = true;
        } else {
            self.error_toast("Couldn't start the backup worker", tx);
        }
    }
}

// ----- Worker job results (applied on the UI thread) -----------------------------------------

/// Applies a finished bundle export job (project or library backup).
pub(crate) fn apply_bundle_exported(
    s: &mut AppState,
    kind: ExportKind,
    result: Result<BundleSummary, String>,
    tx: &mut Tx,
) {
    s.bundle_busy = false;
    match result {
        Ok(summary) => {
            let file = file_name_of(&summary.path);
            let message = match &kind {
                ExportKind::Project { name } => {
                    project_export_message(name, summary.asset_count, summary.edit_count, &file)
                }
                ExportKind::Backup => backup_export_message(summary.asset_count, &file),
            };
            s.push_toast(ToastLevel::Success, message.clone());
            tx.announce(message, LiveRegion::Polite);
        }
        Err(err) => {
            let message = match &kind {
                ExportKind::Project { .. } => format!("Project export failed: {err}"),
                ExportKind::Backup => format!("Backup export failed: {err}"),
            };
            s.error_toast(&message, tx);
        }
    }
}

/// Applies a finished import probe: opens the preview panel or reports an invalid bundle.
pub(crate) fn apply_bundle_probed(
    s: &mut AppState,
    path: PathBuf,
    result: Result<ImportPlan, String>,
    tx: &mut Tx,
) {
    s.bundle_busy = false;
    match result {
        Ok(plan) => {
            if s.import_flow.is_none() {
                s.import_flow = Some(ImportFlow {
                    path,
                    plan,
                    busy: false,
                });
            }
        }
        Err(err) => {
            let message = format!("Invalid bundle: {err}");
            s.error_toast(&message, tx);
        }
    }
}

/// Applies a finished import: closes the preview, refreshes projects and toasts the counts
/// (the service already emitted `LibraryChanged`, which reloads assets).
pub(crate) fn apply_bundle_imported(
    s: &mut AppState,
    result: Result<ImportReport, String>,
    projects: Option<Result<Vec<Project>, String>>,
    tx: &mut Tx,
) {
    s.import_flow = None;
    if let Some(Ok(list)) = projects {
        s.projects = list;
    }
    match result {
        Ok(report) => {
            let message = import_done_message(&report);
            s.push_toast(ToastLevel::Success, message.clone());
            tx.announce(message, LiveRegion::Polite);
            s.bump();
        }
        Err(err) => {
            let message = format!("Import failed: {err}");
            s.error_toast(&message, tx);
        }
    }
}
